/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/* Workdeck Desktop Launcher — Zero-Build Bilingual Controller */

'use strict';

const LANG_STORAGE_KEY = 'workdeck.launcher.lang';

const STRINGS = {
  en: {
    docTitle: 'Workdeck Desktop Launcher',
    subtitle: 'Agent-Native Office Workspace, Wireless Casting & Conference Panel Console',
    sidecarChecking: 'Checking local server...',
    sidecarReady: 'Local Server Ready',
    sidecarMissing: 'Local Server Binary Not Found',
    activeHeading: 'Local Server Running',
    modePersistent: 'Persistent',
    modeDemo: 'Demo (--demo)',
    activeAuthorityPill: 'Detached Anti-Rollback Anchor Active',
    activeAuthorityPrefix: 'Authority anchor: ',
    openActiveToday: 'Personal Assistant (#today)',
    openSettingsBtn: 'Settings',
    openSettingsTitle: 'Open Settings (#settings)',
    settingsStartingBtn: 'Opening...',
    openWorkspace: 'Open Workspace',
    stopServer: 'Stop Server',
    localTag: 'Option 1 · Built-In',
    localHeading: 'Built-In Local Team Server',
    localDesc: 'Start the bundled Workdeck server on loopback 127.0.0.1 with crash-safe local storage and an automatically detached anti-rollback authority anchor inside your OS application data directory.',
    localDataDirPrefix: 'Data directory: ',
    localAuthorityPill: 'Detached Authority Anchor',
    localAuthorityDirPrefix: 'Authority anchor: ',
    prefAutoOpenToday: 'Auto-open #today Personal Assistant when starting local server',
    localHealthChecking: '/api/health: Probing...',
    localHealthStopped: '/api/health: Stopped',
    localHealthOkPrefix: '/api/health: OK (',
    localHealthFail: '/api/health: Unreachable',
    localHealthPreview: '/api/health: Desktop Only',
    omlxHeaderChecking: 'oMLX 127.0.0.1:8000: Checking...',
    omlxHeaderOnlinePrefix: 'oMLX 127.0.0.1:8000: Online (',
    omlxHeaderModelsUnit: ' models)',
    omlxHeaderOffline: 'oMLX 127.0.0.1:8000: Offline',
    omlxHeaderPreview: 'oMLX 127.0.0.1:8000: Desktop Only',
    personalLaunchBtn: 'Personal & OPC Daily Assistant (#today)',
    personalStartingBtn: 'Launching #today Assistant...',
    localLaunchBtn: 'Launch Local Team Server',
    localStartingBtn: 'Starting Local Server...',
    omlxTag: 'Local AI · 127.0.0.1:8000',
    omlxHeading: 'Local oMLX Agent Status',
    omlxChecking: 'Checking...',
    omlxReachablePrefix: 'Reachable · ',
    omlxOffline: 'Offline',
    omlxRefreshBtn: 'Refresh / Re-probe',
    omlxRefreshingBtn: 'Probing...',
    labelOmlxEndpoint: 'Loopback Endpoint',
    labelOmlxSettings: 'Auth Config (~/.omlx/settings.json)',
    labelOmlxModels: 'Discovered MLX Models',
    omlxSettingsFound: 'Detected (~/.omlx/settings.json)',
    omlxSettingsMissing: 'Not found (unauthenticated probe)',
    omlxModelsCountSuffix: ' model(s)',
    omlxModelsNone: '0 models loaded',
    omlxReadyDetail: 'Local oMLX loopback endpoint is reachable and ready for explicit single-item personal assistant suggestions.',
    omlxNoModelsDetail: 'Loopback oMLX server responded, but no loaded MLX models were listed by /v1/models yet.',
    omlxOfflineDetailPrefix: 'Local oMLX endpoint is not reachable: ',
    omlxPreviewDetail: 'Live loopback oMLX probing runs inside the Workdeck Desktop (Tauri) application.',
    demoTag: 'Option 2 · Sandbox',
    demoHeading: 'Instant Local Demo',
    demoDesc: 'Launch an ephemeral sandbox preloaded with all 8 modules (Messenger, Docs, Tasks, OA Approvals, Calendar, Meetings, Casting) and a simulated Android conference panel.',
    demoNote: 'Runs with --demo; sandbox state resets when stopped.',
    demoLaunchBtn: 'Start Instant Demo',
    demoStartingBtn: 'Starting Demo Server...',
    remoteTag: 'Option 3 · Team Cloud / On-Prem',
    remoteHeading: 'Connect to Self-Hosted Team Server',
    remoteDesc: 'Connect securely to your team Workdeck server over HTTPS (or loopback HTTP for local development) and save multiple workspace profiles.',
    labelProfileName: 'Profile Name',
    placeholderProfileName: 'Engineering Team (example.com)',
    labelServerUrl: 'Server URL',
    placeholderServerUrl: 'https://workdeck.example.com',
    serverUrlHint: 'Requires https:// for remote servers, or http://127.0.0.1:<port> for loopback.',
    btnConnect: 'Connect',
    btnConnecting: 'Connecting...',
    btnProbe: 'Test Connection',
    btnProbing: 'Testing...',
    btnSaveProfile: 'Save Profile',
    profilesHeading: 'Saved Server Profiles',
    profilesEmpty: 'No saved server profiles yet. Enter a server URL and choose Save Profile.',
    profileConnect: 'Connect',
    profileDelete: 'Delete',
    footerTip: 'Tip: Use the system tray menu at any time to switch servers or return to this launcher.',
    dialogTitle: 'Delete server profile?',
    dialogCancel: 'Cancel',
    dialogConfirm: 'Delete',
    dialogBodyPrefix: 'Remove saved profile ',
    dialogBodySuffix: ' from this device?',
    errUrlRequired: 'Enter a server URL such as https://workdeck.example.com.',
    errUrlInvalid: 'Enter a valid URL starting with https:// (or http://127.0.0.1:<port> for loopback).',
    errUrlCleartext: 'Remote servers must use https://. Plain http:// is only allowed for 127.0.0.1 or localhost.',
    errUrlCredentials: 'Do not embed usernames or passwords directly in the server URL.',
    statusNoTauri: 'Browser preview mode: native sidecar launch requires running inside the Workdeck Desktop (Tauri) application.',
    statusStartingLocal: 'Starting built-in local server with detached authority anchor and waiting for /api/health...',
    statusStartingPersonal: 'Starting local persistent server with detached authority anchor and opening #today...',
    statusStartingSettings: 'Starting local persistent server with detached authority anchor and opening #settings...',
    statusStartingDemo: 'Starting instant demo workspace (--demo) and waiting for /api/health...',
    statusStoppedLocal: 'Local server stopped.',
    statusProfileSaved: 'Saved server profile.',
    statusProfileDeleted: 'Removed server profile.',
    probeReachablePrefix: 'Reachable: ',
    probeLatencyUnit: ' ms',
    probeHealthySuffix: ' (/api/health OK)',
    probeFailedPrefix: 'Connection check failed: ',
    remoteAssistChecking: 'Remote Assist: Checking...',
    remoteAssistSupportedPrefix: 'Remote Assist: ',
    remoteAssistReadySuffix: ' Ready',
    remoteAssistUnsupportedPrefix: 'Remote Assist: Unavailable (',
    remoteAssistUnsupportedSuffix: ')',
    utilitiesHeading: 'Desktop Security & Diagnostics',
    updaterSummaryLabel: 'Verify Signed Release Manifest (Weir Ed25519)',
    updaterSummaryPill: 'Ed25519 · SHA-256',
    updaterDesc: 'Cryptographically verify a signed Weir release manifest using a pinned Ed25519 public key, enforcing channel pinning, freshness window, monotonic SemVer anti-downgrade, and target artifact SHA-256 checks.',
    labelUpdaterChannel: 'Expected Channel',
    labelUpdaterArch: 'Expected Arch',
    labelUpdaterCurrentVersion: 'Current Version',
    labelUpdaterKeyHex: 'Pinned Ed25519 Verifying Key (64-char hex)',
    placeholderUpdaterKeyHex: '64 lowercase hex characters',
    labelUpdaterManifestJson: 'Signed Release Manifest JSON',
    btnVerifyManifest: 'Verify Signed Manifest',
    btnVerifyingManifest: 'Verifying...',
    btnClear: 'Clear',
    updaterVerifiedUpgrade: 'Verified · Update available: ',
    updaterVerifiedCurrent: 'Verified · Already up to date: ',
    updaterFailedPrefix: 'Manifest verification failed: ',
    updaterArtifactLabel: 'Artifact: ',
    updaterSha256Label: 'SHA-256: ',
    updaterSizeLabel: 'Size: ',
    updaterBytesUnit: ' bytes',
    updaterMissingFields: 'Enter the expected channel, architecture, pinned Ed25519 public key, and signed manifest JSON.',
    assistSummaryLabel: 'Attended Remote Assistance (Telepane)',
    assistSupportedPill: 'Supported',
    assistUnsupportedPill: 'Unsupported on this OS',
    assistFallbackNotes: 'Attended single-display remote assistance enforces interactive host consent and restricts sessions to private LANs or explicitly allowlisted 100.64.0.0/10 overlay peers.',
    labelAssistPlatform: 'Platform',
    labelAssistConsent: 'Consent Policy',
    assistConsentRequired: 'Interactive per-session consent required',
    labelAssistNetwork: 'Network Boundary',
    assistNetworkPrivateOnly: 'Private LAN or explicit 100.64.0.0/10 overlay only',
    labelAssistInvite: 'One-Use Invitation Code',
    placeholderAssistInvite: 'tp1/<private-ipv4>:<port>/<key>',
    labelAssistOverlayPeers: 'Allowed Overlay Peers (optional, comma-separated)',
    btnValidateInvite: 'Validate Invitation',
    btnValidatingInvite: 'Validating...',
    assistInviteRequired: 'Paste a Telepane one-use invitation code to validate.',
    assistInviteValidPrefix: 'Valid invitation · Target endpoint: ',
    assistScopeLabel: 'Network scope: ',
    assistScopePrivateLan: 'Private LAN',
    assistScopeCgnatOverlay: 'Allowlisted CGNAT Overlay (100.64.0.0/10)',
    assistInviteInvalidPrefix: 'Invitation rejected: ',
  },
  zh: {
    docTitle: 'Workdeck 桌面启动器',
    subtitle: 'Agent 原生协同办公、无线投屏与 Android 会议大屏运维平台',
    sidecarChecking: '正在检测内置服务端...',
    sidecarReady: '内置服务端已就绪',
    sidecarMissing: '未检测到内置服务端二进制',
    activeHeading: '本地服务端运行中',
    modePersistent: '持久化模式',
    modeDemo: '演示模式 (--demo)',
    activeAuthorityPill: '独立防回滚锚点运行中',
    activeAuthorityPrefix: '防回滚锚点目录：',
    openActiveToday: '直达每日助手 (#today)',
    openSettingsBtn: '设置',
    openSettingsTitle: '打开设置中心 (#settings)',
    settingsStartingBtn: '正在打开...',
    openWorkspace: '进入工作台',
    stopServer: '停止服务',
    localTag: '选项 1 · 内置本地服务',
    localHeading: '启动内置本地团队服务端',
    localDesc: '在本地回环地址 127.0.0.1 启动内置 Workdeck 服务端，数据安全持久化并自动启用物理隔离的防回滚权威锚点目录。',
    localDataDirPrefix: '数据目录：',
    localAuthorityPill: '独立防回滚锚点',
    localAuthorityDirPrefix: '锚点目录：',
    prefAutoOpenToday: '启动本地服务后自动进入 #today 个人助理',
    localHealthChecking: '/api/health：探测中...',
    localHealthStopped: '/api/health：未运行',
    localHealthOkPrefix: '/api/health：正常 (',
    localHealthFail: '/api/health：不可达',
    localHealthPreview: '/api/health：需桌面端运行',
    omlxHeaderChecking: 'oMLX 127.0.0.1:8000：探测中...',
    omlxHeaderOnlinePrefix: 'oMLX 127.0.0.1:8000：在线 (',
    omlxHeaderModelsUnit: ' 个模型)',
    omlxHeaderOffline: 'oMLX 127.0.0.1:8000：离线',
    omlxHeaderPreview: 'oMLX 127.0.0.1:8000：需桌面端运行',
    personalLaunchBtn: '个人与 OPC 每日助手 (#today)',
    personalStartingBtn: '正在进入 #today 助手...',
    localLaunchBtn: '一键启动本地团队工作台',
    localStartingBtn: '正在启动本地服务...',
    omlxTag: '本机 AI · 127.0.0.1:8000',
    omlxHeading: '本地 oMLX 智能体状态',
    omlxChecking: '正在检测...',
    omlxReachablePrefix: '已连接 · ',
    omlxOffline: '未运行 / 不可达',
    omlxRefreshBtn: '刷新 / 重新探测',
    omlxRefreshingBtn: '正在探测...',
    labelOmlxEndpoint: '本机回环端点',
    labelOmlxSettings: '鉴权配置 (~/.omlx/settings.json)',
    labelOmlxModels: '已发现的 MLX 模型',
    omlxSettingsFound: '已检测到 ~/.omlx/settings.json',
    omlxSettingsMissing: '未检测到（匿名探测）',
    omlxModelsCountSuffix: ' 个模型',
    omlxModelsNone: '0 个已加载模型',
    omlxReadyDetail: '本地 oMLX 回环服务可达，可在个人助手中按需触发显式单条建议。',
    omlxNoModelsDetail: '本地 oMLX 服务端已响应，但 /v1/models 尚未返回已加载的 MLX 模型。',
    omlxOfflineDetailPrefix: '本地 oMLX 回环服务暂不可达：',
    omlxPreviewDetail: '实时回环 oMLX 探测需在 Workdeck 桌面端（Tauri）中运行。',
    demoTag: '选项 2 · 零配置演示沙箱',
    demoHeading: '即时本地演示 (--demo)',
    demoDesc: '一键体验全部 8 大核心模块（消息、文档、任务、OA 审批、日历、音视频会议、无线投屏）及内置模拟会议大屏。',
    demoNote: '使用 --demo 模式运行，停止后自动清理临时演示数据。',
    demoLaunchBtn: '立即体验演示工作台',
    demoStartingBtn: '正在启动演示服务...',
    remoteTag: '选项 3 · 连接团队自托管服务',
    remoteHeading: '连接自托管团队服务器',
    remoteDesc: '通过 HTTPS 安全连接团队部署的 Workdeck 服务器（或本地回环开发地址），支持保存与快速切换多个工作空间。',
    labelProfileName: '服务器名称',
    placeholderProfileName: '研发团队工作台 (example.com)',
    labelServerUrl: '服务器地址',
    placeholderServerUrl: 'https://workdeck.example.com',
    serverUrlHint: '远程团队服务必须使用 https://，本地开发仅允许 http://127.0.0.1:<端口> 或 localhost。',
    btnConnect: '立即连接',
    btnConnecting: '正在连接...',
    btnProbe: '测试连通性',
    btnProbing: '正在测试...',
    btnSaveProfile: '保存配置',
    profilesHeading: '已保存的服务器列表',
    profilesEmpty: '暂无已保存的服务器配置。输入服务器地址后点击“保存配置”。',
    profileConnect: '连接',
    profileDelete: '删除',
    footerTip: '提示：可随时通过系统托盘菜单返回此启动器或切换服务器。',
    dialogTitle: '删除服务器配置？',
    dialogCancel: '取消',
    dialogConfirm: '确认删除',
    dialogBodyPrefix: '确定从本机移除已保存的服务器配置 ',
    dialogBodySuffix: ' 吗？',
    errUrlRequired: '请输入服务器地址，例如 https://workdeck.example.com。',
    errUrlInvalid: '请输入合法的服务器地址，远程请以 https:// 开头。',
    errUrlCleartext: '远程服务器必须使用 https:// 加密连接，明文 http:// 仅限 127.0.0.1 或 localhost。',
    errUrlCredentials: '请勿在服务器地址中内嵌用户名或密码。',
    statusNoTauri: '浏览器预览模式：启动内置本地服务需要在 Workdeck 桌面端（Tauri）内运行。',
    statusStartingLocal: '正在启动内置本地服务端（自动启用独立防回滚锚点）并等待 /api/health 就绪...',
    statusStartingPersonal: '正在启动本地持久化服务端（含防回滚锚点）并直达 #today 个人助手...',
    statusStartingSettings: '正在启动本地持久化服务端（含防回滚锚点）并直达 #settings 设置中心...',
    statusStartingDemo: '正在启动即时演示沙箱 (--demo) 并等待 /api/health 就绪...',
    statusStoppedLocal: '已停止本地服务端。',
    statusProfileSaved: '已保存服务器配置。',
    statusProfileDeleted: '已删除服务器配置。',
    probeReachablePrefix: '连接可达：',
    probeLatencyUnit: ' ms',
    probeHealthySuffix: '（/api/health 正常）',
    probeFailedPrefix: '连通性检测失败：',
    remoteAssistChecking: '远程协助：检测中...',
    remoteAssistSupportedPrefix: '远程协助：',
    remoteAssistReadySuffix: ' 已就绪',
    remoteAssistUnsupportedPrefix: '远程协助：当前系统不可用（',
    remoteAssistUnsupportedSuffix: '）',
    utilitiesHeading: '桌面安全校验与诊断',
    updaterSummaryLabel: '验证签名发布清单（Weir Ed25519）',
    updaterSummaryPill: 'Ed25519 · SHA-256',
    updaterDesc: '使用固定 Ed25519 公钥对 Weir 签名发布清单进行严格验签，强制校验发布通道、有效期窗口、SemVer 防降级及目标平台安装包 SHA-256 摘要。',
    labelUpdaterChannel: '目标发布通道',
    labelUpdaterArch: '目标架构',
    labelUpdaterCurrentVersion: '当前版本号',
    labelUpdaterKeyHex: '固定 Ed25519 验证公钥（64 位十六进制）',
    placeholderUpdaterKeyHex: '64 位十六进制 Ed25519 公钥',
    labelUpdaterManifestJson: '签名发布清单 JSON',
    btnVerifyManifest: '验证签名发布清单',
    btnVerifyingManifest: '正在验签...',
    btnClear: '清空',
    updaterVerifiedUpgrade: '验签通过 · 发现可用更新：',
    updaterVerifiedCurrent: '验签通过 · 当前已是最新版本：',
    updaterFailedPrefix: '发布清单验签失败：',
    updaterArtifactLabel: '安装包文件：',
    updaterSha256Label: 'SHA-256 摘要：',
    updaterSizeLabel: '文件大小：',
    updaterBytesUnit: ' 字节',
    updaterMissingFields: '请填写发布通道、目标架构、固定 Ed25519 公钥以及签名清单 JSON。',
    assistSummaryLabel: '人工确认远程协助（Telepane）',
    assistSupportedPill: '当前平台支持',
    assistUnsupportedPill: '当前系统不支持',
    assistFallbackNotes: '人工确认单屏远程协助强制要求每次会话实时授权，仅限私有局域网或显式白名单内的 100.64.0.0/10 组网节点访问。',
    labelAssistPlatform: '运行平台',
    labelAssistConsent: '授权策略',
    assistConsentRequired: '每次连接必须实时人工确认授权',
    labelAssistNetwork: '网络边界',
    assistNetworkPrivateOnly: '仅限私有局域网或白名单 100.64.0.0/10 节点',
    labelAssistInvite: '一次性邀请码',
    placeholderAssistInvite: 'tp1/<私有IPv4>:<端口>/<密钥>',
    labelAssistOverlayPeers: '允许的组网对端 IP（可选，逗号分隔）',
    btnValidateInvite: '校验邀请码',
    btnValidatingInvite: '正在校验...',
    assistInviteRequired: '请粘贴 Telepane 一次性邀请码后再校验。',
    assistInviteValidPrefix: '邀请码有效 · 目标主机：',
    assistScopeLabel: '网络范围：',
    assistScopePrivateLan: '私有局域网',
    assistScopeCgnatOverlay: '白名单 CGNAT 组网 (100.64.0.0/10)',
    assistInviteInvalidPrefix: '邀请码无效：',
  },
};

