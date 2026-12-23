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
    openWorkspace: 'Open Workspace',
    stopServer: 'Stop Server',
    localTag: 'Option 1 · Built-In',
    localHeading: 'Built-In Local Team Server',
    localDesc: 'Start the bundled Workdeck server on loopback 127.0.0.1 with crash-safe local storage inside your OS application data directory.',
    localDataDirPrefix: 'Data directory: ',
    localLaunchBtn: 'Launch Local Team Server',
    localStartingBtn: 'Starting Local Server...',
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
    statusStartingLocal: 'Starting built-in local server and waiting for /api/health...',
    statusStartingDemo: 'Starting instant demo workspace (--demo) and waiting for /api/health...',
    statusStoppedLocal: 'Local server stopped.',
    statusProfileSaved: 'Saved server profile.',
    statusProfileDeleted: 'Removed server profile.',
    probeReachablePrefix: 'Reachable: ',
    probeLatencyUnit: ' ms',
    probeHealthySuffix: ' (/api/health OK)',
    probeFailedPrefix: 'Connection check failed: ',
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
    openWorkspace: '进入工作台',
    stopServer: '停止服务',
    localTag: '选项 1 · 内置本地团队服务',
    localHeading: '启动内置本地团队服务端',
    localDesc: '在本地回环地址 127.0.0.1 启动内置 Workdeck 服务端，数据安全持久化在系统应用数据目录中。',
    localDataDirPrefix: '数据目录：',
    localLaunchBtn: '一键启动本地团队工作台',
    localStartingBtn: '正在启动本地服务...',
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
    statusStartingLocal: '正在启动内置本地服务端并等待 /api/health 就绪...',
    statusStartingDemo: '正在启动即时演示沙箱 (--demo) 并等待 /api/health 就绪...',
    statusStoppedLocal: '已停止本地服务端。',
    statusProfileSaved: '已保存服务器配置。',
    statusProfileDeleted: '已删除服务器配置。',
    probeReachablePrefix: '连接可达：',
    probeLatencyUnit: ' ms',
    probeHealthySuffix: '（/api/health 正常）',
    probeFailedPrefix: '连通性检测失败：',
  },
};

