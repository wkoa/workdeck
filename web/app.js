// SPDX-License-Identifier: MIT OR Apache-2.0
// Workdeck Web Operations & Office Console — Clean-Room ES Module
// Strictly builds all dynamic DOM via createElement + textContent (zero unsafe HTML sinks).

'use strict';

// ============================================================================
// Constants & TPVF Binary Video Frame Codec (telepane-proto / TelepaneFrameCodec.kt)
// ============================================================================

const TPVF_MAGIC = new Uint8Array([0x54, 0x50, 0x56, 0x46]); // "TPVF"
const TPVF_VERSION = 1;
const TPVF_CODEC_H264 = 0;
const TPVF_CODEC_VP8 = 1;
const TPVF_CODEC_JPEG = 2;
const TPVF_HEADER_BYTES = 40;
const TPVF_MAX_PAYLOAD_BYTES = 512 * 1024;
const TPVF_MAX_DIMENSION_PX = 7680;

const DEFAULT_CHANNELS = ['ops-general', 'conference-rooms', 'security-approvals', 'release-ota'];

const RISK_META = {
  l0_read_only: { code: 'L0', label: 'L0 Read-Only', pillClass: 'risk-l0', btnClass: 'tier-l0' },
  l1_reversible_draft: { code: 'L1', label: 'L1 Reversible', pillClass: 'risk-l1', btnClass: 'tier-l1' },
  l2_human_consent: { code: 'L2', label: 'L2 Ed25519 HITL', pillClass: 'risk-l2', btnClass: 'tier-l2' },
  l3_forbidden: { code: 'L3', label: 'L3 Hard-Deny', pillClass: 'risk-l3', btnClass: 'tier-l3' },
};

/**
 * Encodes a canonical 40-byte big-endian TPVF binary video packet.
 * Byte-for-byte compatible with telepane-proto and Android TelepaneFrameCodec.kt.
 */
function encodeTpvfFrame({
  codec = TPVF_CODEC_JPEG,
  rotation = 0,
  keyframe = true,
  displayId = 0,
  sequence = 0n,
  timestampUs = 0n,
  width,
  height,
  payloadBytes,
}) {
  if (!payloadBytes || payloadBytes.byteLength === 0) {
    throw new Error('TPVF payload must not be empty');
  }
  if (payloadBytes.byteLength > TPVF_MAX_PAYLOAD_BYTES) {
    throw new Error(`TPVF payload exceeds ${TPVF_MAX_PAYLOAD_BYTES} bytes`);
  }
  if (width < 1 || width > TPVF_MAX_DIMENSION_PX || height < 1 || height > TPVF_MAX_DIMENSION_PX) {
    throw new Error(`Invalid TPVF frame dimensions: ${width}x${height}`);
  }

  const buffer = new ArrayBuffer(TPVF_HEADER_BYTES + payloadBytes.byteLength);
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);

  bytes.set(TPVF_MAGIC, 0);
  view.setUint8(4, TPVF_VERSION);
  view.setUint8(5, codec);
  view.setUint8(6, rotation);
  view.setUint8(7, keyframe ? 1 : 0);
  view.setUint32(8, displayId >>> 0, false);
  view.setBigUint64(12, BigInt(sequence), false);
  view.setBigUint64(20, BigInt(timestampUs), false);
  view.setUint32(28, width >>> 0, false);
  view.setUint32(32, height >>> 0, false);
  view.setUint32(36, payloadBytes.byteLength >>> 0, false);
  bytes.set(payloadBytes, TPVF_HEADER_BYTES);

  return buffer;
}

/**
 * Decodes and validates a canonical 40-byte big-endian TPVF binary video packet.
 */
function decodeTpvfFrame(arrayBuffer) {
  if (!(arrayBuffer instanceof ArrayBuffer) || arrayBuffer.byteLength < TPVF_HEADER_BYTES) {
    return { ok: false, error: 'Truncated TPVF packet' };
  }
  const bytes = new Uint8Array(arrayBuffer);
  for (let i = 0; i < TPVF_MAGIC.length; i += 1) {
    if (bytes[i] !== TPVF_MAGIC[i]) {
      return { ok: false, error: 'Invalid TPVF magic bytes' };
    }
  }
  const view = new DataView(arrayBuffer);
  const version = view.getUint8(4);
  if (version !== TPVF_VERSION) {
    return { ok: false, error: `Unsupported TPVF version: ${version}` };
  }
  const codec = view.getUint8(5);
  if (codec !== TPVF_CODEC_H264 && codec !== TPVF_CODEC_VP8 && codec !== TPVF_CODEC_JPEG) {
    return { ok: false, error: `Unsupported TPVF codec: ${codec}` };
  }
  const rotation = view.getUint8(6);
  if (rotation > 3) {
    return { ok: false, error: `Invalid TPVF rotation: ${rotation}` };
  }
  const flags = view.getUint8(7);
  if (flags !== 0 && flags !== 1) {
    return { ok: false, error: `Invalid TPVF flags: ${flags}` };
  }

  const displayId = view.getUint32(8, false);
  const sequence = view.getBigUint64(12, false);
  const timestampUs = view.getBigUint64(20, false);
  const width = view.getUint32(28, false);
  const height = view.getUint32(32, false);
  const payloadLen = view.getUint32(36, false);

  if (width < 1 || width > TPVF_MAX_DIMENSION_PX || height < 1 || height > TPVF_MAX_DIMENSION_PX) {
    return { ok: false, error: `Invalid TPVF dimensions: ${width}x${height}` };
  }
  if (payloadLen === 0 || payloadLen > TPVF_MAX_PAYLOAD_BYTES) {
    return { ok: false, error: `Invalid TPVF payload length: ${payloadLen}` };
  }
  if (arrayBuffer.byteLength !== TPVF_HEADER_BYTES + payloadLen) {
    return { ok: false, error: 'TPVF payload length mismatch' };
  }

  return {
    ok: true,
    frame: {
      codec,
      rotation,
      keyframe: flags === 1,
      displayId,
      sequence,
      timestampUs,
      width,
      height,
      payload: new Uint8Array(arrayBuffer, TPVF_HEADER_BYTES, payloadLen),
    },
  };
}

// ============================================================================
// Safe DOM Construction Helpers (Zero HTML string sinks)
// ============================================================================

function el(tag, attrs = null, ...children) {
  const node = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value === null || value === undefined || value === false) continue;
      if (key === 'className') {
        node.className = value;
      } else if (key === 'text') {
        node.textContent = String(value);
      } else if (key === 'dataset' && typeof value === 'object') {
        for (const [dKey, dVal] of Object.entries(value)) {
          if (dVal !== undefined && dVal !== null) {
            node.dataset[dKey] = String(dVal);
          }
        }
      } else if (key.startsWith('on') && typeof value === 'function') {
        node.addEventListener(key.slice(2).toLowerCase(), value);
      } else if (value === true) {
        node.setAttribute(key, '');
      } else {
        node.setAttribute(key, String(value));
      }
    }
  }
  for (const child of children.flat()) {
    if (child === null || child === undefined || child === false) continue;
    if (child instanceof Node) {
      node.appendChild(child);
    } else {
      node.appendChild(document.createTextNode(String(child)));
    }
  }
  return node;
}

function byId(id) {
  return document.getElementById(id);
}

// ============================================================================
// Resilient API & Normalization Utilities
// ============================================================================

async function apiRequest(path, options = {}) {
  const init = {
    method: options.method || 'GET',
    headers: {
      Accept: 'application/json',
      ...(options.body !== undefined ? { 'Content-Type': 'application/json' } : {}),
    },
    credentials: 'same-origin',
  };
  if (options.body !== undefined) {
    init.body = JSON.stringify(options.body);
  }
  const resp = await fetch(`${window.location.origin}${path}`, init);
  const rawText = await resp.text();
  let data = null;
  if (rawText) {
    try {
      data = JSON.parse(rawText);
    } catch {
      data = { raw: rawText };
    }
  }
  if (!resp.ok) {
    const message =
      (data && (data.error || data.message || data.detail)) ||
      `HTTP ${resp.status} ${resp.statusText}`;
    const err = new Error(message);
    err.status = resp.status;
    err.data = data;
    throw err;
  }
  return data;
}

function extractList(data, keys) {
  if (Array.isArray(data)) return data;
  if (data && typeof data === 'object') {
    for (const key of keys) {
      if (Array.isArray(data[key])) return data[key];
    }
  }
  return [];
}