const state = {
  lang: detectInitialLanguage(),
  busy: false,
  probingOmlx: false,
  probingLocalHealth: false,
  sidecarAvailable: false,
  appVersion: '1.0.0',
  targetArch: '',
  remoteAssist: null,
  dataDirHint: '',
  authorityDirHint: '',
  omlxStatus: null,
  localHealthProbe: null,
  localHealthProbeGen: 0,
  launcherPrefs: {
    auto_open_today: false,
  },
  launcherPrefsGen: 0,
  inFlightPrefsSaves: 0,
  localServer: {
    running: false,
    url: null,
    port: null,
    demo: false,
    data_dir: null,
    authority_dir: null,
  },
  profiles: [],
  pendingDeleteProfile: null,
  urlTouched: false,
};

const dom = {};

function detectInitialLanguage() {
  try {
    const saved = window.localStorage.getItem(LANG_STORAGE_KEY);
    if (saved === 'zh' || saved === 'en') {
      return saved;
    }
  } catch (_err) {
    // Ignore storage access errors in restricted contexts.
  }
  const nav = (navigator.language || 'en').toLowerCase();
  return nav.startsWith('zh') ? 'zh' : 'en';
}

function t(key) {
  const dict = STRINGS[state.lang] || STRINGS.en;
  return dict[key] || STRINGS.en[key] || key;
}

