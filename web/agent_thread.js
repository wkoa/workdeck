// SPDX-License-Identifier: MIT OR Apache-2.0
// Workdeck V4.0 Charter-Aligned Streaming Agent Thread Workbench
// Clean-room ES Module: builds ALL DOM exclusively via createElement + textContent (zero raw HTML sinks).

'use strict';

// ============================================================================
// Shared Provider Normalization & Pure Helpers
// ============================================================================

export function normalizeProviderMode(mode) {
  if (mode === 'openai_compatible' || mode === 'open_ai_compatible') {
    return 'open_ai_compatible';
  }
  if (mode === 'company_default') {
    return 'company_default';
  }
  return 'local_omlx';
}

// Safe DOM tree composer: ignores null / undefined / false, flattens arrays, zero raw HTML sinks.
export function appendNodes(parent, ...nodes) {
  if (!parent) return parent;
  for (const item of nodes) {
    if (item === null || item === undefined || item === false) continue;
    if (Array.isArray(item)) {
      appendNodes(parent, ...item);
    } else if (typeof item === 'object' && 'nodeType' in item) {
      parent.appendChild(item);
    } else {
      parent.appendChild(document.createTextNode(String(item)));
    }
  }
  return parent;
}

function replaceNodes(parent, ...nodes) {
  if (!parent) return parent;
  if (typeof parent.replaceChildren === 'function') {
    parent.replaceChildren();
  } else {
    while (parent.firstChild) parent.removeChild(parent.firstChild);
  }
  return appendNodes(parent, ...nodes);
}

function el(tag, attrs = null, ...children) {
  const node = document.createElement(tag);
  if (attrs && typeof attrs === 'object') {
    for (const [key, value] of Object.entries(attrs)) {
      if (value === null || value === undefined || value === false) continue;
      if (key === 'className') {
        node.className = String(value);
      } else if (key === 'text') {
        node.textContent = String(value);
      } else if (key === 'htmlFor') {
        node.htmlFor = String(value);
      } else if (key === 'value') {
        node.value = String(value);
      } else if (key === 'checked') {
        node.checked = Boolean(value);
      } else if (key === 'disabled') {
        node.disabled = Boolean(value);
      } else if (key === 'selected') {
        node.selected = Boolean(value);
      } else if (key === 'open') {
        node.open = Boolean(value);
      } else if (key === 'hidden') {
        node.hidden = Boolean(value);
      } else if (key === 'tabIndex') {
        node.tabIndex = Number(value);
      } else if (key.startsWith('on') && typeof value === 'function') {
        node.addEventListener(key.slice(2).toLowerCase(), value);
      } else if (value === true) {
        node.setAttribute(key, '');
      } else {
        node.setAttribute(key, String(value));
      }
    }
  }
  appendNodes(node, ...children);
  return node;
}

function shortHash(hash, len = 12) {
  if (!hash || typeof hash !== 'string') return '—';
  if (hash === 'genesis') return 'genesis';
  if (hash.length <= len) return hash;
  return `${hash.slice(0, len)}…`;
}