function formatTimestamp(ts) {
  if (!ts) return '—';
  const date = new Date(ts);
  if (Number.isNaN(date.getTime())) return String(ts);
  return date.toLocaleString(undefined, {
    month: 'short',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}

function shortHash(hex, len = 14) {
  if (!hex || typeof hex !== 'string') return '—';
  if (hex.length <= len) return hex;
  return `${hex.slice(0, len)}…`;
}

function entityRefToUri(ref) {
  if (!ref) return '';
  if (typeof ref === 'string') return ref;
  if (ref.uri) return String(ref.uri);
  if (ref.kind && ref.id) return `workgraph://${ref.kind}/${ref.id}`;
  return String(ref);
}

function docIdFromDoc(doc) {
  if (!doc) return '';
  if (doc.id) return String(doc.id);
  if (doc.doc_ref && typeof doc.doc_ref === 'object' && doc.doc_ref.id) {
    return String(doc.doc_ref.id);
  }
  if (typeof doc.doc_ref === 'string' && doc.doc_ref.includes('/')) {
    return doc.doc_ref.split('/').pop() || '';
  }
  return '';
}

function docUriFromDoc(doc) {
  if (!doc) return '';
  if (doc.doc_ref) return entityRefToUri(doc.doc_ref);
  const id = docIdFromDoc(doc);
  return id ? `workgraph://document/${id}` : '';
}

function normalizePrompt(raw) {
  if (!raw || typeof raw !== 'object') return null;
  return {
    requestId: raw.requestId || raw.request_id || '',
    action: raw.action || '',
    summary: raw.summary || 'Authorize this L2 action with an Ed25519 consent ticket.',
    paramsPreview: raw.paramsPreview !== undefined ? raw.paramsPreview : raw.params_preview,
    paramsDigest: raw.paramsDigest || raw.params_digest || '',
    principalId: raw.principalId || raw.principal_id || 'operator@example.com',
    agentId: raw.agentId || raw.agent_id || null,
    createdAt: raw.createdAt || raw.created_at || '',
    expiresAt: raw.expiresAt || raw.expires_at || '',
  };
}

function normalizeRiskTier(tier) {
  if (!tier) return null;
  const key = String(tier).toLowerCase();
  if (RISK_META[key]) return key;
  if (key.includes('l0')) return 'l0_read_only';
  if (key.includes('l1')) return 'l1_reversible_draft';
  if (key.includes('l2')) return 'l2_human_consent';
  if (key.includes('l3')) return 'l3_forbidden';
  return null;
}

function renderRiskPill(tier) {
  const key = normalizeRiskTier(tier);
  if (!key) {
    return el('span', { className: 'badge-neutral', text: tier ? String(tier) : 'Unknown' });
  }
  const meta = RISK_META[key];
  return el('span', { className: `risk-pill ${meta.pillClass}`, text: meta.label });
}

function describeAuditOutcome(outcome) {
  if (!outcome) return { label: 'Unknown', tone: 'status-neutral', detail: '' };
  if (typeof outcome === 'string') {
    const low = outcome.toLowerCase();
    if (low === 'allowed') return { label: '✓ Allowed', tone: 'status-ok', detail: '' };
    if (low === 'consent_required') return { label: '⏳ Consent Required', tone: 'status-warn', detail: '' };
    return { label: outcome, tone: 'status-neutral', detail: '' };
  }
  if (outcome.denied) {
    const reason = typeof outcome.denied === 'string' ? outcome.denied : outcome.denied.reason || '';
    return { label: '✕ Denied', tone: 'status-danger', detail: reason };
  }
  if (outcome.failed) {
    const err = typeof outcome.failed === 'string' ? outcome.failed : outcome.failed.error || '';
    return { label: '! Failed', tone: 'status-danger', detail: err };
  }
  return { label: JSON.stringify(outcome), tone: 'status-neutral', detail: '' };
}

function renderDocToMarkdown(doc) {
  if (!doc) return '';
  if (typeof doc.markdown === 'string') return doc.markdown;
  const lines = [`# ${doc.title || docIdFromDoc(doc)}`];
  const blocks = Array.isArray(doc.blocks) ? doc.blocks : [];
  for (const block of blocks) {
    const k = block.kind || {};
    switch (k.type) {
      case 'heading': {
        const level = Math.min(6, Math.max(1, Number(k.level) || 2));
        lines.push(`${'#'.repeat(level)} ${k.text || ''}`);
        break;
      }
      case 'paragraph':
        lines.push(k.text || '');
        break;
      case 'checklist_item':
        lines.push(`- [${k.checked ? 'x' : ' '}] ${k.text || ''}`);
        break;
      case 'code_fence':
        lines.push(`\`\`\`${k.language || ''}\n${k.code || ''}\n\`\`\``);
        break;
      case 'callout': {
        const tag = k.tone === 'critical' ? 'CAUTION' : k.tone === 'warning' ? 'WARNING' : 'NOTE';
        lines.push(`> [!${tag}] ${k.text || ''}`);
        break;
      }
      case 'entity_embed':
        lines.push(`> Embedded [${k.caption || 'Entity'}](${entityRefToUri(k.target)})`);
        break;
      default:
        lines.push(JSON.stringify(block));
        break;
    }
  }
  return lines.join('\n\n');
}

// ============================================================================
// Application State
// ============================================================================

const state = {
  activeView: 'panels',
  summary: null,
  principalId: 'alice@example.com',
  messages: [],
  cards: [],
  selectedChannel: 'all',
  docs: [],
  selectedDocId: null,
  showRawMarkdown: false,
  backlinks: { uri: '', incoming: [], outgoing: [] },
  panels: [],
  selectedPanelId: null,
  actions: [],
  consents: [],
  sops: [],
  sopPending: [],
  latestSopTrace: null,
  auditEntries: [],
  auditVerified: null,
  otaDemoLoaded: false,

  // Active native <dialog> L2 consent prompt
  activeConsentPrompt: null,
  deferredToasts: [],

  // Active panel WebSocket & remote rendering state
  ws: null,
  wsPanelId: null,
  wsStatus: 'disconnected',
  wsReconnectTimer: null,
  wsReconnectAttempt: 0,
  frameCountWindow: 0,
  frameFps: 0,
  lastFpsTick: performance.now(),
  lastFrameMeta: { width: 0, height: 0, seq: 0n, bytes: 0, rotation: 0 },
  lastFrameBitmap: null,
  lastImageRect: { x: 0, y: 0, w: 960, h: 540 },
  activeTouch: null,
  lastMoveSentAt: 0,

  // Wireless Cast TO Panel (TPVF outbound)
  castMode: null, // null | 'screen' | 'demo'
  castStream: null,
  castVideoEl: null,
  castTimer: null,
  castSlideIndex: 0,
  castSeq: 1n,
  castBusy: false,
  offscreenCanvas: null,
  offscreenCtx: null,
};

// ============================================================================
// Accessible Notifications (Modern Web Guidance: suppressed while modal open)
// ============================================================================

function announceToScreenReader(message) {
  if (typeof document.ariaNotify === 'function') {
    try {
      document.ariaNotify(message);
      return;
    } catch {
      // Fall back to live region
    }
  }
  const announcer = byId('sr-announcer');
  if (announcer) {
    announcer.textContent = '';
    window.setTimeout(() => {
      announcer.textContent = message;
    }, 25);
  }
}

function showToast(message, tone = 'info') {
  const dialog = byId('consent-dialog');
  if (dialog && dialog.open) {
    state.deferredToasts.push({ message, tone });
    return;
  }

  const region = byId('toast-region');
  if (!region) return;

  const toneClass =
    tone === 'ok'
      ? 'toast-ok'
      : tone === 'warn'
        ? 'toast-warn'
        : tone === 'danger'
          ? 'toast-danger'
          : 'toast-info';

  const prefix =
    tone === 'ok' ? '✓ ' : tone === 'warn' ? '⚠ ' : tone === 'danger' ? '✕ ' : 'ℹ ';

  let dismissTimer = null;
  let paused = false;

  const toastEl = el('div', { className: `toast-item ${toneClass}` });
  const textSpan = el('span', { text: `${prefix}${message}` });
  const closeBtn = el('button', {
    type: 'button',
    className: 'toast-close',
    'aria-label': 'Dismiss notification',
    text: 'Close',
  });

  const removeToast = () => {
    if (dismissTimer) window.clearTimeout(dismissTimer);
    const wasFocused = toastEl.contains(document.activeElement);
    const nextToast = toastEl.nextElementSibling || toastEl.previousElementSibling;
    toastEl.remove();
    if (wasFocused && nextToast) {
      const btn = nextToast.querySelector('button');
      if (btn) btn.focus();
    }
  };

  closeBtn.addEventListener('click', removeToast);
  toastEl.addEventListener('focusin', () => {
    paused = true;
    if (dismissTimer) window.clearTimeout(dismissTimer);
  });
  toastEl.addEventListener('focusout', () => {
    paused = false;
    dismissTimer = window.setTimeout(() => {
      if (!paused) removeToast();
    }, 4500);
  });
  toastEl.addEventListener('pointerenter', () => {
    paused = true;
    if (dismissTimer) window.clearTimeout(dismissTimer);
  });
  toastEl.addEventListener('pointerleave', () => {
    paused = false;
    dismissTimer = window.setTimeout(() => {
      if (!paused) removeToast();
    }, 3500);
  });

  toastEl.append(textSpan, closeBtn);
  region.appendChild(toastEl);

  while (region.children.length > 4) {
    region.firstElementChild.remove();
  }

  announceToScreenReader(message);
  dismissTimer = window.setTimeout(() => {
    if (!paused) removeToast();
  }, 6000);
}

function flushDeferredToasts() {
  const queue = state.deferredToasts.splice(0, state.deferredToasts.length);
  for (const item of queue) {
    showToast(item.message, item.tone);
  }
}

function setBanner(id, message, tone = 'info') {
  const box = byId(id);
  if (!box) return;
  if (!message) {
    box.hidden = true;
    box.textContent = '';
    return;
  }
  box.hidden = false;
  box.className = `inline-banner tone-${tone}`;
  box.textContent = message;
}

// ============================================================================
// Theme Selector (respects system color-scheme by default)
// ============================================================================

function initThemeSwitcher() {
  const saved = window.localStorage.getItem('workdeck-theme') || 'system';
  applyTheme(saved);
  for (const btn of document.querySelectorAll('.theme-btn')) {
    btn.addEventListener('click', () => {
      const choice = btn.dataset.themeChoice || 'system';
      window.localStorage.setItem('workdeck-theme', choice);
      applyTheme(choice);
    });
  }
}

function applyTheme(choice) {
  const root = document.documentElement;
  if (choice === 'light' || choice === 'dark') {
    root.setAttribute('data-theme', choice);
  } else {
    root.removeAttribute('data-theme');
  }
  for (const btn of document.querySelectorAll('.theme-btn')) {
    const active = (btn.dataset.themeChoice || 'system') === choice;
    btn.setAttribute('aria-pressed', active ? 'true' : 'false');
  }
}

// ============================================================================
// Navigation & Workspace Views
// ============================================================================

const VALID_VIEWS = ['feed', 'docs', 'panels', 'sops'];

function switchView(viewId, updateHash = true) {
  if (!VALID_VIEWS.includes(viewId)) return;
  state.activeView = viewId;

  for (const id of VALID_VIEWS) {
    const section = byId(`view-${id}`);
    if (section) {
      section.hidden = id !== viewId;
    }
  }
  for (const btn of document.querySelectorAll('.nav-item')) {
    const isCurrent = btn.dataset.view === viewId;
    btn.setAttribute('aria-current', isCurrent ? 'page' : 'false');
  }

  if (updateHash && window.location.hash !== `#${viewId}`) {
    window.history.replaceState(null, '', `#${viewId}`);
  }

  if (viewId === 'panels') {
    redrawPanelCanvas();
  }
}

function initNavigation() {
  for (const btn of document.querySelectorAll('.nav-item')) {
    btn.addEventListener('click', () => {
      switchView(btn.dataset.view);
    });
  }
  window.addEventListener('hashchange', () => {
    const hash = window.location.hash.replace(/^#/, '');
    if (VALID_VIEWS.includes(hash)) {
      switchView(hash, false);
    }
  });
  const initialHash = window.location.hash.replace(/^#/, '');
  switchView(VALID_VIEWS.includes(initialHash) ? initialHash : 'panels', false);
}

// ============================================================================
// Topbar & KPI Rendering
// ============================================================================

function renderHeaderAndKpis() {
  const modePill = byId('server-mode-pill');
  const modeText = byId('server-mode-text');
  if (state.summary) {
    const demo = Boolean(
      state.summary.demo_mode ||
        state.summary.demo ||
        state.panels.some((p) => p.simulated),
    );
    modePill.className = 'status-pill status-ok';
    modeText.textContent = demo ? 'Server Online · Demo Fleet' : 'Server Online';
    const principal =
      state.summary.principal_id ||
      (state.summary.principal && state.summary.principal.id) ||
      state.principalId;
    state.principalId = principal;
  }
  const principalLabel = byId('principal-label');
  if (principalLabel) principalLabel.textContent = state.principalId;

  const onlineCount = state.panels.filter((p) => p.online).length;
  byId('kpi-panels-online').textContent = `${onlineCount}/${state.panels.length}`;
  byId('kpi-pending-consents').textContent = String(state.consents.length);
  byId('kpi-pending-sops').textContent = String(state.sopPending.length);

  const auditKpi = byId('kpi-audit-chain');
  if (state.auditVerified === true) {
    auditKpi.textContent = `✓ Verified (${state.auditEntries.length})`;
  } else if (state.auditVerified === false) {
    auditKpi.textContent = '✕ Integrity Alert';
  } else {
    auditKpi.textContent = `${state.auditEntries.length} entries`;
  }

  // Nav badges
  const feedBadge = byId('nav-badge-feed');
  feedBadge.textContent = String(state.messages.length + state.consents.length);
  feedBadge.classList.toggle('has-alert', state.consents.length > 0);

  byId('nav-badge-docs').textContent = String(state.docs.length);
  byId('nav-badge-panels').textContent = String(state.panels.length);

  const sopsBadge = byId('nav-badge-sops');
  sopsBadge.textContent = String(state.sopPending.length || state.sops.length);
  sopsBadge.classList.toggle('has-alert', state.sopPending.length > 0);

  // Quick-jump pending approval button in topbar
  const jumpBtn = byId('pending-approvals-jump');
  const jumpLabel = byId('pending-approvals-jump-label');
  if (state.consents.length > 0) {
    jumpBtn.hidden = false;
    jumpLabel.textContent = `${state.consents.length} Pending L2 Approval${state.consents.length === 1 ? '' : 's'}`;
  } else {
    jumpBtn.hidden = true;
  }
}

// ============================================================================
// Native <dialog> L2 Human Consent Flow (Modern Web Guidance)
// ============================================================================

function openConsentDialog(rawPrompt) {
  const prompt = normalizePrompt(rawPrompt);
  if (!prompt || !prompt.requestId) return;

  const dialog = byId('consent-dialog');
  if (!dialog) return;

  state.activeConsentPrompt = prompt;
  byId('consent-dialog-summary').textContent = prompt.summary;
  byId('consent-action').textContent = prompt.action;
  byId('consent-request-id').textContent = prompt.requestId;
  byId('consent-principal').textContent = prompt.agentId
    ? `${prompt.principalId} (via ${prompt.agentId})`
    : prompt.principalId;
  byId('consent-expires').textContent = formatTimestamp(prompt.expiresAt);
  byId('consent-digest').textContent = prompt.paramsDigest || '—';
  byId('consent-params-preview').textContent = JSON.stringify(
    prompt.paramsPreview ?? {},
    null,
    2,
  );

  dialog.returnValue = '';
  if (!dialog.open) {
    dialog.showModal();
  }
}

function initConsentDialog() {
  const dialog = byId('consent-dialog');
  if (!dialog) return;

  dialog.addEventListener('close', async () => {
    const choice = dialog.returnValue;
    // MANDATORY: always reset returnValue so Esc cannot leak a stale decision
    dialog.returnValue = '';

    const prompt = state.activeConsentPrompt;
    state.activeConsentPrompt = null;

    flushDeferredToasts();

    if (!prompt || !prompt.requestId) return;

    if (choice === '') {
      showToast(
        `Dismissed L2 consent dialog for ${prompt.action} without approving (remains pending).`,
        'warn',
      );
      return;
    }

    const approved = choice === 'approve';
    try {
      const result = await apiRequest(
        `/api/consents/${encodeURIComponent(prompt.requestId)}/resolve`,
        {
          method: 'POST',
          body: { approved },
        },
      );
      if (approved) {
        renderInvokeResultBox(
          'ok',
          `✓ Approved & signed Ed25519 consent for ${prompt.action}`,
          result,
        );
        showToast(`Approved & executed ${prompt.action} via Ed25519 ticket.`, 'ok');
      } else {
        renderInvokeResultBox(
          'warn',
          `✕ Rejected L2 consent for ${prompt.action} (recorded in SHA-256 audit chain)`,
          result || { approved: false, request_id: prompt.requestId },
        );
        showToast(`Rejected ${prompt.action}; denial audited.`, 'warn');
      }
      await Promise.all([loadConsents(), loadAudit(), loadPanels(), loadMessages(), loadSummary()]);
    } catch (err) {
      renderInvokeResultBox('danger', `Consent resolution failed: ${err.message}`, err.data);
      showToast(`Consent resolution failed: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// View 1: Feed & Approvals
// ============================================================================

async function loadMessages() {
  try {
    const data = await apiRequest('/api/messages');
    state.messages = extractList(data, ['messages', 'items']);
    state.cards = extractList(data, ['cards']);
    renderFeedView();
    renderHeaderAndKpis();
  } catch (err) {
    showToast(`Failed to load messages: ${err.message}`, 'danger');
  }
}

async function loadConsents() {
  try {
    const data = await apiRequest('/api/consents');
    state.consents = extractList(data, ['consents', 'pending', 'items']).map(normalizePrompt).filter(Boolean);
    renderFeedView();
    renderHeaderAndKpis();
  } catch (err) {
    showToast(`Failed to load pending consents: ${err.message}`, 'danger');
  }
}

function renderInteractiveCard(card) {
  const payload = card.payload || {};
  const kind = payload.kind || 'generic';
  const cardClass =
    kind === 'approval_request'
      ? 'wg-card wg-card-approval'
      : kind === 'sop_progress'
        ? 'wg-card wg-card-sop'
        : 'wg-card';

  const header = el(
    'div',
    { className: 'wg-card-header' },
    el('span', { className: 'wg-card-title', text: card.title || 'Interactive Card' }),
    kind === 'approval_request'
      ? renderRiskPill(payload.risk_tier || 'l2_human_consent')
      : el('span', { className: 'badge-neutral', text: kind }),
  );

  const metaItems = [];
  if (kind === 'approval_request') {
    metaItems.push(el('span', { className: 'mono', text: `Action: ${payload.action || '—'}` }));
    metaItems.push(el('span', { className: 'mono', text: `Principal: ${payload.principal_id || '—'}` }));
    if (payload.params_digest) {
      metaItems.push(
        el('span', { className: 'mono', text: `Digest: ${shortHash(payload.params_digest, 12)}` }),
      );
    }
    if (payload.expires_at) {
      metaItems.push(el('span', { text: `Expires: ${formatTimestamp(payload.expires_at)}` }));
    }
  } else if (kind === 'sop_progress') {
    metaItems.push(
      el('span', {
        className: 'tabular',
        text: `Progress: ${payload.completed_steps ?? 0}/${payload.total_steps ?? 1} steps`,
      }),
    );
    if (payload.suspended_step) {
      metaItems.push(
        el('span', { className: 'risk-pill risk-l2', text: `Paused at: ${payload.suspended_step}` }),
      );
    }
  } else if (kind === 'agent_proposal') {
    metaItems.push(el('span', { className: 'mono', text: `Target: ${entityRefToUri(payload.target_doc)}` }));
    metaItems.push(el('span', { text: `Base rev ${payload.base_revision} · ${payload.op_count} ops` }));
  }

  const actionsRow = el('div', { className: 'wg-card-actions' });

  if (kind === 'approval_request') {
    const approvalId =
      (payload.approval_ref && payload.approval_ref.id) ||
      card.request_id ||
      card.card_id;
    const matchingConsent = state.consents.find(
      (c) => c.requestId === approvalId || c.action === payload.action,
    );
    actionsRow.appendChild(
      el('button', {
        type: 'button',
        className: 'btn btn-primary btn-sm',
        text: matchingConsent ? 'Review & Sign Ed25519 Approval' : 'Inspect Approval',
        onClick: () => {
          if (matchingConsent) {
            openConsentDialog(matchingConsent);
          } else {
            openConsentDialog({
              requestId: approvalId,
              action: payload.action,
              summary: card.summary || card.title,
              paramsPreview: { approval_ref: entityRefToUri(payload.approval_ref) },
              paramsDigest: payload.params_digest || '',
              principalId: payload.principal_id || state.principalId,
              expiresAt: payload.expires_at || '',
            });
          }
        },
      }),
    );
  } else if (kind === 'sop_progress') {
    actionsRow.appendChild(
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        text: 'Open in Living SOPs',
        onClick: () => switchView('sops'),
      }),
    );
  } else if (kind === 'agent_proposal' && payload.target_doc) {
    actionsRow.appendChild(
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        text: 'Open Document',
        onClick: () => openEntityUri(entityRefToUri(payload.target_doc)),
      }),
    );
  }

  return el(
    'div',
    { className: cardClass },
    header,
    card.summary ? el('p', { className: 'muted-text', text: card.summary }) : null,
    metaItems.length > 0 ? el('div', { className: 'wg-card-meta' }, metaItems) : null,
    actionsRow.childNodes.length > 0 ? actionsRow : null,
  );
}

function renderFeedView() {
  // Channel list
  const channelSet = new Set(DEFAULT_CHANNELS);
  for (const msg of state.messages) {
    if (msg.channel) channelSet.add(msg.channel);
  }
  const channelList = byId('channel-list');
  const channelItems = [
    el(
      'li',
      null,
      el(
        'button',
        {
          type: 'button',
          className: 'channel-btn',
          'aria-current': state.selectedChannel === 'all' ? 'true' : 'false',
          onClick: () => {
            state.selectedChannel = 'all';
            renderFeedView();
          },
        },
        el('span', { text: '# all-channels' }),
        el('span', { className: 'badge-neutral tabular', text: String(state.messages.length) }),
      ),
    ),
  ];

  for (const ch of channelSet) {
    const count = state.messages.filter((m) => m.channel === ch).length;
    channelItems.push(
      el(
        'li',
        null,
        el(
          'button',
          {
            type: 'button',
            className: 'channel-btn',
            'aria-current': state.selectedChannel === ch ? 'true' : 'false',
            onClick: () => {
              state.selectedChannel = ch;
              const input = byId('composer-channel');
              if (input) input.value = ch;
              renderFeedView();
            },
          },
          el('span', { text: `# ${ch}` }),
          el('span', { className: 'badge-neutral tabular', text: String(count) }),
        ),
      ),
    );
  }
  channelList.replaceChildren(...channelItems);

  // Pending L2 Consents sidebar
  byId('feed-consent-count').textContent = String(state.consents.length);
  const consentContainer = byId('feed-pending-consents');
  if (state.consents.length === 0) {
    consentContainer.replaceChildren(
      el('p', {
        className: 'muted-text',
        text: 'No pending L2 consent challenges. Invoke any L2 action on a conference panel to test Ed25519 HITL approval.',
      }),
    );
  } else {
    consentContainer.replaceChildren(
      ...state.consents.map((prompt) =>
        el(
          'div',
          { className: 'consent-mini-card' },
          el('span', { className: 'consent-mini-title mono', text: prompt.action }),
          el('span', { text: prompt.summary }),
          el('span', {
            className: 'mono',
            text: `Digest: ${shortHash(prompt.paramsDigest, 12)}`,
          }),
          el('button', {
            type: 'button',
            className: 'btn btn-primary btn-sm',
            text: 'Review / Approve',
            onClick: () => openConsentDialog(prompt),
          }),
        ),
      ),
    );
  }

  // Stream heading & messages
  byId('feed-stream-heading').textContent =
    state.selectedChannel === 'all' ? '# all-channels' : `# ${state.selectedChannel}`;

  const stream = byId('feed-messages');
  const filtered =
    state.selectedChannel === 'all'
      ? state.messages
      : state.messages.filter((m) => m.channel === state.selectedChannel);

  const nodes = [];

  // Surface live pending consents as interactive approval cards in the stream too
  if (state.selectedChannel === 'all' || state.selectedChannel === 'security-approvals') {
    for (const consent of state.consents) {
      nodes.push(
        el(
          'article',
          { className: 'message-item' },
          el(
            'div',
            { className: 'message-meta' },
            el('span', { className: 'message-author', text: 'cordon-policy-bus' }),
            el('span', { className: 'badge-neutral', text: '#security-approvals' }),
            el('span', { className: 'muted-text tabular', text: formatTimestamp(consent.createdAt) }),
          ),
          renderInteractiveCard({
            card_id: consent.requestId,
            title: `L2 Consent Challenge: ${consent.action}`,
            summary: consent.summary,
            payload: {
              kind: 'approval_request',
              approval_ref: { kind: 'approval', id: consent.requestId },
              action: consent.action,
              risk_tier: 'l2_human_consent',
              params_digest: consent.paramsDigest,
              principal_id: consent.principalId,
              expires_at: consent.expiresAt,
            },
          }),
        ),
      );
    }
  }

  // Standalone cards if backend returned them separately
  for (const card of state.cards) {
    nodes.push(
      el(
        'article',
        { className: 'message-item' },
        renderInteractiveCard(card),
      ),
    );
  }

  for (const msg of filtered) {
    const article = el(
      'article',
      { className: 'message-item' },
      el(
        'div',
        { className: 'message-meta' },
        el('span', { className: 'message-author', text: msg.author || 'unknown' }),
        msg.channel ? el('span', { className: 'badge-neutral', text: `#${msg.channel}` }) : null,
        el('span', {
          className: 'muted-text tabular',
          text: formatTimestamp(msg.created_at || msg.timestamp),
        }),
      ),
      msg.body ? el('p', { className: 'message-body', text: msg.body }) : null,
      msg.card ? renderInteractiveCard(msg.card) : null,
    );
    nodes.push(article);
  }

  if (nodes.length === 0) {
    stream.replaceChildren(
      el('p', { className: 'muted-text', text: 'No messages in this channel yet. Post one below.' }),
    );
  } else {
    stream.replaceChildren(...nodes);
  }
}

function initFeedHandlers() {
  const form = byId('message-composer-form');
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const channel = byId('composer-channel').value.trim();
    const author = byId('composer-author').value.trim();
    const body = byId('composer-body').value.trim();
    const statusEl = byId('composer-status');
    if (!channel || !author || !body) return;

    statusEl.textContent = 'Posting...';
    try {
      await apiRequest('/api/messages', {
        method: 'POST',
        body: { channel, author, body },
      });
      byId('composer-body').value = '';
      statusEl.textContent = 'Sent.';
      showToast(`Posted message to #${channel}`, 'ok');
      await loadMessages();
    } catch (err) {
      statusEl.textContent = `Error: ${err.message}`;
      showToast(`Failed to post message: ${err.message}`, 'danger');
    }
  });

  byId('feed-refresh-btn').addEventListener('click', () => {
    Promise.all([loadMessages(), loadConsents()]);
  });
}

// ============================================================================
// View 2: Docs & Graph
// ============================================================================

async function loadDocs() {
  try {
    const data = await apiRequest('/api/docs');
    state.docs = extractList(data, ['docs', 'documents', 'items']);
    if (!state.selectedDocId && state.docs.length > 0) {
      state.selectedDocId = docIdFromDoc(state.docs[0]);
    } else if (
      state.selectedDocId &&
      !state.docs.some((d) => docIdFromDoc(d) === state.selectedDocId)
    ) {
      state.selectedDocId = state.docs.length > 0 ? docIdFromDoc(state.docs[0]) : null;
    }
    renderDocsView();
    renderHeaderAndKpis();
    if (state.selectedDocId) {
      await loadBacklinksForSelectedDoc();
    }
  } catch (err) {
    showToast(`Failed to load documents: ${err.message}`, 'danger');
  }
}

async function loadBacklinks(uri) {
  if (!uri) return;
  try {
    const data = await apiRequest(`/api/graph/backlinks?uri=${encodeURIComponent(uri)}`);
    state.backlinks = {
      uri,
      incoming: extractList(data, ['incoming', 'incoming_refs', 'backlinks']),
      outgoing: extractList(data, ['outgoing', 'outgoing_refs', 'references']),
    };
    renderBacklinks();
  } catch (err) {
    state.backlinks = { uri, incoming: [], outgoing: [] };
    renderBacklinks();
    showToast(`Failed to query graph backlinks: ${err.message}`, 'warn');
  }
}

async function loadBacklinksForSelectedDoc() {
  const doc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
  if (!doc) return;
  await loadBacklinks(docUriFromDoc(doc));
}

function openEntityUri(uri) {
  if (!uri) return;
  if (uri.startsWith('workgraph://document/')) {
    const id = uri.slice('workgraph://document/'.length);
    state.selectedDocId = id;
    switchView('docs');
    renderDocsView();
    loadBacklinks(uri);
    return;
  }
  if (uri.startsWith('workgraph://endpoint/')) {
    const id = uri.slice('workgraph://endpoint/'.length);
    const match = state.panels.find((p) => p.panel_id === id || p.endpoint_ref === uri);
    if (match) {
      selectPanel(match.panel_id);
    }
    switchView('panels');
    return;
  }
  if (uri.startsWith('workgraph://sop/') || uri.startsWith('workgraph://sop_run/')) {
    switchView('sops');
    return;
  }
  loadBacklinks(uri);
}

async function toggleChecklistBlock(doc, block, checked) {
  const docId = docIdFromDoc(doc);
  setBanner('doc-patch-banner', `Applying atomic DocumentPatch (rev ${doc.revision})...`, 'info');
  try {
    await apiRequest(`/api/docs/${encodeURIComponent(docId)}/patch`, {
      method: 'POST',
      body: {
        expected_revision: doc.revision,
        author: state.principalId,
        summary: `${checked ? 'Check' : 'Uncheck'} checklist item ${block.id}`,
        ops: [
          {
            op: 'toggle_checklist',
            block_id: block.id,
            checked,
          },
        ],
      },
    });
    setBanner(
      'doc-patch-banner',
      `✓ Atomic DocumentPatch applied to ${docId} (new revision ${doc.revision + 1}).`,
      'ok',
    );
    await loadDocs();
  } catch (err) {
    setBanner('doc-patch-banner', `✕ Patch failed: ${err.message}`, 'danger');
    showToast(`DocumentPatch failed: ${err.message}`, 'danger');
    await loadDocs();
  }
}

function renderDocBlock(doc, block) {
  const kind = block.kind || {};
  switch (kind.type) {
    case 'heading': {
      const level = Math.min(3, Math.max(1, Number(kind.level) || 2));
      return el('div', {
        className: `doc-block-heading doc-block-h${level}`,
        text: kind.text || '',
      });
    }
    case 'paragraph':
      return el('p', { className: 'doc-block-paragraph', text: kind.text || '' });
    case 'checklist_item': {
      const checkbox = el('input', {
        type: 'checkbox',
        id: `chk-${docIdFromDoc(doc)}-${block.id}`,
        checked: Boolean(kind.checked),
      });
      checkbox.addEventListener('change', () => {
        toggleChecklistBlock(doc, block, checkbox.checked);
      });
      return el(
        'label',
        {
          className: `doc-block-checklist${kind.checked ? ' is-checked' : ''}`,
          for: checkbox.id,
        },
        checkbox,
        el('span', { className: 'checklist-text', text: kind.text || '' }),
      );
    }
    case 'code_fence':
      return el('pre', { className: 'code-block', text: kind.code || '' });
    case 'callout': {
      const tone = kind.tone || 'info';
      const toneClass =
        tone === 'critical'
          ? 'callout-critical'
          : tone === 'warning'
            ? 'callout-warning'
            : 'callout-info';
      const label = tone === 'critical' ? 'CAUTION' : tone === 'warning' ? 'WARNING' : 'NOTE';
      return el(
        'div',
        { className: `doc-block-callout ${toneClass}` },
        el('span', { className: 'callout-label', text: label }),
        el('p', { text: kind.text || '' }),
      );
    }
    case 'entity_embed': {
      const uri = entityRefToUri(kind.target);
      return el(
        'div',
        { className: 'doc-block-embed' },
        el(
          'div',
          null,
          el('strong', { text: kind.caption || 'Embedded Entity' }),
          el('div', { className: 'muted-text mono', text: uri }),
        ),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-sm',
          text: 'Inspect',
          onClick: () => openEntityUri(uri),
        }),
      );
    }
    default:
      return el('pre', { className: 'code-block', text: JSON.stringify(block, null, 2) });
  }
}

