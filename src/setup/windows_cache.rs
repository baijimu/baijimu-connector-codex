//! Only the successful MSIX installation identifies the cache entry to keep.
//! Serialize claiming stale names with the next install, never the slow unlink.
use super::contract::PackageRecovery;
use std::{fs, io, path::Path, sync::Mutex};

static ATTEMPT: Mutex<u64> = Mutex::new(0);

pub(super) fn begin() -> u64 {
    let mut current = ATTEMPT.lock().unwrap_or_else(|err| err.into_inner());
    *current += 1;
    *current
}

fn digest(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn plain_directory(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_dir()
}

fn retire(attempt: u64, path: &Path) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".retired");
    let retired = Path::new(&name);
    // Retry interrupted cleanup without ever unlinking a live cache path.
    if retired.try_exists()? {
        fs::remove_file(retired)?;
    }
    {
        let current = ATTEMPT.lock().unwrap_or_else(|err| err.into_inner());
        if *current != attempt || !path.try_exists()? {
            return Ok(());
        }
        if !fs::symlink_metadata(path)?.is_file() {
            return Ok(());
        }
        fs::rename(path, retired)?;
    }
    fs::remove_file(retired)
}

pub(super) fn cleanup(attempt: u64, state: &Path, installed: &PackageRecovery) {
    let packages = state.join("packages");
    let path = Path::new(&installed.package_path);
    let Some(name) = path.file_name() else { return };
    if !digest(&installed.sha256)
        || path.extension().is_none_or(|ext| ext != "msix")
        || !plain_directory(&packages)
        || !plain_directory(&packages.join(&installed.sha256))
        || path != packages.join(&installed.sha256).join(name)
        || !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
    {
        eprintln!("当前 MSIX 缓存无法确认，跳过清理");
        return;
    }
    if let Err(err) = retire(attempt, &state.join("package-recovery.json")) {
        eprintln!("清理 MSIX 重试记录失败: {err}");
    }
    let entries = match fs::read_dir(&packages) {
        Ok(entries) => entries,
        Err(err) => {
            eprintln!("读取 MSIX 缓存目录失败: {err}");
            return;
        }
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let hash = entry.file_name();
        let Some(hash) = hash.to_str() else { continue };
        if !digest(hash) || hash.eq_ignore_ascii_case(&installed.sha256) || !plain_directory(&dir) {
            continue;
        }
        if let Err(err) = retire(attempt, &dir.join(name)) {
            eprintln!("清理旧版 MSIX 失败: {err}");
            continue;
        }
        // Empty directories only. Never recursively delete unrelated content.
        let current = ATTEMPT.lock().unwrap_or_else(|err| err.into_inner());
        if *current != attempt {
            return;
        }
        let _ = fs::remove_dir(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_verified_installer_and_retires_only_superseded_packages() {
        let state = std::env::temp_dir().join(format!("msix-cache-{}", rand::random::<u64>()));
        let root = state.join("packages");
        let seed = |hash: &str| {
            let dir = root.join(hash);
            fs::create_dir_all(&dir).unwrap();
            let file = dir.join("test.msix");
            fs::write(&file, hash).unwrap();
            file
        };
        let hash = "a".repeat(64);
        let current = seed(&hash);
        let old = seed(&"B".repeat(64));
        let mixed = seed(&"c".repeat(64));
        let other = mixed.with_file_name("other.msix");
        fs::write(&other, b"unrelated").unwrap();
        let unknown = seed("other");
        let interrupted = seed(&"d".repeat(64));
        let retired = interrupted.with_extension("msix.retired");
        fs::rename(&interrupted, &retired).unwrap();
        let receipt = state.join("package-recovery.json");
        fs::write(&receipt, b"recovery").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(unknown.parent().unwrap(), root.join("e".repeat(64))).unwrap();
        let result: super::super::contract::InstallerResultEnvelope =
            serde_json::from_value(serde_json::json!({
                "ok": true,
                "installedPackage": {
                    "sha256": hash, "packagePath": current, "requiresElevation": false
                }
            }))
            .unwrap();
        let installed = result.installed_package.unwrap();
        let stale = begin();
        let live = begin();
        cleanup(stale, &state, &installed);
        assert!(receipt.exists() && old.exists());
        let mut wrong = installed.clone();
        wrong.sha256 = "f".repeat(64);
        cleanup(live, &state, &wrong);
        assert!(receipt.exists() && old.exists());
        cleanup(live, &state, &installed);
        assert_eq!(fs::read_to_string(&current).unwrap(), hash);
        assert!(!old.parent().unwrap().exists());
        assert!(!mixed.exists() && other.exists() && unknown.exists());
        assert!(!receipt.exists() && !retired.exists());
        fs::remove_dir_all(state).unwrap();
    }
}