function formatTime(iso) {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

function formatDateTime(iso) {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return String(iso);
  return d.toLocaleString();
}

function safeJsonPretty(val) {
  if (val === undefined || val === null) return '{}';
  if (typeof val === 'string') return val;
  try {
    return JSON.stringify(val, null, 2);
  } catch {
    return String(val);
  }
}

function triggerJsonDownload(obj, filename) {
  if (typeof URL === 'undefined' || typeof URL.createObjectURL !== 'function') return;
  const text = JSON.stringify(obj, null, 2);
  const blob = new Blob([text], { type: 'application/json;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const link = el('a', { download: filename, href: url });
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

// ============================================================================
// Safe Zero-innerHTML Streaming Markdown Renderer & L0 Tool Bilingual Metadata
// ============================================================================

const MD_MAX_CHARS = 200_000;
const MD_MAX_LINES = 4_000;
const copyTimers = new WeakMap();
let lastCopyAnnouncement = '';

function legacyCopyText(text) {
  if (typeof document === 'undefined' || !document.body) return false;
  const previousFocus = document.activeElement;
  const field = document.createElement('textarea');
  field.value = String(text ?? '');
  field.setAttribute('readonly', '');
  field.style.cssText = 'position:fixed;inset-block-start:0;opacity:0';
  document.body.appendChild(field);
  if (typeof field.select === 'function') field.select();
  try {
    return typeof document.execCommand === 'function' ? document.execCommand('copy') : false;
  } catch {
    return false;
  } finally {
    if (typeof field.remove === 'function') field.remove();
    else if (field.parentNode) field.parentNode.removeChild(field);
    if (previousFocus && typeof previousFocus.focus === 'function') {
      previousFocus.focus({ preventScroll: true });
    }
  }
}

function reportCopyStatus(button, tip, ok, trFn) {
  if (!button) return;
  const prevTimer = copyTimers.get(button);
  if (prevTimer) clearTimeout(prevTimer);
  button.removeAttribute('data-copied');
  button.removeAttribute('data-failed');
  let msg = ok ? trFn('已复制', 'Copied') : trFn('复制失败', 'Copy failed');
  if (msg === lastCopyAnnouncement) msg += '\u00A0';
  lastCopyAnnouncement = msg;
  if (tip) tip.textContent = '';
  button.setAttribute(ok ? 'data-copied' : 'data-failed', '');
  button.textContent = ok ? trFn('✓ 已复制', '✓ Copied') : trFn('! 失败', '! Failed');
  const setTip = () => {
    if (tip) tip.textContent = msg;
  };
  if (typeof requestAnimationFrame === 'function') requestAnimationFrame(setTip);
  else setTip();
  const timer = setTimeout(() => {
    button.removeAttribute('data-copied');
    button.removeAttribute('data-failed');
    button.textContent = trFn('复制', 'Copy');
    if (tip) tip.textContent = '';
  }, 2000);
  copyTimers.set(button, timer);
}

async function copyCodeBlockText(codeText, button, tip, trFn) {
  const value = String(codeText ?? '');
  if (!value) return;
  try {
    if (
      typeof navigator !== 'undefined' &&
      navigator.clipboard &&
      typeof navigator.clipboard.writeText === 'function'
    ) {
      await navigator.clipboard.writeText(value);
      reportCopyStatus(button, tip, true, trFn);
      return;
    }
    if (legacyCopyText(value)) {
      reportCopyStatus(button, tip, true, trFn);
      return;
    }
    reportCopyStatus(button, tip, false, trFn);
  } catch {
    const ok = legacyCopyText(value);
    reportCopyStatus(button, tip, ok, trFn);
  }
}

function appendInlineMarkdownNodes(parent, text, { allowBold = true } = {}) {
  const src = String(text ?? '');
  if (!src) return;
  let i = 0;
  let plain = '';

  const flushPlain = () => {
    if (plain.length > 0) {
      parent.appendChild(document.createTextNode(plain));
      plain = '';
    }
  };

  while (i < src.length) {
    const ch = src[i];

    // Inline code span: `...` (or ``...``)
    if (ch === '`') {
      let tickLen = 1;
      while (i + tickLen < src.length && src[i + tickLen] === '`') tickLen++;
      const fence = src.slice(i, i + tickLen);
      const closeIdx = src.indexOf(fence, i + tickLen);
      if (closeIdx !== -1) {
        flushPlain();
        const codeContent = src.slice(i + tickLen, closeIdx);
        parent.appendChild(
          el('code', { className: 'pd-md-inline-code mono', text: codeContent }),
        );
        i = closeIdx + tickLen;
        continue;
      }
      plain += fence;
      i += tickLen;
      continue;
    }

    // Bold span: **...** (linear search, never backtracks)
    if (allowBold && ch === '*' && src[i + 1] === '*') {
      const closeIdx = src.indexOf('**', i + 2);
      if (closeIdx > i + 2) {
        flushPlain();
        const strongNode = el('strong', { className: 'pd-md-strong' });
        appendInlineMarkdownNodes(strongNode, src.slice(i + 2, closeIdx), { allowBold: false });
        parent.appendChild(strongNode);
        i = closeIdx + 2;
        continue;
      }
      plain += '**';
      i += 2;
      continue;
    }

    plain += ch;
    i++;
  }

  flushPlain();
}

function isHorizontalRuleLine(trimmed) {
  if (trimmed.length < 3) return false;
  let marker = '';
  let count = 0;
  for (let i = 0; i < trimmed.length; i++) {
    const c = trimmed[i];
    if (c === ' ' || c === '\t') continue;
    if (c !== '-' && c !== '*' && c !== '_') return false;
    if (!marker) marker = c;
    else if (c !== marker) return false;
    count++;
  }
  return count >= 3;
}

function parseOrderedListItem(line) {
  let idx = 0;
  while (idx < line.length && idx < 3 && line[idx] === ' ') idx++;
  const numStart = idx;
  while (idx < line.length && line[idx] >= '0' && line[idx] <= '9') idx++;
  if (idx === numStart || idx - numStart > 9) return null;
  if (line[idx] !== '.' && line[idx] !== ')') return null;
  if (line[idx + 1] !== ' ') return null;
  return {
    startNum: Number(line.slice(numStart, idx)),
    text: line.slice(idx + 2),
  };
}

function parseUnorderedListItem(line) {
  let idx = 0;
  while (idx < line.length && idx < 3 && line[idx] === ' ') idx++;
  const c = line[idx];
  if ((c === '-' || c === '*' || c === '•') && line[idx + 1] === ' ') {
    return line.slice(idx + 2);
  }
  return null;
}

function parseHeadingLine(line) {
  let idx = 0;
  while (idx < line.length && line[idx] === '#' && idx < 6) idx++;
  if (idx === 0 || line[idx] !== ' ') return null;
  return { level: idx, text: line.slice(idx + 1).trim() };
}

function parseFenceStart(line) {
  let idx = 0;
  while (idx < line.length && idx < 3 && line[idx] === ' ') idx++;
  if (line.slice(idx, idx + 3) !== '```') return null;
  const info = line.slice(idx + 3).trim();
  const langToken = info ? info.split(/\s+/)[0].slice(0, 32) : '';
  return { lang: langToken };
}

function isFenceClose(line) {
  let idx = 0;
  while (idx < line.length && idx < 3 && line[idx] === ' ') idx++;
  if (line.slice(idx, idx + 3) !== '```') return false;
  return line.slice(idx + 3).trim().length === 0;
}

/**
 * Safe zero-innerHTML streaming Markdown renderer.
 * Builds DOM exclusively via createElement + createTextNode / textContent.
 * Supports headings (#/##/###), unordered & ordered lists, fenced code blocks
 * with accessible copy button, blockquotes, horizontal rules, inline `code`,
 * **bold**, and clean paragraphs. All HTML/JS payloads render strictly as literal text.
 */
export function renderSafeMarkdownNodes(text, options = {}) {
  const trFn =
    typeof options.tr === 'function' ? options.tr : (_zh, en) => en;
  const rawInput = String(text ?? '');
  if (!rawInput) return [];

  const truncatedChars = rawInput.length > MD_MAX_CHARS;
  const normalized = (truncatedChars ? rawInput.slice(0, MD_MAX_CHARS) : rawInput).replace(
    /\r\n?/g,
    '\n',
  );
  const allLines = normalized.split('\n');
  const truncatedLines = allLines.length > MD_MAX_LINES;
  const lines = truncatedLines ? allLines.slice(0, MD_MAX_LINES) : allLines;

  const out = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (trimmed === '') {
      i++;
      continue;
    }

    // Fenced code block (handles unclosed block during live streaming)
    const fence = parseFenceStart(line);
    if (fence) {
      i++;
      const codeLines = [];
      while (i < lines.length && !isFenceClose(lines[i])) {
        codeLines.push(lines[i]);
        i++;
      }
      if (i < lines.length && isFenceClose(lines[i])) i++;
      const codeText = codeLines.join('\n');
      const langLabel = fence.lang || 'text';
      const tip = el('span', { className: 'pd-md-copy-tip', role: 'status' });
      const copyBtn = el('button', {
        type: 'button',
        className: 'pd-md-copy-btn',
        'aria-label': trFn(`复制 ${langLabel} 代码块`, `Copy ${langLabel} code`),
        text: trFn('复制', 'Copy'),
      });
      copyBtn.addEventListener('click', () => {
        copyCodeBlockText(codeText, copyBtn, tip, trFn);
      });
      out.push(
        el(
          'div',
          { className: 'pd-md-codeblock' },
          el(
            'div',
            { className: 'pd-md-codehead' },
            el('span', { className: 'pd-md-codelang mono', text: langLabel }),
            el('span', { className: 'pd-md-copy-wrap' }, copyBtn, tip),
          ),
          el(
            'pre',
            { className: 'pd-md-pre', tabIndex: 0 },
            el('code', { className: 'mono', text: codeText }),
          ),
        ),
      );
      continue;
    }

    // Headings (# / ## / ### / ####) mapped cleanly under article heading hierarchy
    const heading = parseHeadingLine(line);
    if (heading) {
      const tag = heading.level === 1 ? 'h4' : heading.level === 2 ? 'h5' : 'h6';
      const hNode = el(tag, { className: `pd-md-h pd-md-h${Math.min(heading.level, 4)}` });
      appendInlineMarkdownNodes(hNode, heading.text);
      out.push(hNode);
      i++;
      continue;
    }

    // Horizontal rule
    if (isHorizontalRuleLine(trimmed)) {
      out.push(el('hr', { className: 'pd-md-hr' }));
      i++;
      continue;
    }

    // Blockquote
    if (trimmed.startsWith('>')) {
      const quoteLines = [];
      while (i < lines.length && lines[i].trim().startsWith('>')) {
        const q = lines[i].trim();
        quoteLines.push(q.startsWith('> ') ? q.slice(2) : q.slice(1));
        i++;
      }
      const bq = el('blockquote', { className: 'pd-md-quote' });
      quoteLines.forEach((ql, idx) => {
        if (idx > 0) bq.appendChild(el('br'));
        appendInlineMarkdownNodes(bq, ql);
      });
      out.push(bq);
      continue;
    }

    // Unordered list
    const ulFirst = parseUnorderedListItem(line);
    if (ulFirst !== null) {
      const ul = el('ul', { className: 'pd-md-list pd-md-ul' });
      while (i < lines.length) {
        const itemText = parseUnorderedListItem(lines[i]);
        if (itemText === null) break;
        const li = el('li');
        appendInlineMarkdownNodes(li, itemText);
        ul.appendChild(li);
        i++;
      }
      out.push(ul);
      continue;
    }

    // Ordered list
    const olFirst = parseOrderedListItem(line);
    if (olFirst !== null) {
      const olAttrs = { className: 'pd-md-list pd-md-ol' };
      if (olFirst.startNum !== 1 && Number.isFinite(olFirst.startNum)) {
        olAttrs.start = String(olFirst.startNum);
      }
      const ol = el('ol', olAttrs);
      while (i < lines.length) {
        const item = parseOrderedListItem(lines[i]);
        if (item === null) break;
        const li = el('li');
        appendInlineMarkdownNodes(li, item.text);
        ol.appendChild(li);
        i++;
      }
      out.push(ol);
      continue;
    }

    // Paragraph (stop at next block-level marker)
    const pLines = [];
    while (i < lines.length) {
      const cur = lines[i];
      if (cur.trim() === '') break;
      if (
        pLines.length > 0 &&
        (parseFenceStart(cur) ||
          parseHeadingLine(cur) ||
          isHorizontalRuleLine(cur.trim()) ||
          cur.trim().startsWith('>') ||
          parseUnorderedListItem(cur) !== null ||
          parseOrderedListItem(cur) !== null)
      ) {
        break;
      }
      pLines.push(cur);
      i++;
    }
    const pNode = el('p', { className: 'pd-md-p' });
    pLines.forEach((pl, idx) => {
      if (idx > 0) pNode.appendChild(el('br'));
      appendInlineMarkdownNodes(pNode, pl);
    });
    out.push(pNode);
  }

  if (truncatedChars || truncatedLines) {
    out.push(
      el('p', {
        className: 'pd-md-truncated pd-info',
        text: trFn(
          '（内容过长，已按安全渲染上限截断显示）',
          '(Content truncated at safe rendering limit.)',
        ),
      }),
    );
  }

  return out;
}

const L0_TOOL_META = {
  'personal.search_notes': {
    icon: '📝',
    zh: '收件箱笔记',
    en: 'Inbox Notes',
  },
  'personal.list_reminders': {
    icon: '⏰',
    zh: '提醒事项',
    en: 'Reminders',
  },
  'personal.opc_overview': {
    icon: '💼',
    zh: 'OPC 商机与账本',
    en: 'OPC Deals & Ledger',
  },
  'personal.list_tasks': {
    icon: '✅',
    zh: '待办任务',
    en: 'Open Tasks',
  },
  'workspace.search_mail': {
    icon: '✉️',
    zh: '企业邮件',
    en: 'Enterprise Mail',
  },
  'workspace.search_docs': {
    icon: '📄',
    zh: '工作区文档',
    en: 'Workspace Docs',
  },
  'workspace.list_calendar': {
    icon: '📅',
    zh: '日程会议',
    en: 'Calendar Events',
  },
  'workspace.list_approvals': {
    icon: '🧾',
    zh: 'OA 审批',
    en: 'OA Approvals',
  },
  'personal.pilot_status': {
    icon: '🧭',
    zh: 'V4.0 试点状态',
    en: 'V4.0 Pilot Status',
  },
  'workspace.list_channels': {
    icon: '#',
    zh: '团队频道与消息',
    en: 'Team Channels',
  },
};

export function normalizeToolName(rawName) {
  const s = String(rawName || '').trim();
  if (!s) return '';
  if (L0_TOOL_META[s]) return s;
  const dotted = s.replace(/__/g, '.');
  if (L0_TOOL_META[dotted]) return dotted;
  return s;
}

export function getToolDisplayMeta(rawName, currentLang = 'en') {
  const key = normalizeToolName(rawName);
  if (key === 'propose_action') {
    return {
      key: 'propose_action',
      icon: '⚡',
      label: currentLang === 'zh' ? '提交待审动作' : 'Stage Action',
    };
  }
  const meta = L0_TOOL_META[key];
  if (!meta) {
    return {
      key: key || 'tool',
      icon: '🔍',
      label: key || 'tool',
    };
  }
  return {
    key,
    icon: meta.icon,
    label: currentLang === 'zh' ? meta.zh : meta.en,
  };
}

// ============================================================================
// Incremental Multi-Chunk SSE Frame Parser (RFC 8895 / WHATWG EventSource Spec)
// ============================================================================

export function createSseParser(onFrame) {
  let buffer = '';
  let eventType = 'message';
  let dataLines = [];

  function dispatch() {
    if (dataLines.length === 0) {
      eventType = 'message';
      return;
    }
    const rawData = dataLines.join('\n');
    const name = eventType || 'message';
    eventType = 'message';
    dataLines = [];
    let parsed = null;
    if (rawData.length > 0) {
      try {
        parsed = JSON.parse(rawData);
      } catch {
        parsed = { raw: rawData };
      }
    }
    onFrame({ event: name, data: parsed, raw: rawData });
  }

  function processLine(line) {
    if (line === '') {
      dispatch();
      return;
    }
    if (line.startsWith(':')) {
      // SSE keepalive / comment frame.
      return;
    }
    const colonIdx = line.indexOf(':');
    let field = line;
    let value = '';
    if (colonIdx !== -1) {
      field = line.slice(0, colonIdx);
      value = line.slice(colonIdx + 1);
      if (value.startsWith(' ')) value = value.slice(1);
    }
    if (field === 'event') {
      eventType = value || 'message';
    } else if (field === 'data') {
      dataLines.push(value);
    }
  }

  return {
    push(chunk) {
      if (!chunk) return;
      buffer += chunk;
      let start = 0;
      for (let i = 0; i < buffer.length; i++) {
        const ch = buffer[i];
        if (ch === '\n' || ch === '\r') {
          const line = buffer.slice(start, i);
          if (ch === '\r' && i + 1 < buffer.length && buffer[i + 1] === '\n') {
            i++;
          } else if (ch === '\r' && i + 1 === buffer.length) {
            // Defer trailing CR until next chunk so CRLF splits are never misparsed.
            buffer = buffer.slice(start);
            return;
          }
          processLine(line);
          start = i + 1;
        }
      }
      buffer = buffer.slice(start);
    },
    flush() {
      if (buffer.length > 0) {
        const trailing = buffer.endsWith('\r') ? buffer.slice(0, -1) : buffer;
        buffer = '';
        processLine(trailing);
      }
      dispatch();
    },
  };
}

// ============================================================================
// Light-Dismiss Dialog Fallback (Modern Web Guidance: closedby="any" + Safari)
// ============================================================================

function attachDialogLightDismissFallback(dialog) {
  if (!dialog) return;
  const supportsClosedBy =
    typeof HTMLDialogElement !== 'undefined' &&
    'closedBy' in HTMLDialogElement.prototype;
  if (supportsClosedBy) return;

  const isOutside = (event) => {
    if (typeof dialog.getBoundingClientRect !== 'function') return false;
    const rect = dialog.getBoundingClientRect();
    return (
      event.clientX < rect.left ||
      event.clientX > rect.right ||
      event.clientY < rect.top ||
      event.clientY > rect.bottom
    );
  };

  let pressedOutside = false;
  dialog.addEventListener('pointerdown', (event) => {
    pressedOutside = isOutside(event);
  });
  dialog.addEventListener('pointerup', (event) => {
    if (pressedOutside && isOutside(event) && dialog.open) {
      dialog.close();
    }
    pressedOutside = false;
  });
}

// ============================================================================
// Streaming Agent Thread Workbench Factory
// ============================================================================

let instanceCounter = 0;

export function createAgentThreadWorkbench({
  api,
  getLang,
  onOpenSettings,
  onWorkspaceMutated,
  getGoals,
  notify,
  fetchImpl,
} = {}) {
  const uid = `pd-ag-${++instanceCounter}`;
  const lang = () => (typeof getLang === 'function' ? getLang() : 'en');
  const tr = (zh, en) => (lang() === 'zh' ? zh : en);
  const doFetch = (...args) => {
    if (typeof fetchImpl === 'function') return fetchImpl(...args);
    return globalThis.fetch(...args);
  };

  // Persistent workbench state across parent re-renders.
  let loaded = false;
  let loadingList = false;
  let loadingThread = false;
  let creatingThread = false;
  let showNewForm = false;
  let newFormDraft = {
    title: '',
    goalKey: '',
    maxTurns: '24',
    maxToolCalls: '24',
  };
  let threads = [];
  let tools = [];
  let selectedThreadId = null;
  let activeThread = null;
  let chainValid = true;
  let pendingActions = [];
  let draftMessage = '';
  let statusError = '';
  let liveAnnouncement = '';
  let decidingActions = new Set();
  let decisionNotes = new Map();
  let streamController = null;
  let liveStream = null;
  let generation = 0;

  // Thread lifecycle inline controls state.
  let renamingThread = false;
  let renameDraft = '';
  let mutatingThread = false;

  // Evidence Receipt & Deterministic Replay Modal state.
  let evidenceState = {
    open: false,
    loading: false,
    error: '',
    replay: null,
    receipt: null,
    selectedSeq: 1,
    downloading: false,
  };

  // Delete confirmation modal state.
  let deleteState = {
    open: false,
    deleting: false,
    error: '',
    threadId: null,
    threadTitle: '',
    pendingCount: 0,
  };

  // V4.0 Self-Use Pilot Readiness & Evidence Pack state.
  let pilotCardOpen = false;
  let pilotState = {
    open: false,
    loading: false,
    error: '',
    pack: null,
    downloading: false,
  };

  // Root container owned by the workbench so parent re-renders never destroy an active stream.
  const rootEl = el('section', {
    className: 'pd-agent-wb',
    'aria-labelledby': `${uid}-heading`,
  });

  // Live streaming element references for zero-flicker delta token updates.
  let liveDeltaEl = null;
  let liveFeedEl = null;

  function ensureDialogMounted(dlg) {
    if (!dlg || dlg.parentNode) return;
    const host =
      (typeof document !== 'undefined' &&
        (document.getElementById('view-today') || document.body)) ||
      null;
    if (host) host.appendChild(dlg);
  }

  // Dedicated native modal dialog attached outside #pd-content so parent re-renders never close it.
  const evidenceDialog = el('dialog', {
    id: `${uid}-evidence-dialog`,
    className: 'pd-agent-evidence-dialog',
    closedby: 'any',
    'aria-labelledby': `${uid}-evidence-title`,
  });
  attachDialogLightDismissFallback(evidenceDialog);
  evidenceDialog.addEventListener('close', () => {
    evidenceDialog.returnValue = '';
    evidenceState.open = false;
  });

  const deleteDialog = el('dialog', {
    id: `${uid}-delete-dialog`,
    className: 'pd-agent-delete-dialog',
    closedby: 'any',
    'aria-labelledby': `${uid}-delete-title`,
  });
  attachDialogLightDismissFallback(deleteDialog);
  deleteDialog.addEventListener('close', () => {
    deleteDialog.returnValue = '';
    deleteState.open = false;
  });

  const pilotDialog = el('dialog', {
    id: `${uid}-pilot-dialog`,
    className: 'pd-pilot-dialog',
    closedby: 'any',
    'aria-labelledby': `${uid}-pilot-title`,
  });
  attachDialogLightDismissFallback(pilotDialog);
  pilotDialog.addEventListener('close', () => {
    pilotDialog.returnValue = '';
    pilotState.open = false;
  });

  function ensureEvidenceDialogMounted() {
    ensureDialogMounted(evidenceDialog);
  }

  function appendStreamingCaret(container) {
    if (!container) return;
    const caret = el('span', {
      className: 'pd-ag-stream-caret',
      'aria-hidden': 'true',
      text: '▍',
    });
    const last = container.lastElementChild || container.lastChild;
    if (
      last &&
      last.nodeType === 1 &&
      ['P', 'LI', 'BLOCKQUOTE', 'H4', 'H5', 'H6'].includes(String(last.tagName || '').toUpperCase())
    ) {
      last.appendChild(caret);
    } else {
      container.appendChild(caret);
    }
  }

  function renderMarkdownInto(node, markdownText, { streaming = false } = {}) {
    if (!node) return;
    const raw = String(markdownText ?? '');
    if (!raw) {
      if (streaming) {
        const placeholder = el('p', {
          className: 'pd-md-p pd-ag-streaming-placeholder',
          text: tr('正在生成回复…', 'Generating response…'),
        });
        appendStreamingCaret(placeholder);
        replaceNodes(node, placeholder);
      } else {
        replaceNodes(node);
      }
      return;
    }
    const mdNodes = renderSafeMarkdownNodes(raw, { tr });
    replaceNodes(node, ...mdNodes);
    if (streaming) {
      appendStreamingCaret(node);
    }
  }

  function announce(msg) {
    liveAnnouncement = msg || '';
    const liveNode = rootEl.querySelector(`#${uid}-live-status`);
    if (liveNode) liveNode.textContent = liveAnnouncement;
  }

  // --------------------------------------------------------------------------
  // Bilingual Label Helpers
  // --------------------------------------------------------------------------

  function costStatusNotice(costStatus, providerLabel) {
    const raw = String(costStatus || '').trim();
    if (raw === 'unknown_local_power_hardware' || raw.includes('local')) {
      return tr(
        '本机推理无 API 计费；设备与电费成本：未知',
        'Local inference has no API fee; hardware & power cost: unknown',
      );
    }
    if (raw === 'unknown_unbilled_external' || raw.includes('external')) {
      return tr(
        '外部 API 推理；实际账单与人工复核成本：未知',
        'External API inference; billed API & operator review cost: unknown',
      );
    }
    if (raw.includes('offline') || raw.includes('deterministic') || raw.includes('fallback')) {
      return tr(
        '离线确定性回退；设备与人工复核成本：未知',
        'Offline deterministic fallback; hardware & review cost: unknown',
      );
    }
    if (providerLabel && /omlx|local|本机/i.test(providerLabel)) {
      return tr(
        '本机推理无 API 计费；设备与电费成本：未知',
        'Local inference has no API fee; hardware & power cost: unknown',
      );
    }
    return tr(
      `推理与人工复核总成本：未知${raw ? ` (${raw})` : ''}`,
      `Total inference & operator cost: unknown${raw ? ` (${raw})` : ''}`,
    );
  }

  function formatProviderBadge(providerLabel, model, fallback = false) {
    if (fallback) {
      return tr('离线回退 · 确定性规则', 'Offline Fallback · Deterministic');
    }
    const prov = String(providerLabel || '').trim();
    const mod = String(model || '').trim();
    if (prov && mod) return `${prov} · ${mod}`;
    if (prov) return prov;
    if (mod) return mod;
    return tr('本机 oMLX', 'Local oMLX');
  }

  function formatRiskBadge(riskTier) {
    const raw = String(riskTier || '').trim();
    if (raw === 'L0ReadOnly' || raw === 'L0' || raw === 'l0_read_only') {
      return { text: tr('L0 只读工具', 'L0 Read-Only'), tone: 'l0' };
    }
    if (raw === 'L1' || raw === 'L1ReversibleDraft' || raw === 'l1_reversible_draft') {
      return { text: tr('L1 可逆草稿', 'L1 Reversible'), tone: 'l1' };
    }
    if (raw === 'L2' || raw === 'L2HumanConsent' || raw === 'l2_human_consent') {
      return { text: tr('L2 人工审批', 'L2 Human Consent'), tone: 'l2' };
    }
    if (raw === 'L3' || raw === 'L3Forbidden' || raw === 'l3_forbidden') {
      return { text: tr('L3 禁止', 'L3 Forbidden'), tone: 'l3' };
    }
    return { text: raw || 'L0', tone: 'l0' };
  }

  function formatThreadStatus(status) {
    switch (status) {
      case 'awaiting_consent':
        return { text: tr('待审批', 'Awaiting Consent'), tone: 'amber' };
      case 'completed':
        return { text: tr('已完成', 'Completed'), tone: 'green' };
      case 'halted':
        return { text: tr('已暂停', 'Halted'), tone: 'danger' };
      default:
        return { text: tr('进行中', 'Active'), tone: 'blue' };
    }
  }

  function describeActionPayload(actionObj) {
    const a = actionObj?.action || actionObj;
    if (!a || typeof a !== 'object' || !a.kind) return '';
    if (a.kind === 'create_reminder') {
      const due = a.due_at ? formatDateTime(a.due_at) : '—';
      return tr(
        `创建提醒「${a.title || ''}」· 到期 ${due}`,
        `Create reminder "${a.title || ''}" · due ${due}`,
      );
    }
    if (a.kind === 'save_doc') {
      return tr(
        `保存文档「${a.title || ''}」(${String(a.markdown || '').length} 字)`,
        `Save doc "${a.title || ''}" (${String(a.markdown || '').length} chars)`,
      );
    }
    if (a.kind === 'create_mail_draft') {
      const to = Array.isArray(a.to) ? a.to.join(', ') : '';
      return tr(
        `邮件草稿 · 收件人 ${to} · 主题「${a.subject || ''}」`,
        `Mail draft · To ${to} · Subject "${a.subject || ''}"`,
      );
    }
    if (a.kind === 'create_kanban_task') {
      return tr(
        `新建任务「${a.title || ''}」· 优先级 ${a.priority || 'medium'}`,
        `Create task "${a.title || ''}" · priority ${a.priority || 'medium'}`,
      );
    }
    if (a.kind === 'record_opc_cashflow') {
      const minor = Number(a.amount_minor) || 0;
      const major = (minor / 100).toFixed(2);
      const dir = a.entry_kind === 'expense' ? tr('支出', 'Expense') : tr('收入', 'Revenue');
      return `${dir} · ${a.currency || 'CNY'} ${major}${a.memo ? ` · ${a.memo}` : ''}`;
    }
    if (a.kind === 'create_calendar_event') {
      const start = a.start_at ? formatDateTime(a.start_at) : '—';
      const end = a.end_at ? formatDateTime(a.end_at) : '—';
      const room = a.room ? ` · ${a.room}` : '';
      const loc = a.location ? ` · ${a.location}` : '';
      return tr(
        `创建日程「${a.title || ''}」· ${start} → ${end}${room}${loc}`,
        `Create event "${a.title || ''}" · ${start} → ${end}${room}${loc}`,
      );
    }
    if (a.kind === 'post_channel_message') {
      const content = String(a.content || '');
      const snippet = content.length > 90 ? `${content.slice(0, 90)}…` : content;
      const ch = a.channel_id || '—';
      return tr(
        `发送频道消息 → #${ch}：「${snippet}」`,
        `Post to channel #${ch}: "${snippet}"`,
      );
    }
    const kindLabel = String(a.kind || 'unknown');
    const summaryKeys = Object.keys(a)
      .filter((k) => k !== 'kind' && a[k] !== null && a[k] !== undefined && a[k] !== '')
      .slice(0, 3)
      .map((k) => {
        const v = typeof a[k] === 'object' ? JSON.stringify(a[k]) : String(a[k]);
        return `${k}=${v.length > 40 ? `${v.slice(0, 40)}…` : v}`;
      })
      .join(' · ');
    return summaryKeys ? `${kindLabel} · ${summaryKeys}` : kindLabel;
  }

  function quickPrompts() {
    return [
      {
        label: tr('梳理今日 OPC 商机与提醒', "Review today's OPC deals & reminders"),
        prompt: tr(
          '梳理今日 OPC 商机与提醒，列出需要优先跟进的客户与逾期事项。',
          "Review today's OPC deals and reminders, and list top follow-ups and overdue items.",
        ),
      },
      {
        label: tr('检索最近邮件与待办', 'Search recent mail & open tasks'),
        prompt: tr(
          '检索最近的企业邮件与我的待办任务，提炼今天最关键的 3 件事。',
          'Search recent enterprise mail and my open tasks, then extract the top 3 priorities for today.',
        ),
      },
      {
        label: tr('帮我规划今天重点并建提醒', "Plan today's focus & propose reminder"),
        prompt: tr(
          '结合我当前的任务、提醒和 OPC 商机，帮我规划今天的工作重点，并提议一条待审批的跟进提醒。',
          'Using my current tasks, reminders, and OPC deals, plan my focus today and propose a follow-up reminder for my approval.',
        ),
      },
      {
        label: tr('查看今日日程与待审批', 'Check calendar & pending approvals'),
        prompt: tr(
          '查看我接下来的日程会议和待处理 OA 审批，并结合当前 V4.0 试点状态给出今日优先级建议。',
          'Check my upcoming calendar events and pending OA approvals, and summarize priorities alongside my current V4.0 pilot status.',
        ),
      },
      {
        label: tr('汇总收件箱笔记与文档', 'Summarize notes & workspace docs'),
        prompt: tr(
          '检索我的收件箱笔记与相关工作区文档，整理一份简洁的行动备忘。',
          'Search my inbox notes and related workspace docs, and prepare a concise action memo.',
        ),
      },
    ];
  }

  function parseGoalSelection(val) {
    if (!val || !val.includes('::')) return null;
    const [gid, verStr] = val.split('::');
    const version = Number(verStr);
    if (!gid || !Number.isInteger(version) || version < 1) return null;
    return { id: gid, version };
  }

  function availableGoals() {
    const raw = typeof getGoals === 'function' ? getGoals() : [];
    return Array.isArray(raw) ? raw : [];
  }

  // --------------------------------------------------------------------------
  // Backend API Calls & Real SSE Streaming Consumer
  // --------------------------------------------------------------------------

  async function loadThreads(preferThreadId = null) {
    const token = generation;
    loadingList = true;
    statusError = '';
    render();
    try {
      const data = await api('/api/personal/agent/threads');
      if (token !== generation) return;
      threads = Array.isArray(data?.threads) ? data.threads : [];
      tools = Array.isArray(data?.tools) ? data.tools : [];
      loaded = true;

      const targetId =
        preferThreadId ||
        (selectedThreadId && threads.some((t) => t.id === selectedThreadId)
          ? selectedThreadId
          : threads[0]?.id || null);

      selectedThreadId = targetId;
      loadingList = false;
      if (targetId) {
        await loadThreadDetail(targetId, { silent: false });
      } else {
        activeThread = null;
        pendingActions = [];
        chainValid = true;
        render();
      }
    } catch (err) {
      if (token !== generation) return;
      loadingList = false;
      statusError = err?.message || tr('加载对话线程失败。', 'Failed to load agent threads.');
      render();
    }
  }

  async function loadThreadDetail(threadId, { silent = false } = {}) {
    if (!threadId) return null;
    const token = generation;
    if (!silent) {
      loadingThread = true;
      render();
    }
    try {
      const data = await api(`/api/personal/agent/threads/${encodeURIComponent(threadId)}`);
      if (token !== generation) return null;
      const thread = data?.thread || data;
      if (thread && thread.id) {
        activeThread = thread;
        selectedThreadId = thread.id;
        chainValid = typeof data?.chain_valid === 'boolean' ? data.chain_valid : true;
        pendingActions = Array.isArray(data?.pending_actions) ? data.pending_actions : [];
        upsertThreadSummaryFromThread(thread, chainValid);
      }
      loadingThread = false;
      render();
      return activeThread;
    } catch (err) {
      if (token !== generation) return null;
      loadingThread = false;
      statusError = err?.message || tr('读取对话详情失败。', 'Failed to load thread detail.');
      render();
      return null;
    }
  }

  function upsertThreadSummaryFromThread(thread, isValid = true) {
    if (!thread || !thread.id) return;
    const summary = {
      id: thread.id,
      title: thread.title,
      goal_key: thread.goal_key || null,
      status: thread.status || 'active',
      budget: thread.budget || {
        max_turns: 24,
        used_turns: 0,
        max_tool_calls: 24,
        used_tool_calls: 0,
      },
      event_count: Array.isArray(thread.events) ? thread.events.length : 0,
      event_head: thread.event_head || 'genesis',
      chain_valid: isValid,
      pending_consent_count: pendingActions.filter((a) => a.status === 'pending').length,
      created_at: thread.created_at,
      updated_at: thread.updated_at,
    };
    const idx = threads.findIndex((t) => t.id === thread.id);
    if (idx === -1) {
      threads = [summary, ...threads];
    } else {
      threads = threads.map((t, i) => (i === idx ? { ...t, ...summary } : t));
    }
  }

  async function createNewThread({ title, goalKey, maxTurns, maxToolCalls } = {}) {
    const token = generation;
    creatingThread = true;
    statusError = '';
    render();
    try {
      const body = {};
      const cleanTitle = String(title || '').trim();
      if (cleanTitle) body.title = cleanTitle.slice(0, 180);
      if (goalKey) body.goal_key = goalKey;
      const turnsNum = Number(maxTurns);
      if (Number.isInteger(turnsNum) && turnsNum >= 1 && turnsNum <= 100) {
        body.max_turns = turnsNum;
      }
      const toolsNum = Number(maxToolCalls);
      if (Number.isInteger(toolsNum) && toolsNum >= 1 && toolsNum <= 120) {
        body.max_tool_calls = toolsNum;
      }
      const res = await api('/api/personal/agent/threads', {
        method: 'POST',
        body,
      });
      if (token !== generation) return null;
      const created = res?.thread || res;
      if (!created?.id) {
        throw new Error(tr('创建对话返回数据异常。', 'Invalid thread response from server.'));
      }
      activeThread = created;
      selectedThreadId = created.id;
      chainValid = true;
      pendingActions = [];
      upsertThreadSummaryFromThread(created, true);
      showNewForm = false;
      newFormDraft = { title: '', goalKey: '', maxTurns: '24', maxToolCalls: '24' };
      creatingThread = false;
      announce(tr(`已创建新对话「${created.title}」`, `Created thread "${created.title}"`));
      render();
      return created;
    } catch (err) {
      if (token !== generation) return null;
      creatingThread = false;
      statusError = err?.message || tr('创建对话失败。', 'Failed to create thread.');
      render();
      return null;
    }
  }

  function buildRequestUrl(path) {
    if (
      typeof window !== 'undefined' &&
      window.location &&
      window.location.origin &&
      window.location.origin !== 'null'
    ) {
      return `${window.location.origin}${path}`;
    }
    return path;
  }

  function scrollFeedToBottomIfNear() {
    if (!liveFeedEl) return;
    if (typeof liveFeedEl.scrollHeight !== 'number') return;
    const distance =
      liveFeedEl.scrollHeight - liveFeedEl.scrollTop - liveFeedEl.clientHeight;
    if (distance < 140) {
      liveFeedEl.scrollTop = liveFeedEl.scrollHeight;
    }
  }

  function stopStreaming() {
    if (streamController) {
      streamController.abort();
      streamController = null;
    }
  }

  async function sendTurn(rawMessage) {
    const text = String(rawMessage ?? draftMessage).trim();
    if (!text || streamController) return;

    statusError = '';
    const token = generation;

    // Auto-create a fresh thread on first prompt so the user hits zero friction.
    let targetThread = activeThread;
    if (!targetThread || !targetThread.id) {
      const autoTitle = text.length > 44 ? `${text.slice(0, 44)}…` : text;
      targetThread = await createNewThread({ title: autoTitle });
      if (!targetThread || token !== generation) return;
    }

    draftMessage = '';
    const controller = new AbortController();
    streamController = controller;

    liveStream = {
      threadId: targetThread.id,
      userText: text,
      startedAt: new Date().toISOString(),
      turnIndex: (targetThread.budget?.used_turns || 0) + 1,
      providerLabel: '',
      model: '',
      followProviderDefaults: true,
      goalChecks: [],
      toolCalls: [],
      toolCallMap: new Map(),
      replyText: '',
      consents: [],
      turnEnd: null,
      error: '',
      aborted: false,
      streaming: true,
    };

    announce(tr('助理正在思考并调用只读工具…', 'Assistant is reasoning and inspecting read-only tools…'));
    render();
    if (liveFeedEl && typeof liveFeedEl.scrollHeight === 'number') {
      liveFeedEl.scrollTop = liveFeedEl.scrollHeight;
    }

    const handleSseFrame = ({ event, data }) => {
      if (token !== generation || !liveStream) return;
      const payload = data && typeof data === 'object' ? data : {};

      if (event === 'turn_start') {
        liveStream.turnIndex = payload.turn_index ?? liveStream.turnIndex;
        liveStream.providerLabel = payload.provider_label || '';
        liveStream.model = payload.model || '';
        liveStream.followProviderDefaults =
          typeof payload.follow_provider_defaults === 'boolean'
            ? payload.follow_provider_defaults
            : true;
        render();
        return;
      }

      if (event === 'goal_check') {
        liveStream.goalChecks.push({
          goal_key: payload.goal_key || null,
          trust_state: payload.trust_state || 'unknown',
          passed: Boolean(payload.passed),
          detail: payload.detail || '',
        });
        render();
        scrollFeedToBottomIfNear();
        return;
      }

      if (event === 'tool_call') {
        const callId = payload.call_id || `call-${liveStream.toolCalls.length + 1}`;
        const rec = {
          call_id: callId,
          tool_name: payload.tool_name || 'unknown',
          risk_tier: payload.risk_tier || 'L0ReadOnly',
          arguments: payload.arguments ?? {},
          args_digest: payload.args_digest || '',
          pending: true,
          ok: null,
          summary: '',
          result_digest: '',
          item_count: null,
        };
        liveStream.toolCalls.push(rec);
        liveStream.toolCallMap.set(callId, rec);
        render();
        scrollFeedToBottomIfNear();
        return;
      }

      if (event === 'tool_result') {
        const callId = payload.call_id || '';
        let rec = callId ? liveStream.toolCallMap.get(callId) : null;
        if (!rec) {
          rec = {
            call_id: callId || `call-${liveStream.toolCalls.length + 1}`,
            tool_name: payload.tool_name || 'unknown',
            risk_tier: payload.risk_tier || 'L0ReadOnly',
            arguments: {},
            args_digest: '',
            pending: false,
            ok: Boolean(payload.ok),
            summary: payload.summary || '',
            result_digest: payload.result_digest || '',
            item_count: payload.item_count ?? 0,
          };
          liveStream.toolCalls.push(rec);
          liveStream.toolCallMap.set(rec.call_id, rec);
        } else {
          rec.pending = false;
          rec.ok = Boolean(payload.ok);
          rec.summary = payload.summary || '';
          rec.result_digest = payload.result_digest || '';
          rec.item_count = payload.item_count ?? 0;
          if (payload.risk_tier) rec.risk_tier = payload.risk_tier;
        }
        render();
        scrollFeedToBottomIfNear();
        return;
      }

      if (event === 'delta') {
        const chunkText = typeof payload.text === 'string' ? payload.text : '';
        if (!chunkText) return;
        liveStream.replyText += chunkText;
        const deltaLive =
          liveDeltaEl &&
          (typeof rootEl.contains !== 'function' || rootEl.contains(liveDeltaEl));
        if (deltaLive) {
          renderMarkdownInto(liveDeltaEl, liveStream.replyText, {
            streaming: liveStream.streaming,
          });
          scrollFeedToBottomIfNear();
        } else {
          render();
          scrollFeedToBottomIfNear();
        }
        return;
      }

      if (event === 'consent_required') {
        const item = {
          call_id: payload.call_id || '',
          run_id: payload.run_id || '',
          action_id: payload.action_id || '',
          title: payload.title || payload.summary || tr('待审批操作', 'Action requires approval'),
          risk_tier: payload.risk_tier || 'L2',
          summary: payload.summary || '',
          action: payload.action || null,
          status: 'pending',
        };
        if (
          !item.action_id ||
          !liveStream.consents.some((c) => c.action_id === item.action_id)
        ) {
          liveStream.consents.push(item);
        }
        const matchedCall = item.call_id ? liveStream.toolCallMap.get(item.call_id) : null;
        if (matchedCall) {
          matchedCall.pending = false;
          matchedCall.ok = true;
          matchedCall.staged = true;
          matchedCall.summary = item.title || item.summary || matchedCall.summary || '';
          if (item.risk_tier) matchedCall.risk_tier = item.risk_tier;
        }
        announce(
          tr(
            `助理提出 ${item.risk_tier} 待审批提案：${item.title}`,
            `Assistant proposed ${item.risk_tier} action for approval: ${item.title}`,
          ),
        );
        render();
        scrollFeedToBottomIfNear();
        return;
      }

      if (event === 'turn_end') {
        liveStream.turnEnd = payload;
        liveStream.streaming = false;
        if (!liveStream.replyText && typeof payload.reply_text === 'string') {
          liveStream.replyText = payload.reply_text;
        }
        if (typeof payload.chain_valid === 'boolean') {
          chainValid = payload.chain_valid;
        }
        if (activeThread && activeThread.id === targetThread.id) {
          if (payload.event_head) activeThread.event_head = payload.event_head;
          if (activeThread.budget) {
            if (typeof payload.remaining_turns === 'number') {
              activeThread.budget.used_turns = Math.max(
                0,
                activeThread.budget.max_turns - payload.remaining_turns,
              );
            }
            if (typeof payload.remaining_tool_calls === 'number') {
              activeThread.budget.used_tool_calls = Math.max(
                0,
                activeThread.budget.max_tool_calls - payload.remaining_tool_calls,
              );
            }
          }
        }
        announce(tr('本轮回复已完成。', 'Assistant turn completed.'));
        render();
        return;
      }

      if (event === 'error') {
        liveStream.error =
          payload.error || tr('流式推理发生错误。', 'Streaming inference error.');
        liveStream.streaming = false;
        statusError = liveStream.error;
        announce(liveStream.error);
        render();
      }
    };

    try {
      const url = buildRequestUrl(
        `/api/personal/agent/threads/${encodeURIComponent(targetThread.id)}/turns`,
      );
      const resp = await doFetch(url, {
        method: 'POST',
        credentials: 'same-origin',
        signal: controller.signal,
        headers: {
          Accept: 'text/event-stream, application/json',
          'Content-Type': 'application/json',
          'X-Requested-With': 'fetch',
        },
        body: JSON.stringify({ message: text }),
      });

      if (!resp.ok) {
        let errText = `HTTP ${resp.status}`;
        try {
          const raw = await resp.text();
          if (raw) {
            const parsed = JSON.parse(raw);
            errText = parsed.error || parsed.message || parsed.detail || errText;
          }
        } catch {
          // Keep HTTP status fallback.
        }
        throw new Error(errText);
      }

      const contentType =
        (resp.headers && typeof resp.headers.get === 'function'
          ? resp.headers.get('content-type')
          : '') || '';

      if (resp.body && typeof resp.body.getReader === 'function' && !contentType.includes('application/json')) {
        const reader = resp.body.getReader();
        const decoder = new TextDecoder('utf-8');
        const parser = createSseParser(handleSseFrame);
        while (true) {
          const { value, done } = await reader.read();
          if (done) break;
          if (value) {
            parser.push(decoder.decode(value, { stream: true }));
          }
        }
        const tail = decoder.decode();
        if (tail) parser.push(tail);
        parser.flush();
      } else {
        // Fallback for non-streaming / buffered responses.
        const rawText = await resp.text();
        if (contentType.includes('application/json')) {
          const parsed = JSON.parse(rawText);
          if (parsed?.error) handleSseFrame({ event: 'error', data: parsed });
          else handleSseFrame({ event: 'turn_end', data: parsed });
        } else {
          const parser = createSseParser(handleSseFrame);
          parser.push(rawText);
          parser.flush();
        }
      }

      if (token !== generation) return;
      streamController = null;
      const hadError = Boolean(liveStream?.error);
      if (!hadError) {
        // Refresh canonical hash-chained thread from server; if refresh succeeds, replace live preview seamlessly.
        const refreshed = await loadThreadDetail(targetThread.id, { silent: true });
        if (refreshed && token === generation) {
          liveStream = null;
          render();
          if (liveFeedEl && typeof liveFeedEl.scrollHeight === 'number') {
            liveFeedEl.scrollTop = liveFeedEl.scrollHeight;
          }
        }
      } else if (liveStream) {
        liveStream.streaming = false;
        render();
      }
    } catch (err) {
      if (token !== generation) return;
      streamController = null;
      if (err && err.name === 'AbortError') {
        if (liveStream) {
          liveStream.streaming = false;
          liveStream.aborted = true;
        }
        announce(tr('已停止流式生成。', 'Streaming stopped.'));
        render();
        // Refresh server state in case partial turn was committed; clear liveStream if canonical thread loaded.
        loadThreadDetail(targetThread.id, { silent: true })
          .then((refreshed) => {
            if (refreshed && token === generation) {
              liveStream = null;
              render();
            }
          })
          .catch(() => {});
      } else {
        const msg = err?.message || tr('发送消息失败。', 'Failed to send turn.');
        statusError = msg;
        if (liveStream) {
          liveStream.streaming = false;
          liveStream.error = msg;
        }
        announce(msg);
        render();
      }
    }
  }

  async function decideConsent(threadId, actionId, decision) {
    if (!threadId || !actionId || decidingActions.has(actionId)) return;
    const token = generation;
    const prevPendingKind =
      pendingActions.find((a) => a?.id === actionId)?.action?.kind ||
      (liveStream?.consents || []).find((c) => c?.action_id === actionId)?.action?.kind ||
      null;
    decidingActions.add(actionId);
    statusError = '';
    render();
    try {
      const note = (decisionNotes.get(actionId) || '').trim();
      const body = note ? { decision, note } : { decision };
      const res = await api(
        `/api/personal/agent/threads/${encodeURIComponent(threadId)}/actions/${encodeURIComponent(actionId)}/decision`,
        {
          method: 'POST',
          body,
        },
      );
      if (token !== generation) return;
      decisionNotes.delete(actionId);
      if (res?.thread && res.thread.id === threadId) {
        activeThread = res.thread;
        upsertThreadSummaryFromThread(res.thread, chainValid);
      }
      if (liveStream && Array.isArray(liveStream.consents)) {
        liveStream.consents = liveStream.consents.filter((c) => c.action_id !== actionId);
      }
      decidingActions.delete(actionId);
      // Reload canonical thread & pending_actions list.
      await loadThreadDetail(threadId, { silent: true });
      if (decision === 'approve') {
        const kind = res?.action?.action?.kind || prevPendingKind || null;
        onWorkspaceMutated?.(kind);
        notify?.(
          tr('已批准并执行助理提案。', 'Assistant action approved and executed.'),
          'ok',
        );
        announce(tr('提案已批准并执行。', 'Action approved and executed.'));
      } else {
        notify?.(tr('已拒绝该提案。', 'Proposed action rejected.'), 'info');
        announce(tr('提案已拒绝。', 'Proposed action rejected.'));
      }
    } catch (err) {
      if (token !== generation) return;
      decidingActions.delete(actionId);
      statusError = err?.message || tr('审批动作提交失败。', 'Failed to submit action decision.');
      notify?.(statusError, 'danger');
      render();
    }
  }

  // --------------------------------------------------------------------------
  // Evidence Receipt & Deterministic Replay Modal Logic
  // --------------------------------------------------------------------------

  async function openEvidenceModal() {
    if (!activeThread?.id) return;
    ensureEvidenceDialogMounted();
    const threadId = activeThread.id;
    const token = generation;

    evidenceState = {
      open: true,
      loading: true,
      error: '',
      replay: null,
      receipt: null,
      selectedSeq: Math.max(1, (activeThread.events || []).length),
      downloading: false,
    };

    renderEvidenceDialog();
    evidenceDialog.returnValue = '';
    if (!evidenceDialog.open) {
      if (typeof evidenceDialog.showModal === 'function') {
        evidenceDialog.showModal();
      } else {
        evidenceDialog.open = true;
      }
    }

    await refreshEvidenceData(threadId, token);
  }

  async function refreshEvidenceData(threadId, token) {
    evidenceState.loading = true;
    evidenceState.error = '';
    renderEvidenceDialog();
    try {
      const [replayRes, receiptRes] = await Promise.all([
        api(`/api/personal/agent/threads/${encodeURIComponent(threadId)}/replay`, {
          method: 'POST',
        }),
        api(`/api/personal/agent/threads/${encodeURIComponent(threadId)}/receipt`),
      ]);
      if (token !== generation) return;
      evidenceState.replay = replayRes?.report || replayRes;
      evidenceState.receipt = receiptRes?.receipt || receiptRes;
      const total = Array.isArray(evidenceState.receipt?.events)
        ? evidenceState.receipt.events.length
        : (activeThread?.events || []).length;
      if (total > 0 && evidenceState.selectedSeq > total) {
        evidenceState.selectedSeq = total;
      } else if (total > 0 && evidenceState.selectedSeq < 1) {
        evidenceState.selectedSeq = 1;
      }
      if (typeof evidenceState.replay?.chain_valid === 'boolean') {
        chainValid = evidenceState.replay.chain_valid;
        render();
      }
    } catch (err) {
      if (token !== generation) return;
      evidenceState.error =
        err?.message || tr('获取证据回执或执行回放失败。', 'Failed to load evidence receipt or replay.');
    } finally {
      if (token === generation) {
        evidenceState.loading = false;
        renderEvidenceDialog();
      }
    }
  }

  async function downloadEvidenceReceipt() {
    if (!activeThread?.id || evidenceState.downloading) return;
    const threadId = activeThread.id;
    evidenceState.downloading = true;
    renderEvidenceDialog();
    try {
      const res = await api(
        `/api/personal/agent/threads/${encodeURIComponent(threadId)}/receipt`,
      );
      const receipt = res?.receipt || res;
      evidenceState.receipt = receipt;
      triggerJsonDownload(receipt, `workdeck-thread-receipt-${threadId}.json`);
      notify?.(
        tr('已导出 SHA-256 线程证据回执 JSON。', 'Downloaded SHA-256 thread evidence receipt JSON.'),
        'ok',
      );
    } catch (err) {
      evidenceState.error =
        err?.message || tr('导出证据回执失败。', 'Failed to download receipt JSON.');
    } finally {
      evidenceState.downloading = false;
      renderEvidenceDialog();
    }
  }

  function eventGovernanceBadges(ev) {
    const kind = ev?.kind || {};
    const type = kind.type || 'unknown';
    const badges = [];
    if (type === 'user_message') {
      badges.push({ text: tr('所有者输入', 'Owner Prompt'), tone: 'blue' });
    } else if (type === 'assistant_reply') {
      badges.push({ text: tr('模型回复', 'Assistant Reply'), tone: 'blue' });
      if (kind.follow_provider_defaults) {
        badges.push({ text: tr('遵循默认参数', 'Provider Defaults'), tone: '' });
      }
    } else if (type === 'tool_call_requested' || type === 'tool_result') {
      const rm = formatRiskBadge(kind.risk_tier);
      badges.push({ text: rm.text, tone: rm.tone === 'l0' ? 'green' : rm.tone === 'l1' ? 'blue' : 'amber' });
      if (kind.tool_name) badges.push({ text: kind.tool_name, tone: '' });
    } else if (type === 'consent_challenge') {
      const rm = formatRiskBadge(kind.risk_tier);
      badges.push({ text: rm.text, tone: rm.tone === 'l1' ? 'blue' : 'amber' });
      badges.push({ text: String(kind.status || 'pending'), tone: kind.status === 'approved' ? 'green' : kind.status === 'rejected' ? '' : 'amber' });
    } else if (type === 'goal_check') {
      badges.push({
        text: kind.passed ? tr('G0–G5 目标链通过', 'G0–G5 Goal Passed') : tr('G0–G5 目标链异常', 'G0–G5 Goal Alert'),
        tone: kind.passed ? 'green' : 'danger',
      });
      if (kind.trust_state) badges.push({ text: kind.trust_state, tone: '' });
    } else if (type === 'turn_completed') {
      badges.push({ text: tr(`回合 #${kind.turn_index ?? 0} 完成`, `Turn #${kind.turn_index ?? 0} Complete`), tone: '' });
    }
    return badges;
  }

  function renderEvidenceDialog() {
    const rep = evidenceState.replay;
    const rec = evidenceState.receipt;
    const events = Array.isArray(rec?.events)
      ? rec.events
      : Array.isArray(activeThread?.events)
        ? activeThread.events
        : [];

    const closeBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm',
      text: tr('关闭', 'Close'),
      onClick: () => evidenceDialog.close(),
    });

    const header = el(
      'header',
      { className: 'dialog-header pd-ag-ev-header' },
      el(
        'div',
        { className: 'pd-row pd-split pd-ag-ev-title-row' },
        el('h1', {
          id: `${uid}-evidence-title`,
          text: tr('证据回执与确定性回放审计', 'Evidence Receipt & Deterministic Replay Audit'),
        }),
        closeBtn,
      ),
      el('p', {
        className: 'dialog-summary',
        text: activeThread
          ? `${activeThread.title} · ${activeThread.id}`
          : tr('线程审计视图', 'Thread audit inspector'),
      }),
    );

    const bodyNodes = [];

    if (evidenceState.loading) {
      bodyNodes.push(
        el('p', {
          className: 'pd-info',
          role: 'status',
          text: tr('正在执行只读 SHA-256 链校验与回执组装…', 'Running read-only SHA-256 chain verification & receipt assembly…'),
        }),
      );
    }

    if (evidenceState.error) {
      bodyNodes.push(
        el('p', {
          className: 'pd-error',
          role: 'alert',
          text: evidenceState.error,
        }),
      );
    }

    if (rep || rec) {
      const valid = rep ? Boolean(rep.chain_valid) : Boolean(rec?.chain_valid);
      const verifiedEvents = rep?.verified_events ?? events.length;
      const l0Calls = rep?.l0_tool_calls ?? 0;
      const challenges = rep?.l1_l2_challenges ?? 0;
      const approved = rep?.approved_actions ?? 0;
      const rejected = rep?.rejected_actions ?? 0;
      const headHash = rec?.event_head || activeThread?.event_head || 'genesis';
      const anchorActive = Boolean(rec?.authority_anchor_active);
      const anchorHead = rec?.authority_anchor_head || null;

      let goalText = tr('未绑定目标', 'No goal bound');
      let goalTone = '';
      if (rep && typeof rep.goal_binding_ok === 'boolean') {
        goalText = rep.goal_binding_ok
          ? tr('G0–G5 绑定已通过 ✓', 'G0–G5 Binding Verified ✓')
          : tr('G0–G5 绑定异常 !', 'G0–G5 Binding Failed !');
        goalTone = rep.goal_binding_ok ? 'green' : 'danger';
      } else if (activeThread?.goal_key) {
        goalText = `${shortHash(activeThread.goal_key.id, 8)} v${activeThread.goal_key.version}`;
        goalTone = 'blue';
      }

      bodyNodes.push(
        el(
          'div',
          { className: 'pd-ag-ev-kpis' },
          el(
            'div',
            { className: `pd-ag-ev-kpi ${valid ? 'is-ok' : 'is-bad'}` },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('SHA-256 链完整性', 'SHA-256 Chain') }),
            el('strong', {
              className: 'pd-ag-ev-kpi-val',
              text: valid
                ? tr('完整 ✓', 'Intact ✓')
                : tr(`异常 · seq #${rep?.first_invalid_seq ?? 0}`, `Broken · seq #${rep?.first_invalid_seq ?? 0}`),
            }),
          ),
          el(
            'div',
            { className: 'pd-ag-ev-kpi' },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('已校验事件数', 'Verified Events') }),
            el('strong', { className: 'pd-ag-ev-kpi-val pd-tabular', text: String(verifiedEvents) }),
          ),
          el(
            'div',
            { className: 'pd-ag-ev-kpi' },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('L0 只读工具调用', 'L0 Read Calls') }),
            el('strong', { className: 'pd-ag-ev-kpi-val pd-tabular', text: String(l0Calls) }),
          ),
          el(
            'div',
            { className: 'pd-ag-ev-kpi' },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('L1/L2 审批挑战', 'L1/L2 Challenges') }),
            el('strong', {
              className: 'pd-ag-ev-kpi-val pd-tabular',
              text: tr(
                `${challenges}（准 ${approved} / 拒 ${rejected}）`,
                `${challenges} (${approved} ok / ${rejected} rej)`,
              ),
            }),
          ),
        ),
      );

      bodyNodes.push(
        el(
          'dl',
          { className: 'consent-details pd-ag-ev-meta' },
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('链头 SHA-256', 'Chain Head SHA-256') }),
            el('dd', { className: 'mono digest-value', text: headHash }),
          ),
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('目标绑定状态', 'Goal Binding') }),
            el('dd', null, el('span', { className: `pd-tag ${goalTone}`, text: goalText })),
          ),
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('独立权威锚点', 'Detached Authority Anchor') }),
            el(
              'dd',
              { className: 'mono digest-value' },
              anchorActive
                ? tr(
                    `已激活 · ${anchorHead || 'Ed25519'}`,
                    `Active · ${anchorHead || 'Ed25519'}`,
                  )
                : tr(
                    '未配置 --authority-dir（仅本地链完整性校验）',
                    'Not configured (--authority-dir absent; local hash chain only)',
                  ),
            ),
          ),
          rec?.human_signoff_status
            ? el(
                'div',
                { className: 'detail-row' },
                el('dt', { text: tr('签收状态标记', 'Sign-Off Status') }),
                el('dd', { className: 'mono digest-value', text: String(rec.human_signoff_status) }),
              )
            : null,
          rep?.detail
            ? el(
                'div',
                { className: 'detail-row' },
                el('dt', { text: tr('回放摘要', 'Replay Summary') }),
                el('dd', { text: rep.detail }),
              )
            : null,
        ),
      );
    }

    // Interactive Event-Step Scrubber
    if (events.length > 0) {
      const idx = Math.max(1, Math.min(events.length, evidenceState.selectedSeq));
      evidenceState.selectedSeq = idx;
      const ev = events[idx - 1];
      const scrubberId = `${uid}-scrubber`;

      const rangeInput = el('input', {
        id: scrubberId,
        type: 'range',
        min: '1',
        max: String(events.length),
        step: '1',
        value: String(idx),
        className: 'pd-ag-scrubber-range',
        'aria-label': tr('选择事件步骤序号', 'Select event step sequence'),
        onInput: (e) => {
          evidenceState.selectedSeq = Number(e.target.value) || 1;
          renderEvidenceDialog();
        },
      });

      const prevBtn = el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-xs',
        disabled: idx <= 1,
        text: tr('← 上一步', '← Prev'),
        onClick: () => {
          evidenceState.selectedSeq = Math.max(1, idx - 1);
          renderEvidenceDialog();
        },
      });

      const nextBtn = el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-xs',
        disabled: idx >= events.length,
        text: tr('下一步 →', 'Next →'),
        onClick: () => {
          evidenceState.selectedSeq = Math.min(events.length, idx + 1);
          renderEvidenceDialog();
        },
      });

      const govBadges = eventGovernanceBadges(ev);

      bodyNodes.push(
        el(
          'section',
          {
            className: 'pd-ag-scrubber-box',
            'aria-label': tr('事件链逐步检视器', 'Event Chain Step Scrubber'),
          },
          el(
            'div',
            { className: 'pd-row pd-split' },
            el('strong', {
              text: tr(
                `事件链回放检视 · 第 ${idx} / ${events.length} 步`,
                `Event Chain Scrubber · Step ${idx} / ${events.length}`,
              ),
            }),
            el('div', { className: 'pd-row' }, prevBtn, nextBtn),
          ),
          el('label', { htmlFor: scrubberId, className: 'visually-hidden', text: tr('事件序号滑块', 'Event sequence slider') }),
          rangeInput,
          el(
            'div',
            { className: 'pd-row pd-ag-ev-badges' },
            el('span', { className: 'pd-tag pd-tabular', text: `seq #${ev.seq}` }),
            el('span', { className: 'pd-tag', text: ev.kind?.type || 'event' }),
            ...govBadges.map((b) => el('span', { className: `pd-tag ${b.tone}`, text: b.text })),
            el('span', { className: 'pd-info', text: formatDateTime(ev.timestamp) }),
          ),
          el(
            'dl',
            { className: 'consent-details pd-ag-ev-hashes' },
            el(
              'div',
              { className: 'detail-row' },
              el('dt', { text: 'prev_hash' }),
              el('dd', { className: 'mono digest-value', text: ev.prev_hash || 'genesis' }),
            ),
            el(
              'div',
              { className: 'detail-row' },
              el('dt', { text: 'event_hash' }),
              el('dd', { className: 'mono digest-value', text: ev.event_hash || '—' }),
            ),
          ),
          el('pre', {
            className: 'pd-pre pd-ag-ev-json mono',
            text: safeJsonPretty(ev.kind),
          }),
        ),
      );
    } else if (!evidenceState.loading) {
      bodyNodes.push(
        el('p', {
          className: 'pd-info',
          text: tr('当前对话尚未产生持久化事件。发送第一条消息后即可逐步回放哈希链。', 'No persisted events in this thread yet. Send a message to inspect the hash chain.'),
        }),
      );
    }

    // V4.0 Charter Honesty Notices (Mandatory)
    bodyNodes.push(
      el(
        'div',
        { className: 'pd-ag-charter-box' },
        el('strong', {
          text: tr('V4.0 宪章诚实性声明（不可省略）', 'V4.0 Charter Honesty Notices'),
        }),
        el(
          'ul',
          { className: 'pd-ag-charter-list' },
          el('li', {
            text: tr(
              '成本未知：本机推理无云端 API 计费，但设备折旧、电费与人工复核时间成本始终保持未知（Charter §3.3）。',
              'Cost Unknown: Local inference incurs no cloud API fee, while hardware, power, and operator review costs remain unknown (Charter §3.3).',
            ),
          }),
          el('li', {
            text: tr(
              '自记账本 ≠ 外部实收：内部 OPC 账本仅作自记经营记录，不等同权威外部实收凭证（C04/C12 · Charter §3.4）。',
              'Self-Recorded Ledger ≠ Verified External Revenue: Internal OPC cashflow entries are self-recorded and not external verified receipts (C04/C12 · Charter §3.4).',
            ),
          }),
          el('li', {
            text: tr(
              '工程运行回执 ≠ Track B 人工签收：本回执仅验证工程执行与哈希链完整性，不构成外部商业或 Track B 人工签收（Charter §4）。',
              'Engineering Run Receipt ≠ Track B Human Sign-Off: This receipt verifies execution integrity only and does not constitute Track B human/commercial sign-off (Charter §4).',
            ),
          }),
        ),
      ),
    );

    const footer = el(
      'div',
      { className: 'dialog-actions' },
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        disabled: evidenceState.loading || !activeThread?.id,
        text: tr('重新校验回放', 'Re-run Replay'),
        onClick: () => {
          if (activeThread?.id) refreshEvidenceData(activeThread.id, generation);
        },
      }),
      el('button', {
        type: 'button',
        className: 'btn btn-primary btn-sm',
        disabled: evidenceState.downloading || !activeThread?.id,
        text: evidenceState.downloading
          ? tr('正在导出…', 'Downloading…')
          : tr('导出 JSON 证据回执', 'Download Receipt JSON'),
        onClick: () => downloadEvidenceReceipt(),
      }),
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        text: tr('关闭', 'Close'),
        onClick: () => evidenceDialog.close(),
      }),
    );

    replaceNodes(
      evidenceDialog,
      el('div', { className: 'dialog-shell pd-ag-ev-shell' }, header, ...bodyNodes, footer),
    );
  }

  // --------------------------------------------------------------------------
  // Stream Feed Item Builders
  // --------------------------------------------------------------------------

  function buildToolCallCard({
    callId,
    toolName,
    riskTier,
    argumentsVal,
    argsDigest,
    pending,
    ok,
    summary,
    resultDigest,
    itemCount,
    statusLabelOverride = '',
  }) {
    const risk = formatRiskBadge(riskTier);
    const toolMeta = getToolDisplayMeta(toolName, lang());
    const statusText = statusLabelOverride
      ? statusLabelOverride
      : pending
        ? tr('调用中…', 'Running…')
        : ok === false
          ? tr('调用失败', 'Failed')
          : typeof itemCount === 'number'
            ? tr(`→ ${itemCount} 项`, `→ ${itemCount} item(s)`)
            : tr('→ 已完成', '→ Done');

    const digestPreview = resultDigest
      ? `sha256:${shortHash(resultDigest, 10)}`
      : argsDigest
        ? `sha256:${shortHash(argsDigest, 10)}`
        : '';

    const rawToolCode = toolName || toolMeta.key;
    const summaryEl = el(
      'summary',
      { className: 'pd-ag-tool-summary' },
      el('span', { className: 'pd-ag-tool-icon', 'aria-hidden': 'true', text: toolMeta.icon }),
      el('span', { className: `pd-ag-risk-pill is-${risk.tone}`, text: risk.text }),
      el('span', { className: 'pd-ag-tool-sep', 'aria-hidden': 'true', text: '·' }),
      el('span', { className: 'pd-ag-tool-label', text: toolMeta.label }),
      rawToolCode && rawToolCode !== toolMeta.label
        ? el('span', { className: 'pd-ag-tool-name mono', text: rawToolCode })
        : null,
      el('span', {
        className: `pd-ag-tool-count pd-tabular${pending ? ' is-running' : ok === false ? ' is-err' : ''}`,
        text: statusText,
      }),
      digestPreview
        ? el('span', { className: 'pd-ag-tool-digest mono', text: digestPreview })
        : null,
    );

    const detailsBody = el(
      'div',
      { className: 'pd-ag-tool-body' },
      summary
        ? el('p', { className: 'pd-ag-tool-result-summary', text: summary })
        : null,
      el(
        'div',
        { className: 'pd-ag-tool-meta-grid' },
        el(
          'div',
          { className: 'pd-ag-tool-meta-block' },
          el('span', { className: 'pd-ag-micro-label', text: tr('调用参数', 'Arguments') }),
          el('pre', { className: 'pd-pre pd-ag-mini-pre mono', text: safeJsonPretty(argumentsVal) }),
        ),
        el(
          'div',
          { className: 'pd-ag-tool-meta-block' },
          el('span', { className: 'pd-ag-micro-label', text: tr('防篡改摘要 (SHA-256)', 'Tamper-Evident Digests') }),
          el('p', { className: 'mono pd-ag-digest-line', text: `call_id: ${callId || '—'}` }),
          argsDigest
            ? el('p', { className: 'mono pd-ag-digest-line', text: `args_digest: ${argsDigest}` })
            : null,
          resultDigest
            ? el('p', { className: 'mono pd-ag-digest-line', text: `result_digest: ${resultDigest}` })
            : null,
        ),
      ),
    );

    return el(
      'details',
      {
        className: `pd-ag-tool-card${pending ? ' is-pending' : ''}${ok === false ? ' is-error' : ''}`,
      },
      summaryEl,
      detailsBody,
    );
  }

  function buildConsentCard(challenge, pendingAction, threadId) {
    const actionId = challenge.action_id || pendingAction?.id || '';
    const status = pendingAction?.status || challenge.status || 'pending';
    const risk = formatRiskBadge(challenge.risk_tier || pendingAction?.risk_tier || 'L2');
    const title = challenge.title || pendingAction?.summary || tr('待审批动作', 'Proposed Action');
    const detailText =
      describeActionPayload(challenge.action || pendingAction) ||
      challenge.summary ||
      '';
    const receiptRef = pendingAction?.receipt_ref || challenge.receipt_ref || null;
    const errorMsg = pendingAction?.error || challenge.error || null;
    const noteText = challenge.note || null;
    const isDeciding = decidingActions.has(actionId);

    let statusBadge;
    if (status === 'approved') {
      statusBadge = el('span', {
        className: 'pd-tag green',
        text: tr('✓ 已批准并执行', '✓ Approved & Executed'),
      });
    } else if (status === 'rejected') {
      statusBadge = el('span', {
        className: 'pd-tag',
        text: tr('✕ 已拒绝', '✕ Rejected'),
      });
    } else if (status === 'failed') {
      statusBadge = el('span', {
        className: 'pd-tag danger',
        text: tr('! 执行失败', '! Execution Failed'),
      });
    } else {
      statusBadge = el('span', {
        className: 'pd-tag amber',
        text: tr('等待人工审批', 'Awaiting Owner Approval'),
      });
    }

    let actionControls = null;
    if (status === 'pending' && actionId && threadId) {
      const noteId = `${uid}-note-${actionId.slice(0, 8)}`;
      const noteInput = el('input', {
        id: noteId,
        type: 'text',
        className: 'pd-ag-consent-note',
        maxlength: '240',
        disabled: isDeciding,
        value: decisionNotes.get(actionId) || '',
        placeholder: tr('审批备注（可选）…', 'Decision note (optional)…'),
        'aria-label': tr('审批备注（可选）', 'Decision note (optional)'),
        onInput: (e) => {
          decisionNotes.set(actionId, e.target.value);
        },
      });

      const approveBtn = el('button', {
        type: 'button',
        className: 'btn btn-primary btn-sm',
        disabled: isDeciding,
        text: isDeciding
          ? tr('正在执行…', 'Executing…')
          : tr('✓ 批准并执行', '✓ Approve & Execute'),
        onClick: () => decideConsent(threadId, actionId, 'approve'),
      });

      const rejectBtn = el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        disabled: isDeciding,
        text: tr('✕ 拒绝', '✕ Reject'),
        onClick: () => decideConsent(threadId, actionId, 'reject'),
      });

      actionControls = el(
        'div',
        { className: 'pd-ag-consent-controls' },
        noteInput,
        el('div', { className: 'pd-row' }, approveBtn, rejectBtn),
      );
    }

    return el(
      'div',
      {
        className: `pd-ag-consent-card is-${status}`,
        role: 'group',
        'aria-label': tr(`待审批动作：${title}`, `Consent challenge: ${title}`),
      },
      el(
        'div',
        { className: 'pd-row pd-split' },
        el(
          'div',
          { className: 'pd-row' },
          el('span', { className: `pd-ag-risk-pill is-${risk.tone}`, text: risk.text }),
          statusBadge,
        ),
        actionId
          ? el('span', { className: 'pd-code pd-ag-micro-id', text: shortHash(actionId, 8) })
          : null,
      ),
      el('strong', { className: 'pd-ag-consent-title', text: title }),
      detailText ? el('p', { className: 'pd-info pd-ag-consent-detail', text: detailText }) : null,
      noteText
        ? el('p', {
            className: 'pd-info',
            text: tr(`审批备注：${noteText}`, `Note: ${noteText}`),
          })
        : null,
      receiptRef
        ? el('span', {
            className: 'pd-code pd-ag-digest-line',
            text: tr(`执行回执：${receiptRef}`, `Receipt: ${receiptRef}`),
          })
        : null,
      errorMsg ? el('p', { className: 'pd-error', text: errorMsg }) : null,
      actionControls,
    );
  }

  function buildGoalCheckBadge(gc) {
    const passed = Boolean(gc.passed);
    const gk = gc.goal_key;
    const keyLabel = gk ? `${shortHash(gk.id, 8)} v${gk.version ?? gk.revision ?? 1}` : 'G0–G5';
    return el(
      'div',
      { className: `pd-ag-goal-badge ${passed ? 'is-pass' : 'is-fail'}` },
      el('span', {
        className: `pd-tag ${passed ? 'green' : 'danger'}`,
        text: passed
          ? tr(`目标治理 ✓ · ${keyLabel}`, `Goal Check ✓ · ${keyLabel}`)
          : tr(`目标治理 ! · ${keyLabel}`, `Goal Check ! · ${keyLabel}`),
      }),
      gc.trust_state
        ? el('span', { className: 'pd-tag', text: String(gc.trust_state) })
        : null,
      gc.detail ? el('span', { className: 'pd-ag-goal-detail', text: gc.detail }) : null,
    );
  }

  function buildAssistantBubble({
    content,
    providerLabel,
    model,
    followProviderDefaults,
    promptTokens,
    completionTokens,
    costStatus,
    fallbackDeterministic = false,
    timestamp = null,
    streaming = false,
    aborted = false,
  }) {
    const badgeText = formatProviderBadge(providerLabel, model, fallbackDeterministic);
    const badgeTone = fallbackDeterministic
      ? 'amber'
      : /api|openai|deepseek|dashscope|openrouter|外部/i.test(badgeText)
        ? 'blue'
        : 'green';

    const contentNode = el('div', {
      className: `pd-ag-msg-body pd-ag-md-body${streaming ? ' is-streaming' : ''}`,
    });
    renderMarkdownInto(contentNode, content, { streaming });
    if (streaming) {
      liveDeltaEl = contentNode;
    }

    const tokenText =
      typeof promptTokens === 'number' || typeof completionTokens === 'number'
        ? `${promptTokens ?? 0}→${completionTokens ?? 0} tok`
        : null;

    return el(
      'article',
      { className: `pd-ag-bubble is-assistant${streaming ? ' is-live' : ''}` },
      el(
        'header',
        { className: 'pd-ag-bubble-head' },
        el(
          'div',
          { className: 'pd-row' },
          el('span', { className: `pd-tag ${badgeTone}`, text: badgeText }),
          followProviderDefaults
            ? el('span', {
                className: 'pd-tag',
                text: tr('遵循默认参数', 'Provider Defaults'),
              })
            : el('span', {
                className: 'pd-tag blue',
                text: tr('自定义参数', 'Custom Params'),
              }),
          tokenText
            ? el('span', { className: 'pd-tag pd-tabular', text: tokenText })
            : null,
          streaming
            ? el('span', { className: 'pd-tag blue', text: tr('流式输出中…', 'Streaming…') })
            : null,
          aborted
            ? el('span', { className: 'pd-tag amber', text: tr('已停止生成', 'Stopped') })
            : null,
        ),
        timestamp ? el('span', { className: 'pd-ag-time', text: formatTime(timestamp) }) : null,
      ),
      contentNode,
      el(
        'footer',
        { className: 'pd-ag-bubble-foot' },
        el('span', { text: costStatusNotice(costStatus, providerLabel) }),
      ),
    );
  }

  function buildUserBubble(text, timestamp, contextDigest) {
    return el(
      'article',
      { className: 'pd-ag-bubble is-user' },
      el(
        'header',
        { className: 'pd-ag-bubble-head' },
        el('strong', { className: 'pd-ag-role-label', text: tr('我（所有者）', 'You (Owner)') }),
        el(
          'div',
          { className: 'pd-row' },
          contextDigest
            ? el('span', {
                className: 'pd-code pd-ag-micro-id',
                text: `ctx:${shortHash(contextDigest, 8)}`,
              })
            : null,
          timestamp ? el('span', { className: 'pd-ag-time', text: formatTime(timestamp) }) : null,
        ),
      ),
      el('div', { className: 'pd-ag-msg-body', text: text || '' }),
    );
  }

  function renderPersistedEvents(thread) {
    const events = Array.isArray(thread?.events) ? thread.events : [];
    const nodes = [];

    // Pre-index tool results & consent challenges by call_id & latest consent status by action_id.
    const toolResultByCallId = new Map();
    const consentByCallId = new Map();
    const latestConsentByActionId = new Map();
    for (const ev of events) {
      const k = ev?.kind;
      if (!k) continue;
      if (k.type === 'tool_result' && k.call_id) {
        toolResultByCallId.set(k.call_id, k);
      } else if (k.type === 'consent_challenge') {
        if (k.call_id && !consentByCallId.has(k.call_id)) {
          consentByCallId.set(k.call_id, k);
        }
        if (k.action_id) {
          latestConsentByActionId.set(k.action_id, k);
        }
      }
    }

    const pendingByActionId = new Map();
    for (const pa of pendingActions) {
      if (pa?.id) pendingByActionId.set(pa.id, pa);
    }

    const renderedToolResults = new Set();
    const renderedConsentIds = new Set();

    for (const ev of events) {
      const k = ev?.kind;
      if (!k) continue;

      if (k.type === 'user_message') {
        nodes.push(buildUserBubble(k.text, ev.timestamp, k.context_digest));
        continue;
      }

      if (k.type === 'goal_check') {
        nodes.push(buildGoalCheckBadge(k));
        continue;
      }

      if (k.type === 'tool_call_requested') {
        const res = k.call_id ? toolResultByCallId.get(k.call_id) : null;
        const stagedConsent = !res && k.call_id ? consentByCallId.get(k.call_id) : null;
        if (res && k.call_id) renderedToolResults.add(k.call_id);
        nodes.push(
          buildToolCallCard({
            callId: k.call_id,
            toolName: k.tool_name,
            riskTier: res?.risk_tier || stagedConsent?.risk_tier || k.risk_tier,
            argumentsVal: k.arguments,
            argsDigest: k.args_digest,
            pending: !res && !stagedConsent,
            ok: res ? Boolean(res.ok) : stagedConsent ? true : null,
            summary: res?.summary || (stagedConsent ? stagedConsent.title || stagedConsent.summary || tr('已提交人工审批提案', 'Staged for human approval') : ''),
            resultDigest: res?.result_digest || '',
            itemCount: res ? res.item_count : null,
            statusLabelOverride: stagedConsent ? tr('→ 已提交审批', '→ Staged') : '',
          }),
        );
        continue;
      }

      if (k.type === 'tool_result') {
        if (k.call_id && renderedToolResults.has(k.call_id)) continue;
        nodes.push(
          buildToolCallCard({
            callId: k.call_id,
            toolName: k.tool_name,
            riskTier: k.risk_tier,
            argumentsVal: {},
            argsDigest: '',
            pending: false,
            ok: Boolean(k.ok),
            summary: k.summary,
            resultDigest: k.result_digest,
            itemCount: k.item_count,
          }),
        );
        continue;
      }

      if (k.type === 'consent_challenge') {
        const aid = k.action_id || ev.id;
        if (renderedConsentIds.has(aid)) continue;
        renderedConsentIds.add(aid);
        const latest = latestConsentByActionId.get(k.action_id) || k;
        const pa = pendingByActionId.get(k.action_id) || null;
        nodes.push(buildConsentCard(latest, pa, thread.id));
        continue;
      }

      if (k.type === 'assistant_reply') {
        nodes.push(
          buildAssistantBubble({
            content: k.content,
            providerLabel: k.provider_label,
            model: k.model,
            followProviderDefaults: Boolean(k.follow_provider_defaults),
            promptTokens: k.prompt_tokens,
            completionTokens: k.completion_tokens,
            costStatus: k.cost_status,
            fallbackDeterministic:
              String(k.cost_status || '').includes('fallback') ||
              String(k.provider_label || '').toLowerCase().includes('offline'),
            timestamp: ev.timestamp,
          }),
        );
        continue;
      }

      if (k.type === 'turn_completed') {
        const turnIdx = k.turn_index ?? 0;
        const toolUsed = k.tool_calls_used ?? 0;
        const latMs = k.latency_ms ?? '—';
        nodes.push(
          el(
            'div',
            { className: 'pd-ag-turn-divider pd-tabular' },
            el('span', {
              text: tr(
                `第 ${turnIdx} 轮完成 · 工具 ${toolUsed} 次 · ${latMs} ms`,
                `Turn ${turnIdx} complete · ${toolUsed} tool call(s) · ${latMs} ms`,
              ),
            }),
            k.fallback_deterministic
              ? el('span', {
                  className: 'pd-tag amber',
                  text: tr('离线确定性回退', 'Offline Fallback'),
                })
              : null,
          ),
        );
      }
    }

    return nodes;
  }

  function renderLiveStreamNodes() {
    if (!liveStream) return [];
    const nodes = [];

    nodes.push(buildUserBubble(liveStream.userText, liveStream.startedAt, ''));

    for (const gc of liveStream.goalChecks) {
      nodes.push(buildGoalCheckBadge(gc));
    }

    for (const tc of liveStream.toolCalls) {
      nodes.push(
        buildToolCallCard({
          callId: tc.call_id,
          toolName: tc.tool_name,
          riskTier: tc.risk_tier,
          argumentsVal: tc.arguments,
          argsDigest: tc.args_digest,
          pending: tc.pending,
          ok: tc.ok,
          summary: tc.summary,
          resultDigest: tc.result_digest,
          itemCount: tc.item_count,
          statusLabelOverride: tc.staged ? tr('→ 已提交审批', '→ Staged') : '',
        }),
      );
    }

    if (liveStream.replyText || liveStream.streaming || liveStream.aborted) {
      nodes.push(
        buildAssistantBubble({
          content: liveStream.replyText,
          providerLabel: liveStream.providerLabel,
          model: liveStream.model,
          followProviderDefaults: liveStream.followProviderDefaults,
          costStatus:
            liveStream.turnEnd?.cost_status ||
            (liveStream.turnEnd?.fallback_deterministic
              ? 'offline_deterministic'
              : 'unknown_local_power_hardware'),
          fallbackDeterministic: Boolean(liveStream.turnEnd?.fallback_deterministic),
          streaming: liveStream.streaming,
          aborted: liveStream.aborted,
        }),
      );
    }

    const persistedConsentIds = new Set();
    if (Array.isArray(activeThread?.events)) {
      for (const ev of activeThread.events) {
        if (ev?.kind?.type === 'consent_challenge' && ev.kind.action_id) {
          persistedConsentIds.add(ev.kind.action_id);
        }
      }
    }
    for (const consent of liveStream.consents) {
      if (consent.action_id && persistedConsentIds.has(consent.action_id)) continue;
      nodes.push(buildConsentCard(consent, null, liveStream.threadId));
    }

    if (liveStream.error) {
      nodes.push(
        el('div', {
          className: 'pd-error',
          role: 'alert',
          text: liveStream.error,
        }),
      );
    }

    return nodes;
  }

  // --------------------------------------------------------------------------
  // Header Bar, New Thread Form, Feed & Composer Rendering
  // --------------------------------------------------------------------------

  function renderNewThreadForm() {
    const goals = availableGoals();
    const titleId = `${uid}-new-title`;
    const goalId = `${uid}-new-goal`;
    const turnsId = `${uid}-new-turns`;
    const toolsId = `${uid}-new-tools`;

    const goalOptions = [
      el('option', {
        value: '',
        selected: newFormDraft.goalKey === '',
        text: tr('不绑定目标（自由对话）', 'No goal binding (free conversation)'),
      }),
      ...goals.map((g) => {
        const val = `${g.id}::${g.version ?? g.revision ?? 1}`;
        const purpose = String(g.purpose || '');
        const snippet = purpose.length > 38 ? `${purpose.slice(0, 38)}…` : purpose;
        const prefix = g.levelLabel || g.level || 'Goal';
        return el('option', {
          value: val,
          selected: newFormDraft.goalKey === val,
          text: `${prefix} · ${snippet} (v${g.version ?? g.revision ?? 1})`,
        });
      }),
    ];

    const formEl = el(
      'form',
      {
        className: 'pd-ag-new-form',
        'aria-label': tr('新建多轮对话线程', 'Create new agent thread'),
        onSubmit: async (e) => {
          e.preventDefault();
          if (creatingThread) return;
          await createNewThread({
            title: newFormDraft.title,
            goalKey: parseGoalSelection(newFormDraft.goalKey),
            maxTurns: Number(newFormDraft.maxTurns) || 24,
            maxToolCalls: Number(newFormDraft.maxToolCalls) || 24,
          });
        },
      },
      el(
        'div',
        { className: 'pd-ag-new-grid' },
        el(
          'div',
          { className: 'pd-field' },
          el('label', { htmlFor: titleId, text: tr('对话标题（可选）', 'Thread Title (optional)') }),
          el('input', {
            id: titleId,
            type: 'text',
            maxlength: '180',
            value: newFormDraft.title,
            placeholder: tr('例如：今日 OPC 客户跟进梳理', 'e.g., Daily OPC follow-up review'),
            onInput: (e) => {
              newFormDraft.title = e.target.value;
            },
          }),
        ),
        el(
          'div',
          { className: 'pd-field' },
          el('label', {
            htmlFor: goalId,
            text: tr('绑定 G0–G5 目标（可选）', 'Bind G0–G5 Goal (optional)'),
          }),
          el(
            'select',
            {
              id: goalId,
              onChange: (e) => {
                newFormDraft.goalKey = e.target.value;
              },
            },
            ...goalOptions,
          ),
        ),
        el(
          'div',
          { className: 'pd-field' },
          el('label', { htmlFor: turnsId, text: tr('最大回合数', 'Max Turns') }),
          el(
            'select',
            {
              id: turnsId,
              onChange: (e) => {
                newFormDraft.maxTurns = e.target.value;
              },
            },
            ...['8', '16', '24', '48', '100'].map((n) =>
              el('option', {
                value: n,
                selected: String(newFormDraft.maxTurns) === n,
                text: tr(`${n} 回合`, `${n} turns`),
              }),
            ),
          ),
        ),
        el(
          'div',
          { className: 'pd-field' },
          el('label', { htmlFor: toolsId, text: tr('工具调用预算', 'Tool Call Budget') }),
          el(
            'select',
            {
              id: toolsId,
              onChange: (e) => {
                newFormDraft.maxToolCalls = e.target.value;
              },
            },
            ...['12', '24', '48', '80', '120'].map((n) =>
              el('option', {
                value: n,
                selected: String(newFormDraft.maxToolCalls) === n,
                text: tr(`${n} 次 L0 工具`, `${n} L0 calls`),
              }),
            ),
          ),
        ),
      ),
      el(
        'div',
        { className: 'pd-row pd-split' },
        el('span', {
          className: 'pd-info',
          text: tr(
            '预算硬上限在服务端强制执行；所有 L1/L2 写操作需在流中显式审批。',
            'Budget ceilings are server-enforced; all L1/L2 mutations require inline approval.',
          ),
        }),
        el(
          'div',
          { className: 'pd-row' },
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-sm',
            disabled: creatingThread,
            text: tr('取消', 'Cancel'),
            onClick: () => {
              showNewForm = false;
              render();
            },
          }),
          el('button', {
            type: 'submit',
            className: 'btn btn-primary btn-sm',
            disabled: creatingThread,
            text: creatingThread ? tr('创建中…', 'Creating…') : tr('创建对话', 'Create Thread'),
          }),
        ),
      ),
    );

    return formEl;
  }

  // --------------------------------------------------------------------------
  // Thread Lifecycle Actions (PATCH rename / status, DELETE with dialog guard)
  // --------------------------------------------------------------------------

  async function patchActiveThread(patchBody) {
    if (!activeThread?.id || mutatingThread) return null;
    const threadId = activeThread.id;
    const token = generation;
    mutatingThread = true;
    statusError = '';
    render();
    try {
      const res = await api(`/api/personal/agent/threads/${encodeURIComponent(threadId)}`, {
        method: 'PATCH',
        body: patchBody,
      });
      if (token !== generation) return null;
      const updated = res?.thread || res;
      if (updated && updated.id) {
        activeThread = { ...activeThread, ...updated };
        upsertThreadSummaryFromThread(activeThread, chainValid);
      }
      renamingThread = false;
      renameDraft = '';
      mutatingThread = false;
      if (patchBody.title !== undefined) {
        notify?.(tr('已重命名对话线程。', 'Thread renamed.'), 'ok');
        announce(tr(`已重命名对话为「${activeThread.title}」`, `Renamed thread to "${activeThread.title}"`));
      } else if (patchBody.status === 'completed') {
        notify?.(tr('已标记对话为已完成。', 'Thread marked completed.'), 'ok');
        announce(tr('对话已标记为已完成。', 'Thread marked completed.'));
      } else if (patchBody.status === 'active') {
        notify?.(tr('已重新打开对话。', 'Thread reopened.'), 'ok');
        announce(tr('对话已恢复进行中。', 'Thread set to active.'));
      }
      render();
      return activeThread;
    } catch (err) {
      if (token !== generation) return null;
      mutatingThread = false;
      const status = Number(err?.status || err?.statusCode || 0);
      const rawMsg = String(err?.message || '');
      if (status === 409 || /409|conflict|pending|consent|busy/i.test(rawMsg)) {
        statusError = tr(
          '当前线程存在待审批动作或正在执行，无法完成此状态变更。请先处理审批卡。',
          'Cannot update thread while pending consents exist or a turn is running. Resolve approvals first.',
        );
      } else {
        statusError = rawMsg || tr('更新对话线程失败。', 'Failed to update thread.');
      }
      notify?.(statusError, 'danger');
      announce(statusError);
      render();
      return null;
    }
  }

  function openDeleteThreadDialog() {
    if (!activeThread?.id) return;
    ensureDialogMounted(deleteDialog);
    const pendingCount = pendingActions.filter((a) => a.status === 'pending').length;
    deleteState = {
      open: true,
      deleting: false,
      error: '',
      threadId: activeThread.id,
      threadTitle: activeThread.title || activeThread.id,
      pendingCount,
    };
    renderDeleteDialog();
    deleteDialog.returnValue = '';
    if (!deleteDialog.open) {
      if (typeof deleteDialog.showModal === 'function') deleteDialog.showModal();
      else deleteDialog.open = true;
    }
  }

  async function confirmDeleteThread() {
    if (!deleteState.threadId || deleteState.deleting) return;
    const targetId = deleteState.threadId;
    const token = generation;
    deleteState.deleting = true;
    deleteState.error = '';
    renderDeleteDialog();
    try {
      await api(`/api/personal/agent/threads/${encodeURIComponent(targetId)}`, {
        method: 'DELETE',
      });
      if (token !== generation) return;
      threads = threads.filter((t) => t.id !== targetId);
      if (selectedThreadId === targetId) {
        selectedThreadId = threads[0]?.id || null;
        activeThread = null;
        pendingActions = [];
        liveStream = null;
      }
      deleteState.deleting = false;
      deleteState.open = false;
      if (deleteDialog.open) deleteDialog.close();
      notify?.(tr('已删除对话线程。', 'Thread deleted.'), 'ok');
      announce(tr('对话线程已删除。', 'Thread deleted.'));
      if (selectedThreadId) {
        await loadThreadDetail(selectedThreadId, { silent: false });
      } else {
        render();
      }
    } catch (err) {
      if (token !== generation) return;
      deleteState.deleting = false;
      const status = Number(err?.status || err?.statusCode || 0);
      const rawMsg = String(err?.message || '');
      if (status === 409 || /409|conflict|pending|consent|busy/i.test(rawMsg)) {
        deleteState.error = tr(
          '无法删除：该对话仍存在未决的 L1/L2 审批提案（HTTP 409）。请先批准或拒绝后再删除。',
          'Cannot delete: unresolved pending consents remain on this thread (HTTP 409). Approve or reject them first.',
        );
      } else {
        deleteState.error = rawMsg || tr('删除对话线程失败。', 'Failed to delete thread.');
      }
      renderDeleteDialog();
    }
  }

  function renderDeleteDialog() {
    const cancelBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm',
      autofocus: true,
      disabled: deleteState.deleting,
      text: tr('取消', 'Cancel'),
      onClick: () => deleteDialog.close(),
    });
    const confirmBtn = el('button', {
      type: 'button',
      className: 'btn btn-danger-outline btn-sm',
      disabled: deleteState.deleting,
      text: deleteState.deleting ? tr('删除中…', 'Deleting…') : tr('确认删除对话', 'Delete Thread'),
      onClick: () => confirmDeleteThread(),
    });

    replaceNodes(
      deleteDialog,
      el(
        'div',
        { className: 'dialog-shell pd-ag-del-shell' },
        el(
          'header',
          { className: 'dialog-header' },
          el('h1', {
            id: `${uid}-delete-title`,
            text: tr('删除对话线程？', 'Delete agent thread?'),
          }),
          el('p', {
            className: 'dialog-summary',
            text: tr(
              `将永久移除「${deleteState.threadTitle}」及其本地 SHA-256 事件记录。`,
              `This permanently removes "${deleteState.threadTitle}" and its local SHA-256 event log.`,
            ),
          }),
        ),
        deleteState.pendingCount > 0
          ? el('p', {
              className: 'pd-warning',
              text: tr(
                `注意：当前检测到 ${deleteState.pendingCount} 项待审批提案；服务端会拦截删除并返回 409，请先处理审批。`,
                `Warning: ${deleteState.pendingCount} pending consent(s) detected. The server rejects deletion with 409 until resolved.`,
              ),
            })
          : null,
        deleteState.error
          ? el('p', { className: 'pd-error', role: 'alert', text: deleteState.error })
          : null,
        el('div', { className: 'dialog-actions' }, cancelBtn, confirmBtn),
      ),
    );
  }

  // --------------------------------------------------------------------------
  // V4.0 Self-Use Pilot Readiness & Evidence Pack Panel & Modal
  // --------------------------------------------------------------------------

  function extractPilotMetrics(pack) {
    const p = pack && typeof pack === 'object' ? pack : {};
    const signoffCount =
      typeof p.track_b_signoff_count === 'number' ? p.track_b_signoff_count : 0;
    const totalNodes =
      typeof p.track_b_total_nodes === 'number' ? p.track_b_total_nodes : 217;
    const blockingGates = Array.isArray(p.blocking_gates) && p.blocking_gates.length > 0
      ? p.blocking_gates.map((g) => String(g))
      : ['G40-H1 / W164 / C01', 'G40-H2 / W165 / C03'];

    const goalsObj = p.goals;
    let goalsTotal = 0;
    let goalsApproved = 0;
    if (Array.isArray(goalsObj)) {
      goalsTotal = goalsObj.length;
      goalsApproved = goalsObj.filter(
        (g) => g?.status === 'approved' || g?.approved === true || g?.trust_state === 'owner_approved',
      ).length;
    } else if (goalsObj && typeof goalsObj === 'object') {
      goalsTotal = Number(goalsObj.total ?? goalsObj.count ?? goalsObj.declared ?? 0) || 0;
      goalsApproved = Number(goalsObj.approved ?? goalsObj.confirmed ?? 0) || 0;
    }

    const roundsObj = p.rounds;
    let roundsTotal = 0;
    let roundsGoverned = 0;
    if (Array.isArray(roundsObj)) {
      roundsTotal = roundsObj.length;
      roundsGoverned = roundsObj.filter(
        (r) => r?.governed === true || r?.status === 'settled' || r?.status === 'verified',
      ).length;
    } else if (roundsObj && typeof roundsObj === 'object') {
      roundsTotal = Number(roundsObj.total ?? roundsObj.count ?? 0) || 0;
      roundsGoverned = Number(roundsObj.governed ?? roundsObj.accounted ?? roundsTotal) || 0;
    }

    const threadsObj = p.threads;
    let threadsTotal = 0;
    let validChains = 0;
    let allChainsValid = true;
    if (Array.isArray(threadsObj)) {
      threadsTotal = threadsObj.length;
      validChains = threadsObj.filter((t) => t?.chain_valid !== false).length;
      allChainsValid = validChains === threadsTotal;
    } else if (threadsObj && typeof threadsObj === 'object') {
      threadsTotal = Number(threadsObj.total ?? threadsObj.count ?? 0) || 0;
      validChains = Number(threadsObj.valid_chains ?? threadsObj.intact_count ?? threadsTotal) || 0;
      allChainsValid =
        typeof threadsObj.all_chains_valid === 'boolean'
          ? threadsObj.all_chains_valid
          : validChains === threadsTotal;
    }

    const anchor = p.authority_anchor && typeof p.authority_anchor === 'object'
      ? p.authority_anchor
      : {};
    const anchorActive = Boolean(anchor.active || anchor.authority_anchor_active);
    const anchorDetached = Boolean(anchor.detached ?? anchorActive);
    const anchorHead = anchor.head || anchor.anchor_head || null;
    const anchorEntries = Number(anchor.entries ?? anchor.entry_count ?? 0) || 0;

    return {
      packDigest: typeof p.pack_digest === 'string' && p.pack_digest ? p.pack_digest : '',
      signoffCount,
      totalNodes,
      blockingGates,
      goalsTotal,
      goalsApproved,
      roundsTotal,
      roundsGoverned,
      threadsTotal,
      validChains,
      allChainsValid,
      anchorActive,
      anchorDetached,
      anchorHead,
      anchorEntries,
      costNotice:
        p.cost_honesty_notice ||
        tr(
          '本机推理无云端 API 计费，但硬件折旧、电费与人工复核成本保持未知（Charter §3.3）。',
          'Local inference incurs no cloud API fee; hardware, power, and operator review costs remain unknown (Charter §3.3).',
        ),
      ledgerNotice:
        p.ledger_honesty_notice ||
        tr(
          '内部 OPC 账本仅作自记经营记录，不等同权威外部实收凭证（C04/C12）。',
          'Internal OPC cashflow entries are self-recorded and do not equal verified external revenue receipts (C04/C12).',
        ),
      humanSignoffStatus:
        p.human_signoff_status || 'unverified_engineering_evidence_pack_not_track_b_signoff',
    };
  }

  async function fetchPilotEvidencePack() {
    const token = generation;
    pilotState.loading = true;
    pilotState.error = '';
    if (pilotState.open) renderPilotDialog();
    render();
    try {
      const data = await api('/api/personal/pilot/evidence-pack');
      if (token !== generation) return null;
      pilotState.pack = data?.pack || data;
      pilotState.loading = false;
      if (pilotState.open) renderPilotDialog();
      render();
      return pilotState.pack;
    } catch (err) {
      if (token !== generation) return null;
      pilotState.loading = false;
      pilotState.error =
        err?.message || tr('读取 V4.0 试点证据包失败。', 'Failed to load V4.0 pilot evidence pack.');
      if (pilotState.open) renderPilotDialog();
      render();
      return null;
    }
  }

  async function downloadPilotEvidencePack() {
    if (pilotState.downloading) return;
    pilotState.downloading = true;
    if (pilotState.open) renderPilotDialog();
    try {
      const data = pilotState.pack
        ? pilotState.pack
        : await api('/api/personal/pilot/evidence-pack');
      const pack = data?.pack || data;
      pilotState.pack = pack;
      triggerJsonDownload(pack, 'workdeck-pilot-evidence-pack.json');
      notify?.(
        tr('已导出 V4.0 试点证据包 JSON（无密钥）。', 'Downloaded V4.0 pilot evidence pack JSON (zero secrets).'),
        'ok',
      );
    } catch (err) {
      const msg =
        err?.message || tr('导出试点证据包失败。', 'Failed to export pilot evidence pack.');
      pilotState.error = msg;
      notify?.(msg, 'danger');
    } finally {
      pilotState.downloading = false;
      if (pilotState.open) renderPilotDialog();
    }
  }

  async function openPilotEvidencePack() {
    ensureDialogMounted(pilotDialog);
    pilotState.open = true;
    renderPilotDialog();
    pilotDialog.returnValue = '';
    if (!pilotDialog.open) {
      if (typeof pilotDialog.showModal === 'function') pilotDialog.showModal();
      else pilotDialog.open = true;
    }
    await fetchPilotEvidencePack();
  }

  function renderPilotDialog() {
    const m = extractPilotMetrics(pilotState.pack);
    const closeBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-xs',
      'aria-label': tr('关闭', 'Close'),
      title: tr('关闭', 'Close'),
      text: '×',
      onClick: () => pilotDialog.close(),
    });

    const bodyNodes = [];

    if (pilotState.loading && !pilotState.pack) {
      bodyNodes.push(
        el('p', {
          className: 'pd-info',
          role: 'status',
          text: tr('正在聚合 G0–G5 目标、治理回合与线程哈希链状态…', 'Aggregating G0–G5 goals, governed rounds, and thread hash chains…'),
        }),
      );
    }

    if (pilotState.error) {
      bodyNodes.push(
        el('p', { className: 'pd-error', role: 'alert', text: pilotState.error }),
      );
    }

    bodyNodes.push(
      el(
        'div',
        { className: 'pd-pilot-honesty-banner' },
        el('span', {
          className: 'pd-ag-risk-pill is-l2 pd-tabular',
          text: `Track B ${m.signoffCount} / ${m.totalNodes}`,
        }),
        el('span', {
          className: 'pd-pilot-banner-text',
          text: tr(
            `诚实状态：仅工程运行证据包，非 Track B 人工签收（阻塞门禁：${m.blockingGates.join(' · ')}）`,
            `Engineering evidence pack only — NOT Track B human sign-off (pending gates: ${m.blockingGates.join(' · ')})`,
          ),
        }),
      ),
    );

    if (pilotState.pack) {
      bodyNodes.push(
        el(
          'div',
          { className: 'pd-ag-ev-kpis' },
          el(
            'div',
            { className: 'pd-ag-ev-kpi' },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('所有者 G0–G5 目标', 'Owner G0–G5 Goals') }),
            el('strong', {
              className: 'pd-ag-ev-kpi-val pd-tabular',
              text: tr(
                `${m.goalsApproved} 已批 / ${m.goalsTotal} 总计`,
                `${m.goalsApproved} approved / ${m.goalsTotal} total`,
              ),
            }),
          ),
          el(
            'div',
            { className: 'pd-ag-ev-kpi' },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('治理回合', 'Governed Rounds') }),
            el('strong', {
              className: 'pd-ag-ev-kpi-val pd-tabular',
              text: tr(
                `${m.roundsGoverned} / ${m.roundsTotal}`,
                `${m.roundsGoverned} / ${m.roundsTotal}`,
              ),
            }),
          ),
          el(
            'div',
            { className: `pd-ag-ev-kpi ${m.allChainsValid ? 'is-ok' : 'is-bad'}` },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('对话线程哈希链', 'Thread Hash Chains') }),
            el('strong', {
              className: 'pd-ag-ev-kpi-val pd-tabular',
              text: m.allChainsValid
                ? tr(`${m.validChains}/${m.threadsTotal} 完整 ✓`, `${m.validChains}/${m.threadsTotal} intact ✓`)
                : tr(`${m.validChains}/${m.threadsTotal} 异常 !`, `${m.validChains}/${m.threadsTotal} alert !`),
            }),
          ),
          el(
            'div',
            { className: 'pd-ag-ev-kpi' },
            el('span', { className: 'pd-ag-ev-kpi-label', text: tr('独立权威锚点', 'Detached Anchor') }),
            el('strong', {
              className: 'pd-ag-ev-kpi-val pd-tabular',
              text: m.anchorActive
                ? tr(`已启用 · ${m.anchorEntries} 条`, `Active · ${m.anchorEntries} entries`)
                : tr('未配置', 'Not configured'),
            }),
          ),
        ),
      );

      bodyNodes.push(
        el(
          'dl',
          { className: 'consent-details pd-ag-ev-meta' },
          m.packDigest
            ? el(
                'div',
                { className: 'detail-row' },
                el('dt', { text: tr('证据包 SHA-256', 'Pack Digest SHA-256') }),
                el('dd', { className: 'mono digest-value', text: m.packDigest }),
              )
            : null,
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('阻塞门禁', 'Blocking Gates') }),
            el('dd', { className: 'mono digest-value', text: m.blockingGates.join(', ') }),
          ),
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('锚点摘要', 'Anchor Head') }),
            el('dd', {
              className: 'mono digest-value',
              text: m.anchorActive
                ? `${m.anchorDetached ? 'detached' : 'local'} · ${m.anchorHead || 'genesis'}`
                : tr('未配置 --authority-dir', '--authority-dir not configured'),
            }),
          ),
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('签收状态', 'Sign-Off Status') }),
            el('dd', { className: 'mono digest-value', text: String(m.humanSignoffStatus) }),
          ),
          el(
            'div',
            { className: 'detail-row' },
            el('dt', { text: tr('密钥隔离', 'Secret Hygiene') }),
            el('dd', {
              text: tr(
                '不包含任何 API Key、会话令牌或私有密钥。',
                'Contains zero API keys, session tokens, or private keys.',
              ),
            }),
          ),
        ),
      );

      bodyNodes.push(
        el(
          'div',
          { className: 'pd-ag-charter-box' },
          el('strong', { text: tr('V4.0 宪章诚实性声明', 'V4.0 Charter Honesty Notices') }),
          el(
            'ul',
            { className: 'pd-ag-charter-list' },
            el('li', { text: String(m.costNotice) }),
            el('li', { text: String(m.ledgerNotice) }),
            el('li', {
              text: tr(
                'Track B 节点构成：158 + 32 + 14 + 13 = 217，当前人工签收保持 0 / 217。',
                'Track B accounting invariant: 158 + 32 + 14 + 13 = 217; human sign-off remains 0 / 217.',
              ),
            }),
          ),
        ),
      );
    }

    const footer = el(
      'div',
      { className: 'dialog-actions' },
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        disabled: pilotState.loading,
        text: tr('刷新状态', 'Refresh'),
        onClick: () => fetchPilotEvidencePack(),
      }),
      el('button', {
        type: 'button',
        className: 'btn btn-primary btn-sm',
        disabled: pilotState.downloading,
        text: pilotState.downloading
          ? tr('正在导出…', 'Downloading…')
          : tr('导出证据包 JSON', 'Download Pack JSON'),
        onClick: () => downloadPilotEvidencePack(),
      }),
      el('button', {
        type: 'button',
        className: 'btn btn-secondary btn-sm',
        text: tr('关闭', 'Close'),
        onClick: () => pilotDialog.close(),
      }),
    );

    replaceNodes(
      pilotDialog,
      el(
        'div',
        { className: 'dialog-shell pd-ag-ev-shell' },
        el(
          'header',
          { className: 'dialog-header pd-ag-ev-header' },
          el(
            'div',
            { className: 'pd-row pd-split pd-ag-ev-title-row' },
            el('h1', {
              id: `${uid}-pilot-title`,
              text: tr('V4.0 自用试点准备度与证据包', 'V4.0 Pilot Readiness & Evidence Pack'),
            }),
            closeBtn,
          ),
          el('p', {
            className: 'dialog-summary',
            text: tr(
              '汇总真实所有者 G0–G5 目标、治理回合、线程哈希链与独立锚点状态，供 G40-H1 / G40-H2 人工复核使用。',
              'Aggregates owner G0–G5 goals, governed rounds, thread hash chains, and detached anchor metadata for G40-H1 / G40-H2 review.',
            ),
          }),
        ),
        ...bodyNodes,
        footer,
      ),
    );
  }

  function renderPilotReadinessCard() {
    const m = extractPilotMetrics(pilotState.pack);
    const detailsEl = el(
      'details',
      {
        className: 'pd-ag-pilot-card',
        open: pilotCardOpen,
      },
      el(
        'summary',
        { className: 'pd-ag-pilot-summary' },
        el('span', {
          className: 'pd-ag-pilot-title',
          text: tr('V4.0 试点证据包', 'V4.0 Pilot Pack'),
        }),
        el('span', {
          className: 'pd-ag-risk-pill is-l2 pd-tabular',
          text: `Track B ${m.signoffCount} / ${m.totalNodes}`,
        }),
        el(
          'span',
          { className: 'pd-ag-pilot-actions' },
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            text: tr('详情', 'Inspect'),
            onClick: (e) => {
              e.preventDefault();
              e.stopPropagation();
              openPilotEvidencePack();
            },
          }),
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            disabled: pilotState.downloading,
            text: pilotState.downloading
              ? tr('导出中…', 'Exporting…')
              : tr('导出 JSON', 'Export JSON'),
            onClick: (e) => {
              e.preventDefault();
              e.stopPropagation();
              downloadPilotEvidencePack();
            },
          }),
        ),
      ),
      el(
        'div',
        { className: 'pd-ag-pilot-body' },
        pilotState.loading && !pilotState.pack
          ? el('p', {
              className: 'pd-info',
              text: tr('正在读取试点证据摘要…', 'Loading pilot evidence summary…'),
            })
          : null,
        pilotState.error
          ? el('p', { className: 'pd-error', role: 'alert', text: pilotState.error })
          : null,
        el(
          'div',
          { className: 'pd-ag-pilot-grid' },
          el(
            'div',
            { className: 'pd-ag-pilot-cell' },
            el('span', { className: 'pd-ag-micro-label', text: tr('Track B 人工签收', 'Track B Sign-Off') }),
            el('strong', { className: 'pd-tabular', text: `${m.signoffCount} / ${m.totalNodes} (158+32+14+13)` }),
          ),
          el(
            'div',
            { className: 'pd-ag-pilot-cell' },
            el('span', { className: 'pd-ag-micro-label', text: tr('阻塞门禁', 'Blocking Gates') }),
            el('span', { className: 'mono pd-ag-pilot-mono', text: m.blockingGates.join(' · ') }),
          ),
          pilotState.pack
            ? el(
                'div',
                { className: 'pd-ag-pilot-cell' },
                el('span', { className: 'pd-ag-micro-label', text: tr('G0–G5 / 回合 / 线程', 'Goals / Rounds / Threads') }),
                el('span', {
                  className: 'pd-tabular',
                  text: `${m.goalsApproved}/${m.goalsTotal} · ${m.roundsGoverned}/${m.roundsTotal} · ${m.validChains}/${m.threadsTotal}`,
                }),
              )
            : null,
          el(
            'div',
            { className: 'pd-ag-pilot-cell' },
            el('span', { className: 'pd-ag-micro-label', text: tr('密钥卫生', 'Secret Hygiene') }),
            el('span', { text: tr('零 API Key / 令牌导出', 'Zero API keys / tokens exported') }),
          ),
        ),
      ),
    );
    detailsEl.addEventListener('toggle', () => {
      pilotCardOpen = detailsEl.open;
      if (pilotCardOpen && !pilotState.pack && !pilotState.loading) {
        fetchPilotEvidencePack();
      }
    });
    return detailsEl;
  }

  function renderHeaderBar() {
    const selectId = `${uid}-thread-select`;
    const budget = activeThread?.budget || {
      used_turns: 0,
      max_turns: 24,
      used_tool_calls: 0,
      max_tool_calls: 24,
    };

    const threadOptions =
      threads.length === 0
        ? [
            el('option', {
              value: '',
              selected: true,
              text: loadingList
                ? tr('正在读取对话线程…', 'Loading threads…')
                : tr('暂无对话线程（发送消息自动创建）', 'No threads yet (send to auto-create)'),
            }),
          ]
        : threads.map((t) =>
            el('option', {
              value: t.id,
              selected: t.id === selectedThreadId,
              text: `${t.title} · ${t.budget?.used_turns ?? 0}/${t.budget?.max_turns ?? 24}${
                t.pending_consent_count > 0
                  ? tr(` · 待审${t.pending_consent_count}`, ` · ${t.pending_consent_count} pending`)
                  : ''
              }`,
            }),
          );

    const threadSelect = el(
      'select',
      {
        id: selectId,
        className: 'pd-ag-thread-select',
        disabled: Boolean(streamController) || threads.length === 0,
        onChange: (e) => {
          const nextId = e.target.value;
          if (nextId && nextId !== selectedThreadId) {
            selectedThreadId = nextId;
            liveStream = null;
            loadThreadDetail(nextId);
          }
        },
      },
      ...threadOptions,
    );

    const newThreadBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm pd-ag-new-btn',
      disabled: Boolean(streamController),
      'aria-expanded': String(showNewForm),
      text: tr('+ 新建', '+ New'),
      title: tr('新建多轮对话线程', 'Create new agent thread'),
      onClick: () => {
        showNewForm = !showNewForm;
        render();
      },
    });

    const isCompleted = activeThread?.status === 'completed';
    const moreMenu = activeThread?.id
      ? el(
          'details',
          { className: 'pd-ag-more-menu' },
          el('summary', {
            className: 'btn btn-secondary btn-sm pd-ag-more-btn',
            'aria-label': tr('更多线程操作', 'More thread actions'),
            title: tr('重命名、标记完成或删除', 'Rename, complete, or delete'),
            text: '⋮',
          }),
          el(
            'div',
            { className: 'pd-ag-more-popover', role: 'menu' },
            el('button', {
              type: 'button',
              className: 'pd-ag-menu-item',
              role: 'menuitem',
              disabled: Boolean(streamController) || mutatingThread,
              text: tr('✎ 重命名对话', '✎ Rename thread'),
              onClick: (e) => {
                const det = e.currentTarget.closest('details');
                if (det) det.open = false;
                renamingThread = true;
                renameDraft = activeThread?.title || '';
                render();
                const inputNode = rootEl.querySelector(`#${uid}-rename-input`);
                if (inputNode && typeof inputNode.focus === 'function') {
                  inputNode.focus();
                  if (typeof inputNode.select === 'function') inputNode.select();
                }
              },
            }),
            el('button', {
              type: 'button',
              className: 'pd-ag-menu-item',
              role: 'menuitem',
              disabled: Boolean(streamController) || mutatingThread,
              text: isCompleted
                ? tr('↺ 恢复进行中', '↺ Mark active')
                : tr('✓ 标记已完成', '✓ Mark completed'),
              onClick: (e) => {
                const det = e.currentTarget.closest('details');
                if (det) det.open = false;
                patchActiveThread({ status: isCompleted ? 'active' : 'completed' });
              },
            }),
            el('button', {
              type: 'button',
              className: 'pd-ag-menu-item is-danger',
              role: 'menuitem',
              disabled: Boolean(streamController) || mutatingThread,
              text: tr('🗑 删除对话', '🗑 Delete thread'),
              onClick: (e) => {
                const det = e.currentTarget.closest('details');
                if (det) det.open = false;
                openDeleteThreadDialog();
              },
            }),
          ),
        )
      : null;

    const leftControls = renamingThread && activeThread?.id
      ? el(
          'form',
          {
            className: 'pd-ag-rename-form',
            onSubmit: (e) => {
              e.preventDefault();
              const nextTitle = String(renameDraft || '').trim();
              if (!nextTitle) return;
              patchActiveThread({ title: nextTitle });
            },
          },
          el('label', {
            htmlFor: `${uid}-rename-input`,
            className: 'visually-hidden',
            text: tr('新对话标题', 'New thread title'),
          }),
          el('input', {
            id: `${uid}-rename-input`,
            type: 'text',
            className: 'pd-ag-rename-input',
            maxlength: '200',
            required: true,
            disabled: mutatingThread,
            value: renameDraft,
            onInput: (e) => {
              renameDraft = e.target.value;
            },
            onKeydown: (e) => {
              if (e.key === 'Escape') {
                renamingThread = false;
                renameDraft = '';
                render();
              }
            },
          }),
          el('button', {
            type: 'submit',
            className: 'btn btn-primary btn-xs',
            disabled: mutatingThread,
            text: tr('保存', 'Save'),
          }),
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            disabled: mutatingThread,
            text: tr('取消', 'Cancel'),
            onClick: () => {
              renamingThread = false;
              renameDraft = '';
              render();
            },
          }),
        )
      : el(
          'div',
          { className: 'pd-ag-header-left' },
          el('h3', {
            id: `${uid}-heading`,
            className: 'visually-hidden',
            text: tr('流式多轮 AI 助理对话工作台', 'Streaming Multi-Turn Agent Thread Workbench'),
          }),
          el('label', {
            htmlFor: selectId,
            className: 'visually-hidden',
            text: tr('选择对话线程', 'Select agent thread'),
          }),
          threadSelect,
          newThreadBtn,
          moreMenu,
        );

    const turnsRatio = budget.max_turns > 0 ? budget.used_turns / budget.max_turns : 0;
    const toolsRatio =
      budget.max_tool_calls > 0 ? budget.used_tool_calls / budget.max_tool_calls : 0;
    const budgetTone =
      turnsRatio >= 1 || toolsRatio >= 1
        ? 'danger'
        : turnsRatio >= 0.8 || toolsRatio >= 0.8
          ? 'amber'
          : '';

    const budgetPill = el('span', {
      className: `pd-tag pd-tabular pd-ag-budget-pill ${budgetTone}`,
      text: tr(
        `回合 ${budget.used_turns}/${budget.max_turns} · 工具 ${budget.used_tool_calls}/${budget.max_tool_calls}`,
        `Turns ${budget.used_turns}/${budget.max_turns} · Tools ${budget.used_tool_calls}/${budget.max_tool_calls}`,
      ),
    });

    const chainPill = el('span', {
      className: `pd-tag pd-ag-chain-pill ${chainValid ? 'green' : 'danger'}`,
      title: `SHA-256 head: ${activeThread?.event_head || 'genesis'}`,
      text: chainValid ? tr('链完整 ✓', 'Chain Intact ✓') : tr('链异常 !', 'Chain Alert !'),
    });

    const statusInfo =
      activeThread?.status && activeThread.status !== 'active'
        ? formatThreadStatus(activeThread.status)
        : null;

    const evidenceBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm pd-ag-evidence-btn',
      disabled: !activeThread?.id,
      text: tr('📜 证据回执 / 回放', '📜 Evidence & Replay'),
      onClick: () => openEvidenceModal(),
    });

    return el(
      'div',
      { className: 'pd-ag-header' },
      leftControls,
      el(
        'div',
        { className: 'pd-ag-header-right' },
        budgetPill,
        chainPill,
        statusInfo
          ? el('span', { className: `pd-tag ${statusInfo.tone}`, text: statusInfo.text })
          : null,
        evidenceBtn,
      ),
    );
  }

  function renderEmptyFeedGuide() {
    const toolList =
      tools.length > 0
        ? el(
            'details',
            { className: 'pd-ag-tools-overview' },
            el('summary', {
              text: tr(
                `已启用 ${tools.length} 个所有者隔离 L0 只读工具（点击查看清单）`,
                `${tools.length} owner-scoped L0 Read-Only tools ready (inspect)`,
              ),
            }),
            el(
              'ul',
              { className: 'pd-ag-tools-list' },
              ...tools.map((t) => {
                const tm = getToolDisplayMeta(t.name, lang());
                return el(
                  'li',
                  null,
                  el('span', { className: 'pd-ag-risk-pill is-l0', text: formatRiskBadge(t.risk_tier).text }),
                  el('span', { 'aria-hidden': 'true', text: tm.icon }),
                  el('strong', { className: 'pd-ag-tool-label', text: tm.label }),
                  el('code', { className: 'mono', text: t.name }),
                  t.description
                    ? el('span', { className: 'pd-info', text: ` — ${t.description}` })
                    : null,
                );
              }),
            ),
          )
        : null;

    return el(
      'div',
      { className: 'pd-ag-empty' },
      el('strong', {
        text: tr(
          '实时流式多轮助理 · 自动调用 L0 只读工具 · 内联 L1/L2 人工审批',
          'Live Streaming Agent · Autonomous L0 Read Tools · Inline L1/L2 Approval',
        ),
      }),
      el('p', {
        className: 'pd-info',
        text: tr(
          '点击下方快捷提示词或直接输入问题。助理可实时检索你的笔记、待办、OPC 商机、提醒、邮件与文档，所有写操作均以交互审批卡呈现并记录 SHA-256 证据链。',
          'Pick a quick prompt below or type any question. The agent inspects your notes, tasks, OPC deals, reminders, mail, and docs via L0 read tools; mutations pause inline for your approval in a SHA-256 hash chain.',
        ),
      }),
      toolList,
      typeof onOpenSettings === 'function'
        ? el(
            'div',
            { className: 'pd-row' },
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              text: tr('⚙ 配置本机 oMLX / API Key', '⚙ Configure Local oMLX / API Key'),
              onClick: () => onOpenSettings('model'),
            }),
          )
        : null,
    );
  }

  function renderComposer() {
    const inputId = `${uid}-composer-input`;
    const isStreaming = Boolean(streamController);
    const budgetExhausted =
      Boolean(activeThread?.budget) &&
      activeThread.budget.used_turns >= activeThread.budget.max_turns;

    const chipsRow = el(
      'div',
      {
        className: 'pd-ag-quick-chips',
        role: 'group',
        'aria-label': tr('一键测试 L0 工具快捷提示', 'Quick L0 tool prompt chips'),
      },
      ...quickPrompts().map((chip) =>
        el('button', {
          type: 'button',
          className: 'btn btn-xs pd-ag-chip-btn',
          disabled: isStreaming || creatingThread || budgetExhausted,
          text: chip.label,
          onClick: () => {
            sendTurn(chip.prompt);
          },
        }),
      ),
    );

    const textarea = el('textarea', {
      id: inputId,
      className: 'pd-ag-textarea',
      rows: '2',
      maxlength: '16000',
      disabled: isStreaming || budgetExhausted,
      value: draftMessage,
      placeholder: budgetExhausted
        ? tr('本对话回合预算已用完，请点击「+ 新建对话」继续。', 'Turn budget reached. Click "+ New Thread" to continue.')
        : tr(
            '输入指令与助理多轮对话…（⌘/Ctrl + Enter 发送 · 自动实时流式返回）',
            'Ask your agent anything… (⌘/Ctrl + Enter to stream live)',
          ),
      onInput: (e) => {
        draftMessage = e.target.value;
      },
      onKeydown: (e) => {
        if (
          e.key === 'Enter' &&
          (e.metaKey || e.ctrlKey) &&
          !e.isComposing &&
          e.keyCode !== 229 &&
          !isStreaming &&
          !budgetExhausted
        ) {
          e.preventDefault();
          sendTurn(textarea.value);
        }
      },
    });

    const actionBtn = isStreaming
      ? el('button', {
          type: 'button',
          className: 'btn btn-danger-outline btn-sm pd-ag-stop-btn',
          text: tr('■ 停止生成', '■ Stop'),
          onClick: () => stopStreaming(),
        })
      : el('button', {
          type: 'submit',
          className: 'btn btn-primary btn-sm pd-ag-send-btn',
          disabled: creatingThread || budgetExhausted,
          text: tr('发送 ↵', 'Send ↵'),
        });

    const composerForm = el(
      'form',
      {
        className: 'pd-ag-composer-form',
        onSubmit: (e) => {
          e.preventDefault();
          if (isStreaming || budgetExhausted) return;
          sendTurn(textarea.value);
        },
      },
      el('label', {
        htmlFor: inputId,
        className: 'visually-hidden',
        text: tr('输入助理对话消息', 'Message to agent'),
      }),
      el('div', { className: 'pd-ag-input-row' }, textarea, actionBtn),
    );

    return el('div', { className: 'pd-ag-composer' }, chipsRow, composerForm);
  }

  function render() {
    liveDeltaEl = null;

    const feedNodes = [
      ...(activeThread ? renderPersistedEvents(activeThread) : []),
      ...renderLiveStreamNodes(),
    ];

    if (feedNodes.length === 0) {
      if (loadingThread || loadingList) {
        feedNodes.push(
          el('p', {
            className: 'pd-info pd-ag-loading',
            text: tr('正在同步加密哈希事件流…', 'Syncing hash-chained event stream…'),
          }),
        );
      } else {
        feedNodes.push(renderEmptyFeedGuide());
      }
    }

    const feed = el(
      'div',
      {
        className: 'pd-ag-feed',
        role: 'log',
        'aria-live': 'off',
        'aria-label': tr('助理实时对话流', 'Live agent conversation feed'),
      },
      ...feedNodes,
    );
    liveFeedEl = feed;

    const statusBar = el('p', {
      id: `${uid}-live-status`,
      className: 'visually-hidden',
      role: 'status',
      'aria-live': 'polite',
      text: liveAnnouncement,
    });

    const errBanner = statusError
      ? el('p', { className: 'pd-error pd-ag-err-banner', role: 'alert', text: statusError })
      : null;

    replaceNodes(
      rootEl,
      statusBar,
      renderHeaderBar(),
      showNewForm ? renderNewThreadForm() : null,
      errBanner,
      feed,
      renderComposer(),
      renderPilotReadinessCard(),
    );

    if (evidenceState.open && evidenceDialog.open) {
      renderEvidenceDialog();
    }
    if (deleteState.open && deleteDialog.open) {
      renderDeleteDialog();
    }
    if (pilotState.open && pilotDialog.open) {
      renderPilotDialog();
    }
  }

  // Initial synchronous render so mounting immediately displays a clean UI.
  render();

  return {
    el: rootEl,
    evidenceDialog,
    deleteDialog,
    pilotDialog,
    ensureLoaded() {
      if (!loaded && !loadingList) {
        return loadThreads();
      }
      return Promise.resolve();
    },
    reload() {
      return loadThreads(selectedThreadId);
    },
    translate() {
      render();
      if (evidenceState.open && evidenceDialog.open) {
        renderEvidenceDialog();
      }
      if (deleteState.open && deleteDialog.open) {
        renderDeleteDialog();
      }
      if (pilotState.open && pilotDialog.open) {
        renderPilotDialog();
      }
    },
    syncGoals() {
      if (showNewForm) render();
    },
    pause() {
      stopStreaming();
      if (evidenceDialog.open) evidenceDialog.close();
      if (deleteDialog.open) deleteDialog.close();
      if (pilotDialog.open) pilotDialog.close();
    },
    reset() {
      generation++;
      stopStreaming();
      loaded = false;
      loadingList = false;
      loadingThread = false;
      creatingThread = false;
      showNewForm = false;
      renamingThread = false;
      renameDraft = '';
      mutatingThread = false;
      newFormDraft = { title: '', goalKey: '', maxTurns: '24', maxToolCalls: '24' };
      threads = [];
      tools = [];
      selectedThreadId = null;
      activeThread = null;
      chainValid = true;
      pendingActions = [];
      draftMessage = '';
      statusError = '';
      liveAnnouncement = '';
      decidingActions.clear();
      decisionNotes.clear();
      liveStream = null;
      evidenceState = {
        open: false,
        loading: false,
        error: '',
        replay: null,
        receipt: null,
        selectedSeq: 1,
        downloading: false,
      };
      deleteState = {
        open: false,
        deleting: false,
        error: '',
        threadId: null,
        threadTitle: '',
        pendingCount: 0,
      };
      pilotCardOpen = false;
      pilotState = {
        open: false,
        loading: false,
        error: '',
        pack: null,
        downloading: false,
      };
      if (evidenceDialog.open) evidenceDialog.close();
      if (deleteDialog.open) deleteDialog.close();
      if (pilotDialog.open) pilotDialog.close();
      render();
    },
    prefillDraft(promptText, { autoFocus = true, autoSend = false } = {}) {
      const next = String(promptText ?? '').trim();
      if (!next) return;
      draftMessage = next;
      if (autoSend) {
        return sendTurn(next);
      }
      render();
      if (autoFocus) {
        const focusComposer = () => {
          const inputNode = rootEl.querySelector(`#${uid}-composer-input`);
          if (inputNode) {
            if (typeof inputNode.scrollIntoView === 'function') {
              inputNode.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
            }
            if (typeof inputNode.focus === 'function') inputNode.focus();
            if (typeof inputNode.setSelectionRange === 'function') {
              const len = inputNode.value.length;
              inputNode.setSelectionRange(len, len);
            }
          }
        };
        if (typeof requestAnimationFrame === 'function') requestAnimationFrame(focusComposer);
        else focusComposer();
      }
    },
    sendPrompt(promptText) {
      return sendTurn(promptText);
    },
    openEvidenceModal,
    openPilotEvidencePack,
    patchActiveThread,
    openDeleteThreadDialog,
    getState() {
      return {
        loaded,
        threads,
        tools,
        selectedThreadId,
        activeThread,
        chainValid,
        pendingActions,
        streaming: Boolean(streamController),
        draftMessage,
        pilotPack: pilotState.pack,
      };
    },
  };
}