function renderDocsView() {
  byId('docs-count-pill').textContent = String(state.docs.length);

  const listEl = byId('docs-list');
  if (state.docs.length === 0) {
    listEl.replaceChildren(
      el('p', { className: 'muted-text', text: 'No documents yet. Import Markdown below.' }),
    );
  } else {
    listEl.replaceChildren(
      ...state.docs.map((doc) => {
        const id = docIdFromDoc(doc);
        const active = id === state.selectedDocId;
        return el(
          'button',
          {
            type: 'button',
            className: 'doc-list-btn',
            'aria-current': active ? 'true' : 'false',
            onClick: () => {
              state.selectedDocId = id;
              setBanner('doc-patch-banner', '');
              renderDocsView();
              loadBacklinksForSelectedDoc();
            },
          },
          el('span', { className: 'doc-list-title', text: doc.title || id }),
          el('span', {
            className: 'doc-list-sub mono tabular',
            text: `${id} · rev ${doc.revision ?? 1} · ${(doc.blocks || []).length} blocks`,
          }),
        );
      }),
    );
  }

  const activeDoc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
  const blocksEl = byId('doc-blocks-container');
  const rawEl = byId('doc-raw-markdown');
  const addForm = byId('doc-add-task-form');

  if (!activeDoc) {
    byId('doc-viewer-title').textContent = 'Select a document';
    byId('doc-viewer-meta').textContent = 'workgraph://document/...';
    blocksEl.replaceChildren(
      el('p', { className: 'muted-text', text: 'Select or import a Workgraph document to view structured blocks.' }),
    );
    rawEl.hidden = true;
    addForm.hidden = true;
    return;
  }

  byId('doc-viewer-title').textContent = activeDoc.title || docIdFromDoc(activeDoc);
  byId('doc-viewer-meta').textContent = `${docUriFromDoc(activeDoc)} · revision ${activeDoc.revision ?? 1}`;
  addForm.hidden = false;

  if (state.showRawMarkdown) {
    blocksEl.hidden = true;
    rawEl.hidden = false;
    rawEl.textContent = renderDocToMarkdown(activeDoc);
  } else {
    blocksEl.hidden = false;
    rawEl.hidden = true;
    const blocks = Array.isArray(activeDoc.blocks) ? activeDoc.blocks : [];
    blocksEl.replaceChildren(
      ...(blocks.length > 0
        ? blocks.map((b) => renderDocBlock(activeDoc, b))
        : [el('p', { className: 'muted-text', text: 'This document has no blocks yet.' })]),
    );
  }
}