function getTauriInvoke() {
  if (
    window.__TAURI__ &&
    window.__TAURI__.core &&
    typeof window.__TAURI__.core.invoke === 'function'
  ) {
    return window.__TAURI__.core.invoke;
  }
  return null;
}

async function invokeTauri(cmd, args) {
  const invoke = getTauriInvoke();
  if (!invoke) {
    throw new Error(t('statusNoTauri'));
  }
  return invoke(cmd, args);
}

function showStatusBanner(message, tone) {
  if (!message) {
    dom.statusBanner.hidden = true;
    dom.statusBannerText.textContent = '';
    dom.statusBanner.removeAttribute('data-tone');
    return;
  }
  dom.statusBanner.hidden = false;
  dom.statusBanner.setAttribute('data-tone', tone || 'info');
  dom.statusBannerText.textContent = message;
}

function showProbeResult(message, tone) {
  if (!message) {
    dom.probeResult.hidden = true;
    dom.probeResult.textContent = '';
    dom.probeResult.removeAttribute('data-tone');
    return;
  }
  dom.probeResult.hidden = false;
  dom.probeResult.setAttribute('data-tone', tone || 'info');
  dom.probeResult.textContent = message;
}

function validateUrlClient(raw) {
  const trimmed = (raw || '').trim();
  if (!trimmed) {
    return { ok: false, errorKey: 'errUrlRequired' };
  }
  let parsed;
  try {
    parsed = new URL(trimmed);
  } catch (_err) {
    return { ok: false, errorKey: 'errUrlInvalid' };
  }
  if (parsed.username || parsed.password) {
    return { ok: false, errorKey: 'errUrlCredentials' };
  }
  if (parsed.protocol === 'https:') {
    if (!parsed.hostname) {
      return { ok: false, errorKey: 'errUrlInvalid' };
    }
    return { ok: true, url: parsed.toString() };
  }
  if (parsed.protocol === 'http:') {
    const host = parsed.hostname.toLowerCase();
    const isLoopback = host === '127.0.0.1' || host === 'localhost' || host === '[::1]' || host === '::1';
    if (!isLoopback) {
      return { ok: false, errorKey: 'errUrlCleartext' };
    }
    return { ok: true, url: parsed.toString() };
  }
  return { ok: false, errorKey: 'errUrlInvalid' };
}

function setUrlFieldError(errorKey) {
  if (!errorKey) {
    dom.serverUrl.removeAttribute('aria-invalid');
    dom.serverUrl.setCustomValidity('');
    dom.serverUrlError.textContent = '';
    dom.serverUrlError.hidden = true;
    return;
  }
  const msg = t(errorKey);
  dom.serverUrl.setAttribute('aria-invalid', 'true');
  dom.serverUrl.setCustomValidity(msg);
  dom.serverUrlError.textContent = msg;
  dom.serverUrlError.hidden = false;
}

function updateBusyUi() {
  const noSidecar = !state.sidecarAvailable;
  dom.btnLaunchPersonal.disabled = state.busy || noSidecar;
  dom.btnLaunchSettings.disabled = state.busy || noSidecar;
  dom.btnLaunchLocal.disabled = state.busy || noSidecar;
  dom.btnLaunchDemo.disabled = state.busy || noSidecar;
  dom.prefAutoOpenToday.disabled = state.busy;
  dom.btnStopLocal.disabled = state.busy;
  dom.btnOpenActiveToday.disabled = state.busy;
  dom.btnOpenActiveSettings.disabled = state.busy;
  dom.btnOpenActive.disabled = state.busy;
  dom.btnProbeOmlx.disabled = state.probingOmlx;
  dom.btnConnectRemote.disabled = state.busy;
  dom.btnProbeRemote.disabled = state.busy;
  dom.btnSaveProfile.disabled = state.busy;
  dom.btnVerifyManifest.disabled = state.busy;
  dom.btnClearManifest.disabled = state.busy;
  dom.btnValidateInvite.disabled = state.busy;
  dom.btnClearInvite.disabled = state.busy;
}

function renderLocalHealthBadges() {
  const srv = state.localServer;
  const probe = state.localHealthProbe;

  let pillClass = 'pill pill-neutral';
  let text = t('localHealthStopped');

  if (!getTauriInvoke()) {
    pillClass = 'pill pill-neutral';
    text = t('localHealthPreview');
  } else if (srv && srv.running && srv.url) {
    if (state.probingLocalHealth && !probe) {
      pillClass = 'pill pill-info';
      text = t('localHealthChecking');
    } else if (probe && probe.ok) {
      pillClass = 'pill pill-emerald';
      const ms = typeof probe.latencyMs === 'number' ? String(probe.latencyMs) : '0';
      text = t('localHealthOkPrefix') + ms + t('probeLatencyUnit') + ')';
    } else if (probe && probe.ok === false) {
      pillClass = 'pill pill-warn';
      text = t('localHealthFail');
    } else {
      pillClass = 'pill pill-info';
      text = t('localHealthChecking');
    }
  }

  dom.localHealthBadge.className = pillClass;
  dom.localHealthBadge.textContent = text;
  dom.activeHealthPill.className = pillClass;
  dom.activeHealthPill.textContent = text;
}

