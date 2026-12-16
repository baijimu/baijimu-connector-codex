export function connectorStartupRetryable(error) {
  const code = String(
    error?.code || error?.data?.code || error?.data?.error?.code || "",
  ).toLowerCase();
  const message = error instanceof Error
    ? error.message.toLowerCase()
    : String(error || "").toLowerCase();
  return code === "connector_initializing"
    || code === "state_committing"
    || message.includes("state_committing")
    || message.includes("connector_initializing")
    || message.includes("正在初始化 codex connector");
}

function positiveInteger(value) {
  const number = Number(value);
  return Number.isInteger(number) && number > 0 ? number : null;
}

export function normalizeCredentialState(value) {
  const input = value && typeof value === "object" ? value : {};
  const workspaces = Array.isArray(input.workspaces)
    ? input.workspaces
        .map((workspace) => ({
          workspaceId: positiveInteger(workspace?.workspaceId),
          name: String(workspace?.name || "").trim(),
          authorized: workspace?.authorized === true && workspace?.authorizationCheckFailed !== true,
          authorizationCheckFailed: workspace?.authorizationCheckFailed === true,
          configured: workspace?.configured === true,
          userIds: Array.isArray(workspace?.userIds) ? workspace.userIds.map(positiveInteger).filter(Boolean) : [],
        }))
        .filter((workspace) => workspace.workspaceId)
    : [];
  const profiles = Array.isArray(input.profiles)
    ? input.profiles.map(normalizeProfile).filter(Boolean)
    : [];
  const codexWorkspaces = Array.isArray(input.codexWorkspaces)
    ? input.codexWorkspaces.map(normalizeCodexWorkspace).filter(Boolean)
    : [];
  const activeCodexWorkspaceId = String(input.activeCodexWorkspaceId || "default").trim() || "default";
  return {
    activeMode: input.activeMode === "chatgpt" ? "chatgpt" : "baijimu",
    currentWorkspaceId: positiveInteger(input.currentWorkspaceId),
    activeWorkspaceId: positiveInteger(input.activeWorkspaceId),
    codexConfigured: input.codexConfigured === true,
    credentialStatus: String(input.credentialStatus || "not_configured"),
    activeProfile: normalizeProfile(input.activeProfile),
    profiles,
    workspaces,
    codexWorkspaces,
    activeCodexWorkspaceId,
    activeCodexWorkspace: normalizeCodexWorkspace(input.activeCodexWorkspace)
      || codexWorkspaces.find((workspace) => workspace.workspaceId === activeCodexWorkspaceId)
      || null,
    originalCodexHome: String(input.originalCodexHome || ""),
    originalCodexHomeState: {
      captured: input.originalCodexHomeState?.captured === true,
      wasSet: typeof input.originalCodexHomeState?.value === "string",
      value: typeof input.originalCodexHomeState?.value === "string" ? input.originalCodexHomeState.value : "",
      captureSource: String(input.originalCodexHomeState?.captureSource || ""),
    },
    activeCodexHome: String(input.activeCodexHome || ""),
    externalCodexHome: typeof input.externalCodexHome === "string" ? input.externalCodexHome : "",
    legacyGlobalCodexHome: {
      restoreRequired: input.legacyGlobalCodexHome?.restoreRequired === true,
      canRestore: input.legacyGlobalCodexHome?.canRestore === true,
      currentValue: typeof input.legacyGlobalCodexHome?.currentValue === "string"
        ? input.legacyGlobalCodexHome.currentValue
        : "",
      restoreValue: typeof input.legacyGlobalCodexHome?.restoreValue === "string"
        ? input.legacyGlobalCodexHome.restoreValue
        : "",
      restoredAtEpochSeconds: Math.max(
        0,
        Number(input.legacyGlobalCodexHome?.restoredAtEpochSeconds) || 0,
      ),
    },
    discoveryWarning: typeof input.discoveryWarning === "string" ? input.discoveryWarning.trim() : "",
  };
}