function renderBacklinks() {
  byId('backlinks-uri').textContent = state.backlinks.uri || 'No entity selected';

  const renderRefList = (containerId, refs, emptyMsg) => {
    const ul = byId(containerId);
    if (!refs || refs.length === 0) {
      ul.replaceChildren(el('li', { className: 'muted-text', text: emptyMsg }));
      return;
    }
    ul.replaceChildren(
      ...refs.map((ref) => {
        const uri = entityRefToUri(ref);
        return el(
          'li',
          null,
          el(
            'button',
            {
              type: 'button',
              className: 'entity-link-btn',
              onClick: () => openEntityUri(uri),
            },
            el('span', { text: uri }),
            el('span', { 'aria-hidden': 'true', text: '→' }),
          ),
        );
      }),
    );
  };

  renderRefList('backlinks-incoming', state.backlinks.incoming, 'No incoming backlinks.');
  renderRefList('backlinks-outgoing', state.backlinks.outgoing, 'No outgoing entity embeds.');
}

function initDocsHandlers() {
  byId('docs-refresh-btn').addEventListener('click', loadDocs);
  byId('backlinks-refresh-btn').addEventListener('click', loadBacklinksForSelectedDoc);

  byId('doc-toggle-raw-btn').addEventListener('click', (event) => {
    state.showRawMarkdown = !state.showRawMarkdown;
    event.currentTarget.setAttribute('aria-pressed', state.showRawMarkdown ? 'true' : 'false');
    event.currentTarget.textContent = state.showRawMarkdown ? 'Block View' : 'Markdown View';
    renderDocsView();
  });

  byId('doc-import-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const id = byId('doc-import-id').value.trim();
    const markdown = byId('doc-import-markdown').value;
    const statusEl = byId('doc-import-status');
    statusEl.textContent = 'Importing...';
    try {
      await apiRequest('/api/docs/import-markdown', {
        method: 'POST',
        body: { id, markdown },
      });
      state.selectedDocId = id;
      statusEl.textContent = `Imported ${id}.`;
      showToast(`Imported Workgraph document '${id}'.`, 'ok');
      await loadDocs();
    } catch (err) {
      statusEl.textContent = `Error: ${err.message}`;
      showToast(`Markdown import failed: ${err.message}`, 'danger');
    }
  });

  byId('doc-add-task-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const doc = state.docs.find((d) => docIdFromDoc(d) === state.selectedDocId);
    const input = byId('doc-new-task-text');
    const text = input.value.trim();
    if (!doc || !text) return;

    const docId = docIdFromDoc(doc);
    const blocks = Array.isArray(doc.blocks) ? doc.blocks : [];
    const lastBlockId = blocks.length > 0 ? blocks[blocks.length - 1].id : null;
    const newBlockId = `task-${Date.now().toString(36)}`;

    try {
      await apiRequest(`/api/docs/${encodeURIComponent(docId)}/patch`, {
        method: 'POST',
        body: {
          expected_revision: doc.revision,
          author: state.principalId,
          summary: `Append checklist item: ${text}`,
          ops: [
            {
              op: 'insert_after',
              after_block_id: lastBlockId,
              block: {
                id: newBlockId,
                kind: {
                  type: 'checklist_item',
                  checked: false,
                  text,
                },
              },
            },
          ],
        },
      });
      input.value = '';
      setBanner('doc-patch-banner', `✓ Appended checklist block '${newBlockId}' atomically.`, 'ok');
      await loadDocs();
    } catch (err) {
      setBanner('doc-patch-banner', `✕ Patch failed: ${err.message}`, 'danger');
      showToast(`Failed to append checklist item: ${err.message}`, 'danger');
    }
  });
}

// ============================================================================
// View 3: Conference Panels & Casting (Flagship View)
// ============================================================================

async function loadPanels() {
  try {
    const data = await apiRequest('/api/panels');
    state.panels = extractList(data, ['panels', 'items']);
    if (!state.selectedPanelId && state.panels.length > 0) {
      state.selectedPanelId = state.panels[0].panel_id;
    } else if (
      state.selectedPanelId &&
      !state.panels.some((p) => p.panel_id === state.selectedPanelId)
    ) {
      state.selectedPanelId = state.panels.length > 0 ? state.panels[0].panel_id : null;
    }
    renderPanelsView();
    renderSopPanelSelector();
    renderHeaderAndKpis();
    if (state.selectedPanelId && state.wsPanelId !== state.selectedPanelId) {
      connectPanelWebSocket(state.selectedPanelId);
    }
  } catch (err) {
    showToast(`Failed to load panels: ${err.message}`, 'danger');
  }
}

async function loadActions() {
  try {
    const data = await apiRequest('/api/actions');
    state.actions = extractList(data, ['actions', 'items']);
    renderCordonActions();
  } catch (err) {
    showToast(`Failed to load Cordon action catalog: ${err.message}`, 'danger');
  }
}

function getSelectedPanel() {
  return state.panels.find((p) => p.panel_id === state.selectedPanelId) || null;
}

function selectPanel(panelId) {
  if (!panelId) return;
  if (state.selectedPanelId !== panelId) {
    stopWirelessCast(false);
    state.selectedPanelId = panelId;
    clearLastFrame();
    renderPanelsView();
    connectPanelWebSocket(panelId);
  }
}

function renderPanelsView() {
  byId('fleet-count-pill').textContent = String(state.panels.length);

  const fleetList = byId('fleet-list');
  if (state.panels.length === 0) {
    fleetList.replaceChildren(
      el('p', {
        className: 'muted-text',
        text: 'No conference panels registered. Start workdeck-server with --demo or connect an Android agent.',
      }),
    );
  } else {
    fleetList.replaceChildren(
      ...state.panels.map((panel) => {
        const active = panel.panel_id === state.selectedPanelId;
        const caps = panel.capabilities || {};
        const tel = panel.telemetry || {};
        const badges = [];
        if (caps.device_owner) badges.push(el('span', { className: 'cap-badge cap-on', text: 'Device Owner' }));
        if (caps.accessibility) badges.push(el('span', { className: 'cap-badge cap-on', text: 'Accessibility' }));
        if (caps.media_projection) badges.push(el('span', { className: 'cap-badge cap-on', text: 'MediaProjection' }));
        if (caps.cast_receiver) badges.push(el('span', { className: 'cap-badge cap-on', text: 'Cast Receiver' }));
        if (panel.simulated) badges.push(el('span', { className: 'badge-neutral', text: 'Demo Sim' }));

        const telemetryParts = [];
        if (typeof tel.battery_pct === 'number' && tel.battery_pct >= 0) {
          telemetryParts.push(`${tel.battery_pct}%${tel.is_charging ? ' ⚡' : ''}`);
        }
        if (typeof tel.temperature_c === 'number') {
          telemetryParts.push(`${tel.temperature_c.toFixed(1)}°C`);
        }
        if (tel.in_meeting) {
          telemetryParts.push('In Meeting');
        }

        return el(
          'button',
          {
            type: 'button',
            className: 'fleet-card',
            'aria-current': active ? 'true' : 'false',
            onClick: () => selectPanel(panel.panel_id),
          },
          el(
            'div',
            { className: 'fleet-card-top' },
            el('span', { className: 'fleet-room', text: panel.room_name || panel.panel_id }),
            el(
              'span',
              { className: `status-pill ${panel.online ? 'status-ok' : 'status-neutral'}` },
              el('span', { className: 'status-dot', 'aria-hidden': 'true' }),
              panel.online ? 'Online' : 'Offline',
            ),
          ),
          el('div', {
            className: 'fleet-meta mono',
            text: `${panel.model || 'Android Panel'} · API ${panel.android_api_level ?? '?'} · v${panel.app_version || '?'}`,
          }),
          telemetryParts.length > 0
            ? el('div', { className: 'fleet-meta tabular', text: telemetryParts.join(' · ') })
            : null,
          el('div', { className: 'fleet-badges' }, badges),
        );
      }),
    );
  }

  renderActivePanelHeader();
  renderCordonActions();
  redrawPanelCanvas();
}