function renderLauncherPrefs() {
  const enabled = Boolean(state.launcherPrefs && state.launcherPrefs.auto_open_today);
  dom.prefAutoOpenToday.checked = enabled;
  dom.prefAutoOpenTodayLabel.textContent = t('prefAutoOpenToday');
}

function renderActiveServer() {
  const srv = state.localServer;
  renderLocalHealthBadges();
  if (!srv || !srv.running || !srv.url) {
    dom.activeServerBanner.hidden = true;
    return;
  }
  dom.activeServerBanner.hidden = false;
  dom.activeServerHeading.textContent = t('activeHeading');
  dom.activeServerModePill.textContent = srv.demo ? t('modeDemo') : t('modePersistent');
  dom.activeServerUrlText.textContent = srv.url;
  if (!srv.demo && srv.authority_dir) {
    dom.activeAuthorityPill.textContent = t('activeAuthorityPill');
    dom.activeAuthorityPill.hidden = false;
    dom.activeAuthorityDirText.textContent = t('activeAuthorityPrefix') + srv.authority_dir;
    dom.activeAuthorityDirText.hidden = false;
  } else {
    dom.activeAuthorityPill.hidden = true;
    dom.activeAuthorityDirText.textContent = '';
    dom.activeAuthorityDirText.hidden = true;
  }
  dom.btnOpenActiveToday.textContent = t('openActiveToday');
  dom.btnOpenActiveSettingsLabel.textContent = t('openSettingsBtn');
  dom.btnOpenActiveSettings.title = t('openSettingsTitle');
  dom.btnOpenActive.textContent = t('openWorkspace');
  dom.btnStopLocal.textContent = t('stopServer');
}

function renderOmlxStatus() {
  const res = state.omlxStatus;
  dom.btnProbeOmlx.textContent = state.probingOmlx ? t('omlxRefreshingBtn') : t('omlxRefreshBtn');

  if (!res) {
    dom.omlxHeaderBadge.className = 'pill pill-neutral';
    dom.omlxHeaderBadge.textContent = t('omlxHeaderChecking');
    dom.omlxStatusPill.className = 'pill pill-neutral';
    dom.omlxStatusPill.textContent = t('omlxChecking');
    dom.omlxEndpointVal.textContent = 'http://127.0.0.1:8000';
    dom.omlxSettingsVal.textContent = t('omlxChecking');
    dom.omlxModelsCountVal.textContent = '—';
    dom.omlxModelsList.replaceChildren();
    dom.omlxModelsList.hidden = true;
    dom.omlxDetailNote.textContent = '';
    return;
  }

  if (res.previewOnly) {
    dom.omlxHeaderBadge.className = 'pill pill-neutral';
    dom.omlxHeaderBadge.textContent = t('omlxHeaderPreview');
    dom.omlxStatusPill.className = 'pill pill-neutral';
    dom.omlxStatusPill.textContent = t('omlxOffline');
    dom.omlxEndpointVal.textContent = 'http://127.0.0.1:8000';
    dom.omlxSettingsVal.textContent = '—';
    dom.omlxModelsCountVal.textContent = '—';
    dom.omlxModelsList.replaceChildren();
    dom.omlxModelsList.hidden = true;
    dom.omlxDetailNote.textContent = t('omlxPreviewDetail');
    return;
  }

  dom.omlxEndpointVal.textContent = res.base_url || 'http://127.0.0.1:8000';
  dom.omlxSettingsVal.textContent = res.settings_file_found
    ? t('omlxSettingsFound')
    : t('omlxSettingsMissing');

  const models = Array.isArray(res.models) ? res.models : [];
  if (res.reachable) {
    dom.omlxHeaderBadge.className = 'pill pill-emerald';
    dom.omlxHeaderBadge.textContent =
      t('omlxHeaderOnlinePrefix') + String(models.length) + t('omlxHeaderModelsUnit');
    dom.omlxStatusPill.className = 'pill pill-emerald';
    dom.omlxStatusPill.textContent =
      t('omlxReachablePrefix') + String(res.latency_ms ?? 0) + t('probeLatencyUnit');
    dom.omlxModelsCountVal.textContent =
      models.length > 0
        ? String(models.length) + t('omlxModelsCountSuffix')
        : t('omlxModelsNone');

    if (models.length > 0) {
      const frag = document.createDocumentFragment();
      for (const modelId of models) {
        const li = document.createElement('li');
        li.className = 'omlx-model-chip';
        li.textContent = modelId;
        frag.append(li);
      }
      dom.omlxModelsList.replaceChildren(frag);
      dom.omlxModelsList.hidden = false;
      dom.omlxDetailNote.textContent = t('omlxReadyDetail');
    } else {
      dom.omlxModelsList.replaceChildren();
      dom.omlxModelsList.hidden = true;
      dom.omlxDetailNote.textContent = t('omlxNoModelsDetail');
    }
  } else {
    dom.omlxHeaderBadge.className = 'pill pill-warn';
    dom.omlxHeaderBadge.textContent = t('omlxHeaderOffline');
    dom.omlxStatusPill.className = 'pill pill-warn';
    dom.omlxStatusPill.textContent = t('omlxOffline');
    dom.omlxModelsCountVal.textContent = t('omlxModelsNone');
    dom.omlxModelsList.replaceChildren();
    dom.omlxModelsList.hidden = true;
    dom.omlxDetailNote.textContent =
      t('omlxOfflineDetailPrefix') + (res.error || '127.0.0.1:8000');
  }
}

function formatPlatformLabel(platform) {
  if (platform === 'macos') {
    return 'macOS';
  }
  if (platform === 'windows') {
    return 'Windows';
  }
  if (platform === 'linux') {
    return 'Linux';
  }
  return platform || 'unknown';
}

function renderRemoteAssistStatus() {
  const cap = state.remoteAssist;
  if (!cap) {
    dom.remoteAssistBadge.className = 'pill pill-neutral';
    dom.remoteAssistBadge.textContent = t('remoteAssistChecking');
    dom.remoteAssistBadge.removeAttribute('title');
    dom.assistSummaryPill.className = 'pill pill-neutral';
    dom.assistSummaryPill.textContent = t('remoteAssistChecking');
    dom.assistNotes.textContent = t('assistFallbackNotes');
    dom.assistPlatformVal.textContent = '—';
    dom.assistConsentVal.textContent = t('assistConsentRequired');
    dom.assistNetworkVal.textContent = t('assistNetworkPrivateOnly');
    return;
  }

  const label = formatPlatformLabel(cap.platform);
  if (cap.supported) {
    dom.remoteAssistBadge.className = 'pill pill-emerald';
    dom.remoteAssistBadge.textContent =
      t('remoteAssistSupportedPrefix') + label + t('remoteAssistReadySuffix');
    dom.assistSummaryPill.className = 'pill pill-emerald';
    dom.assistSummaryPill.textContent = label + ' · ' + t('assistSupportedPill');
  } else {
    dom.remoteAssistBadge.className = 'pill pill-neutral';
    dom.remoteAssistBadge.textContent =
      t('remoteAssistUnsupportedPrefix') + label + t('remoteAssistUnsupportedSuffix');
    dom.assistSummaryPill.className = 'pill pill-warn';
    dom.assistSummaryPill.textContent = label + ' · ' + t('assistUnsupportedPill');
  }
  if (cap.notes) {
    dom.remoteAssistBadge.title = cap.notes;
    dom.assistNotes.textContent = cap.notes;
  } else {
    dom.assistNotes.textContent = t('assistFallbackNotes');
  }
  dom.assistPlatformVal.textContent = label;
  dom.assistConsentVal.textContent = t('assistConsentRequired');
  dom.assistNetworkVal.textContent = t('assistNetworkPrivateOnly');
}

function renderSidecarBadge() {
  const versionLabel = state.appVersion === '1.0.0' ? 'v1.0.0 GA' : 'v' + state.appVersion;
  dom.versionBadge.textContent = versionLabel;
  dom.sidecarBadge.className = 'pill ' + (state.sidecarAvailable ? 'pill-success' : 'pill-warn');
  dom.sidecarBadge.textContent = state.sidecarAvailable ? t('sidecarReady') : t('sidecarMissing');
  if (state.dataDirHint) {
    dom.dataDirNote.textContent = t('localDataDirPrefix') + state.dataDirHint;
    dom.dataDirNote.hidden = false;
  } else {
    dom.dataDirNote.textContent = '';
    dom.dataDirNote.hidden = true;
  }
  if (state.authorityDirHint) {
    dom.authorityAnchorPill.textContent = t('localAuthorityPill');
    dom.authorityDirNote.textContent = t('localAuthorityDirPrefix') + state.authorityDirHint;
    dom.authorityDirRow.hidden = false;
  } else {
    dom.authorityDirNote.textContent = '';
    dom.authorityDirRow.hidden = true;
  }
  renderRemoteAssistStatus();
}