export function normalizeCodexWorkspace(value) {
  if (!value || typeof value !== "object") return null;
  const workspaceId = String(value.workspaceId || "").trim();
  const name = String(value.name || "").trim();
  const codexHome = String(value.codexHome || "").trim();
  if (!workspaceId || !name || !codexHome) return null;
  return {
    workspaceId,
    name,
    codexHome,
    authProfileId: typeof value.authProfileId === "string" ? value.authProfileId : "",
    createdAtEpochSeconds: Math.max(0, Number(value.createdAtEpochSeconds) || 0),
    updatedAtEpochSeconds: Math.max(0, Number(value.updatedAtEpochSeconds) || 0),
    active: value.active === true,
    isDefault: value.isDefault === true,
    imported: value.imported === true,
  };
}

export function codexWorkspaceMeta(workspace, profiles = []) {
  const profile = profiles.find((item) => item.profileId === workspace?.authProfileId) || null;
  const requiresAuthorization = profile
    && ["missing", "invalid"].includes(profile.credentialStatus);
  return {
    profile,
    channelName: profile
      ? (profile.kind === "personal"
        ? "ChatGPT 登录"
        : profile.name || profile.workspaceName || `工作区 ${profile.workspaceId}`)
      : "未选择认证通道",
    channelDetail: profile
      ? (requiresAuthorization ? "认证通道需要重新授权" : profile.kind === "personal"
        ? "官方 ChatGPT 账号认证"
        : `百积木工作区 ${profile.workspaceId} 模型授权`)
      : "请先选择一个认证通道",
    channelAvailable: Boolean(profile) && !requiresAuthorization,
  };
}

export function normalizeProfile(value) {
  if (!value || typeof value !== "object") return null;
  const kind = value.kind === "personal" ? "personal" : "baijimu";
  const workspaceId = positiveInteger(value.workspaceId);
  if (kind === "baijimu" && !workspaceId) return null;
  return {
    profileId: String(value.profileId || ""),
    kind,
    name: String(value.name || (kind === "personal" ? "ChatGPT 登录" : value.workspaceName || "")).trim(),
    environment: String(value.environment || "prod"),
    userId: positiveInteger(value.userId),
    clientId: String(value.clientId || ""),
    workspaceId,
    workspaceName: String(value.workspaceName || (workspaceId ? `工作区 ${workspaceId}` : "")).trim(),
    activatedAtEpochSeconds: Math.max(0, Number(value.activatedAtEpochSeconds) || 0),
    credentialStatus: String(value.credentialStatus || ""),
  };
}

export function profileBadgeMeta({
  active = false,
  kind = "baijimu",
  disabled = false,
  configured = true,
  credentialStatus = "",
} = {}) {
  const badges = [];
  if (active) badges.push({ label: "当前", tone: "current" });
  badges.push({
    label: kind === "personal" ? "ChatGPT 登录" : "百积木授权",
    tone: "default",
  });
  if (disabled) badges.push({ label: "未授权", tone: "warning" });
  else if (!configured) badges.push({ label: "未初始化", tone: "warning" });
  else if (credentialStatus === "external") {
    badges.push({ label: "系统凭据库", tone: "neutral" });
  }
  else if (credentialStatus === "login_required") {
    badges.push({ label: "需登录", tone: "warning" });
  }
  else if (["missing", "invalid"].includes(credentialStatus)) {
    badges.push({ label: "需重新授权", tone: "danger" });
  }
  return badges;
}