function renderActivePanelHeader() {
  const panel = getSelectedPanel();
  if (!panel) {
    byId('active-panel-title').textContent = 'No panel selected';
    byId('active-panel-meta').textContent = 'Select an Android conference panel from the fleet sidebar.';
    byId('active-panel-online-pill').className = 'status-pill status-neutral';
    byId('active-panel-online-pill').textContent = 'Offline';
    byId('active-panel-consent-pill').className = 'status-pill status-warn';
    byId('active-panel-consent-pill').textContent = 'Consent Required';
    byId('active-cast-code').textContent = '------';
    byId('active-cast-mode').textContent = 'idle';
    byId('active-panel-capabilities').replaceChildren();
    return;
  }

  byId('active-panel-title').textContent = panel.room_name || panel.panel_id;
  const tel = panel.telemetry || {};
  const metaParts = [
    panel.panel_id,
    panel.model || 'Conference Panel',
    `Android API ${panel.android_api_level ?? '?'}`,
    `v${panel.app_version || '?'} (${panel.version_code ?? '?'})`,
  ];
  if (typeof tel.battery_pct === 'number' && tel.battery_pct >= 0) {
    metaParts.push(`Battery ${tel.battery_pct}%${tel.is_charging ? ' charging' : ''}`);
  }
  if (typeof tel.temperature_c === 'number') {
    metaParts.push(`${tel.temperature_c.toFixed(1)}°C`);
  }
  byId('active-panel-meta').textContent = metaParts.join(' · ');

  const onlinePill = byId('active-panel-online-pill');
  onlinePill.className = `status-pill ${panel.online ? 'status-ok' : 'status-neutral'}`;
  onlinePill.textContent = panel.online
    ? panel.simulated
      ? '● Online (Sim)'
      : '● Online'
    : '○ Offline';

  const consentPill = byId('active-panel-consent-pill');
  consentPill.className = `status-pill ${panel.consent_active ? 'status-ok' : 'status-warn'}`;
  consentPill.textContent = panel.consent_active ? '✓ Consent Active' : '🔒 Consent Required';

  const castCode = panel.cast_code || (tel && tel.active_cast_code) || '------';
  byId('active-cast-code').textContent = castCode;
  byId('active-cast-mode').textContent = panel.cast_mode || (state.castMode ? 'casting' : 'idle');

  const caps = panel.capabilities || {};
  const capDefs = [
    ['Device Owner (MDM)', caps.device_owner],
    ['Accessibility Input', caps.accessibility],
    ['MediaProjection Capture', caps.media_projection],
    ['Wireless Cast Receiver', caps.cast_receiver],
    ['Native Rust Core', caps.native_rust_core],
  ];
  byId('active-panel-capabilities').replaceChildren(
    ...capDefs.map(([label, enabled]) =>
      el('span', {
        className: `cap-badge ${enabled ? 'cap-on' : 'cap-off'}`,
        text: `${enabled ? '✓' : '○'} ${label}`,
      }),
    ),
  );

  // Sync OTA form defaults from selected panel if untouched
  if (panel.app_version && !state.otaDemoLoaded) {
    byId('ota-current-version').value = panel.app_version;
  }
  if (panel.version_code && !state.otaDemoLoaded) {
    byId('ota-current-code').value = String(panel.version_code);
  }
  if (panel.android_api_level && !state.otaDemoLoaded) {
    byId('ota-device-sdk').value = String(panel.android_api_level);
  }
}

function buildDefaultParamsForAction(actionName, panel) {
  const params = {};
  if (panel) {
    params.panel_id = panel.panel_id;
  }
  const lower = actionName.toLowerCase();
  if (lower.includes('volume')) {
    params.level = 55;
  } else if (lower.includes('input') || lower.includes('source')) {
    params.source = 'HDMI-1';
  } else if (lower.includes('notice') || lower.includes('banner') || lower.includes('message')) {
    params.message = 'Meeting starting in 5 minutes — Workdeck Ops';
  } else if (lower.includes('reboot') || lower.includes('restart')) {
    params.reason = 'Scheduled conference panel maintenance';
  } else if (lower.includes('kiosk') || lower.includes('lock')) {
    params.enabled = true;
  } else if (lower.includes('ota') || lower.includes('install')) {
    params.channel = 'stable';
  }
  return params;
}

function renderCordonActions() {
  const container = byId('cordon-action-groups');
  const panel = getSelectedPanel();
  const tiers = ['l0_read_only', 'l1_reversible_draft', 'l2_human_consent', 'l3_forbidden'];

  const grouped = new Map(tiers.map((t) => [t, []]));
  for (const act of state.actions) {
    const tier = normalizeRiskTier(act.risk_tier) || 'l0_read_only';
    grouped.get(tier).push(act);
  }

  // Always guarantee an L3 Factory Reset hard-deny demo button is visible
  if (grouped.get('l3_forbidden').length === 0) {
    grouped.get('l3_forbidden').push({
      name: 'panel.factory.reset',
      description: 'Factory wipe panel storage (hard-denied by Cordon L3 policy)',
      risk_tier: 'l3_forbidden',
    });
  }

  const tierNodes = [];
  for (const tier of tiers) {
    const list = grouped.get(tier);
    if (!list || list.length === 0) continue;
    const meta = RISK_META[tier];

    tierNodes.push(
      el(
        'div',
        { className: 'tier-group' },
        el(
          'div',
          { className: 'tier-group-header' },
          el('span', { className: `risk-pill ${meta.pillClass}`, text: meta.label }),
        ),
        el(
          'div',
          { className: 'tier-action-grid' },
          ...list.map((act) =>
            el(
              'button',
              {
                type: 'button',
                className: `action-invoke-btn ${meta.btnClass}`,
                disabled: !panel,
                onClick: () => invokePanelAction(act),
              },
              el('span', { className: 'action-invoke-name', text: act.name }),
              act.description
                ? el('span', { className: 'action-invoke-desc', text: act.description })
                : null,
            ),
          ),
        ),
      ),
    );
  }

  if (tierNodes.length === 0) {
    container.replaceChildren(
      el('p', { className: 'muted-text', text: 'Loading registered Cordon actions...' }),
    );
  } else {
    container.replaceChildren(...tierNodes);
  }
}

function renderInvokeResultBox(tone, heading, payload) {
  const box = byId('cordon-invoke-result');
  if (!box) return;
  box.hidden = false;
  box.className = `result-box tone-${tone}`;
  box.replaceChildren(
    el('strong', { text: heading }),
    payload !== undefined && payload !== null
      ? el('pre', { className: 'code-block', text: JSON.stringify(payload, null, 2) })
      : null,
  );
}

async function invokePanelAction(actionDef) {
  const panel = getSelectedPanel();
  if (!panel) {
    showToast('Select a conference panel first.', 'warn');
    return;
  }

  const params = buildDefaultParamsForAction(actionDef.name, panel);
  renderInvokeResultBox('info', `Invoking ${actionDef.name} on ${panel.panel_id}...`, params);

  try {
    const outcome = await apiRequest(`/api/panels/${encodeURIComponent(panel.panel_id)}/invoke`, {
      method: 'POST',
      body: { action: actionDef.name, params },
    });

    const status = outcome && (outcome.status || outcome.outcome);
    if (status === 'consentRequired' || status === 'consent_required') {
      const prompt = normalizePrompt(outcome.prompt);
      renderInvokeResultBox(
        'warn',
        `⏳ L2 Consent Required for ${actionDef.name} — opened Ed25519 HITL approval dialog`,
        prompt,
      );
      await Promise.all([loadConsents(), loadAudit()]);
      openConsentDialog(prompt);
      return;
    }

    if (status === 'completed' || outcome) {
      const seq = outcome.auditSeq ?? outcome.audit_seq;
      const hash = outcome.auditHash ?? outcome.audit_hash;
      const suffix = seq !== undefined ? ` (audit #${seq} · ${shortHash(hash, 10)})` : '';
      renderInvokeResultBox('ok', `✓ Completed ${actionDef.name}${suffix}`, outcome.output ?? outcome);
      showToast(`Executed ${actionDef.name}${suffix}`, 'ok');
      await Promise.all([loadPanels(), loadAudit(), loadSummary()]);
    }
  } catch (err) {
    const isL3 = normalizeRiskTier(actionDef.risk_tier) === 'l3_forbidden' || err.status === 403;
    renderInvokeResultBox(
      'danger',
      isL3
        ? `✕ Cordon Policy Hard-Deny (${actionDef.name}): ${err.message}`
        : `✕ Action failed (${actionDef.name}): ${err.message}`,
      err.data || { status: err.status, error: err.message },
    );
    showToast(
      isL3 ? `Hard-denied ${actionDef.name} (audited in SHA-256 chain).` : `Action failed: ${err.message}`,
      'danger',
    );
    await loadAudit();
  }
}

// ============================================================================
// WebSocket Console (/ws/console/{panel_id}), TPVF Video & Remote Touch
// ============================================================================

function updateWsHud() {
  const pill = byId('ws-state-pill');
  if (!pill) return;
  const labelMap = {
    connected: '● WS: Connected',
    connecting: '◌ WS: Connecting...',
    disconnected: '○ WS: Disconnected',
    error: '✕ WS: Error',
  };
  pill.textContent = labelMap[state.wsStatus] || `WS: ${state.wsStatus}`;

  const statsPill = byId('frame-stats-pill');
  if (statsPill) {
    const m = state.lastFrameMeta;
    const kb = m.bytes ? `${(m.bytes / 1024).toFixed(1)} KiB` : '0 KiB';
    statsPill.textContent = `${state.frameFps} FPS · ${m.width}x${m.height} · seq ${m.seq} · ${kb}`;
  }

  const touchPill = byId('touch-coords-pill');
  if (touchPill) {
    if (state.activeTouch) {
      touchPill.textContent = `Touch: (${state.activeTouch.xNorm.toFixed(3)}, ${state.activeTouch.yNorm.toFixed(3)})`;
    } else {
      touchPill.textContent = 'Touch: idle';
    }
  }
}

function clearLastFrame() {
  if (state.lastFrameBitmap && typeof state.lastFrameBitmap.close === 'function') {
    state.lastFrameBitmap.close();
  }
  state.lastFrameBitmap = null;
  state.lastFrameMeta = { width: 0, height: 0, seq: 0n, bytes: 0, rotation: 0 };
  state.frameFps = 0;
  state.frameCountWindow = 0;
  updateWsHud();
}

function sendWsJson(payload) {
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    setBanner('panel-ws-banner', 'WebSocket is not connected. Click "Reconnect WS".', 'warn');
    showToast('Panel WebSocket is not connected.', 'warn');
    return false;
  }
  state.ws.send(JSON.stringify(payload));
  return true;
}

function connectPanelWebSocket(panelId) {
  if (state.wsReconnectTimer) {
    window.clearTimeout(state.wsReconnectTimer);
    state.wsReconnectTimer = null;
  }
  if (state.ws) {
    try {
      state.ws.onclose = null;
      state.ws.onerror = null;
      state.ws.onmessage = null;
      state.ws.close();
    } catch {
      // Ignore close errors
    }
    state.ws = null;
  }

  state.wsPanelId = panelId;
  state.wsStatus = 'connecting';
  updateWsHud();

  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const url = `${proto}//${window.location.host}/ws/console/${encodeURIComponent(panelId)}`;
  const ws = new WebSocket(url);
  ws.binaryType = 'arraybuffer';
  state.ws = ws;

  ws.addEventListener('open', () => {
    if (state.ws !== ws) return;
    state.wsStatus = 'connected';
    state.wsReconnectAttempt = 0;
    setBanner('panel-ws-banner', `Connected to Telepane console stream for ${panelId}.`, 'ok');
    updateWsHud();
    redrawPanelCanvas();
  });

  ws.addEventListener('message', (event) => {
    if (state.ws !== ws) return;
    if (event.data instanceof ArrayBuffer) {
      handleInboundTpvfPacket(event.data);
    } else if (typeof event.data === 'string') {
      handleInboundWsJson(event.data);
    }
  });

  ws.addEventListener('error', () => {
    if (state.ws !== ws) return;
    state.wsStatus = 'error';
    updateWsHud();
  });

  ws.addEventListener('close', () => {
    if (state.ws !== ws) return;
    state.wsStatus = 'disconnected';
    state.activeTouch = null;
    updateWsHud();
    redrawPanelCanvas();

    if (state.selectedPanelId === panelId) {
      const delay = Math.min(8000, 1000 * 2 ** state.wsReconnectAttempt);
      state.wsReconnectAttempt = Math.min(state.wsReconnectAttempt + 1, 4);
      state.wsReconnectTimer = window.setTimeout(() => {
        if (state.selectedPanelId === panelId && state.wsStatus === 'disconnected') {
          connectPanelWebSocket(panelId);
        }
      }, delay);
    }
  });
}

function handleInboundWsJson(raw) {
  let msg;
  try {
    msg = JSON.parse(raw);
  } catch {
    return;
  }
  const panel = getSelectedPanel();
  const type = msg.type;

  if (type === 'panel_state') {
    if (panel) {
      if (typeof msg.online === 'boolean') panel.online = msg.online;
      if (typeof msg.consent_active === 'boolean') panel.consent_active = msg.consent_active;
      if (msg.cast_mode !== undefined) panel.cast_mode = msg.cast_mode;
      if (msg.cast_code !== undefined) panel.cast_code = msg.cast_code;
      if (msg.telemetry && typeof msg.telemetry === 'object') {
        panel.telemetry = { ...(panel.telemetry || {}), ...msg.telemetry };
      }
      renderActivePanelHeader();
      redrawPanelCanvas();
    }
  } else if (type === 'session_update') {
    if (panel && typeof msg.consent_active === 'boolean') {
      panel.consent_active = msg.consent_active;
    } else if (panel && (msg.state === 'active' || msg.decision === 'approved')) {
      panel.consent_active = true;
    } else if (panel && (msg.state === 'revoked' || msg.state === 'closed' || msg.decision === 'revoked')) {
      panel.consent_active = false;
    }
    const detail = msg.detail || msg.reason || msg.state || 'Session updated';
    setBanner(
      'panel-ws-banner',
      `Session: ${detail}`,
      panel && panel.consent_active ? 'ok' : 'warn',
    );
    renderActivePanelHeader();
    redrawPanelCanvas();
  } else if (type === 'cast_update') {
    if (panel) {
      if (msg.cast_mode !== undefined) panel.cast_mode = msg.cast_mode;
      if (msg.mode !== undefined) panel.cast_mode = msg.mode;
      if (msg.cast_code !== undefined) panel.cast_code = msg.cast_code;
      renderActivePanelHeader();
    }
    const detail = msg.detail || msg.reason || `Cast mode: ${msg.cast_mode || msg.mode || 'updated'}`;
    setBanner('panel-ws-banner', detail, 'info');
  } else if (type === 'error') {
    const errText = msg.message || msg.error || 'WebSocket panel error';
    setBanner('panel-ws-banner', `✕ ${errText}`, 'danger');
    showToast(errText, 'danger');
  }
}