function renderProfiles() {
  const list = state.profiles || [];
  dom.profilesCount.textContent = String(list.length);

  if (list.length === 0) {
    dom.profilesEmpty.hidden = false;
    dom.profilesList.hidden = true;
    dom.profilesList.replaceChildren();
    return;
  }

  dom.profilesEmpty.hidden = true;
  dom.profilesList.hidden = false;

  const fragment = document.createDocumentFragment();
  for (const profile of list) {
    const li = document.createElement('li');
    li.className = 'profile-item';

    const meta = document.createElement('div');
    meta.className = 'profile-meta';

    const nameEl = document.createElement('span');
    nameEl.className = 'profile-name';
    nameEl.textContent = profile.name;

    const urlEl = document.createElement('span');
    urlEl.className = 'profile-url';
    urlEl.textContent = profile.url;

    meta.append(nameEl, urlEl);

    const actions = document.createElement('div');
    actions.className = 'profile-actions';

    const connectBtn = document.createElement('button');
    connectBtn.type = 'button';
    connectBtn.className = 'btn btn-primary btn-sm';
    connectBtn.textContent = t('profileConnect');
    connectBtn.disabled = state.busy;
    connectBtn.addEventListener('click', () => {
      void connectToUrl(profile.url);
    });

    const deleteBtn = document.createElement('button');
    deleteBtn.type = 'button';
    deleteBtn.className = 'btn btn-danger-outline btn-sm';
    deleteBtn.textContent = t('profileDelete');
    deleteBtn.disabled = state.busy;
    deleteBtn.addEventListener('click', () => {
      openDeleteDialog(profile);
    });

    actions.append(connectBtn, deleteBtn);
    li.append(meta, actions);
    fragment.append(li);
  }

  dom.profilesList.replaceChildren(fragment);
}

function applyLanguage() {
  document.documentElement.lang = state.lang === 'zh' ? 'zh-CN' : 'en';
  document.title = t('docTitle');

  dom.langZh.setAttribute('aria-pressed', state.lang === 'zh' ? 'true' : 'false');
  dom.langEn.setAttribute('aria-pressed', state.lang === 'en' ? 'true' : 'false');

  dom.appSubtitle.textContent = t('subtitle');
  dom.cardLocalTag.textContent = t('localTag');
  dom.cardLocalHeading.textContent = t('localHeading');
  dom.cardLocalDesc.textContent = t('localDesc');
  dom.btnLaunchPersonal.textContent = t('personalLaunchBtn');
  dom.btnLaunchSettingsLabel.textContent = t('openSettingsBtn');
  dom.btnLaunchSettings.title = t('openSettingsTitle');
  dom.btnOpenActiveSettingsLabel.textContent = t('openSettingsBtn');
  dom.btnOpenActiveSettings.title = t('openSettingsTitle');
  dom.btnLaunchLocal.textContent = t('localLaunchBtn');

  dom.omlxTag.textContent = t('omlxTag');
  dom.omlxHeading.textContent = t('omlxHeading');
  dom.labelOmlxEndpoint.textContent = t('labelOmlxEndpoint');
  dom.labelOmlxSettings.textContent = t('labelOmlxSettings');
  dom.labelOmlxModels.textContent = t('labelOmlxModels');

  dom.cardDemoTag.textContent = t('demoTag');
  dom.cardDemoHeading.textContent = t('demoHeading');
  dom.cardDemoDesc.textContent = t('demoDesc');
  dom.cardDemoNote.textContent = t('demoNote');
  dom.btnLaunchDemo.textContent = t('demoLaunchBtn');

  dom.remoteTag.textContent = t('remoteTag');
  dom.remoteHeading.textContent = t('remoteHeading');
  dom.remoteDesc.textContent = t('remoteDesc');

  dom.labelProfileName.textContent = t('labelProfileName');
  dom.profileName.placeholder = t('placeholderProfileName');

  // Rebuild Server URL label cleanly with required asterisk (zero innerHTML)
  const reqStar = document.createElement('span');
  reqStar.setAttribute('aria-hidden', 'true');
  reqStar.textContent = ' *';
  dom.labelServerUrl.replaceChildren(document.createTextNode(t('labelServerUrl')), reqStar);

  dom.serverUrl.placeholder = t('placeholderServerUrl');
  dom.serverUrlHint.textContent = t('serverUrlHint');
  dom.btnConnectRemote.textContent = t('btnConnect');
  dom.btnProbeRemote.textContent = t('btnProbe');
  dom.btnSaveProfile.textContent = t('btnSaveProfile');

  dom.profilesHeading.textContent = t('profilesHeading');
  dom.profilesEmpty.textContent = t('profilesEmpty');
  dom.footerTrayTip.textContent = t('footerTip');

  dom.utilitiesHeading.textContent = t('utilitiesHeading');
  dom.updaterSummaryLabel.textContent = t('updaterSummaryLabel');
  dom.updaterSummaryPill.textContent = t('updaterSummaryPill');
  dom.updaterDesc.textContent = t('updaterDesc');
  dom.labelUpdaterChannel.textContent = t('labelUpdaterChannel');
  dom.labelUpdaterArch.textContent = t('labelUpdaterArch');
  dom.labelUpdaterCurrentVersion.textContent = t('labelUpdaterCurrentVersion');
  dom.labelUpdaterKeyHex.textContent = t('labelUpdaterKeyHex');
  dom.updaterKeyHex.placeholder = t('placeholderUpdaterKeyHex');
  dom.labelUpdaterManifestJson.textContent = t('labelUpdaterManifestJson');
  dom.btnVerifyManifest.textContent = t('btnVerifyManifest');
  dom.btnClearManifest.textContent = t('btnClear');

  dom.assistSummaryLabel.textContent = t('assistSummaryLabel');
  dom.labelAssistPlatform.textContent = t('labelAssistPlatform');
  dom.labelAssistConsent.textContent = t('labelAssistConsent');
  dom.labelAssistNetwork.textContent = t('labelAssistNetwork');
  dom.labelAssistInvite.textContent = t('labelAssistInvite');
  dom.assistInvite.placeholder = t('placeholderAssistInvite');
  dom.labelAssistOverlayPeers.textContent = t('labelAssistOverlayPeers');
  dom.btnValidateInvite.textContent = t('btnValidateInvite');
  dom.btnClearInvite.textContent = t('btnClear');

  dom.dialogTitle.textContent = t('dialogTitle');
  dom.dialogCancelBtn.textContent = t('dialogCancel');
  dom.dialogConfirmBtn.textContent = t('dialogConfirm');

  renderSidecarBadge();
  renderLauncherPrefs();
  renderActiveServer();
  renderOmlxStatus();
  renderProfiles();
}

function setLanguage(lang) {
  if (lang !== 'zh' && lang !== 'en') {
    return;
  }
  state.lang = lang;
  try {
    window.localStorage.setItem(LANG_STORAGE_KEY, lang);
  } catch (_err) {
    // Ignore storage persistence failure.
  }
  applyLanguage();
}

async function probeLocalServerHealth() {
  const gen = ++state.localHealthProbeGen;
  if (!getTauriInvoke()) {
    state.localHealthProbe = { previewOnly: true };
    state.probingLocalHealth = false;
    renderLocalHealthBadges();
    return;
  }
  const targetUrl =
    state.localServer && state.localServer.running ? state.localServer.url : null;
  if (!targetUrl) {
    state.localHealthProbe = null;
    state.probingLocalHealth = false;
    renderLocalHealthBadges();
    return;
  }
  state.localHealthProbe = null;
  state.probingLocalHealth = true;
  renderLocalHealthBadges();
  try {
    const res = await invokeTauri('probe_remote_server', { url: targetUrl });
    if (
      gen !== state.localHealthProbeGen ||
      !state.localServer ||
      !state.localServer.running ||
      state.localServer.url !== targetUrl
    ) {
      return;
    }
    state.localHealthProbe = {
      ok: Boolean(res && res.health_ok),
      latencyMs: typeof (res && res.latency_ms) === 'number' ? res.latency_ms : null,
    };
  } catch (_err) {
    if (
      gen !== state.localHealthProbeGen ||
      !state.localServer ||
      !state.localServer.running ||
      state.localServer.url !== targetUrl
    ) {
      return;
    }
    state.localHealthProbe = { ok: false, latencyMs: null };
  } finally {
    if (gen === state.localHealthProbeGen) {
      state.probingLocalHealth = false;
      renderLocalHealthBadges();
    }
  }
}

async function saveAutoOpenTodayPref() {
  const gen = ++state.launcherPrefsGen;
  const prev = Boolean(state.launcherPrefs && state.launcherPrefs.auto_open_today);
  const next = Boolean(dom.prefAutoOpenToday.checked);
  state.launcherPrefs = { auto_open_today: next };
  if (!getTauriInvoke()) {
    return;
  }
  state.inFlightPrefsSaves += 1;
  try {
    const saved = await invokeTauri('set_launcher_prefs', {
      prefs: { auto_open_today: next },
    });
    if (gen !== state.launcherPrefsGen) {
      return;
    }
    state.launcherPrefs = {
      auto_open_today: Boolean(saved && saved.auto_open_today),
    };
    renderLauncherPrefs();
  } catch (err) {
    if (gen !== state.launcherPrefsGen) {
      return;
    }
    state.launcherPrefs = { auto_open_today: prev };
    renderLauncherPrefs();
    showStatusBanner(String(err), 'error');
  } finally {
    state.inFlightPrefsSaves = Math.max(0, state.inFlightPrefsSaves - 1);
  }
}