export function defaultWorkspaceMeta(value) {
  const state = value && typeof value === "object" ? value : {};
  const activeProfile = normalizeProfile(state.activeProfile);
  const codexHome = String(
    state.activeCodexHome || state.originalCodexHome || state.externalCodexHome || "",
  ).trim() || "系统默认 .codex";
  const selectableChannelCount = (Array.isArray(state.profiles) ? state.profiles.length : 0)
    + (Array.isArray(state.workspaces)
      ? state.workspaces.filter((workspace) => workspace?.authorized && !workspace?.configured).length
      : 0);

  if (activeProfile?.kind === "baijimu") {
    const requiresAuthorization = ["missing", "invalid"].includes(activeProfile.credentialStatus);
    return {
      name: activeProfile.name || activeProfile.workspaceName || `工作区 ${activeProfile.workspaceId}`,
      detail: requiresAuthorization
        ? "当前百积木工作区凭证需要重新授权。"
        : `百积木工作区 ${activeProfile.workspaceId} 提供模型访问授权。`,
      badge: requiresAuthorization
        ? { label: "需重新授权", tone: "danger" }
        : { label: "百积木授权", tone: "success" },
      codexHome,
      selectableChannelCount,
    };
  }

  if (activeProfile?.kind === "personal" || state.activeMode === "chatgpt") {
    const loginRequired = activeProfile?.credentialStatus === "login_required";
    return {
      name: "ChatGPT 登录",
      detail: loginRequired
        ? "启动 Codex 后使用官方 ChatGPT 登录完成认证。"
        : "使用官方 ChatGPT 账号提供模型访问授权。",
      badge: loginRequired
        ? { label: "ChatGPT · 需登录", tone: "warning" }
        : { label: "ChatGPT 登录", tone: "success" },
      codexHome,
      selectableChannelCount,
    };
  }

  return {
    name: "未选择认证通道",
    detail: "请选择 ChatGPT 登录或百积木工作区授权。",
    badge: { label: "未选择", tone: "neutral" },
    codexHome,
    selectableChannelCount,
  };
}

export function credentialStatusMeta(status) {
  switch (status) {
    case "verified":
      return { label: "已验证", tone: "success" };
    case "invalid":
      return { label: "凭证无效", tone: "danger" };
    case "invalid_context":
      return { label: "归属异常", tone: "danger" };
    case "unverified":
      return { label: "暂未验证", tone: "warning" };
    case "not_configured":
      return { label: "尚未配置", tone: "neutral" };
    default:
      return { label: "状态未知", tone: "neutral" };
  }
}

export function setupStatusMeta(value) {
  const status = String(value?.status || "pending");
  const labels = {
    pending: "等待初始化",
    running: "正在初始化",
    succeeded: "已完成",
    failed: "初始化失败",
    interrupted: "初始化已中断",
    needs_retry: "需要重新验证",
  };
  return {
    status,
    label: labels[status] || status,
    retryable: status !== "succeeded" && (value?.retryable === true
      || ["failed", "interrupted", "needs_retry"].includes(status)),
    showCurrentError: status === "failed" && Boolean(String(value?.error || "").trim()),
  };
}

export function codexCapabilityMeta(value) {
  const status = String(value?.status || "pending");
  if (status === "succeeded") {
    return {
      available: true,
      label: "可用",
      tone: "success",
      message: "Codex 应用安装和工作区配置已完成，可以打开使用。",
    };
  }
  if (status === "running") {
    return {
      available: false,
      label: "安装中",
      tone: "warning",
      message: "Codex 桌面环境正在安装，完成前暂时不能启动工作区环境。",
    };
  }
  if (["failed", "interrupted", "needs_retry"].includes(status)) {
    return {
      available: false,
      label: status === "failed" ? "安装失败" : "需要处理",
      tone: "danger",
      message: "Codex 桌面环境需要修复，完成前暂时不能启动工作区环境。",
    };
  }
  return {
    available: false,
    label: "准备中",
    tone: "neutral",
    message: "正在准备自动初始化 Codex 桌面环境。",
  };
}

export function primaryViewMeta(value) {
  const workspaceVisible = String(value?.status || "pending") === "succeeded";
  return {
    workspaceVisible,
    setupVisible: !workspaceVisible,
  };
}