async function handleInboundTpvfPacket(arrayBuffer) {
  const decoded = decodeTpvfFrame(arrayBuffer);
  if (!decoded.ok) {
    return;
  }
  const { frame } = decoded;
  state.lastFrameMeta = {
    width: frame.width,
    height: frame.height,
    seq: frame.sequence,
    bytes: frame.payload.byteLength,
    rotation: frame.rotation,
  };

  state.frameCountWindow += 1;
  const now = performance.now();
  if (now - state.lastFpsTick >= 1000) {
    state.frameFps = Math.round((state.frameCountWindow * 1000) / (now - state.lastFpsTick));
    state.frameCountWindow = 0;
    state.lastFpsTick = now;
  }
  updateWsHud();

  if (frame.codec !== TPVF_CODEC_JPEG) {
    // Non-JPEG frame metadata received; draw status HUD cleanly
    redrawPanelCanvas();
    return;
  }

  const blob = new Blob([frame.payload], { type: 'image/jpeg' });
  if (typeof createImageBitmap === 'function') {
    try {
      const bitmap = await createImageBitmap(blob);
      if (state.lastFrameBitmap && typeof state.lastFrameBitmap.close === 'function') {
        state.lastFrameBitmap.close();
      }
      state.lastFrameBitmap = bitmap;
      redrawPanelCanvas();
      return;
    } catch {
      // Fall through to object URL Image fallback
    }
  }

  const objectUrl = URL.createObjectURL(blob);
  const img = new Image();
  img.onload = () => {
    URL.revokeObjectURL(objectUrl);
    if (state.lastFrameBitmap && typeof state.lastFrameBitmap.close === 'function') {
      state.lastFrameBitmap.close();
    }
    state.lastFrameBitmap = img;
    redrawPanelCanvas();
  };
  img.onerror = () => {
    URL.revokeObjectURL(objectUrl);
  };
  img.src = objectUrl;
}

function redrawPanelCanvas() {
  const canvas = byId('panel-canvas');
  if (!canvas) return;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;

  const cw = canvas.width;
  const ch = canvas.height;
  ctx.save();
  ctx.fillStyle = '#070b11';
  ctx.fillRect(0, 0, cw, ch);

  const img = state.lastFrameBitmap;
  if (img) {
    const iw = img.width || state.lastFrameMeta.width || cw;
    const ih = img.height || state.lastFrameMeta.height || ch;
    const scale = Math.min(cw / iw, ch / ih);
    const dw = Math.round(iw * scale);
    const dh = Math.round(ih * scale);
    const dx = Math.round((cw - dw) / 2);
    const dy = Math.round((ch - dh) / 2);
    state.lastImageRect = { x: dx, y: dy, w: dw, h: dh };
    ctx.drawImage(img, dx, dy, dw, dh);
  } else {
    state.lastImageRect = { x: 0, y: 0, w: cw, h: ch };
    const panel = getSelectedPanel();

    // Subtle grid backdrop
    ctx.strokeStyle = '#182232';
    ctx.lineWidth = 1;
    for (let x = 40; x < cw; x += 40) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, ch);
      ctx.stroke();
    }
    for (let y = 40; y < ch; y += 40) {
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(cw, y);
      ctx.stroke();
    }

    ctx.fillStyle = '#e6edf7';
    ctx.font = '600 24px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
    ctx.textAlign = 'center';
    ctx.fillText(
      panel ? `${panel.room_name || panel.panel_id} — Telepane Display Stage` : 'Workdeck Conference Panel Stage',
      cw / 2,
      ch / 2 - 26,
    );

    ctx.fillStyle = '#9aa7ba';
    ctx.font = '400 15px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
    const subline =
      state.wsStatus === 'connected'
        ? 'Connected via WebSocket. Click "Approve Demo Consent" or "Cast Demo Slide" to stream TPVF JPEG frames.'
        : 'Waiting for WebSocket stream (/ws/console/{panel_id})...';
    ctx.fillText(subline, cw / 2, ch / 2 + 10);

    if (panel && panel.cast_code) {
      ctx.fillStyle = '#6ba1ff';
      ctx.font = '700 18px ui-monospace, Menlo, Consolas, monospace';
      ctx.fillText(`Cast Code: ${panel.cast_code}`, cw / 2, ch / 2 + 48);
    }
  }

  // Draw crisp touch cursor reticle directly on canvas (zero inline styles)
  if (state.activeTouch) {
    const r = state.lastImageRect;
    const tx = r.x + state.activeTouch.xNorm * r.w;
    const ty = r.y + state.activeTouch.yNorm * r.h;

    ctx.beginPath();
    ctx.arc(tx, ty, 18, 0, Math.PI * 2);
    ctx.fillStyle = 'rgba(93, 228, 188, 0.25)';
    ctx.fill();
    ctx.lineWidth = 2.5;
    ctx.strokeStyle = '#5de4bc';
    ctx.stroke();

    ctx.beginPath();
    ctx.arc(tx, ty, 4, 0, Math.PI * 2);
    ctx.fillStyle = '#5de4bc';
    ctx.fill();
  }

  ctx.restore();
}

function pointerEventToNormalized(event, canvas) {
  const rect = canvas.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  const cx = ((event.clientX - rect.left) / rect.width) * canvas.width;
  const cy = ((event.clientY - rect.top) / rect.height) * canvas.height;
  const imgRect = state.lastImageRect;
  const xNorm = Math.min(1, Math.max(0, (cx - imgRect.x) / Math.max(1, imgRect.w)));
  const yNorm = Math.min(1, Math.max(0, (cy - imgRect.y) / Math.max(1, imgRect.h)));
  return { xNorm, yNorm };
}

function sendTouchEvent(action, event, coords) {
  const panel = getSelectedPanel();
  if (!panel || !panel.consent_active) {
    if (action === 'down') {
      setBanner(
        'panel-ws-banner',
        '🔒 Remote touch is fail-closed prior to explicit consent. Click "Request Remote Consent" or "Approve Demo Consent".',
        'warn',
      );
    }
    return;
  }
  sendWsJson({
    type: 'touch_event',
    action,
    pointer_id: event.pointerId % 10,
    x_norm: Number(coords.xNorm.toFixed(4)),
    y_norm: Number(coords.yNorm.toFixed(4)),
    pressure: action === 'up' || action === 'cancel' ? 0.0 : Math.max(0.1, event.pressure || 1.0),
  });
}

function initCanvasPointerInput() {
  const canvas = byId('panel-canvas');
  if (!canvas) return;

  canvas.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 && event.pointerType === 'mouse') return;
    const coords = pointerEventToNormalized(event, canvas);
    if (!coords) return;
    try {
      canvas.setPointerCapture(event.pointerId);
    } catch {
      // Ignore synthetic capture failures
    }
    state.activeTouch = { pointerId: event.pointerId, ...coords };
    updateWsHud();
    redrawPanelCanvas();
    sendTouchEvent('down', event, coords);
  });

  canvas.addEventListener('pointermove', (event) => {
    if (!state.activeTouch || state.activeTouch.pointerId !== event.pointerId) return;
    const coords = pointerEventToNormalized(event, canvas);
    if (!coords) return;
    state.activeTouch = { pointerId: event.pointerId, ...coords };
    updateWsHud();
    redrawPanelCanvas();
    const now = performance.now();
    if (now - state.lastMoveSentAt >= 32) {
      state.lastMoveSentAt = now;
      sendTouchEvent('move', event, coords);
    }
  });

  const endTouch = (action) => (event) => {
    if (!state.activeTouch || state.activeTouch.pointerId !== event.pointerId) return;
    const coords = pointerEventToNormalized(event, canvas) || state.activeTouch;
    sendTouchEvent(action, event, coords);
    state.activeTouch = null;
    updateWsHud();
    redrawPanelCanvas();
  };

  canvas.addEventListener('pointerup', endTouch('up'));
  canvas.addEventListener('pointercancel', endTouch('cancel'));
}

// ============================================================================
// Wireless Cast TO Panel (Outbound Canonical 40-byte TPVF JPEG Frames)
// ============================================================================

function ensureOffscreenCanvas(width = 960, height = 540) {
  if (!state.offscreenCanvas) {
    state.offscreenCanvas = document.createElement('canvas');
    state.offscreenCtx = state.offscreenCanvas.getContext('2d');
  }
  if (state.offscreenCanvas.width !== width || state.offscreenCanvas.height !== height) {
    state.offscreenCanvas.width = width;
    state.offscreenCanvas.height = height;
  }
  return { canvas: state.offscreenCanvas, ctx: state.offscreenCtx };
}

function canvasToBlob(canvas, quality) {
  return new Promise((resolve) => {
    canvas.toBlob((blob) => resolve(blob), 'image/jpeg', quality);
  });
}

async function encodeCanvasToTpvfBytes(canvas) {
  const qualities = [0.72, 0.54, 0.36];
  for (const q of qualities) {
    const blob = await canvasToBlob(canvas, q);
    if (!blob) continue;
    const buf = await blob.arrayBuffer();
    if (buf.byteLength > 0 && buf.byteLength <= TPVF_MAX_PAYLOAD_BYTES) {
      return new Uint8Array(buf);
    }
  }
  return null;
}

async function sendOffscreenCanvasAsTpvf(canvas) {
  if (state.castBusy) return;
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) return;
  if (state.ws.bufferedAmount > 1024 * 1024) return;

  state.castBusy = true;
  try {
    const jpegBytes = await encodeCanvasToTpvfBytes(canvas);
    if (!jpegBytes) return;
    const seq = state.castSeq;
    state.castSeq += 1n;
    const tsUs = BigInt(Date.now()) * 1000n;
    const packet = encodeTpvfFrame({
      codec: TPVF_CODEC_JPEG,
      rotation: 0,
      keyframe: true,
      displayId: 0,
      sequence: seq,
      timestampUs: tsUs,
      width: canvas.width,
      height: canvas.height,
      payloadBytes: jpegBytes,
    });
    state.ws.send(packet);
  } finally {
    state.castBusy = false;
  }
}

const DEMO_SLIDES = [
  {
    kicker: 'SLIDE 1 / 4 · WORKDECK WIRELESS CAST (TPVF)',
    title: 'Agent-Native Office & Conference Panel Ops',
    bullets: [
      'Clean-room MIT OR Apache-2.0 stack built on wkoa/trestle',
      'Live 40-byte canonical TPVF binary JPEG stream over WebSocket',
      'Zero GPL FFmpeg / zero x264 — pure Browser Canvas + Android MediaCodec',
      'End-to-end cryptographic trust boundary kept exclusively in Rust',
    ],
    accent: '#6ba1ff',
  },
  {
    kicker: 'SLIDE 2 / 4 · CORDON CAPABILITY BUS',
    title: 'Deterministic L0–L3 Risk Tier Policy Matrix',
    bullets: [
      'L0 Read-Only: panel telemetry, diagnostics, status queries (auto-audited)',
      'L1 Reversible: volume, HDMI input switch, wake display, meeting notice',
      'L2 Human Consent: reboot, kiosk mode, silent OTA — Ed25519 HITL ticket',
      'L3 Forbidden: factory reset & destructive wipes hard-denied fail-closed',
    ],
    accent: '#ffc466',
  },
  {
    kicker: 'SLIDE 3 / 4 · WEIR ZERO-TRUST ANDROID OTA',
    title: 'Cryptographically Verified Silent APK Updates',
    bullets: [
      'Strict Ed25519 signature check over domain-separated v2 canonical bytes',
      'Pinned release channel enforcement prevents nightly-to-stable downgrade',
      'Monotonic Android versionCode + SemVer + min_sdk compatibility floor',
      'Pinned APK signing certificate SHA-256 verified prior to PackageInstaller',
    ],
    accent: '#5de4bc',
  },
  {
    kicker: 'SLIDE 4 / 4 · TELEPANE SAFE INPUT & AUDIT',
    title: 'Fail-Closed Remote Control & Tamper-Evident Logs',
    bullets: [
      'Touch & hardware actions blocked until explicit operator/room consent',
      'SafeInputDispatcher cancels all active pointers automatically on drop',
      'Every action, approval, and denial commits to a SHA-256 hash chain',
      'Waybook Living SOPs pause at human_gate checkpoints with full traces',
    ],
    accent: '#ff8297',
  },
];