async function refreshLauncherInfo() {
  if (!getTauriInvoke()) {
    state.sidecarAvailable = false;
    state.localHealthProbe = { previewOnly: true };
    renderSidecarBadge();
    renderLauncherPrefs();
    renderActiveServer();
    renderProfiles();
    updateBusyUi();
    showStatusBanner(t('statusNoTauri'), 'warn');
    return;
  }

  const prefsGenAtStart = state.launcherPrefsGen;
  const prevServerUrl =
    state.localServer && state.localServer.running ? state.localServer.url : null;

  try {
    const info = await invokeTauri('get_launcher_info');
    state.appVersion = info.app_version || '1.0.0';
    state.sidecarAvailable = Boolean(info.sidecar_available);
    state.dataDirHint = info.data_dir_hint || '';
    state.authorityDirHint = info.authority_dir_hint || '';
    state.targetArch = info.target_arch || '';
    state.remoteAssist = info.remote_assist || null;
    if (state.inFlightPrefsSaves === 0 && state.launcherPrefsGen === prefsGenAtStart) {
      state.launcherPrefs = {
        auto_open_today: Boolean(info.launcher_prefs && info.launcher_prefs.auto_open_today),
      };
    }
    const nextLocalServer = info.local_server || {
      running: false,
      url: null,
      port: null,
      demo: false,
      data_dir: null,
      authority_dir: null,
    };
    const nextServerUrl = nextLocalServer.running ? nextLocalServer.url : null;
    if (nextServerUrl !== prevServerUrl) {
      state.localHealthProbe = null;
      state.localHealthProbeGen += 1;
    }
    state.localServer = nextLocalServer;
    state.profiles = Array.isArray(info.profiles) ? info.profiles : [];
    if (state.targetArch && !dom.updaterArch.value.trim()) {
      dom.updaterArch.value = state.targetArch;
    }
    if (state.appVersion && !dom.updaterCurrentVersion.value.trim()) {
      dom.updaterCurrentVersion.placeholder = state.appVersion;
    }
    renderSidecarBadge();
    renderLauncherPrefs();
    renderActiveServer();
    renderProfiles();
    updateBusyUi();
    void probeLocalServerHealth();
  } catch (err) {
    showStatusBanner(String(err), 'error');
  }
}

function renderStructuredResult(container, tone, headlineText, details) {
  if (!headlineText) {
    container.hidden = true;
    container.removeAttribute('data-tone');
    container.replaceChildren();
    return;
  }
  container.hidden = false;
  container.setAttribute('data-tone', tone || 'info');

  const headline = document.createElement('div');
  headline.className = 'result-headline';
  headline.textContent = headlineText;

  if (!details || details.length === 0) {
    container.replaceChildren(headline);
    return;
  }

  const list = document.createElement('ul');
  list.className = 'result-meta-list';
  for (const item of details) {
    const li = document.createElement('li');
    li.textContent = item;
    list.append(li);
  }
  container.replaceChildren(headline, list);
}

async function verifySignedManifest() {
  if (state.busy) {
    return;
  }
  const expectedChannel = dom.updaterChannel.value.trim();
  const expectedArch = dom.updaterArch.value.trim();
  const verifyingKeyHex = dom.updaterKeyHex.value.trim();
  const manifestJson = dom.updaterManifestJson.value.trim();
  const currentVersionRaw = dom.updaterCurrentVersion.value.trim();

  if (!expectedChannel || !expectedArch || !verifyingKeyHex || !manifestJson) {
    renderStructuredResult(dom.updaterResult, 'error', t('updaterMissingFields'), []);
    return;
  }

  state.busy = true;
  updateBusyUi();
  dom.btnVerifyManifest.textContent = t('btnVerifyingManifest');

  try {
    const res = await invokeTauri('verify_release_manifest', {
      request: {
        manifest_json: manifestJson,
        verifying_key_hex: verifyingKeyHex,
        expected_channel: expectedChannel,
        expected_arch: expectedArch,
        current_version: currentVersionRaw || null,
      },
    });
    if (res && res.verified) {
      const headline = res.update_available
        ? t('updaterVerifiedUpgrade') + res.current_version + ' -> ' + (res.manifest_version || '')
        : t('updaterVerifiedCurrent') + (res.manifest_version || res.current_version);
      const details = [];
      if (res.artifact_url) {
        details.push(t('updaterArtifactLabel') + res.artifact_url);
      }
      if (res.artifact_sha256) {
        details.push(t('updaterSha256Label') + res.artifact_sha256);
      }
      if (typeof res.artifact_size_bytes === 'number') {
        details.push(
          t('updaterSizeLabel') + String(res.artifact_size_bytes) + t('updaterBytesUnit')
        );
      }
      renderStructuredResult(dom.updaterResult, 'success', headline, details);
    } else {
      const errMsg = (res && res.error) || 'unknown verification failure';
      renderStructuredResult(dom.updaterResult, 'error', t('updaterFailedPrefix') + errMsg, []);
    }
  } catch (err) {
    renderStructuredResult(dom.updaterResult, 'error', t('updaterFailedPrefix') + String(err), []);
  } finally {
    state.busy = false;
    dom.btnVerifyManifest.textContent = t('btnVerifyManifest');
    updateBusyUi();
  }
}

async function validateRemoteAssistInvite() {
  if (state.busy) {
    return;
  }
  const inviteText = dom.assistInvite.value.trim();
  if (!inviteText) {
    renderStructuredResult(dom.assistResult, 'error', t('assistInviteRequired'), []);
    return;
  }
  const overlayRaw = dom.assistOverlayPeers.value.trim();
  const allowedOverlayPeers = overlayRaw
    ? overlayRaw
        .split(',')
        .map((entry) => entry.trim())
        .filter(Boolean)
    : [];

  state.busy = true;
  updateBusyUi();
  dom.btnValidateInvite.textContent = t('btnValidatingInvite');

  try {
    const res = await invokeTauri('validate_remote_assist_invite', {
      inviteText,
      allowedOverlayPeers,
    });
    if (res && res.valid) {
      const scopeLabel =
        res.network_scope === 'cgnat_overlay'
          ? t('assistScopeCgnatOverlay')
          : t('assistScopePrivateLan');
      renderStructuredResult(
        dom.assistResult,
        'success',
        t('assistInviteValidPrefix') + (res.host_addr || ''),
        [t('assistScopeLabel') + scopeLabel]
      );
    } else {
      const errMsg = (res && res.error) || 'invalid invitation';
      renderStructuredResult(dom.assistResult, 'error', t('assistInviteInvalidPrefix') + errMsg, []);
    }
  } catch (err) {
    renderStructuredResult(
      dom.assistResult,
      'error',
      t('assistInviteInvalidPrefix') + String(err),
      []
    );
  } finally {
    state.busy = false;
    dom.btnValidateInvite.textContent = t('btnValidateInvite');
    updateBusyUi();
  }
}

async function probeLocalOmlx() {
  if (state.probingOmlx) {
    return;
  }
  if (!getTauriInvoke()) {
    state.omlxStatus = { previewOnly: true };
    renderOmlxStatus();
    return;
  }
  state.probingOmlx = true;
  updateBusyUi();
  renderOmlxStatus();

  try {
    const res = await invokeTauri('probe_local_omlx', { port: 8000 });
    state.omlxStatus = res;
  } catch (err) {
    state.omlxStatus = {
      reachable: false,
      base_url: 'http://127.0.0.1:8000',
      models: [],
      settings_file_found: false,
      latency_ms: 0,
      error: String(err),
    };
  } finally {
    state.probingOmlx = false;
    updateBusyUi();
    renderOmlxStatus();
  }
}

async function openPersonalWorkspace(url) {
  if (state.busy) {
    return;
  }
  state.busy = true;
  updateBusyUi();
  try {
    await invokeTauri('open_personal_workspace', { url: url || null });
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    updateBusyUi();
    renderProfiles();
  }
}

async function openSettingsWorkspace(url) {
  if (state.busy) {
    return;
  }
  state.busy = true;
  updateBusyUi();
  try {
    await invokeTauri('open_workspace_url', { url, fragment: 'settings' });
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    updateBusyUi();
    renderProfiles();
  }
}