const state = {
  lang: detectInitialLanguage(),
  busy: false,
  sidecarAvailable: false,
  appVersion: '0.3.0',
  dataDirHint: '',
  localServer: {
    running: false,
    url: null,
    port: null,
    demo: false,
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
  dom.btnLaunchLocal.disabled = state.busy || noSidecar;
  dom.btnLaunchDemo.disabled = state.busy || noSidecar;
  dom.btnStopLocal.disabled = state.busy;
  dom.btnOpenActive.disabled = state.busy;
  dom.btnConnectRemote.disabled = state.busy;
  dom.btnProbeRemote.disabled = state.busy;
  dom.btnSaveProfile.disabled = state.busy;
}

function renderActiveServer() {
  const srv = state.localServer;
  if (!srv || !srv.running || !srv.url) {
    dom.activeServerBanner.hidden = true;
    return;
  }
  dom.activeServerBanner.hidden = false;
  dom.activeServerHeading.textContent = t('activeHeading');
  dom.activeServerModePill.textContent = srv.demo ? t('modeDemo') : t('modePersistent');
  dom.activeServerUrlText.textContent = srv.url;
  dom.btnOpenActive.textContent = t('openWorkspace');
  dom.btnStopLocal.textContent = t('stopServer');
}

function renderSidecarBadge() {
  dom.versionBadge.textContent = 'v' + state.appVersion;
  dom.sidecarBadge.className = 'pill ' + (state.sidecarAvailable ? 'pill-success' : 'pill-warn');
  dom.sidecarBadge.textContent = state.sidecarAvailable ? t('sidecarReady') : t('sidecarMissing');
  if (state.dataDirHint) {
    dom.dataDirNote.textContent = t('localDataDirPrefix') + state.dataDirHint;
    dom.dataDirNote.hidden = false;
  } else {
    dom.dataDirNote.textContent = '';
    dom.dataDirNote.hidden = true;
  }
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
  dom.btnLaunchLocal.textContent = t('localLaunchBtn');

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

  dom.dialogTitle.textContent = t('dialogTitle');
  dom.dialogCancelBtn.textContent = t('dialogCancel');
  dom.dialogConfirmBtn.textContent = t('dialogConfirm');

  renderSidecarBadge();
  renderActiveServer();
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

async function refreshLauncherInfo() {
  if (!getTauriInvoke()) {
    state.sidecarAvailable = false;
    renderSidecarBadge();
    renderActiveServer();
    renderProfiles();
    updateBusyUi();
    showStatusBanner(t('statusNoTauri'), 'warn');
    return;
  }

  try {
    const info = await invokeTauri('get_launcher_info');
    state.appVersion = info.app_version || '0.3.0';
    state.sidecarAvailable = Boolean(info.sidecar_available);
    state.dataDirHint = info.data_dir_hint || '';
    state.localServer = info.local_server || { running: false, url: null, port: null, demo: false };
    state.profiles = Array.isArray(info.profiles) ? info.profiles : [];
    renderSidecarBadge();
    renderActiveServer();
    renderProfiles();
    updateBusyUi();
  } catch (err) {
    showStatusBanner(String(err), 'error');
  }
}

async function startLocalServer(demo) {
  if (state.busy) {
    return;
  }
  state.busy = true;
  updateBusyUi();
  dom.btnLaunchLocal.textContent = demo ? t('localLaunchBtn') : t('localStartingBtn');
  dom.btnLaunchDemo.textContent = demo ? t('demoStartingBtn') : t('demoLaunchBtn');
  showStatusBanner(demo ? t('statusStartingDemo') : t('statusStartingLocal'), 'info');

  try {
    const status = await invokeTauri('start_local_server', { demo: Boolean(demo) });
    state.localServer = status;
    renderActiveServer();
    if (status && status.url) {
      await invokeTauri('open_workspace_url', { url: status.url });
    }
  } catch (err) {
    showStatusBanner(String(err), 'error');
  } finally {
    state.busy = false;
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
  dom.langZh = document.getElementById('lang-zh');
  dom.langEn = document.getElementById('lang-en');

  dom.statusBanner = document.getElementById('status-banner');
  dom.statusBannerText = document.getElementById('status-banner-text');

  dom.activeServerBanner = document.getElementById('active-server-banner');
  dom.activeServerHeading = document.getElementById('active-server-heading');
  dom.activeServerModePill = document.getElementById('active-server-mode-pill');
  dom.activeServerUrlText = document.getElementById('active-server-url-text');
  dom.btnOpenActive = document.getElementById('btn-open-active');
  dom.btnStopLocal = document.getElementById('btn-stop-local');

  dom.cardLocalTag = document.getElementById('card-local-tag');
  dom.cardLocalHeading = document.getElementById('card-local-heading');
  dom.cardLocalDesc = document.getElementById('card-local-desc');
  dom.dataDirNote = document.getElementById('data-dir-note');
  dom.btnLaunchLocal = document.getElementById('btn-launch-local');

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

  dom.btnLaunchLocal.addEventListener('click', () => {
    void startLocalServer(false);
  });

  dom.btnLaunchDemo.addEventListener('click', () => {
    void startLocalServer(true);
  });

  dom.btnStopLocal.addEventListener('click', () => {
    void stopLocalServer();
  });

  dom.btnOpenActive.addEventListener('click', () => {
    if (state.localServer && state.localServer.url) {
      void connectToUrl(state.localServer.url);
    }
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
}

document.addEventListener('DOMContentLoaded', () => {
  bindDom();
  attachEvents();
  applyLanguage();
  void refreshLauncherInfo();
});