function drawDemoSlideOnCanvas(canvas, ctx) {
  const slide = DEMO_SLIDES[state.castSlideIndex % DEMO_SLIDES.length];
  const panel = getSelectedPanel();
  const presenter = byId('cast-presenter-name').value.trim() || 'Alice (Workdeck)';
  const w = canvas.width;
  const h = canvas.height;

  // Crisp slate backdrop
  ctx.fillStyle = '#0e1522';
  ctx.fillRect(0, 0, w, h);

  // Top accent strip
  ctx.fillStyle = slide.accent;
  ctx.fillRect(0, 0, w, 8);

  // Subtle decorative card panel
  ctx.fillStyle = '#152033';
  ctx.fillRect(48, 48, w - 96, h - 96);
  ctx.strokeStyle = '#2a3c59';
  ctx.lineWidth = 2;
  ctx.strokeRect(48, 48, w - 96, h - 96);

  // Kicker
  ctx.fillStyle = slide.accent;
  ctx.font = '700 15px ui-monospace, Menlo, Consolas, monospace';
  ctx.textAlign = 'left';
  ctx.fillText(slide.kicker, 84, 102);

  // Title
  ctx.fillStyle = '#f1f5fb';
  ctx.font = '700 32px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
  ctx.fillText(slide.title, 84, 152);

  // Divider
  ctx.fillStyle = '#2a3c59';
  ctx.fillRect(84, 174, w - 168, 2);

  // Bullets
  ctx.font = '400 20px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';
  let y = 224;
  for (const line of slide.bullets) {
    ctx.fillStyle = slide.accent;
    ctx.beginPath();
    ctx.arc(96, y - 7, 5, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = '#d7e2f2';
    ctx.fillText(line, 118, y);
    y += 50;
  }

  // Footer telemetry bar
  ctx.fillStyle = '#0b111c';
  ctx.fillRect(49, h - 102, w - 98, 53);
  ctx.fillStyle = '#9aa7ba';
  ctx.font = '600 14px ui-monospace, Menlo, Consolas, monospace';
  const room = panel ? panel.room_name || panel.panel_id : 'Conference Panel';
  const nowStr = new Date().toLocaleTimeString();
  ctx.fillText(`ROOM: ${room}   |   PRESENTER: ${presenter}`, 84, h - 70);
  ctx.textAlign = 'right';
  ctx.fillStyle = slide.accent;
  ctx.fillText(`TPVF SEQ #${state.castSeq} · ${nowStr}`, w - 84, h - 70);
  ctx.textAlign = 'left';
}

function updateCastButtons() {
  const casting = state.castMode !== null;
  const demoMode = state.castMode === 'demo';
  byId('cast-stop-btn').hidden = !casting;
  byId('cast-prev-slide-btn').hidden = !demoMode;
  byId('cast-next-slide-btn').hidden = !demoMode;
}

async function startScreenCast() {
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    showToast('Connect to a panel WebSocket before starting wireless cast.', 'warn');
    return;
  }
  if (!navigator.mediaDevices || typeof navigator.mediaDevices.getDisplayMedia !== 'function') {
    showToast('Browser getDisplayMedia() is unavailable here — starting Built-in Demo Slide cast instead.', 'warn');
    startDemoSlideCast();
    return;
  }

  stopWirelessCast(false);
  const presenter = byId('cast-presenter-name').value.trim() || 'Alice (Workdeck)';
  try {
    const stream = await navigator.mediaDevices.getDisplayMedia({
      video: { frameRate: { ideal: 8, max: 12 }, width: { max: 1280 }, height: { max: 720 } },
      audio: false,
    });
    const video = document.createElement('video');
    video.srcObject = stream;
    video.muted = true;
    await video.play();

    state.castMode = 'screen';
    state.castStream = stream;
    state.castVideoEl = video;
    updateCastButtons();

    sendWsJson({ type: 'start_cast', presenter_name: presenter });
    setBanner('panel-ws-banner', `Wireless screen cast active (TPVF JPEG) as ${presenter}.`, 'ok');

    const [track] = stream.getVideoTracks();
    if (track) {
      track.addEventListener('ended', () => {
        stopWirelessCast(true, 'Browser screen share ended');
      });
    }

    const pushScreenFrame = async () => {
      if (state.castMode !== 'screen' || !state.castVideoEl) return;
      const vw = state.castVideoEl.videoWidth || 960;
      const vh = state.castVideoEl.videoHeight || 540;
      const scale = Math.min(1, 960 / vw, 540 / vh);
      const cw = Math.max(320, Math.round(vw * scale));
      const ch = Math.max(180, Math.round(vh * scale));
      const { canvas, ctx } = ensureOffscreenCanvas(cw, ch);
      ctx.drawImage(state.castVideoEl, 0, 0, cw, ch);
      await sendOffscreenCanvasAsTpvf(canvas);
    };

    await pushScreenFrame();
    state.castTimer = window.setInterval(pushScreenFrame, 160);
  } catch (err) {
    showToast(`Screen cast cancelled or unavailable: ${err.message}`, 'warn');
  }
}

async function startDemoSlideCast() {
  if (!state.ws || state.ws.readyState !== WebSocket.OPEN) {
    showToast('Connect to a panel WebSocket before casting demo slides.', 'warn');
    return;
  }
  stopWirelessCast(false);

  const presenter = byId('cast-presenter-name').value.trim() || 'Alice (Workdeck)';
  state.castMode = 'demo';
  updateCastButtons();

  sendWsJson({ type: 'start_cast', presenter_name: presenter });
  setBanner('panel-ws-banner', `Casting Demo Slide Deck (TPVF binary JPEG) as ${presenter}.`, 'ok');

  const pushDemoSlide = async () => {
    if (state.castMode !== 'demo') return;
    const { canvas, ctx } = ensureOffscreenCanvas(960, 540);
    drawDemoSlideOnCanvas(canvas, ctx);
    await sendOffscreenCanvasAsTpvf(canvas);
  };

  await pushDemoSlide();
  state.castTimer = window.setInterval(pushDemoSlide, 700);
}

function stopWirelessCast(notifyServer = true, reason = 'Presenter stopped wireless cast') {
  if (state.castTimer) {
    window.clearInterval(state.castTimer);
    state.castTimer = null;
  }
  if (state.castStream) {
    for (const track of state.castStream.getTracks()) {
      track.stop();
    }
    state.castStream = null;
  }
  state.castVideoEl = null;
  const wasActive = state.castMode !== null;
  state.castMode = null;
  updateCastButtons();

  if (notifyServer && wasActive) {
    sendWsJson({ type: 'stop_cast', reason });
    setBanner('panel-ws-banner', `Wireless cast stopped: ${reason}`, 'info');
  }
}

// ============================================================================
// Weir Android APK OTA Verifier
// ============================================================================

async function loadOtaDemoManifest() {
  try {
    const data = await apiRequest('/api/ota/demo-manifest');
    const signedManifest = data.signed_manifest || data;
    byId('ota-manifest-json').value = JSON.stringify(signedManifest, null, 2);

    const artifacts =
      (signedManifest.manifest && signedManifest.manifest.artifacts) || [];
    const androidArt =
      artifacts.find((a) => a.target_os === 'android' && a.android) || artifacts[0];
    const androidMeta = androidArt && androidArt.android;

    byId('ota-current-version').value =
      data.current_version ||
      (signedManifest.manifest && signedManifest.manifest.min_compatible_version) ||
      '2.0.0';
    byId('ota-current-code').value = String(
      data.current_version_code ??
        (androidMeta && androidMeta.version_code > 1 ? androidMeta.version_code - 1 : 200),
    );
    byId('ota-device-sdk').value = String(data.device_sdk ?? (androidMeta ? androidMeta.min_sdk : 34));
    byId('ota-package-name').value =
      data.expected_package_name ||
      (androidMeta && androidMeta.package_name) ||
      'org.workdeck.panelagent';
    byId('ota-cert-pin').value =
      data.pinned_signing_cert_sha256 ||
      (androidMeta && androidMeta.signing_cert_sha256) ||
      '';

    state.otaDemoLoaded = true;
    showToast('Loaded live Ed25519-signed Weir Android APK demo manifest.', 'ok');
  } catch (err) {
    showToast(`Failed to load demo OTA manifest: ${err.message}`, 'danger');
  }
}

async function runOtaVerification() {
  const resultBox = byId('ota-verify-result');
  let signedManifest;
  try {
    signedManifest = JSON.parse(byId('ota-manifest-json').value);
  } catch (err) {
    resultBox.hidden = false;
    resultBox.className = 'result-box tone-danger';
    resultBox.textContent = `✕ Invalid JSON in Signed Manifest field: ${err.message}`;
    return;
  }

  const payload = {
    signed_manifest: signedManifest,
    current_version: byId('ota-current-version').value.trim(),
    current_version_code: Number.parseInt(byId('ota-current-code').value, 10),
    device_sdk: Number.parseInt(byId('ota-device-sdk').value, 10),
    expected_package_name: byId('ota-package-name').value.trim(),
    pinned_signing_cert_sha256: byId('ota-cert-pin').value.trim(),
  };

  try {
    const res = await apiRequest('/api/ota/verify', {
      method: 'POST',
      body: payload,
    });
    const ok = res && (res.verified === true || res.valid === true || res.ok === true);
    resultBox.hidden = false;
    resultBox.className = `result-box ${ok ? 'tone-ok' : 'tone-danger'}`;
    resultBox.replaceChildren(
      el('strong', {
        text: ok
          ? '✓ Weir OTA Verification Passed (Ed25519 + Channel + Anti-Downgrade + Cert Pin)'
          : `✕ Weir OTA Verification Rejected: ${res.error || res.reason || 'Policy failure'}`,
      }),
      el('pre', { className: 'code-block', text: JSON.stringify(res, null, 2) }),
    );
    showToast(ok ? 'Weir Android APK OTA manifest verified.' : 'Weir OTA manifest rejected.', ok ? 'ok' : 'danger');
  } catch (err) {
    resultBox.hidden = false;
    resultBox.className = 'result-box tone-danger';
    resultBox.replaceChildren(
      el('strong', { text: `✕ Weir OTA Verification Blocked (Fail-Closed): ${err.message}` }),
      err.data
        ? el('pre', { className: 'code-block', text: JSON.stringify(err.data, null, 2) })
        : null,
    );
    showToast(`Weir OTA rejected: ${err.message}`, 'danger');
  }
}

function initPanelsHandlers() {
  initCanvasPointerInput();

  byId('panels-refresh-btn').addEventListener('click', () => {
    Promise.all([loadPanels(), loadActions()]);
  });

  byId('ws-connect-btn').addEventListener('click', () => {
    if (state.selectedPanelId) connectPanelWebSocket(state.selectedPanelId);
  });

  byId('ws-request-consent-btn').addEventListener('click', () => {
    sendWsJson({
      type: 'request_consent',
      mode: 'remote_control',
      reason: 'Workdeck remote conference panel operator session',
    });
  });

  byId('ws-approve-demo-btn').addEventListener('click', () => {
    sendWsJson({ type: 'approve_demo_consent' });
  });

  byId('ws-revoke-btn').addEventListener('click', () => {
    stopWirelessCast(false);
    sendWsJson({
      type: 'revoke_session',
      reason: 'Operator ended remote panel session',
    });
  });

  byId('cast-screen-btn').addEventListener('click', startScreenCast);
  byId('cast-demo-btn').addEventListener('click', startDemoSlideCast);
  byId('cast-stop-btn').addEventListener('click', () => stopWirelessCast(true));

  byId('cast-prev-slide-btn').addEventListener('click', async () => {
    state.castSlideIndex = (state.castSlideIndex - 1 + DEMO_SLIDES.length) % DEMO_SLIDES.length;
    if (state.castMode === 'demo') {
      const { canvas, ctx } = ensureOffscreenCanvas(960, 540);
      drawDemoSlideOnCanvas(canvas, ctx);
      await sendOffscreenCanvasAsTpvf(canvas);
    }
  });

  byId('cast-next-slide-btn').addEventListener('click', async () => {
    state.castSlideIndex = (state.castSlideIndex + 1) % DEMO_SLIDES.length;
    if (state.castMode === 'demo') {
      const { canvas, ctx } = ensureOffscreenCanvas(960, 540);
      drawDemoSlideOnCanvas(canvas, ctx);
      await sendOffscreenCanvasAsTpvf(canvas);
    }
  });

  for (const btn of document.querySelectorAll('.hw-action-btn')) {
    btn.addEventListener('click', () => {
      const action = btn.dataset.hwAction;
      if (!action) return;
      const panel = getSelectedPanel();
      if (!panel || !panel.consent_active) {
        setBanner(
          'panel-ws-banner',
          '🔒 Hardware actions require active session consent. Click "Approve Demo Consent" or "Request Remote Consent".',
          'warn',
        );
        return;
      }
      sendWsJson({ type: 'system_action', action });
    });
  }

  byId('panel-text-form').addEventListener('submit', (event) => {
    event.preventDefault();
    const input = byId('panel-text-input');
    const text = input.value;
    if (!text) return;
    const panel = getSelectedPanel();
    if (!panel || !panel.consent_active) {
      setBanner('panel-ws-banner', '🔒 Text input requires active session consent.', 'warn');
      return;
    }
    if (sendWsJson({ type: 'text_sequence', text })) {
      input.value = '';
    }
  });

  byId('ota-load-demo-btn').addEventListener('click', loadOtaDemoManifest);

  byId('ota-verify-form').addEventListener('submit', (event) => {
    event.preventDefault();
    runOtaVerification();
  });

  byId('ota-tamper-downgrade-btn').addEventListener('click', async () => {
    if (!byId('ota-manifest-json').value.trim()) {
      await loadOtaDemoManifest();
    }
    byId('ota-current-code').value = '999999';
    byId('ota-current-version').value = '9.9.9';
    await runOtaVerification();
  });

  byId('ota-tamper-cert-btn').addEventListener('click', async () => {
    if (!byId('ota-manifest-json').value.trim()) {
      await loadOtaDemoManifest();
    }
    byId('ota-cert-pin').value = '0'.repeat(64);
    await runOtaVerification();
  });
}