async function startLocalServer(demo, targetView) {
  if (state.busy) {
    return;
  }
  const isPersonal = !demo && targetView === 'today';
  const isSettings = !demo && targetView === 'settings';
  const persistentRunning =
    state.localServer &&
    state.localServer.running &&
    !state.localServer.demo &&
    state.localServer.url;
  if (isPersonal && persistentRunning) {
    await openPersonalWorkspace(state.localServer.url);
    return;
  }
  if (isSettings && persistentRunning) {
    await openSettingsWorkspace(state.localServer.url);
    return;
  }

  state.busy = true;
  updateBusyUi();
  dom.btnLaunchPersonal.textContent = isPersonal ? t('personalStartingBtn') : t('personalLaunchBtn');
  dom.btnLaunchSettingsLabel.textContent = isSettings ? t('settingsStartingBtn') : t('openSettingsBtn');
  dom.btnLaunchLocal.textContent =
    !demo && !isPersonal && !isSettings ? t('localStartingBtn') : t('localLaunchBtn');
  dom.btnLaunchDemo.textContent = demo ? t('demoStartingBtn') : t('demoLaunchBtn');
  showStatusBanner(
    demo
      ? t('statusStartingDemo')
      : isPersonal
        ? t('statusStartingPersonal')
        : isSettings
          ? t('statusStartingSettings')
          : t('statusStartingLocal'),
    'info'
  );

  try {
    state.localHealthProbe = null;
    state.localHealthProbeGen += 1;
    const status = await invokeTauri('start_local_server', { demo: Boolean(demo) });
    state.localServer = status;
    state.localHealthProbe = null;
    renderActiveServer();
    void probeLocalServerHealth();
    if (status && status.url) {
      if (isPersonal) {
        await invokeTauri('open_personal_workspace', { url: status.url });
      } else if (isSettings) {
        await invokeTauri('open_workspace_url', { url: status.url, fragment: 'settings' });
      } else {
        await invokeTauri('open_workspace_url', { url: status.url });
      }
    }
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    dom.btnLaunchPersonal.textContent = t('personalLaunchBtn');
    dom.btnLaunchSettingsLabel.textContent = t('openSettingsBtn');
    dom.btnLaunchLocal.textContent = t('localLaunchBtn');
    dom.btnLaunchDemo.textContent = t('demoLaunchBtn');
    updateBusyUi();
    renderProfiles();
  }
}

async function stopLocalServer() {
  if (state.busy) {
    return;
  }
  state.busy = true;
  updateBusyUi();
  try {
    const status = await invokeTauri('stop_local_server');
    state.localServer = status;
    state.localHealthProbe = null;
    renderActiveServer();
    showStatusBanner(t('statusStoppedLocal'), 'success');
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    updateBusyUi();
    renderProfiles();
  }
}

async function connectToUrl(rawUrl) {
  if (state.busy) {
    return;
  }
  const check = validateUrlClient(rawUrl);
  if (!check.ok) {
    setUrlFieldError(check.errorKey);
    dom.serverUrl.focus();
    return;
  }
  setUrlFieldError(null);
  state.busy = true;
  updateBusyUi();
  dom.btnConnectRemote.textContent = t('btnConnecting');

  try {
    await invokeTauri('open_workspace_url', { url: check.url });
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    dom.btnConnectRemote.textContent = t('btnConnect');
    updateBusyUi();
    renderProfiles();
  }
}

async function probeRemoteServer() {
  if (state.busy) {
    return;
  }
  const check = validateUrlClient(dom.serverUrl.value);
  if (!check.ok) {
    setUrlFieldError(check.errorKey);
    dom.serverUrl.focus();
    return;
  }
  setUrlFieldError(null);
  state.busy = true;
  updateBusyUi();
  dom.btnProbeRemote.textContent = t('btnProbing');
  showProbeResult(t('btnProbing'), 'info');

  try {
    const res = await invokeTauri('probe_remote_server', { url: check.url });
    let msg =
      t('probeReachablePrefix') +
      res.host +
      ':' +
      String(res.port) +
      ' (' +
      String(res.latency_ms) +
      t('probeLatencyUnit') +
      ')';
    if (res.health_ok) {
      msg += t('probeHealthySuffix');
    }
    showProbeResult(msg, 'success');
  } catch (err) {
    showProbeResult(t('probeFailedPrefix') + String(err), 'error');
  } finally {
    state.busy = false;
    dom.btnProbeRemote.textContent = t('btnProbe');
    updateBusyUi();
    renderProfiles();
  }
}

async function saveCurrentProfile() {
  if (state.busy) {
    return;
  }
  const check = validateUrlClient(dom.serverUrl.value);
  if (!check.ok) {
    setUrlFieldError(check.errorKey);
    dom.serverUrl.focus();
    return;
  }
  setUrlFieldError(null);
  state.busy = true;
  updateBusyUi();

  try {
    const name = dom.profileName.value.trim();
    const updated = await invokeTauri('save_server_profile', {
      name,
      url: check.url,
    });
    state.profiles = Array.isArray(updated) ? updated : [];
    renderProfiles();
    showStatusBanner(t('statusProfileSaved'), 'success');
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    updateBusyUi();
    renderProfiles();
  }
}

function openDeleteDialog(profile) {
  state.pendingDeleteProfile = profile;
  dom.dialogBody.textContent =
    t('dialogBodyPrefix') + '"' + profile.name + '" (' + profile.url + ')' + t('dialogBodySuffix');
  dom.confirmDialog.returnValue = '';
  dom.confirmDialog.showModal();
}

async function handleDeleteDialogClose() {
  const choice = dom.confirmDialog.returnValue;
  dom.confirmDialog.returnValue = '';
  const target = state.pendingDeleteProfile;
  state.pendingDeleteProfile = null;

  if (choice !== 'confirm' || !target) {
    return;
  }

  state.busy = true;
  updateBusyUi();
  try {
    const updated = await invokeTauri('delete_server_profile', { id: target.id });
    state.profiles = Array.isArray(updated) ? updated : [];
    renderProfiles();
    showStatusBanner(t('statusProfileDeleted'), 'success');
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
    updateBusyUi();
    renderProfiles();
  }
}