export function installerRecoveryMeta(value) {
  const installer = value?.installerStatus;
  const recovery = installer?.packageRecovery;
  const available = ["failed", "interrupted"].includes(value?.status)
    && installer?.platform === "windows"
    && Boolean(recovery?.packagePath)
    && /^[a-f0-9]{64}$/i.test(recovery?.sha256 || "");
  return { canReveal: available, canElevate: available && recovery.requiresElevation === true };
}

export function setupActionMeta(value) {
  const meta = setupStatusMeta(value);
  if (installerRecoveryMeta(value).canElevate) {
    return { visible: true, operation: "elevate", label: "授权并继续安装" };
  }
  if (meta.retryable) {
    const labels = {
      interrupted: "立即重试",
      needs_retry: "重新验证",
    };
    return {
      visible: true,
      operation: "retry",
      label: labels[meta.status] || "重新安装并修复",
    };
  }
  return {
    visible: false,
    operation: null,
    label: meta.status === "running" || meta.status === "pending"
      ? "正在处理…"
      : "重新安装并修复",
  };
}

export function normalizeSetupProgress(value) {
  const setupStatus = String(value?.status || "pending");
  const installer = value?.installerStatus && typeof value.installerStatus === "object"
    ? value.installerStatus
    : {};
  const sourceSteps = setupStatus === "needs_retry" ? [] : installer.steps;
  const steps = (Array.isArray(sourceSteps) ? sourceSteps : []).map((step, index) => ({
    index: Math.max(1, Number(step?.index) || index + 1),
    name: String(step?.name || `步骤 ${index + 1}`),
    state: String(step?.state || "pending"),
    detail: String(step?.detail || ""),
    downloadedBytes: step?.downloadedBytes != null && Number.isFinite(Number(step.downloadedBytes))
      ? Number(step.downloadedBytes)
      : null,
    totalBytes: step?.totalBytes != null && Number.isFinite(Number(step.totalBytes))
      ? Number(step.totalBytes)
      : null,
  }));
  const finishedStates = new Set(["completed", "skipped"]);
  const finished = steps.filter((step) => finishedStates.has(step.state)).length;
  const current = steps.find((step) => step.state === "running");
  const downloadFraction = current?.totalBytes > 0 && current?.downloadedBytes >= 0
    ? Math.min(1, current.downloadedBytes / current.totalBytes)
    : 0;
  const calculated = steps.length > 0
    ? Math.round(((finished + downloadFraction) / steps.length) * 100)
    : 0;
  const percent = setupStatus === "succeeded" ? 100 : Math.max(0, Math.min(99, calculated));
  return {
    status: setupStatus,
    locale: String(installer.locale || ""),
    percent,
    currentStep: Math.max(0, Number(installer.currentStep) || current?.index || 0),
    startedAt: String(installer.startedAt || ""),
    updatedAt: String(installer.updatedAt || ""),
    steps,
  };
}

export function shouldShowSetupProgress(value) {
  const progress = normalizeSetupProgress(value);
  return progress.status !== "succeeded" && progress.steps.length > 0;
}

// This is the user's selected Codex workspace binding, never a CLI default or
// the first entry in a credential/membership list.
export function boundSetupWorkspaceId(state) {
  const binding = state?.activeCodexWorkspace?.authProfileId;
  const profile = state?.profiles?.find((item) => item.profileId === binding);
  return profile?.kind === "baijimu" ? positiveInteger(profile.workspaceId) : null;
}

// Only an existing channel binding may submit a target on page load. A
// single verified option can be preselected, but still requires a click.
export function setupWorkspaceChoices(state) {
  const bound = boundSetupWorkspaceId(state);
  const verified = (state?.workspaces || []).filter((item) => item.authorized);
  const target = verified.some((item) => item.workspaceId === bound) ? bound : null;
  const selection = target ?? (verified.length === 1 && !bound ? verified[0].workspaceId : null);
  return { target, selection };
}

export function setupRetryWorkspaceId(setup, selectedWorkspaceId) {
  // Retry the captured operation target even after the UI selection changes.
  return positiveInteger(setup?.workspaceId) || positiveInteger(selectedWorkspaceId);
}