// ============================================================================
// View 4: Living SOPs & SHA-256 Audit Chain
// ============================================================================

async function loadSops() {
  try {
    const [sopsData, pendingData] = await Promise.all([
      apiRequest('/api/sops'),
      apiRequest('/api/sop/pending'),
    ]);
    state.sops = extractList(sopsData, ['sops', 'items']);
    state.sopPending = extractList(pendingData, ['pending', 'runs', 'checkpoints', 'items']);
    renderSopsView();
    renderHeaderAndKpis();
  } catch (err) {
    showToast(`Failed to load Waybook SOPs: ${err.message}`, 'danger');
  }
}

async function loadAudit() {
  try {
    const data = await apiRequest('/api/audit');
    state.auditEntries = extractList(data, ['entries', 'audit', 'items']);
    renderAuditTable();
    renderHeaderAndKpis();
  } catch (err) {
    showToast(`Failed to load audit chain: ${err.message}`, 'danger');
  }
}

async function verifyAuditChain() {
  try {
    const data = await apiRequest('/api/audit/verify');
    const valid =
      typeof data === 'boolean'
        ? data
        : Boolean(data && (data.valid ?? data.verified ?? data.ok));
    state.auditVerified = valid;
    const count = (data && (data.entries ?? data.count)) ?? state.auditEntries.length;
    setBanner(
      'audit-verify-banner',
      valid
        ? `✓ SHA-256 hash chain cryptographically verified across ${count} record(s) from genesis anchor.`
        : '✕ SHA-256 hash chain verification FAILED — possible tampering detected!',
      valid ? 'ok' : 'danger',
    );
    renderHeaderAndKpis();
    showToast(
      valid ? `SHA-256 audit chain verified (${count} entries).` : 'Audit chain integrity failure!',
      valid ? 'ok' : 'danger',
    );
  } catch (err) {
    showToast(`Audit verification request failed: ${err.message}`, 'danger');
  }
}

function renderSopPanelSelector() {
  const select = byId('sop-target-panel');
  if (!select) return;
  const current = select.value || state.selectedPanelId;
  select.replaceChildren(
    ...state.panels.map((p) =>
      el('option', {
        value: p.panel_id,
        selected: p.panel_id === current,
        text: `${p.room_name || p.panel_id} (${p.panel_id})`,
      }),
    ),
  );
}

function renderSopsView() {
  renderSopPanelSelector();

  // SOP Catalog
  const catalogEl = byId('sop-catalog-list');
  if (state.sops.length === 0) {
    catalogEl.replaceChildren(el('p', { className: 'muted-text', text: 'No SOP definitions registered.' }));
  } else {
    catalogEl.replaceChildren(
      ...state.sops.map((sop) => {
        const sopId = sop.id || sop.sop_id || '';
        const stepCount = Array.isArray(sop.steps) ? sop.steps.length : sop.step_count;
        return el(
          'div',
          { className: 'sop-item-card' },
          el(
            'div',
            { className: 'sop-item-top' },
            el(
              'div',
              null,
              el('strong', { text: sop.title || sop.name || sopId }),
              el('div', {
                className: 'muted-text mono',
                text: `${sopId}${sop.version ? ` · v${sop.version}` : ''}${stepCount ? ` · ${stepCount} steps` : ''}`,
              }),
            ),
            el('button', {
              type: 'button',
              className: 'btn btn-primary btn-sm',
              text: 'Run SOP',
              onClick: () => runSopOnSelectedPanel(sopId),
            }),
          ),
          sop.description ? el('p', { className: 'muted-text', text: sop.description }) : null,
        );
      }),
    );
  }

  // Suspended Human Gates
  byId('sop-pending-badge').textContent = `${state.sopPending.length} Pending`;
  const pendingEl = byId('sop-pending-list');
  if (state.sopPending.length === 0) {
    pendingEl.replaceChildren(
      el('p', {
        className: 'muted-text',
        text: 'No SOP runs currently suspended at a human_gate checkpoint.',
      }),
    );
  } else {
    pendingEl.replaceChildren(
      ...state.sopPending.map((cp) => {
        const runId = cp.run_id || cp.id;
        const noteInput = el('input', {
          type: 'text',
          placeholder: 'Operator decision note (recorded in step trace)...',
          value: 'Verified room schedule and signed manifest checks.',
          'aria-label': `Decision note for SOP run ${runId}`,
        });
        return el(
          'div',
          { className: 'sop-gate-card' },
          el(
            'div',
            { className: 'sop-item-top' },
            el('strong', { className: 'mono', text: `${cp.sop_id} · gate: ${cp.suspended_step_id || 'human_gate'}` }),
            el('span', { className: 'risk-pill risk-l2', text: 'Suspended' }),
          ),
          el('div', {
            className: 'muted-text mono',
            text: `Run ${runId} · spec digest ${shortHash(cp.spec_digest, 12)}`,
          }),
          cp.prompt ? el('p', { text: cp.prompt }) : null,
          noteInput,
          el(
            'div',
            { className: 'btn-group' },
            el('button', {
              type: 'button',
              className: 'btn btn-primary btn-sm',
              text: 'Approve & Resume',
              onClick: () => resumeSopRun(runId, true, noteInput.value.trim()),
            }),
            el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-sm',
              text: 'Reject & Escalate',
              onClick: () => resumeSopRun(runId, false, noteInput.value.trim() || 'Rejected by operator'),
            }),
          ),
        );
      }),
    );
  }

  renderLatestSopTrace();
}

function renderLatestSopTrace() {
  const section = byId('sop-trace-section');
  const trace = state.latestSopTrace;
  if (!trace) {
    section.hidden = true;
    return;
  }
  section.hidden = false;
  byId('sop-trace-meta').textContent = `Run ${trace.run_id || '—'} · ${trace.sop_id || ''} v${trace.sop_version || ''}`;

  const statePill = byId('sop-trace-state');
  const runState = trace.state;
  if (runState === 'completed') {
    statePill.className = 'status-pill status-ok';
    statePill.textContent = '✓ Completed';
  } else if (runState && typeof runState === 'object' && runState.suspended) {
    statePill.className = 'status-pill status-warn';
    statePill.textContent = `⏸ Suspended at ${runState.suspended.step_id}`;
  } else if (runState && typeof runState === 'object' && runState.escalated) {
    statePill.className = 'status-pill status-danger';
    statePill.textContent = `✕ Escalated at ${runState.escalated.step_id}`;
  } else {
    statePill.className = 'status-pill status-neutral';
    statePill.textContent = String(runState || 'Unknown');
  }

  const steps = Array.isArray(trace.steps) ? trace.steps : [];
  byId('sop-trace-steps').replaceChildren(
    ...steps.map((step, index) => {
      const outcomeStr =
        typeof step.outcome === 'string' ? step.outcome : JSON.stringify(step.outcome);
      const tone =
        outcomeStr === 'succeeded' || outcomeStr.includes('approved_by_human')
          ? 'status-ok'
          : outcomeStr.includes('failed') || outcomeStr.includes('rejected')
            ? 'status-danger'
            : 'status-warn';

      return el(
        'li',
        { className: 'trace-step' },
        el(
          'div',
          { className: 'trace-step-top' },
          el('strong', {
            className: 'mono',
            text: `${index + 1}. ${step.step_id} (${step.kind}${step.tool ? ` · ${step.tool}` : ''})`,
          }),
          el('span', { className: `status-pill ${tone}`, text: outcomeStr }),
        ),
        step.audit_seq !== undefined && step.audit_seq !== null
          ? el('div', {
              className: 'muted-text mono',
              text: `Cordon Audit #${step.audit_seq} · ${shortHash(step.audit_hash, 14)}`,
            })
          : null,
        step.intervention_note
          ? el('p', { className: 'muted-text', text: `Note: ${step.intervention_note}` })
          : null,
        step.output && Object.keys(step.output).length > 0
          ? el('pre', { className: 'code-block', text: JSON.stringify(step.output, null, 2) })
          : null,
      );
    }),
  );
}

async function runSopOnSelectedPanel(sopId) {
  const select = byId('sop-target-panel');
  const panelId = (select && select.value) || state.selectedPanelId;
  if (!panelId) {
    showToast('Select a target conference panel to run this SOP.', 'warn');
    return;
  }

  try {
    const res = await apiRequest(`/api/panels/${encodeURIComponent(panelId)}/sop/run`, {
      method: 'POST',
      body: { sop_id: sopId },
    });
    state.latestSopTrace = res.trace || res;
    renderLatestSopTrace();
    await Promise.all([loadSops(), loadAudit(), loadSummary()]);
    showToast(`Started SOP '${sopId}' on ${panelId}.`, 'ok');
  } catch (err) {
    showToast(`Failed to run SOP '${sopId}': ${err.message}`, 'danger');
  }
}

async function resumeSopRun(runId, approved, note) {
  try {
    const res = await apiRequest(`/api/sop/runs/${encodeURIComponent(runId)}/resume`, {
      method: 'POST',
      body: { approved, note: note || null },
    });
    state.latestSopTrace = res.trace || res;
    renderLatestSopTrace();
    await Promise.all([loadSops(), loadAudit(), loadSummary()]);
    showToast(
      approved ? `Approved & resumed SOP run ${runId}.` : `Rejected & escalated SOP run ${runId}.`,
      approved ? 'ok' : 'warn',
    );
  } catch (err) {
    showToast(`Failed to resume SOP run: ${err.message}`, 'danger');
  }
}

function renderAuditTable() {
  const tbody = byId('audit-table-body');
  const entries = [...state.auditEntries].sort((a, b) => (b.seq ?? 0) - (a.seq ?? 0));

  if (entries.length === 0) {
    tbody.replaceChildren(
      el(
        'tr',
        null,
        el('th', { scope: 'row', text: '—' }),
        el('td', { colspan: '7', className: 'muted-text', text: 'No audit entries recorded yet.' }),
      ),
    );
    return;
  }

  tbody.replaceChildren(
    ...entries.map((entry) => {
      const outcome = describeAuditOutcome(entry.outcome);
      return el(
        'tr',
        null,
        el('th', { scope: 'row', text: `#${entry.seq}` }),
        el('td', { className: 'tabular', text: formatTimestamp(entry.timestamp) }),
        el('td', { className: 'mono', text: entry.actor || entry.principal_id || '—' }),
        el('td', { className: 'mono', text: entry.action || '—' }),
        el('td', null, renderRiskPill(entry.risk_tier)),
        el(
          'td',
          null,
          el('span', {
            className: `status-pill ${outcome.tone}`,
            title: outcome.detail || outcome.label,
            text: outcome.detail ? `${outcome.label}: ${outcome.detail}` : outcome.label,
          }),
        ),
        el('td', {
          className: 'hash-cell',
          title: entry.params_digest || '',
          text: shortHash(entry.params_digest, 12),
        }),
        el('td', {
          className: 'hash-cell',
          title: entry.entry_hash || '',
          text: shortHash(entry.entry_hash, 14),
        }),
      );
    }),
  );
}

function exportAuditJsonl() {
  const lines = state.auditEntries.map((entry) => JSON.stringify(entry)).join('\n');
  const blob = new Blob([lines ? `${lines}\n` : ''], { type: 'application/x-ndjson' });
  const url = URL.createObjectURL(blob);
  const link = el('a', { href: url, download: 'workdeck-audit-chain.jsonl' });
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

function initSopsHandlers() {
  byId('sops-refresh-btn').addEventListener('click', () => {
    Promise.all([loadSops(), loadAudit()]);
  });
  byId('audit-verify-btn').addEventListener('click', verifyAuditChain);
  byId('audit-export-btn').addEventListener('click', exportAuditJsonl);
}

// ============================================================================
// Bootstrap & Workspace Synchronization
// ============================================================================

async function loadSummary() {
  try {
    state.summary = await apiRequest('/api/workspace/summary');
    renderHeaderAndKpis();
  } catch {
    const modePill = byId('server-mode-pill');
    const modeText = byId('server-mode-text');
    if (modePill && modeText) {
      modePill.className = 'status-pill status-danger';
      modeText.textContent = 'Server Unreachable';
    }
  }
}

async function refreshAll() {
  await Promise.all([
    loadSummary(),
    loadPanels(),
    loadActions(),
    loadConsents(),
    loadMessages(),
    loadDocs(),
    loadSops(),
    loadAudit(),
  ]);
}

function bootstrap() {
  initThemeSwitcher();
  initNavigation();
  initConsentDialog();
  initFeedHandlers();
  initDocsHandlers();
  initPanelsHandlers();
  initSopsHandlers();

  byId('refresh-all-btn').addEventListener('click', () => {
    refreshAll();
    showToast('Workspace synchronized.', 'info');
  });

  byId('pending-approvals-jump').addEventListener('click', () => {
    if (state.consents.length > 0) {
      openConsentDialog(state.consents[0]);
    } else {
      switchView('feed');
    }
  });

  window.addEventListener('beforeunload', () => {
    stopWirelessCast(false);
    if (state.ws) {
      try {
        state.ws.close();
      } catch {
        // Ignore teardown error
      }
    }
  });

  redrawPanelCanvas();
  refreshAll();
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', bootstrap);
} else {
  bootstrap();
}