function bindDom() {
  dom.appSubtitle = document.getElementById('app-subtitle');
  dom.versionBadge = document.getElementById('version-badge');
  dom.sidecarBadge = document.getElementById('sidecar-badge');
  dom.localHealthBadge = document.getElementById('local-health-badge');
  dom.omlxHeaderBadge = document.getElementById('omlx-header-badge');
  dom.remoteAssistBadge = document.getElementById('remote-assist-badge');
  dom.langZh = document.getElementById('lang-zh');
  dom.langEn = document.getElementById('lang-en');

  dom.statusBanner = document.getElementById('status-banner');
  dom.statusBannerText = document.getElementById('status-banner-text');

  dom.activeServerBanner = document.getElementById('active-server-banner');
  dom.activeServerHeading = document.getElementById('active-server-heading');
  dom.activeServerModePill = document.getElementById('active-server-mode-pill');
  dom.activeHealthPill = document.getElementById('active-health-pill');
  dom.activeAuthorityPill = document.getElementById('active-authority-pill');
  dom.activeServerUrlText = document.getElementById('active-server-url-text');
  dom.activeAuthorityDirText = document.getElementById('active-authority-dir-text');
  dom.btnOpenActiveToday = document.getElementById('btn-open-active-today');
  dom.btnOpenActiveSettings = document.getElementById('btn-open-active-settings');
  dom.btnOpenActiveSettingsLabel = document.getElementById('btn-open-active-settings-label');
  dom.btnOpenActive = document.getElementById('btn-open-active');
  dom.btnStopLocal = document.getElementById('btn-stop-local');

  dom.cardLocalTag = document.getElementById('card-local-tag');
  dom.cardLocalHeading = document.getElementById('card-local-heading');
  dom.cardLocalDesc = document.getElementById('card-local-desc');
  dom.dataDirNote = document.getElementById('data-dir-note');
  dom.authorityDirRow = document.getElementById('authority-dir-row');
  dom.authorityAnchorPill = document.getElementById('authority-anchor-pill');
  dom.authorityDirNote = document.getElementById('authority-dir-note');
  dom.prefAutoOpenToday = document.getElementById('pref-auto-open-today');
  dom.prefAutoOpenTodayLabel = document.getElementById('pref-auto-open-today-label');
  dom.btnLaunchPersonal = document.getElementById('btn-launch-personal');
  dom.btnLaunchSettings = document.getElementById('btn-launch-settings');
  dom.btnLaunchSettingsLabel = document.getElementById('btn-launch-settings-label');
  dom.btnLaunchLocal = document.getElementById('btn-launch-local');

  dom.omlxTag = document.getElementById('omlx-tag');
  dom.omlxHeading = document.getElementById('omlx-heading');
  dom.omlxStatusPill = document.getElementById('omlx-status-pill');
  dom.btnProbeOmlx = document.getElementById('btn-probe-omlx');
  dom.labelOmlxEndpoint = document.getElementById('label-omlx-endpoint');
  dom.omlxEndpointVal = document.getElementById('omlx-endpoint-val');
  dom.labelOmlxSettings = document.getElementById('label-omlx-settings');
  dom.omlxSettingsVal = document.getElementById('omlx-settings-val');
  dom.labelOmlxModels = document.getElementById('label-omlx-models');
  dom.omlxModelsCountVal = document.getElementById('omlx-models-count-val');
  dom.omlxModelsList = document.getElementById('omlx-models-list');
  dom.omlxDetailNote = document.getElementById('omlx-detail-note');

  dom.cardDemoTag = document.getElementById('card-demo-tag');
  dom.cardDemoHeading = document.getElementById('card-demo-heading');
  dom.cardDemoDesc = document.getElementById('card-demo-desc');
  dom.cardDemoNote = document.getElementById('card-demo-note');
  dom.btnLaunchDemo = document.getElementById('btn-launch-demo');

  dom.remoteTag = document.getElementById('remote-tag');
  dom.remoteHeading = document.getElementById('remote-heading');
  dom.remoteDesc = document.getElementById('remote-desc');
  dom.remoteForm = document.getElementById('remote-form');
  dom.labelProfileName = document.getElementById('label-profile-name');
  dom.profileName = document.getElementById('profile-name');
  dom.labelServerUrl = document.getElementById('label-server-url');
  dom.serverUrl = document.getElementById('server-url');
  dom.serverUrlHint = document.getElementById('server-url-hint');
  dom.serverUrlError = document.getElementById('server-url-error');
  dom.probeResult = document.getElementById('probe-result');
  dom.btnConnectRemote = document.getElementById('btn-connect-remote');
  dom.btnProbeRemote = document.getElementById('btn-probe-remote');
  dom.btnSaveProfile = document.getElementById('btn-save-profile');

  dom.profilesHeading = document.getElementById('profiles-heading');
  dom.profilesCount = document.getElementById('profiles-count');
  dom.profilesEmpty = document.getElementById('profiles-empty');
  dom.profilesList = document.getElementById('profiles-list');

  dom.utilitiesHeading = document.getElementById('utilities-heading');
  dom.updaterSummaryLabel = document.getElementById('updater-summary-label');
  dom.updaterSummaryPill = document.getElementById('updater-summary-pill');
  dom.updaterDesc = document.getElementById('updater-desc');
  dom.updaterForm = document.getElementById('updater-form');
  dom.labelUpdaterChannel = document.getElementById('label-updater-channel');
  dom.updaterChannel = document.getElementById('updater-channel');
  dom.labelUpdaterArch = document.getElementById('label-updater-arch');
  dom.updaterArch = document.getElementById('updater-arch');
  dom.labelUpdaterCurrentVersion = document.getElementById('label-updater-current-version');
  dom.updaterCurrentVersion = document.getElementById('updater-current-version');
  dom.labelUpdaterKeyHex = document.getElementById('label-updater-key-hex');
  dom.updaterKeyHex = document.getElementById('updater-key-hex');
  dom.labelUpdaterManifestJson = document.getElementById('label-updater-manifest-json');
  dom.updaterManifestJson = document.getElementById('updater-manifest-json');
  dom.btnVerifyManifest = document.getElementById('btn-verify-manifest');
  dom.btnClearManifest = document.getElementById('btn-clear-manifest');
  dom.updaterResult = document.getElementById('updater-result');

  dom.assistSummaryLabel = document.getElementById('assist-summary-label');
  dom.assistSummaryPill = document.getElementById('assist-summary-pill');
  dom.assistNotes = document.getElementById('assist-notes');
  dom.labelAssistPlatform = document.getElementById('label-assist-platform');
  dom.assistPlatformVal = document.getElementById('assist-platform-val');
  dom.labelAssistConsent = document.getElementById('label-assist-consent');
  dom.assistConsentVal = document.getElementById('assist-consent-val');
  dom.labelAssistNetwork = document.getElementById('label-assist-network');
  dom.assistNetworkVal = document.getElementById('assist-network-val');
  dom.assistForm = document.getElementById('assist-form');
  dom.labelAssistInvite = document.getElementById('label-assist-invite');
  dom.assistInvite = document.getElementById('assist-invite');
  dom.labelAssistOverlayPeers = document.getElementById('label-assist-overlay-peers');
  dom.assistOverlayPeers = document.getElementById('assist-overlay-peers');
  dom.btnValidateInvite = document.getElementById('btn-validate-invite');
  dom.btnClearInvite = document.getElementById('btn-clear-invite');
  dom.assistResult = document.getElementById('assist-result');

  dom.footerTrayTip = document.getElementById('footer-tray-tip');

  dom.confirmDialog = document.getElementById('confirm-delete-dialog');
  dom.dialogTitle = document.getElementById('confirm-delete-title');
  dom.dialogBody = document.getElementById('confirm-delete-message');
  dom.dialogCancelBtn = document.getElementById('dialog-cancel-btn');
  dom.dialogConfirmBtn = document.getElementById('dialog-confirm-btn');
}

function attachEvents() {
  dom.langZh.addEventListener('click', () => setLanguage('zh'));
  dom.langEn.addEventListener('click', () => setLanguage('en'));

  dom.btnLaunchPersonal.addEventListener('click', () => {
    void startLocalServer(false, 'today');
  });

  dom.btnLaunchSettings.addEventListener('click', () => {
    void startLocalServer(false, 'settings');
  });

  dom.btnLaunchLocal.addEventListener('click', () => {
    const targetView =
      state.launcherPrefs && state.launcherPrefs.auto_open_today ? 'today' : 'workspace';
    void startLocalServer(false, targetView);
  });

  dom.prefAutoOpenToday.addEventListener('change', () => {
    void saveAutoOpenTodayPref();
  });

  dom.btnLaunchDemo.addEventListener('click', () => {
    void startLocalServer(true, 'workspace');
  });

  dom.btnStopLocal.addEventListener('click', () => {
    void stopLocalServer();
  });

  dom.btnOpenActiveToday.addEventListener('click', () => {
    if (state.localServer && state.localServer.url) {
      void openPersonalWorkspace(state.localServer.url);
    }
  });

  dom.btnOpenActiveSettings.addEventListener('click', () => {
    if (state.localServer && state.localServer.url) {
      void openSettingsWorkspace(state.localServer.url);
    }
  });

  dom.btnOpenActive.addEventListener('click', () => {
    if (state.localServer && state.localServer.url) {
      void connectToUrl(state.localServer.url);
    }
  });

  dom.btnProbeOmlx.addEventListener('click', () => {
    void probeLocalOmlx();
  });

  dom.btnProbeRemote.addEventListener('click', () => {
    void probeRemoteServer();
  });

  dom.btnSaveProfile.addEventListener('click', () => {
    void saveCurrentProfile();
  });

  dom.remoteForm.addEventListener('submit', (event) => {
    event.preventDefault();
    void connectToUrl(dom.serverUrl.value);
  });

  // Validate on blur after interaction; clear error on input once fixed.
  dom.serverUrl.addEventListener('input', () => {
    state.urlTouched = true;
    showProbeResult('', '');
    if (dom.serverUrl.getAttribute('aria-invalid') === 'true') {
      const check = validateUrlClient(dom.serverUrl.value);
      if (check.ok) {
        setUrlFieldError(null);
      }
    }
  });

  dom.serverUrl.addEventListener('blur', () => {
    if (!state.urlTouched || !dom.serverUrl.value.trim()) {
      return;
    }
    const check = validateUrlClient(dom.serverUrl.value);
    setUrlFieldError(check.ok ? null : check.errorKey);
  });

  dom.confirmDialog.addEventListener('close', () => {
    void handleDeleteDialogClose();
  });

  dom.updaterForm.addEventListener('submit', (event) => {
    event.preventDefault();
    void verifySignedManifest();
  });

  dom.btnClearManifest.addEventListener('click', () => {
    dom.updaterKeyHex.value = '';
    dom.updaterManifestJson.value = '';
    renderStructuredResult(dom.updaterResult, '', '', []);
  });

  dom.assistForm.addEventListener('submit', (event) => {
    event.preventDefault();
    void validateRemoteAssistInvite();
  });

  dom.btnClearInvite.addEventListener('click', () => {
    dom.assistInvite.value = '';
    dom.assistOverlayPeers.value = '';
    renderStructuredResult(dom.assistResult, '', '', []);
  });
}

document.addEventListener('DOMContentLoaded', () => {
  bindDom();
  attachEvents();
  applyLanguage();
  void refreshLauncherInfo();
  void probeLocalOmlx();

  if (
    window.__TAURI__ &&
    window.__TAURI__.event &&
    typeof window.__TAURI__.event.listen === 'function'
  ) {
    void window.__TAURI__.event.listen('local-server-status', (event) => {
      if (event && event.payload) {
        const prevUrl =
          state.localServer && state.localServer.running ? state.localServer.url : null;
        state.localServer = event.payload;
        const nextUrl =
          state.localServer && state.localServer.running ? state.localServer.url : null;
        if (!state.localServer.running || nextUrl !== prevUrl) {
          state.localHealthProbe = null;
          state.localHealthProbeGen += 1;
        }
        renderActiveServer();
        if (state.localServer.running) {
          void probeLocalServerHealth();
        }
      }
    });
  }

  window.addEventListener('focus', () => {
    if (getTauriInvoke()) {
      void refreshLauncherInfo();
    }
  });
});
