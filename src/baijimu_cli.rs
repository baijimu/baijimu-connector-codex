use anyhow::{bail, Context, Result};
use baijimu_cmodel_core::CModelResponse;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const BAIJIMU_BINARY_ENV: &str = "CODEX_DESKTOP_BAIJIMU_BINARY";
const WORKSPACE_PAGE_SIZE: u64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthStatus {
    pub authenticated: bool,
    pub base_url: String,
    pub all_user_workspaces: bool,
    pub workspace_ids: Vec<u64>,
}

impl AuthStatus {
    pub fn covers_workspace(&self, workspace_id: u64) -> bool {
        self.authenticated
            && workspace_id > 0
            && (self.all_user_workspaces || self.workspace_ids.contains(&workspace_id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthStatusContract {
    authenticated: bool,
    base_url: String,
    all_user_workspaces: bool,
    workspace_ids: Vec<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceListContract {
    list: Vec<WorkspaceContract>,
    total_pages: u64,
}

#[derive(Clone, Debug, Deserialize)]
struct WorkspaceContract {
    id: u64,
    name: String,
}

struct WorkspacePage {
    items: Vec<WorkspaceContract>,
    total_pages: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LlmCredentialContract {
    created: bool,
    key_type: String,
    workspace_id: u64,
    project_id: Option<u64>,
    credential: String,
}

pub fn command() -> Result<Command> {
    Ok(Command::new(binary()?))
}

pub fn auth_status() -> Result<AuthStatus> {
    let contract: AuthStatusContract = run_json("auth status", &["auth", "status", "--json"])?;
    parse_auth_status(contract)
}

fn parse_auth_status(contract: AuthStatusContract) -> Result<AuthStatus> {
    if contract.authenticated && !contract.all_user_workspaces && contract.workspace_ids.is_empty()
    {
        bail!("baijimu CLI 报告已认证，但授权工作区为空");
    }
    Ok(AuthStatus {
        authenticated: contract.authenticated,
        base_url: required_text(contract.base_url, "auth status.baseUrl")?,
        all_user_workspaces: contract.all_user_workspaces,
        workspace_ids: positive_unique_ids(contract.workspace_ids, "auth status.workspaceIds")?,
    })
}

#[derive(Debug, Default)]
pub struct WorkspaceDiscovery {
    pub workspaces: Vec<Workspace>,
    pub failures: BTreeMap<u64, String>,
}

pub fn discover_workspaces(auth: &AuthStatus) -> Result<WorkspaceDiscovery> {
    let mut result = WorkspaceDiscovery::default();
    if !auth.authenticated {
        return Ok(result);
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    if auth.all_user_workspaces {
        result.workspaces = list_workspaces(deadline)?;
        return Ok(result);
    }

    // Bound both subprocess concurrency and the entire discovery operation.
    const MAX_PARALLEL_LOOKUPS: usize = 4;
    for batch in auth.workspace_ids.chunks(MAX_PARALLEL_LOOKUPS) {
        if Instant::now() >= deadline {
            for &id in batch {
                result
                    .failures
                    .insert(id, "工作区发现超过 15 秒期限".to_string());
            }
            continue;
        }
        std::thread::scope(|scope| {
            let lookups = batch
                .iter()
                .map(|&id| {
                    (
                        id,
                        scope.spawn(move || {
                            let remaining = deadline
                                .checked_duration_since(Instant::now())
                                .context("工作区发现超过 15 秒期限")?;
                            get_workspace_with_timeout(id, remaining.min(Duration::from_secs(10)))
                        }),
                    )
                })
                .collect::<Vec<_>>();
            for (id, lookup) in lookups {
                match lookup
                    .join()
                    .unwrap_or_else(|_| anyhow::bail!("工作区查询线程异常"))
                {
                    Ok(workspace) => result.workspaces.push(workspace),
                    Err(error) => {
                        result.failures.insert(id, format!("{error:#}"));
                    }
                }
            }
        });
    }
    Ok(result)
}

fn list_workspaces(deadline: Instant) -> Result<Vec<Workspace>> {
    let mut page = 1_u64;
    let mut workspaces = BTreeMap::new();
    loop {
        let page_text = page.to_string();
        let page_size_text = WORKSPACE_PAGE_SIZE.to_string();
        let contract: WorkspaceListContract = cmodel_data(
            run_json_with_timeout(
                "workspace list",
                &[
                    "workspace",
                    "list",
                    "--json",
                    "--page",
                    &page_text,
                    "--page-size",
                    &page_size_text,
                ],
                deadline
                    .checked_duration_since(std::time::Instant::now())
                    .context("工作区发现超过 15 秒期限")?,
            )?,
            "workspace list",
        )?;
        let result = WorkspacePage {
            items: contract.list,
            total_pages: contract.total_pages,
        };
        for workspace in result.items {
            if workspace.id == 0 {
                bail!("baijimu CLI workspace list 返回了非法工作区 ID");
            }
            let name = required_text(workspace.name, "workspace list.data.list[].name")?;
            workspaces.insert(
                workspace.id,
                Workspace {
                    id: workspace.id,
                    name,
                },
            );
        }
        let total_pages = result.total_pages.max(1);
        if page >= total_pages {
            break;
        }
        page += 1;
    }
    Ok(workspaces.into_values().collect())
}

pub fn get_workspace(workspace_id: u64) -> Result<Workspace> {
    get_workspace_with_timeout(workspace_id, Duration::from_secs(10))
}

fn get_workspace_with_timeout(workspace_id: u64, timeout: Duration) -> Result<Workspace> {
    require_workspace_id(workspace_id)?;
    let args = workspace_get_args(workspace_id);
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    let workspace: WorkspaceContract = cmodel_data(
        run_json_with_timeout("workspace get", &args, timeout)?,
        "workspace get",
    )?;
    if workspace.id != workspace_id {
        bail!(
            "baijimu CLI workspace get 返回的工作区不匹配：expected={workspace_id}, actual={}",
            workspace.id
        );
    }
    Ok(Workspace {
        id: workspace.id,
        name: required_text(workspace.name, "workspace get.data.name")?,
    })
}

pub fn create_llm_credential(workspace_id: u64) -> Result<String> {
    require_workspace_id(workspace_id)?;
    let workspace_text = workspace_id.to_string();
    let contract: LlmCredentialContract = run_json(
        "workspace llm-credential create",
        &[
            "workspace",
            "llm-credential",
            "create",
            "--json",
            "--workspace-id",
            &workspace_text,
            "--show-secret",
        ],
    )?;
    if !contract.created || contract.key_type != "llmCredential" {
        bail!("baijimu CLI 未确认 LLM credential 已创建");
    }
    if contract.workspace_id != workspace_id || contract.project_id.is_some() {
        bail!("baijimu CLI 返回的 LLM credential 归属不匹配");
    }
    required_text(
        contract.credential,
        "workspace llm-credential create.credential",
    )
}

fn binary() -> Result<PathBuf> {
    let value = env::var_os(BAIJIMU_BINARY_ENV)
        .filter(|value| !value.is_empty())
        .context("Bridge Agent 未注入平台管理的 baijimu CLI 绝对路径；请升级或重启 Bridge Agent")?;
    validate_binary_path(PathBuf::from(value))
}

fn validate_binary_path(path: PathBuf) -> Result<PathBuf> {
    if !path.is_absolute() {
        bail!("{BAIJIMU_BINARY_ENV} 必须是绝对路径，不能依赖 PATH 查找")
    }
    if !Path::new(&path).is_file() {
        bail!("Bridge Agent 注入的 baijimu CLI 不存在：{}", path.display())
    }
    Ok(path)
}

fn run_json<T>(operation: &str, args: &[&str]) -> Result<T>
where
    T: DeserializeOwned,
{
    run_json_with_timeout(operation, args, std::time::Duration::from_secs(10))
}

fn run_json_with_timeout<T: DeserializeOwned>(
    operation: &str,
    args: &[&str],
    timeout: std::time::Duration,
) -> Result<T> {
    let output = crate::child_process::output(command()?.args(args), timeout)
        .map_err(|error| anyhow::anyhow!("baijimu CLI {operation} 执行失败：{error:#}"))?;
    if !output.status.success() {
        let detail = command_failure(&output.stdout, &output.stderr);
        bail!(
            "baijimu CLI {operation} 失败{}",
            if detail.is_empty() {
                String::new()
            } else {
                format!("：{detail}")
            }
        );
    }
    crate::json_compat::from_slice(&output.stdout)
        .with_context(|| format!("baijimu CLI {operation} 未返回合法 JSON"))
}

fn cmodel_data<T>(response: CModelResponse<T>, operation: &str) -> Result<T> {
    if !response.is_success() {
        bail!("baijimu CLI {operation} 失败（{}）", response.error_code());
    }
    response
        .into_data()
        .with_context(|| format!("baijimu CLI {operation} 成功响应缺少 data"))
}

fn required_text(value: String, field: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        bail!("baijimu CLI 响应缺少 {field}");
    }
    Ok(value.to_string())
}

fn require_workspace_id(workspace_id: u64) -> Result<()> {
    if workspace_id == 0 {
        bail!("工作区 ID 必须大于 0");
    }
    Ok(())
}

fn workspace_get_args(workspace_id: u64) -> Vec<String> {
    vec![
        "workspace".to_string(),
        "get".to_string(),
        "--workspace-id".to_string(),
        workspace_id.to_string(),
        "--json".to_string(),
    ]
}

fn positive_unique_ids(mut ids: Vec<u64>, field: &str) -> Result<Vec<u64>> {
    if ids.contains(&0) {
        bail!("baijimu CLI 响应中的 {field} 包含非法 ID");
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn compact_error(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(400)
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliFailureEnvelope {
    contract_version: String,
    error_code: baijimu_cmodel_core::ErrorCode,
    data: Option<CliFailureDetails>,
}

#[derive(Deserialize)]
struct CliFailureDetails {
    message: Option<String>,
}

fn command_failure(stdout: &[u8], stderr: &[u8]) -> String {
    let mut details = Vec::new();
    // Read only failure fields; stdout can contain secret delivery on success.
    if let Ok(response) = crate::json_compat::from_slice::<CliFailureEnvelope>(stdout) {
        if response.contract_version == "1.0.0" && response.error_code.as_str() != "0" {
            details.push(response.error_code.to_string());
            if let Some(message) = response.data.and_then(|data| data.message) {
                details.push(message);
            }
        }
    } else if let Ok(response) = crate::json_compat::from_slice::<serde_json::Value>(stdout) {
        if response["error"]["kind"] == "CLIENT_ERROR" {
            if let Some(message) = response["error"]["message"].as_str() {
                details.push(message.to_string());
            }
        }
    }
    let diagnostic = crate::json_compat::from_slice::<serde_json::Value>(stderr).ok();
    if let Some(diagnostic) = diagnostic.filter(|value| value["kind"] == "REQUEST_CONTEXT") {
        if let Some(message) = diagnostic["message"].as_str() {
            details.push(message.to_string());
        }
    } else {
        let text = String::from_utf8_lossy(stderr);
        if !text.trim().is_empty() {
            details.push(text.trim().to_string());
        }
    }
    compact_error(&details.join("；"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_failure_preserves_owner_code_and_request_context_without_dumping_stdout() {
        let stdout = br#"{"contractVersion":"1.0.0","errorCode":"FORBIDDEN","data":null}"#;
        let stderr = r#"{"kind":"REQUEST_CONTEXT","context":{"workspaceId":1560,"projectId":8073},"message":"本次请求工作区 1560，项目 8073；请用 --workspace-id 选择目标"}"#.as_bytes();
        let detail = command_failure(stdout, stderr);
        assert!(detail.contains("FORBIDDEN"));
        assert!(detail.contains("1560"));
        assert!(detail.contains("8073"));
        assert!(detail.contains("--workspace-id"));
        let secret = br#"{"contractVersion":"1.0.0","errorCode":"0","data":{"credential":"fixture-secret"}}"#;
        assert!(!command_failure(secret, b"process failed").contains("fixture-secret"));
        let failure = br#"{"contractVersion":"1.0.0","errorCode":"DENIED","data":{"message":"scope denied","credential":"fixture-secret"}}"#;
        let detail = command_failure(failure, b"");
        assert!(detail.contains("DENIED"));
        assert!(detail.contains("scope denied"));
        assert!(!detail.contains("fixture-secret"));
    }

    #[test]
    fn cli_failure_preserves_local_error_and_handles_non_json_stderr() {
        let stdout =
            br#"{"error":{"kind":"CLIENT_ERROR","message":"workspace 999 has no credential"}}"#;
        assert!(command_failure(stdout, b"").contains("999"));
        assert_eq!(
            command_failure(b"invalid output", b"cannot start process"),
            "cannot start process"
        );
    }

    #[test]
    fn auth_status_accepts_cli_0128_without_a_default_workspace() {
        let contract = crate::json_compat::from_slice(
            br#"{
            "authenticated":true,"baseUrl":"https://example.test",
            "allUserWorkspaces":false,"workspaceIds":[42,7,42]
        }"#,
        )
        .unwrap();
        let status = parse_auth_status(contract).unwrap();
        assert_eq!(status.workspace_ids, vec![7, 42]);
        assert!(status.covers_workspace(42));
        assert!(!status.covers_workspace(99));
    }

    #[test]
    fn dynamic_authorization_is_not_a_fixed_workspace_enumeration() {
        let contract = crate::json_compat::from_slice(
            br#"{
            "authenticated":true,"baseUrl":"https://example.test",
            "allUserWorkspaces":true,"workspaceIds":[]
        }"#,
        )
        .unwrap();
        let mut status = parse_auth_status(contract).unwrap();
        assert!(status.covers_workspace(99));
        assert!(!status.covers_workspace(0));
        status.authenticated = false;
        assert!(!status.covers_workspace(99));
    }

    #[test]
    fn fixed_empty_scope_and_missing_scope_contract_are_rejected() {
        let contract = crate::json_compat::from_slice(
            br#"{
            "authenticated":true,"baseUrl":"https://example.test",
            "allUserWorkspaces":false,"workspaceIds":[]
        }"#,
        )
        .unwrap();
        assert!(parse_auth_status(contract).is_err());
        assert!(crate::json_compat::from_slice::<AuthStatusContract>(
            br#"{
            "authenticated":true,"baseUrl":"https://example.test","workspaceIds":[42]
        }"#
        )
        .is_err());
    }

    #[test]
    fn workspace_contract_rejects_failed_envelopes() {
        let envelope: CModelResponse<WorkspaceContract> = crate::json_compat::from_slice(
            r#"{
                "errorCode": "BAIJIMU_UNAUTHORIZED",
                "value": "这个旧字段必须被忽略",
                "data": null
            }"#
            .as_bytes(),
        )
        .unwrap();
        let error = cmodel_data(envelope, "workspace get").unwrap_err();
        assert!(error.to_string().contains("BAIJIMU_UNAUTHORIZED"));
        assert!(!error.to_string().contains("这个旧字段必须被忽略"));
    }

    #[test]
    fn workspace_get_uses_the_current_cli_workspace_option_contract() {
        assert_eq!(
            workspace_get_args(1272),
            vec!["workspace", "get", "--workspace-id", "1272", "--json"]
        );
    }

    #[test]
    fn llm_credential_contract_exposes_only_the_typed_secret_field() {
        let contract: LlmCredentialContract = crate::json_compat::from_slice(
            br#"{
                "created": true,
                "keyType": "llmCredential",
                "workspaceId": 642,
                "projectId": null,
                "agentConfigId": null,
                "agentSessionId": null,
                "sessionId": null,
                "maskedLlmCredential": "secret****tail",
                "credential": "workspace-llm-secret",
                "llmCredential": "workspace-llm-secret",
                "apiKey": "workspace-llm-secret"
            }"#,
        )
        .unwrap();
        assert!(contract.created);
        assert_eq!(contract.workspace_id, 642);
        assert_eq!(contract.credential, "workspace-llm-secret");
    }

    #[test]
    fn invalid_workspace_ids_fail_closed() {
        assert!(require_workspace_id(0).is_err());
        assert!(positive_unique_ids(vec![642, 0], "workspaceIds").is_err());
    }

    #[test]
    fn managed_cli_path_requires_an_absolute_existing_file() {
        assert!(validate_binary_path(PathBuf::from("baijimu")).is_err());
        let executable = std::env::current_exe().unwrap();
        assert_eq!(
            validate_binary_path(executable.clone()).unwrap(),
            executable
        );
    }
}
