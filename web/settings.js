// SPDX-License-Identifier: MIT OR Apache-2.0
// Workdeck Dedicated Settings Center (#settings) & First-Launch Onboarding Dialog
// Clean-room ES Module: builds ALL DOM exclusively via createElement + textContent (zero raw HTML sinks).

'use strict';

const CURRENCIES = ['CNY', 'USD', 'EUR', 'GBP', 'JPY', 'HKD'];

const PERSONAL_LANDING_VIEWS = [
  { value: 'today', zh: '今天（个人助理与 OPC）', en: 'Today (Personal Desk & OPC)' },
  { value: 'messenger', zh: '消息', en: 'Messenger' },
  { value: 'mail', zh: '企业邮箱', en: 'Enterprise Mail' },
  { value: 'docs', zh: '文档与知识库', en: 'Docs & Wiki' },
  { value: 'tasks', zh: '任务看板', en: 'Tasks & Kanban' },
  { value: 'settings', zh: '设置中心', en: 'Settings' },
];

const ORG_LANDING_VIEWS = [
  { value: 'today', zh: '今天（个人助理与 OPC）', en: 'Today (Personal Desk & OPC)' },
  { value: 'messenger', zh: '消息', en: 'Messenger' },
];

const API_PROVIDER_PRESETS = [
  {
    id: 'openai',
    labelZh: 'OpenAI',
    labelEn: 'OpenAI',
    provider_name: 'OpenAI',
    base_url: 'https://api.openai.com/v1',
    model_hint: 'gpt-4o-mini',
  },
  {
    id: 'deepseek',
    labelZh: 'DeepSeek',
    labelEn: 'DeepSeek',
    provider_name: 'DeepSeek',
    base_url: 'https://api.deepseek.com/v1',
    model_hint: 'deepseek-chat',
  },
  {
    id: 'dashscope',
    labelZh: '通义千问 DashScope',
    labelEn: 'Qwen DashScope',
    provider_name: 'DashScope',
    base_url: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    model_hint: 'qwen-plus',
  },
  {
    id: 'openrouter',
    labelZh: 'OpenRouter',
    labelEn: 'OpenRouter',
    provider_name: 'OpenRouter',
    base_url: 'https://openrouter.ai/api/v1',
    model_hint: 'openai/gpt-4o-mini',
  },
  {
    id: 'siliconflow',
    labelZh: 'SiliconFlow',
    labelEn: 'SiliconFlow',
    provider_name: 'SiliconFlow',
    base_url: 'https://api.siliconflow.cn/v1',
    model_hint: 'Qwen/Qwen2.5-72B-Instruct',
  },
  {
    id: 'custom',
    labelZh: '自定义网关',
    labelEn: 'Custom Gateway',
    provider_name: 'Custom',
    base_url: '',
    model_hint: '',
  },
];

const VISUAL_ROADMAP_URL = 'https://github.com/wkoa/workdeck/blob/main/docs/ROADMAP.md';

// ============================================================================
// Safe DOM Helpers (Zero Raw HTML Sinks, Zero Literal "null" Appends)
// ============================================================================

function appendNodes(parent, ...nodes) {
  if (!parent) return parent;
  for (const item of nodes) {
    if (item === null || item === undefined || item === false) continue;
    if (Array.isArray(item)) {
      appendNodes(parent, ...item);
    } else if (item instanceof Node) {
      parent.appendChild(item);
    } else {
      parent.appendChild(document.createTextNode(String(item)));
    }
  }
  return parent;
}

function replaceNodes(parent, ...nodes) {
  if (!parent) return parent;
  parent.replaceChildren();
  return appendNodes(parent, ...nodes);
}

function el(tag, attrs = null, ...children) {
  const node = document.createElement(tag);
  if (attrs) {
    for (const [key, value] of Object.entries(attrs)) {
      if (value === null || value === undefined || value === false) continue;
      if (key === 'className') {
        node.className = value;
      } else if (key === 'text') {
        node.textContent = String(value);
      } else if (key === 'htmlFor') {
        node.htmlFor = String(value);
      } else if (key === 'checked') {
        node.checked = Boolean(value);
      } else if (key === 'value') {
        node.value = String(value);
      } else if (key === 'disabled') {
        node.disabled = Boolean(value);
      } else if (key === 'selected') {
        node.selected = Boolean(value);
      } else if (key === 'tabIndex') {
        node.tabIndex = Number(value);
      } else if (key === 'dataset' && typeof value === 'object') {
        for (const [dKey, dVal] of Object.entries(value)) {
          if (dVal !== undefined && dVal !== null) node.dataset[dKey] = String(dVal);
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
  appendNodes(node, ...children);
  return node;
}

function byId(id) {
  return document.getElementById(id);
}

function normalizeProviderMode(mode) {
  if (mode === 'openai_compatible' || mode === 'open_ai_compatible') return 'open_ai_compatible';
  if (mode === 'company_default') return 'company_default';
  return 'local_omlx';
}

function isFollowingDefaults(cfg) {
  if (!cfg || typeof cfg !== 'object') return true;
  if (typeof cfg.follow_provider_defaults === 'boolean') return cfg.follow_provider_defaults;
  return cfg.max_tokens == null && cfg.temperature_pct == null;
}

function modelDraftFromPublic(cfg, fallbackEnabled = true, allowCompanyDefault = true) {
  const raw = cfg && typeof cfg === 'object' ? cfg : {};
  let mode = normalizeProviderMode(raw.provider_mode);
  if (!allowCompanyDefault && mode === 'company_default') mode = 'local_omlx';
  const follow = isFollowingDefaults(raw);
  return {
    provider_mode: mode,
    enabled: typeof raw.enabled === 'boolean' ? raw.enabled : fallbackEnabled,
    provider_name: raw.provider_name || '',
    base_url: raw.base_url || (mode === 'local_omlx' ? 'http://127.0.0.1:8000' : ''),
    model: raw.model || '',
    follow_provider_defaults: follow,
    max_tokens: raw.max_tokens != null ? String(raw.max_tokens) : '',
    temperature_pct: raw.temperature_pct != null ? String(raw.temperature_pct) : '',
    settings_path: raw.settings_path || '',
    api_key: '',
    clear_api_key: false,
    api_key_configured: Boolean(raw.api_key_configured),
  };
}

function prefsDraftFromPublic(prefs) {
  const raw = prefs && typeof prefs === 'object' ? prefs : {};
  return {
    onboarding_completed: Boolean(raw.onboarding_completed),
    default_currency: CURRENCIES.includes(raw.default_currency) ? raw.default_currency : 'CNY',
    default_language: raw.default_language === 'zh' || raw.default_language === 'en' ? raw.default_language : '',
    landing_view: PERSONAL_LANDING_VIEWS.some((v) => v.value === raw.landing_view)
      ? raw.landing_view
      : 'today',
    desktop_notifications: Boolean(raw.desktop_notifications),
    briefing_hour_local:
      Number.isInteger(Number(raw.briefing_hour_local)) &&
      Number(raw.briefing_hour_local) >= 0 &&
      Number(raw.briefing_hour_local) <= 23
        ? Number(raw.briefing_hour_local)
        : 9,
  };
}

function orgDraftFromPublic(org) {
  const raw = org && typeof org === 'object' ? org : {};
  return {
    default_language: raw.default_language === 'en' ? 'en' : 'zh',
    default_currency: CURRENCIES.includes(raw.default_currency) ? raw.default_currency : 'CNY',
    default_landing_view: raw.default_landing_view === 'messenger' ? 'messenger' : 'today',
    allow_personal_model_override: raw.allow_personal_model_override !== false,
    default_model: modelDraftFromPublic(raw.default_model, false, false),
  };
}

function formatHour(hour) {
  return `${String(hour).padStart(2, '0')}:00`;
}

// ============================================================================
// Settings Center & First-Launch Onboarding Factory
// ============================================================================

export function createSettingsCenter({
  api,
  language,
  setLanguage,
  notify,
  openView,
  openTotpDialog,
  verifyAdminAuditChain,
  exportAuditJsonl,
  getServerVersion,
  onSettingsSaved,
  onDesktopNotificationsChange,
  onDialogClose,
  anyModalOpen,
  isActive,
  actor,
}) {
  const tr = (zh, en) => (language() === 'zh' ? zh : en);

  let settingsData = null;
  let activeTab = 'general';
  let loadingSettings = false;
  let loadError = '';
  let savingGeneral = false;
  let savingModel = false;
  let savingOrg = false;
  let savingOnboarding = false;
  let firstRunCheckedActor = null;
  let loadSeq = 0;

  let generalDraft = prefsDraftFromPublic(null);
  let personalModelDraft = modelDraftFromPublic(null, true, true);
  let orgDraft = orgDraftFromPublic(null);

  let personalProbe = { loading: false, result: null, error: '' };
  let companyProbe = { loading: false, result: null, error: '' };
  let orgProbe = { loading: false, result: null, error: '' };
  let auditFeedback = { loading: false, text: '', tone: 'info' };

  let onboardingDraft = {
    preferences: prefsDraftFromPublic(null),
    model: modelDraftFromPublic(null, true, true),
    probe: { loading: false, result: null, error: '', autoProbed: false },
    companyProbe: { loading: false, result: null, error: '' },
    error: '',
  };

  function setStatusBanner(message = '', tone = 'info') {
    const banner = byId('settings-status-banner');
    if (!banner) return;
    if (!message) {
      banner.hidden = true;
      banner.textContent = '';
      return;
    }
    banner.hidden = false;
    banner.className = `inline-banner tone-${tone}`;
    banner.textContent = message;
  }

  function hydrateDrafts(data) {
    if (!data || typeof data !== 'object') return;
    settingsData = data;
    generalDraft = prefsDraftFromPublic(data.preferences);
    personalModelDraft = modelDraftFromPublic(data.model, true, true);
    orgDraft = orgDraftFromPublic(data.org_defaults);
  }

  function buildModelUpdatePayload(draft, allowCompanyDefault = true) {
    const mode = allowCompanyDefault
      ? normalizeProviderMode(draft.provider_mode)
      : normalizeProviderMode(draft.provider_mode) === 'open_ai_compatible'
        ? 'open_ai_compatible'
        : 'local_omlx';

    if (mode === 'company_default') {
      return {
        provider_mode: 'company_default',
        enabled: Boolean(draft.enabled),
        provider_name: '',
        base_url: '',
        model: '',
        max_tokens: null,
        temperature_pct: null,
        settings_path: null,
        api_key: null,
        clear_api_key: false,
      };
    }

    const baseUrl = String(draft.base_url || '').trim();
    if (!baseUrl) {
      throw new Error(
        tr('请填写模型服务地址 (Base URL)。', 'Please enter a provider Base URL.'),
      );
    }

    const follow = Boolean(draft.follow_provider_defaults);
    let maxTokens = null;
    let tempPct = null;
    if (!follow) {
      const rawTok = String(draft.max_tokens ?? '').trim();
      if (rawTok !== '') {
        const parsedTok = Math.round(Number(rawTok));
        if (!Number.isFinite(parsedTok) || parsedTok < 128 || parsedTok > 131072) {
          throw new Error(
            tr(
              '最大输出 Tokens 需在 128 至 131072 之间（或留空）。',
              'Max tokens must be between 128 and 131072 (or left blank).',
            ),
          );
        }
        maxTokens = parsedTok;
      }
      const rawTemp = String(draft.temperature_pct ?? '').trim();
      if (rawTemp !== '') {
        const parsedTemp = Math.round(Number(rawTemp));
        if (!Number.isFinite(parsedTemp) || parsedTemp < 0 || parsedTemp > 200) {
          throw new Error(
            tr(
              '温度百分比需在 0 至 200 之间（对应 0.00–2.00，或留空）。',
              'Temperature % must be between 0 and 200 (0.00–2.00, or left blank).',
            ),
          );
        }
        tempPct = parsedTemp;
      }
    }

    const settingsPath =
      mode === 'local_omlx' ? String(draft.settings_path || '').trim() || null : null;
    const clearKey = Boolean(draft.clear_api_key);
    const rawKey = String(draft.api_key || '').trim();
    const apiKey = clearKey ? null : rawKey ? rawKey : null;

    return {
      provider_mode: mode,
      enabled: Boolean(draft.enabled),
      provider_name: String(draft.provider_name || '').trim(),
      base_url: baseUrl,
      model: String(draft.model || '').trim(),
      max_tokens: follow ? null : maxTokens,
      temperature_pct: follow ? null : tempPct,
      settings_path: settingsPath,
      api_key: apiKey,
      clear_api_key: clearKey,
    };
  }

  async function runModelProbe(draft, probeState, scope, afterUpdate) {
    probeState.loading = true;
    probeState.error = '';
    afterUpdate();
    try {
      let body;
      if (scope === 'company_default') {
        body = { scope: 'company_default' };
      } else {
        const mode = normalizeProviderMode(draft.provider_mode);
        const baseUrl = String(draft.base_url || '').trim();
        const settingsPath =
          mode === 'local_omlx' ? String(draft.settings_path || '').trim() : '';
        const rawKey = String(draft.api_key || '').trim();
        body = {
          provider_mode: mode,
          base_url: baseUrl || undefined,
          settings_path: settingsPath || undefined,
          api_key: rawKey || undefined,
          scope,
        };
      }
      const res = await api('/api/personal/omlx/discover', {
        method: 'POST',
        body,
      });
      probeState.result = res;
      if (draft && res?.base_url && !String(draft.base_url || '').trim()) {
        draft.base_url = res.base_url;
      }
      if (
        draft &&
        res?.reachable &&
        (res.selected_model || (Array.isArray(res.models) && res.models.length > 0))
      ) {
        const discovered = Array.isArray(res.models) ? res.models : [];
        const picked = res.selected_model || discovered[0] || '';
        if (picked && (!draft.model || (discovered.length > 0 && !discovered.includes(draft.model)))) {
          draft.model = picked;
        }
      }
      return res;
    } catch (err) {
      probeState.result = null;
      probeState.error = err.message || tr('探测请求失败', 'Discovery request failed');
      return null;
    } finally {
      probeState.loading = false;
      afterUpdate();
    }
  }

  // ==========================================================================
  // Reusable UI Components
  // ==========================================================================

  function renderProbeStatusPill(probeState) {
    if (probeState.loading) {
      return el('span', {
        className: 'status-pill status-info',
        text: tr('探测中…', 'Probing…'),
      });
    }
    if (probeState.error) {
      return el('span', {
        className: 'status-pill status-danger',
        text: tr('探测失败：', 'Probe failed: ') + probeState.error,
      });
    }
    const res = probeState.result;
    if (!res) return null;
    if (res.reachable) {
      const count = Array.isArray(res.models) ? res.models.length : 0;
      const ms = res.latency_ms ?? 0;
      return el('span', {
        className: 'status-pill status-ok tabular',
        text: tr(
          `在线 · ${ms} ms · ${count} 个模型`,
          `Online · ${ms} ms · ${count} model(s)`,
        ),
      });
    }
    return el('span', {
      className: 'status-pill status-warn',
      text: tr('未连通：', 'Offline: ') + (res.error || tr('服务不可达', 'unreachable')),
    });
  }

  function renderPresetBar(draft, disabled, onPick) {
    return el(
      'div',
      {
        className: 'wd-preset-bar',
        role: 'group',
        'aria-label': tr('常用 API 提供商预设', 'Quick provider presets'),
      },
      ...API_PROVIDER_PRESETS.map((preset) => {
        const active =
          preset.base_url
            ? draft.base_url.trim().replace(/\/+$/, '') === preset.base_url.replace(/\/+$/, '')
            : draft.provider_name === 'Custom';
        return el('button', {
          type: 'button',
          className: `btn btn-xs wd-preset-btn${active ? ' is-active' : ''}`,
          'aria-pressed': String(active),
          disabled,
          text: language() === 'zh' ? preset.labelZh : preset.labelEn,
          onClick: () => {
            draft.provider_name = preset.provider_name;
            if (preset.base_url) {
              draft.base_url = preset.base_url;
            }
            if (preset.model_hint && !draft.model) {
              draft.model = preset.model_hint;
            }
            onPick();
          },
        });
      }),
    );
  }

  function renderMaskedApiKeyField({ idPrefix, draft, disabled, optional = false, onRerender }) {
    const inputId = `${idPrefix}-apikey`;
    const hintId = `${idPrefix}-apikey-hint`;
    const warnId = `${idPrefix}-apikey-toggle-warn`;

    const keyInput = el('input', {
      id: inputId,
      name: 'api_key',
      type: 'password',
      className: 'mono-input',
      autocomplete: 'off',
      autocorrect: 'off',
      autocapitalize: 'none',
      spellcheck: 'false',
      disabled,
      value: draft.api_key || '',
      'aria-describedby': hintId,
      placeholder: draft.api_key_configured && !draft.clear_api_key
        ? tr('已安全保存密钥（留空保留现有密钥）', 'Key saved on server (leave blank to keep)')
        : optional
          ? tr('可选：本机认证密钥（留空则不使用）', 'Optional local API key')
          : tr('输入 API Key（仅服务端保存）', 'Enter API key (stored server-side only)'),
      onInput: (e) => {
        draft.api_key = e.target.value;
        if (draft.api_key.trim() && draft.clear_api_key) {
          draft.clear_api_key = false;
          onRerender();
        }
      },
    });

    const toggleBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm wd-password-toggle',
      'aria-pressed': 'false',
      'aria-label': tr('显示 API 密钥', 'Show API key'),
      'aria-describedby': warnId,
      disabled,
      text: tr('显示', 'Show'),
      onClick: () => {
        const showing = keyInput.type === 'text';
        keyInput.type = showing ? 'password' : 'text';
        toggleBtn.setAttribute('aria-pressed', String(!showing));
        toggleBtn.setAttribute(
          'aria-label',
          showing ? tr('显示 API 密钥', 'Show API key') : tr('隐藏 API 密钥', 'Hide API key'),
        );
        toggleBtn.textContent = showing ? tr('显示', 'Show') : tr('隐藏', 'Hide');
      },
    });

    let statusRow;
    if (draft.api_key_configured && !draft.clear_api_key) {
      statusRow = el(
        'div',
        { className: 'wd-key-status-row' },
        el('span', {
          className: 'status-pill status-ok',
          text: tr('已安全保存密钥', 'API Key Saved'),
        }),
        !disabled
          ? el('button', {
              type: 'button',
              className: 'btn btn-danger-outline btn-xs',
              text: tr('清除已保存密钥', 'Clear Saved Key'),
              onClick: () => {
                draft.clear_api_key = true;
                draft.api_key = '';
                onRerender();
              },
            })
          : null,
      );
    } else if (draft.api_key_configured && draft.clear_api_key) {
      statusRow = el(
        'div',
        { className: 'wd-key-status-row' },
        el('span', {
          className: 'status-pill status-warn',
          text: tr('保存后将清除已存密钥', 'Saved key will be removed on save'),
        }),
        !disabled
          ? el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-xs',
              text: tr('撤销清除', 'Undo Clear'),
              onClick: () => {
                draft.clear_api_key = false;
                onRerender();
              },
            })
          : null,
      );
    } else {
      statusRow = el(
        'div',
        { className: 'wd-key-status-row' },
        el('span', {
          className: 'badge-neutral',
          text: tr('未配置密钥', 'No Key Configured'),
        }),
      );
    }

    return el(
      'div',
      { className: 'field' },
      el('label', {
        htmlFor: inputId,
        text: optional
          ? tr('API Key（可选 · 仅写入服务端）', 'API Key (Optional · Write-Only)')
          : tr('API Key（仅写入服务端）', 'API Key (Write-Only)'),
      }),
      el('div', { className: 'wd-password-row' }, keyInput, toggleBtn),
      el('span', {
        id: warnId,
        className: 'visually-hidden',
        text: tr('警告：点击显示将在屏幕上明文展示密钥。', 'Warning: showing will display the API key on screen.'),
      }),
      statusRow,
      el('span', {
        id: hintId,
        className: 'field-hint',
        text: tr(
          '密钥仅加密/隔离保存在服务端，界面永不回显；留空直接保存将保留现有密钥。',
          'Keys stay strictly on the server and are never returned; leave blank on save to keep your existing key.',
        ),
      }),
    );
  }

  function renderModelDiscoveryAndPicker({
    idPrefix,
    draft,
    probeState,
    disabled,
    scope,
    onRerender,
  }) {
    const selectId = `${idPrefix}-model-select`;
    const customId = `${idPrefix}-model-custom`;

    const discovered = Array.isArray(probeState.result?.models) ? probeState.result.models : [];
    const modelOptions = [{ value: '', label: tr('自动选择首个可用模型 (Auto)', 'Auto-select first model') }];
    const seen = new Set(['']);
    for (const m of discovered) {
      if (m && !seen.has(m)) {
        seen.add(m);
        modelOptions.push({ value: m, label: m });
      }
    }
    const currentModel = String(draft.model || '').trim();
    if (currentModel && !seen.has(currentModel)) {
      seen.add(currentModel);
      modelOptions.push({
        value: currentModel,
        label: `${currentModel} (${tr('自定义/已保存', 'Custom/Saved')})`,
      });
    }

    const customInput = el('input', {
      id: customId,
      name: 'model_custom',
      type: 'text',
      className: 'mono-input',
      maxlength: '256',
      autocomplete: 'off',
      autocorrect: 'off',
      autocapitalize: 'none',
      spellcheck: 'false',
      disabled,
      value: currentModel,
      placeholder: tr('留空自动选择，或手动输入模型 ID', 'Leave blank for auto, or type any model ID'),
    });

    const modelSelect = el(
      'select',
      {
        id: selectId,
        name: 'model_select',
        disabled,
        onChange: (e) => {
          draft.model = e.target.value;
          customInput.value = draft.model;
        },
      },
      ...modelOptions.map((opt) =>
        el('option', {
          value: opt.value,
          selected: opt.value === currentModel,
          text: opt.label,
        }),
      ),
    );

    customInput.addEventListener('input', () => {
      draft.model = customInput.value.trim();
      const matchingOption = [...modelSelect.options].find((o) => o.value === draft.model);
      if (matchingOption) {
        modelSelect.value = draft.model;
      } else if (!draft.model) {
        modelSelect.value = '';
      }
    });

    const probeBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm',
      disabled: disabled || probeState.loading,
      text: probeState.loading
        ? tr('正在探测 /v1/models…', 'Probing /v1/models…')
        : tr('探测可用模型 (/v1/models)', 'Discover Models (/v1/models)'),
      onClick: async () => {
        const res = await runModelProbe(draft, probeState, scope, onRerender);
        if (res?.reachable) {
          notify?.(
            tr(
              `模型服务在线 (${res.latency_ms ?? 0}ms)，发现 ${(res.models || []).length} 个模型。`,
              `Provider reachable (${res.latency_ms ?? 0}ms), ${(res.models || []).length} model(s) discovered.`,
            ),
            'ok',
          );
        } else if (res) {
          notify?.(
            tr(`未能连通模型服务：${res.error || '连接失败'}`, `Provider unreachable: ${res.error || 'failed'}`),
            'warn',
          );
        }
      },
    });

    return el(
      'div',
      { className: 'stack-sm' },
      el(
        'div',
        { className: 'wd-probe-row' },
        probeBtn,
        renderProbeStatusPill(probeState),
      ),
      el(
        'div',
        { className: 'form-row-2' },
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: selectId, text: tr('探测到的模型 (/v1/models)', 'Discovered Model (/v1/models)') }),
          modelSelect,
        ),
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: customId, text: tr('自定义模型 ID（兜底输入）', 'Custom Model ID (Fallback)') }),
          customInput,
        ),
      ),
    );
  }

  function renderFollowDefaultsSection({ idPrefix, draft, disabled, onRerender }) {
    const checkId = `${idPrefix}-follow-defaults`;
    const hintId = `${idPrefix}-follow-hint`;
    const maxTokId = `${idPrefix}-max-tokens`;
    const tempId = `${idPrefix}-temp-pct`;

    const tempPreview = el('span', {
      className: 'field-hint mono tabular',
      text: formatTempPreview(draft.temperature_pct),
    });

    function formatTempPreview(raw) {
      const cleaned = String(raw ?? '').trim();
      if (!cleaned) return tr('留空则沿用服务端默认温度', 'Leave blank to keep provider default');
      const n = Number(cleaned);
      if (!Number.isFinite(n)) return tr('请输入 0–200 的整数', 'Enter an integer 0–200');
      const clamped = Math.max(0, Math.min(200, Math.round(n)));
      return `${clamped}% → temperature = ${(clamped / 100).toFixed(2)}`;
    }

    return el(
      'div',
      { className: 'wd-follow-box stack-xs' },
      el(
        'div',
        { className: 'checkbox-field' },
        el('input', {
          id: checkId,
          name: 'follow_provider_defaults',
          type: 'checkbox',
          checked: Boolean(draft.follow_provider_defaults),
          disabled,
          'aria-describedby': hintId,
          onChange: (e) => {
            draft.follow_provider_defaults = e.target.checked;
            onRerender();
          },
        }),
        el('label', {
          htmlFor: checkId,
          text: tr(
            '沿用 oMLX / 模型服务端默认参数（推荐）',
            'Follow oMLX / provider default parameters (Recommended)',
          ),
        }),
      ),
      el('p', {
        id: hintId,
        className: 'muted-text',
        text: tr(
          '勾选后，Workdeck 调用模型时不发送 max_tokens 与 temperature，直接沿用 oMLX 或模型服务端自身配置的默认参数。',
          'When checked, Workdeck omits max_tokens and temperature so oMLX or your provider defaults apply directly.',
        ),
      }),
      !draft.follow_provider_defaults
        ? el(
            'div',
            { className: 'form-row-2 wd-custom-params' },
            el(
              'div',
              { className: 'field' },
              el('label', {
                htmlFor: maxTokId,
                text: tr('最大输出 Tokens (128–131072)', 'Max Tokens (128–131072)'),
              }),
              el('input', {
                id: maxTokId,
                name: 'max_tokens',
                type: 'number',
                min: '128',
                max: '131072',
                step: '128',
                inputmode: 'numeric',
                disabled,
                value: draft.max_tokens || '',
                placeholder: tr('留空沿用默认，例如 2048', 'Blank for default, e.g. 2048'),
                onInput: (e) => {
                  draft.max_tokens = e.target.value;
                },
              }),
            ),
            el(
              'div',
              { className: 'field' },
              el('label', {
                htmlFor: tempId,
                text: tr('温度百分比 (0–200 → 0.00–2.00)', 'Temperature % (0–200 → 0.00–2.00)'),
              }),
              el('input', {
                id: tempId,
                name: 'temperature_pct',
                type: 'number',
                min: '0',
                max: '200',
                step: '5',
                inputmode: 'numeric',
                disabled,
                value: draft.temperature_pct || '',
                placeholder: tr('留空沿用默认，例如 20', 'Blank for default, e.g. 20'),
                onInput: (e) => {
                  draft.temperature_pct = e.target.value;
                  tempPreview.textContent = formatTempPreview(e.target.value);
                },
              }),
              tempPreview,
            ),
          )
        : null,
    );
  }

  function renderCompanyDefaultSummaryCard({ orgModel, probeState, onRerender }) {
    const model = orgModel || {};
    const mode = normalizeProviderMode(model.provider_mode);
    const follow = isFollowingDefaults(model);
    const paramSummary = follow
      ? tr('遵循服务端默认参数', 'Follow provider defaults')
      : [
          model.max_tokens != null ? `max_tokens=${model.max_tokens}` : null,
          model.temperature_pct != null
            ? `temperature=${(Number(model.temperature_pct) / 100).toFixed(2)}`
            : null,
        ]
          .filter(Boolean)
          .join(' · ') || tr('自定义参数', 'Custom params');

    const testBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary btn-sm',
      disabled: probeState.loading,
      text: probeState.loading
        ? tr('正在测试连接…', 'Testing Connection…')
        : tr('测试连接', 'Test Connection'),
      onClick: async () => {
        const res = await runModelProbe(null, probeState, 'company_default', onRerender);
        if (res?.reachable) {
          notify?.(
            tr(
              `公司默认模型连接正常 (${res.latency_ms ?? 0}ms)。`,
              `Company default model reachable (${res.latency_ms ?? 0}ms).`,
            ),
            'ok',
          );
        } else if (res) {
          notify?.(
            tr(
              `公司默认模型未连通：${res.error || '不可达'}`,
              `Company default model unreachable: ${res.error || 'offline'}`,
            ),
            'warn',
          );
        }
      },
    });

    return el(
      'div',
      { className: 'wd-company-summary stack-sm' },
      el(
        'div',
        { className: 'title-row' },
        el('strong', { text: tr('公司默认 AI 模型摘要（只读）', 'Company Default AI Model Summary (Read-Only)') }),
        el('span', {
          className: `status-pill ${model.enabled ? 'status-ok' : 'status-neutral'}`,
          text: model.enabled ? tr('已启用', 'Enabled') : tr('未启用 · 离线回退', 'Disabled · Offline fallback'),
        }),
      ),
      el(
        'dl',
        { className: 'consent-details' },
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('接入模式', 'Provider Mode') }),
          el('dd', {
            text:
              mode === 'open_ai_compatible'
                ? tr('外部 API Key（OpenAI 兼容）', 'External API Key (OpenAI-Compatible)')
                : tr('本机 oMLX（回环本地推理）', 'Local oMLX (Loopback Inference)'),
          }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('提供商', 'Provider') }),
          el('dd', { text: model.provider_name || (mode === 'local_omlx' ? 'oMLX' : '—') }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('服务地址', 'Base URL') }),
          el('dd', { className: 'mono', text: model.base_url || '—' }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('默认模型', 'Model') }),
          el('dd', {
            className: 'mono',
            text: model.model || tr('自动选择首个模型 (Auto)', 'Auto-select first model'),
          }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('推理参数', 'Parameters') }),
          el('dd', { text: paramSummary }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('公司密钥状态', 'Company API Key') }),
          el('dd', {
            text: model.api_key_configured
              ? tr('已由管理员安全配置（密钥永不向成员暴露）', 'Configured by admin (never exposed to members)')
              : tr('未配置密钥', 'No key configured'),
          }),
        ),
      ),
      el('div', { className: 'wd-probe-row' }, testBtn, renderProbeStatusPill(probeState)),
    );
  }

  function renderModeRadioCards({ groupName, idPrefix, selectedMode, allowCompanyDefault, disabled, onSelect }) {
    const cards = [
      {
        mode: 'local_omlx',
        titleZh: '本机 oMLX（本地运行 · 无云端外传）',
        titleEn: 'Local oMLX (Loopback · No Cloud Upload)',
        descZh: '直连本机回环 oMLX 服务，文档与消息不离开本机。无云端 API 计费（设备与电费成本：未知）。',
        descEn: 'Connect to local loopback oMLX. No cloud API fee (power/hardware cost: unknown).',
      },
      {
        mode: 'open_ai_compatible',
        titleZh: '外部 API Key（OpenAI 兼容）',
        titleEn: 'External API Key (OpenAI-Compatible)',
        descZh: '支持 OpenAI、DeepSeek、通义千问 DashScope、OpenRouter、SiliconFlow 或自定义网关。',
        descEn: 'Connect OpenAI, DeepSeek, Qwen DashScope, OpenRouter, SiliconFlow, or any custom gateway.',
      },
    ];
    if (allowCompanyDefault) {
      cards.push({
        mode: 'company_default',
        titleZh: '跟随公司默认设置',
        titleEn: 'Follow Company Default',
        descZh: '直接沿用管理员统一配置的公司模型与密钥，个人无需重复配置。',
        descEn: 'Inherit the organization default model managed by admins without exposing company keys.',
      });
    }

    return el(
      'fieldset',
      { className: 'wd-mode-fieldset' },
      el('legend', { text: tr('选择 AI 模型接入方式', 'Select AI Model Provider Mode') }),
      el(
        'div',
        { className: `wd-mode-grid${allowCompanyDefault ? ' is-three' : ' is-two'}` },
        ...cards.map((c) => {
          const radioId = `${idPrefix}-mode-${c.mode}`;
          const checked = selectedMode === c.mode;
          return el(
            'div',
            { className: `wd-mode-card${checked ? ' is-selected' : ''}${disabled ? ' is-disabled' : ''}` },
            el('input', {
              id: radioId,
              name: groupName,
              type: 'radio',
              value: c.mode,
              checked,
              disabled,
              onChange: () => {
                if (!disabled) onSelect(c.mode);
              },
            }),
            el(
              'label',
              { htmlFor: radioId, className: 'wd-mode-label' },
              el('strong', { text: language() === 'zh' ? c.titleZh : c.titleEn }),
              el('span', {
                className: 'muted-text',
                text: language() === 'zh' ? c.descZh : c.descEn,
              }),
            ),
          );
        }),
      ),
    );
  }

  // ==========================================================================
  // Tab 1: General Preferences
  // ==========================================================================

  function renderGeneralTab() {
    const langId = 'settings-gen-lang';
    const curId = 'settings-gen-currency';
    const landId = 'settings-gen-landing';
    const notifyId = 'settings-gen-notify';
    const hourId = 'settings-gen-briefing-hour';

    const formEl = el(
      'form',
      {
        id: 'settings-general-form',
        className: 'stack-md',
        'aria-labelledby': 'settings-general-heading',
        onSubmit: async (e) => {
          e.preventDefault();
          if (savingGeneral) return;
          savingGeneral = true;
          setStatusBanner('');
          render();
          try {
            const payload = {
              preferences: {
                onboarding_completed: generalDraft.onboarding_completed,
                default_currency: generalDraft.default_currency,
                default_language: generalDraft.default_language,
                landing_view: generalDraft.landing_view,
                desktop_notifications: generalDraft.desktop_notifications,
                briefing_hour_local: Number(generalDraft.briefing_hour_local),
              },
            };
            const updated = await api('/api/settings/personal', {
              method: 'POST',
              body: payload,
            });
            hydrateDrafts(updated);
            if (generalDraft.default_language === 'zh' || generalDraft.default_language === 'en') {
              setLanguage?.(generalDraft.default_language, true);
            } else {
              const orgLang = updated?.org_defaults?.default_language;
              if (orgLang === 'zh' || orgLang === 'en') {
                setLanguage?.(orgLang, false);
              }
            }
            onDesktopNotificationsChange?.(generalDraft.desktop_notifications);
            onSettingsSaved?.(updated);
            const msg = tr('基础设置已保存。', 'General preferences saved.');
            setStatusBanner(`✓ ${msg}`, 'ok');
            notify?.(msg, 'ok');
          } catch (err) {
            setStatusBanner(`✕ ${err.message}`, 'danger');
            notify?.(err.message, 'danger');
          } finally {
            savingGeneral = false;
            render();
          }
        },
      },
      el(
        'section',
        { className: 'panel-card stack-md' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            null,
            el('h2', { id: 'settings-general-heading', text: tr('基础偏好设置', 'General Workspace Preferences') }),
            el('p', {
              className: 'muted-text',
              text: tr(
                '自定义界面语言、默认币种、启动默认首页与每日简报提醒时间。',
                'Customize your interface language, default currency, landing page, and daily briefing schedule.',
              ),
            }),
          ),
        ),
        el(
          'div',
          { className: 'form-row-2' },
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: langId, text: tr('界面语言', 'Interface Language') }),
            el(
              'select',
              {
                id: langId,
                name: 'default_language',
                onChange: (e) => {
                  generalDraft.default_language = e.target.value;
                },
              },
              el('option', {
                value: '',
                selected: generalDraft.default_language === '',
                text: tr('跟随公司默认', 'Follow Company Default'),
              }),
              el('option', {
                value: 'zh',
                selected: generalDraft.default_language === 'zh',
                text: '简体中文',
              }),
              el('option', {
                value: 'en',
                selected: generalDraft.default_language === 'en',
                text: 'English',
              }),
            ),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: curId, text: tr('默认币种', 'Default Currency') }),
            el(
              'select',
              {
                id: curId,
                name: 'default_currency',
                onChange: (e) => {
                  generalDraft.default_currency = e.target.value;
                },
              },
              ...CURRENCIES.map((c) =>
                el('option', {
                  value: c,
                  selected: generalDraft.default_currency === c,
                  text: c,
                }),
              ),
            ),
          ),
        ),
        el(
          'div',
          { className: 'form-row-2' },
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: landId, text: tr('默认首页', 'Default Landing View') }),
            el(
              'select',
              {
                id: landId,
                name: 'landing_view',
                onChange: (e) => {
                  generalDraft.landing_view = e.target.value;
                },
              },
              ...PERSONAL_LANDING_VIEWS.map((v) =>
                el('option', {
                  value: v.value,
                  selected: generalDraft.landing_view === v.value,
                  text: language() === 'zh' ? v.zh : v.en,
                }),
              ),
            ),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: hourId, text: tr('每日简报时间（本地时钟）', 'Daily Briefing Hour (Local)') }),
            el(
              'select',
              {
                id: hourId,
                name: 'briefing_hour_local',
                className: 'tabular',
                onChange: (e) => {
                  generalDraft.briefing_hour_local = Number(e.target.value);
                },
              },
              ...Array.from({ length: 24 }, (_, hr) =>
                el('option', {
                  value: String(hr),
                  selected: Number(generalDraft.briefing_hour_local) === hr,
                  text: formatHour(hr),
                }),
              ),
            ),
          ),
        ),
        el(
          'div',
          { className: 'checkbox-field' },
          el('input', {
            id: notifyId,
            name: 'desktop_notifications',
            type: 'checkbox',
            checked: Boolean(generalDraft.desktop_notifications),
            onChange: (e) => {
              generalDraft.desktop_notifications = e.target.checked;
            },
          }),
          el('label', {
            htmlFor: notifyId,
            text: tr(
              '启用桌面通知提醒（到期提醒、后台消息与 L2 人工签批）',
              'Enable desktop notifications (due reminders, background messages & L2 approvals)',
            ),
          }),
        ),
        el(
          'div',
          { className: 'wd-settings-actions' },
          el('button', {
            type: 'submit',
            className: 'btn btn-primary btn-sm',
            disabled: savingGeneral,
            text: savingGeneral
              ? tr('正在保存…', 'Saving…')
              : tr('保存基础设置', 'Save General Settings'),
          }),
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-sm',
            text: tr('重新打开首次启动向导', 'Reopen First-Launch Setup Wizard'),
            onClick: () => openOnboardingDialog(true),
          }),
        ),
      ),
    );

    return el('div', { className: 'wd-settings-panel-inner stack-md' }, formEl);
  }

  // ==========================================================================
  // Tab 2: AI Model & Providers
  // ==========================================================================

  function renderModelTab() {
    const canOverride = settingsData ? Boolean(settingsData.can_override_model) : true;
    const locked = !canOverride;
    const mode = normalizeProviderMode(personalModelDraft.provider_mode);

    const lockBanner = locked
      ? el(
          'div',
          { className: 'inline-banner tone-warn', role: 'status' },
          tr(
            '管理员已锁定 AI 模型配置为公司默认设置，当前账号无法覆盖个人模型。下方展示实际生效的公司默认配置并支持连接测试。',
            'Your administrator has locked AI model settings to Company Defaults. Personal overrides are disabled; inspect the active company model and test connectivity below.',
          ),
        )
      : null;

    let modeBody;
    if (locked || mode === 'company_default') {
      const companySummary = renderCompanyDefaultSummaryCard({
        orgModel: settingsData?.org_defaults?.default_model || settingsData?.effective_model || {},
        probeState: companyProbe,
        onRerender: render,
      });
      if (!locked) {
        const cdEnabledId = 'settings-pm-company-enabled';
        modeBody = el(
          'div',
          { className: 'stack-md' },
          el(
            'div',
            { className: 'checkbox-field' },
            el('input', {
              id: cdEnabledId,
              name: 'enabled',
              type: 'checkbox',
              checked: Boolean(personalModelDraft.enabled),
              onChange: (e) => {
                personalModelDraft.enabled = e.target.checked;
              },
            }),
            el('label', {
              htmlFor: cdEnabledId,
              text: tr(
                '启用公司默认 AI 模型推理（取消勾选则仅使用本机离线确定性回退）',
                'Enable company default AI inference (uncheck to use offline deterministic fallback only)',
              ),
            }),
          ),
          companySummary,
        );
      } else {
        modeBody = companySummary;
      }
    } else if (mode === 'local_omlx') {
      const enabledId = 'settings-pm-enabled';
      const urlId = 'settings-pm-url';
      const pathId = 'settings-pm-settings-path';
      modeBody = el(
        'div',
        { className: 'stack-md' },
        el(
          'div',
          { className: 'checkbox-field' },
          el('input', {
            id: enabledId,
            name: 'enabled',
            type: 'checkbox',
            checked: Boolean(personalModelDraft.enabled),
            onChange: (e) => {
              personalModelDraft.enabled = e.target.checked;
            },
          }),
          el('label', {
            htmlFor: enabledId,
            text: tr('启用本机 oMLX 模型推理', 'Enable local oMLX inference'),
          }),
        ),
        el(
          'div',
          { className: 'form-row-2' },
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: urlId, text: tr('本机 oMLX 地址 (Base URL)', 'Local oMLX Base URL') }),
            el('input', {
              id: urlId,
              name: 'base_url',
              type: 'url',
              required: true,
              className: 'mono-input',
              autocomplete: 'off',
              autocorrect: 'off',
              autocapitalize: 'none',
              spellcheck: 'false',
              value: personalModelDraft.base_url || 'http://127.0.0.1:8000',
              placeholder: 'http://127.0.0.1:8000',
              onInput: (e) => {
                personalModelDraft.base_url = e.target.value;
              },
            }),
            el('span', {
              className: 'field-hint',
              text: tr(
                '仅允许回环地址 (127.0.0.1 / localhost / [::1])。无云端 API 计费（设备与电费成本：未知）。',
                'Loopback only (127.0.0.1 / localhost / [::1]). No cloud API fee (power/hardware cost: unknown).',
              ),
            }),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', {
              htmlFor: pathId,
              text: tr('settings.json 绝对路径（可选）', 'settings.json Absolute Path (Optional)'),
            }),
            el('input', {
              id: pathId,
              name: 'settings_path',
              type: 'text',
              className: 'mono-input',
              maxlength: '1024',
              autocomplete: 'off',
              autocorrect: 'off',
              autocapitalize: 'none',
              spellcheck: 'false',
              value: personalModelDraft.settings_path || '',
              placeholder: '/Users/example/.omlx/settings.json',
              onInput: (e) => {
                personalModelDraft.settings_path = e.target.value;
              },
            }),
          ),
        ),
        renderMaskedApiKeyField({
          idPrefix: 'settings-pm',
          draft: personalModelDraft,
          disabled: false,
          optional: true,
          onRerender: render,
        }),
        renderModelDiscoveryAndPicker({
          idPrefix: 'settings-pm',
          draft: personalModelDraft,
          probeState: personalProbe,
          disabled: false,
          scope: 'personal',
          onRerender: render,
        }),
        renderFollowDefaultsSection({
          idPrefix: 'settings-pm',
          draft: personalModelDraft,
          disabled: false,
          onRerender: render,
        }),
      );
    } else {
      // open_ai_compatible
      const enabledId = 'settings-pm-enabled';
      const provNameId = 'settings-pm-provider-name';
      const urlId = 'settings-pm-url';
      modeBody = el(
        'div',
        { className: 'stack-md' },
        el(
          'div',
          { className: 'checkbox-field' },
          el('input', {
            id: enabledId,
            name: 'enabled',
            type: 'checkbox',
            checked: Boolean(personalModelDraft.enabled),
            onChange: (e) => {
              personalModelDraft.enabled = e.target.checked;
            },
          }),
          el('label', {
            htmlFor: enabledId,
            text: tr('启用外部 OpenAI 兼容 API 模型推理', 'Enable OpenAI-compatible API inference'),
          }),
        ),
        el(
          'div',
          { className: 'field' },
          el('span', { className: 'wd-field-title', text: tr('快捷提供商预设', 'Quick Provider Presets') }),
          renderPresetBar(personalModelDraft, false, () => {
            personalProbe = { loading: false, result: null, error: '' };
            render();
          }),
        ),
        el(
          'div',
          { className: 'form-row-2' },
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: provNameId, text: tr('提供商名称', 'Provider Display Name') }),
            el('input', {
              id: provNameId,
              name: 'provider_name',
              type: 'text',
              maxlength: '80',
              autocomplete: 'off',
              value: personalModelDraft.provider_name || '',
              placeholder: 'OpenAI / DeepSeek / DashScope',
              onInput: (e) => {
                personalModelDraft.provider_name = e.target.value;
              },
            }),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: urlId, text: tr('API Base URL', 'API Base URL') }),
            el('input', {
              id: urlId,
              name: 'base_url',
              type: 'url',
              required: true,
              className: 'mono-input',
              autocomplete: 'off',
              autocorrect: 'off',
              autocapitalize: 'none',
              spellcheck: 'false',
              value: personalModelDraft.base_url || '',
              placeholder: 'https://api.example.com/v1',
              onInput: (e) => {
                personalModelDraft.base_url = e.target.value;
              },
            }),
          ),
        ),
        renderMaskedApiKeyField({
          idPrefix: 'settings-pm',
          draft: personalModelDraft,
          disabled: false,
          optional: false,
          onRerender: render,
        }),
        renderModelDiscoveryAndPicker({
          idPrefix: 'settings-pm',
          draft: personalModelDraft,
          probeState: personalProbe,
          disabled: false,
          scope: 'personal',
          onRerender: render,
        }),
        renderFollowDefaultsSection({
          idPrefix: 'settings-pm',
          draft: personalModelDraft,
          disabled: false,
          onRerender: render,
        }),
      );
    }

    const formEl = el(
      'form',
      {
        id: 'settings-model-form',
        className: 'stack-md',
        'aria-labelledby': 'settings-model-heading',
        onSubmit: async (e) => {
          e.preventDefault();
          if (locked || savingModel) return;
          savingModel = true;
          setStatusBanner('');
          render();
          try {
            const modelPayload = buildModelUpdatePayload(personalModelDraft, true);
            const updated = await api('/api/settings/personal', {
              method: 'POST',
              body: { model: modelPayload },
            });
            hydrateDrafts(updated);
            onSettingsSaved?.(updated);
            const msg = tr('个人 AI 模型设置已保存，今日工作台已同步更新。', 'Personal AI model settings saved and synced.');
            setStatusBanner(`✓ ${msg}`, 'ok');
            notify?.(msg, 'ok');
          } catch (err) {
            setStatusBanner(`✕ ${err.message}`, 'danger');
            notify?.(err.message, 'danger');
          } finally {
            savingModel = false;
            render();
          }
        },
      },
      el(
        'section',
        { className: 'panel-card stack-md' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            null,
            el('h2', { id: 'settings-model-heading', text: tr('AI 模型与接入配置', 'AI Model & Provider Configuration') }),
            el('p', {
              className: 'muted-text',
              text: tr(
                '统一配置本机 oMLX、外部 OpenAI 兼容 API Key，或跟随公司默认模型；所有写操作仍受显式人工审批与 Cordon 策略约束。',
                'Configure local oMLX, an external OpenAI-compatible API Key, or follow Company Defaults; all mutations still require explicit approval.',
              ),
            }),
          ),
        ),
        lockBanner,
        renderModeRadioCards({
          groupName: 'personal_provider_mode',
          idPrefix: 'settings-pm',
          selectedMode: locked ? 'company_default' : mode,
          allowCompanyDefault: true,
          disabled: locked,
          onSelect: (nextMode) => {
            personalModelDraft.provider_mode = nextMode;
            if (nextMode === 'local_omlx' && !personalModelDraft.base_url.trim()) {
              personalModelDraft.base_url = 'http://127.0.0.1:8000';
            } else if (
              nextMode === 'open_ai_compatible' &&
              /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])/i.test(personalModelDraft.base_url.trim())
            ) {
              personalModelDraft.base_url = '';
            }
            personalProbe = { loading: false, result: null, error: '' };
            render();
          },
        }),
        modeBody,
        !locked
          ? el(
              'div',
              { className: 'wd-settings-actions' },
              el('button', {
                type: 'submit',
                className: 'btn btn-primary btn-sm',
                disabled: savingModel,
                text: savingModel
                  ? tr('正在保存…', 'Saving…')
                  : tr('保存模型配置', 'Save Model Settings'),
              }),
            )
          : null,
      ),
    );

    return el('div', { className: 'wd-settings-panel-inner stack-md' }, formEl);
  }

  // ==========================================================================
  // Tab 3: Company Defaults (Admin/Owner Editable, Member Read-Only)
  // ==========================================================================

  function renderCompanyTab() {
    const isAdmin = Boolean(settingsData?.is_admin);
    const readOnly = !isAdmin;
    const orgModel = orgDraft.default_model;
    const mode = normalizeProviderMode(orgModel.provider_mode) === 'open_ai_compatible'
      ? 'open_ai_compatible'
      : 'local_omlx';

    const langId = 'settings-org-lang';
    const curId = 'settings-org-currency';
    const landId = 'settings-org-landing';
    const overrideId = 'settings-org-allow-override';
    const enabledId = 'settings-org-model-enabled';
    const urlId = 'settings-org-model-url';
    const provNameId = 'settings-org-model-prov';
    const pathId = 'settings-org-model-path';

    const modelConfigSection = el(
      'div',
      { className: 'stack-md' },
      el(
        'div',
        { className: 'checkbox-field' },
        el('input', {
          id: enabledId,
          name: 'org_model_enabled',
          type: 'checkbox',
          checked: Boolean(orgModel.enabled),
          disabled: readOnly,
          onChange: (e) => {
            orgModel.enabled = e.target.checked;
          },
        }),
        el('label', {
          htmlFor: enabledId,
          text: tr('启用公司默认 AI 模型', 'Enable Company Default AI Model'),
        }),
      ),
      renderModeRadioCards({
        groupName: 'org_provider_mode',
        idPrefix: 'settings-org',
        selectedMode: mode,
        allowCompanyDefault: false,
        disabled: readOnly,
        onSelect: (nextMode) => {
          orgModel.provider_mode = nextMode;
          if (nextMode === 'local_omlx' && !orgModel.base_url.trim()) {
            orgModel.base_url = 'http://127.0.0.1:8000';
          } else if (
            nextMode === 'open_ai_compatible' &&
            /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])/i.test(orgModel.base_url.trim())
          ) {
            orgModel.base_url = '';
          }
          orgProbe = { loading: false, result: null, error: '' };
          render();
        },
      }),
      mode === 'open_ai_compatible'
        ? el(
            'div',
            { className: 'field' },
            el('span', { className: 'wd-field-title', text: tr('快捷提供商预设', 'Quick Provider Presets') }),
            renderPresetBar(orgModel, readOnly, () => {
              orgProbe = { loading: false, result: null, error: '' };
              render();
            }),
          )
        : null,
      el(
        'div',
        { className: 'form-row-2' },
        mode === 'open_ai_compatible'
          ? el(
              'div',
              { className: 'field' },
              el('label', { htmlFor: provNameId, text: tr('提供商名称', 'Provider Display Name') }),
              el('input', {
                id: provNameId,
                name: 'org_provider_name',
                type: 'text',
                maxlength: '80',
                disabled: readOnly,
                value: orgModel.provider_name || '',
                placeholder: 'OpenAI / DeepSeek / DashScope',
                onInput: (e) => {
                  orgModel.provider_name = e.target.value;
                },
              }),
            )
          : null,
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: urlId, text: tr('模型服务地址 (Base URL)', 'Model Base URL') }),
          el('input', {
            id: urlId,
            name: 'org_base_url',
            type: 'url',
            required: true,
            className: 'mono-input',
            autocomplete: 'off',
            autocorrect: 'off',
            autocapitalize: 'none',
            spellcheck: 'false',
            disabled: readOnly,
            value: orgModel.base_url || '',
            placeholder: mode === 'local_omlx' ? 'http://127.0.0.1:8000' : 'https://api.example.com/v1',
            onInput: (e) => {
              orgModel.base_url = e.target.value;
            },
          }),
        ),
        mode === 'local_omlx'
          ? el(
              'div',
              { className: 'field' },
              el('label', {
                htmlFor: pathId,
                text: tr('settings.json 绝对路径（可选）', 'settings.json Absolute Path (Optional)'),
              }),
              el('input', {
                id: pathId,
                name: 'org_settings_path',
                type: 'text',
                className: 'mono-input',
                maxlength: '1024',
                disabled: readOnly,
                value: orgModel.settings_path || '',
                placeholder: '/Users/example/.omlx/settings.json',
                onInput: (e) => {
                  orgModel.settings_path = e.target.value;
                },
              }),
            )
          : null,
      ),
      isAdmin
        ? renderMaskedApiKeyField({
            idPrefix: 'settings-org',
            draft: orgModel,
            disabled: false,
            optional: mode === 'local_omlx',
            onRerender: render,
          })
        : el(
            'div',
            { className: 'wd-key-status-row' },
            el('span', { className: 'muted-text', text: tr('公司模型密钥：', 'Company API Key:') }),
            el('span', {
              className: orgModel.api_key_configured ? 'status-pill status-ok' : 'badge-neutral',
              text: orgModel.api_key_configured
                ? tr('已由管理员安全保存', 'Configured by Admin')
                : tr('未配置密钥', 'Not Configured'),
            }),
          ),
      renderModelDiscoveryAndPicker({
        idPrefix: 'settings-org',
        draft: orgModel,
        probeState: orgProbe,
        disabled: readOnly,
        scope: 'org_defaults',
        onRerender: render,
      }),
      renderFollowDefaultsSection({
        idPrefix: 'settings-org',
        draft: orgModel,
        disabled: readOnly,
        onRerender: render,
      }),
    );

    const formEl = el(
      'form',
      {
        id: 'settings-org-form',
        className: 'stack-md',
        'aria-labelledby': 'settings-org-heading',
        onSubmit: async (e) => {
          e.preventDefault();
          if (readOnly || savingOrg) return;
          savingOrg = true;
          setStatusBanner('');
          render();
          try {
            const payload = {
              default_language: orgDraft.default_language,
              default_currency: orgDraft.default_currency,
              default_landing_view: orgDraft.default_landing_view,
              allow_personal_model_override: Boolean(orgDraft.allow_personal_model_override),
              default_model: buildModelUpdatePayload(orgDraft.default_model, false),
            };
            const res = await api('/api/settings/org-defaults', {
              method: 'POST',
              body: payload,
            });
            const merged = {
              ...(settingsData || {}),
              org_defaults: res?.org_defaults || settingsData?.org_defaults,
              effective_model: res?.effective_model || settingsData?.effective_model,
              can_override_model: Boolean(
                settingsData?.is_admin ||
                  (res?.org_defaults
                    ? res.org_defaults.allow_personal_model_override !== false
                    : orgDraft.allow_personal_model_override),
              ),
            };
            hydrateDrafts(merged);
            onSettingsSaved?.(merged);
            const msg = tr('公司默认设置已保存并生效。', 'Company default settings saved.');
            setStatusBanner(`✓ ${msg}`, 'ok');
            notify?.(msg, 'ok');
          } catch (err) {
            setStatusBanner(`✕ ${err.message}`, 'danger');
            notify?.(err.message, 'danger');
          } finally {
            savingOrg = false;
            render();
          }
        },
      },
      el(
        'section',
        { className: 'panel-card stack-md' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            null,
            el('h2', { id: 'settings-org-heading', text: tr('公司默认设置', 'Company Defaults') }),
            el('p', {
              className: 'muted-text',
              text: tr(
                '统一配置组织默认语言、币种、落地页以及共享默认 AI 模型，并控制成员是否允许覆盖个人模型。',
                'Manage organization default language, currency, landing view, shared AI model, and member override policy.',
              ),
            }),
          ),
          el('span', {
            className: isAdmin ? 'status-pill status-ok' : 'status-pill status-warn',
            text: isAdmin ? tr('管理员可编辑', 'Admin Editable') : tr('仅管理员可修改', 'Admin Only'),
          }),
        ),
        el(
          'div',
          { className: 'form-row-3' },
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: langId, text: tr('公司默认语言', 'Company Language') }),
            el(
              'select',
              {
                id: langId,
                name: 'org_default_language',
                disabled: readOnly,
                onChange: (e) => {
                  orgDraft.default_language = e.target.value;
                },
              },
              el('option', { value: 'zh', selected: orgDraft.default_language === 'zh', text: '简体中文' }),
              el('option', { value: 'en', selected: orgDraft.default_language === 'en', text: 'English' }),
            ),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: curId, text: tr('公司默认币种', 'Company Currency') }),
            el(
              'select',
              {
                id: curId,
                name: 'org_default_currency',
                disabled: readOnly,
                onChange: (e) => {
                  orgDraft.default_currency = e.target.value;
                },
              },
              ...CURRENCIES.map((c) =>
                el('option', {
                  value: c,
                  selected: orgDraft.default_currency === c,
                  text: c,
                }),
              ),
            ),
          ),
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: landId, text: tr('公司默认首页', 'Company Landing View') }),
            el(
              'select',
              {
                id: landId,
                name: 'org_default_landing_view',
                disabled: readOnly,
                onChange: (e) => {
                  orgDraft.default_landing_view = e.target.value;
                },
              },
              ...ORG_LANDING_VIEWS.map((v) =>
                el('option', {
                  value: v.value,
                  selected: orgDraft.default_landing_view === v.value,
                  text: language() === 'zh' ? v.zh : v.en,
                }),
              ),
            ),
          ),
        ),
        el(
          'div',
          { className: 'checkbox-field' },
          el('input', {
            id: overrideId,
            name: 'allow_personal_model_override',
            type: 'checkbox',
            checked: Boolean(orgDraft.allow_personal_model_override),
            disabled: readOnly,
            onChange: (e) => {
              orgDraft.allow_personal_model_override = e.target.checked;
            },
          }),
          el('label', {
            htmlFor: overrideId,
            text: tr(
              '允许成员覆盖使用个人模型（关闭后非管理员成员将强制使用公司默认模型）',
              'Allow members to override with personal AI model (when unchecked, non-admin members use Company Default)',
            ),
          }),
        ),
        el('div', { className: 'sidebar-divider' }),
        el('h3', { className: 'subheading', text: tr('公司默认 AI 模型', 'Company Default AI Model') }),
        modelConfigSection,
        isAdmin
          ? el(
              'div',
              { className: 'wd-settings-actions' },
              el('button', {
                type: 'submit',
                className: 'btn btn-primary btn-sm',
                disabled: savingOrg,
                text: savingOrg
                  ? tr('正在保存…', 'Saving…')
                  : tr('保存公司默认设置', 'Save Company Defaults'),
              }),
            )
          : null,
      ),
    );

    return el('div', { className: 'wd-settings-panel-inner stack-md' }, formEl);
  }

  // ==========================================================================
  // Tab 4: Security & System
  // ==========================================================================

  function renderSecurityTab() {
    const anchor = settingsData?.authority_anchor || null;
    const isAdmin = Boolean(settingsData?.is_admin);
    const verInfo = getServerVersion?.() || {};

    let anchorBadgeClass = 'badge-neutral';
    let anchorBadgeText = tr('未配置独立锚点', 'Unanchored Local Mode');
    if (anchor?.configured) {
      if (anchor.rollback_detected) {
        anchorBadgeClass = 'status-pill status-danger';
        anchorBadgeText = tr('检测到快照回滚', 'Snapshot Rollback Detected');
      } else if (anchor.verified) {
        anchorBadgeClass = 'status-pill status-ok';
        anchorBadgeText = tr('防回滚锚点已验证', 'Detached Anchor Verified');
      } else {
        anchorBadgeClass = 'status-pill status-warn';
        anchorBadgeText = tr('独立锚点未通过校验', 'Anchor Unverified');
      }
    }

    const anchorCard = el(
      'section',
      { className: 'panel-card stack-sm' },
      el(
        'div',
        { className: 'card-header' },
        el(
          'div',
          null,
          el('h2', { text: tr('独立防回滚权威锚点', 'Detached Anti-Rollback Authority Anchor') }),
          el('p', {
            className: 'muted-text',
            text: tr(
              '独立于主快照之外的密码学顺序锚点，用于检测磁盘回滚并保护已撤回的目标与授权记录。',
              'Cryptographic out-of-band authority anchor detecting snapshot rollbacks and protecting revocations.',
            ),
          }),
        ),
        el('span', { className: anchorBadgeClass, text: anchorBadgeText }),
      ),
      el(
        'dl',
        { className: 'consent-details' },
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('状态', 'Status') }),
          el('dd', { text: anchorBadgeText }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('代数 / 序号', 'Generation / Sequence') }),
          el('dd', {
            className: 'mono tabular',
            text: anchor?.configured ? `g${anchor.generation ?? 0} #${anchor.sequence ?? 0}` : '—',
          }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('密钥标识', 'Key ID') }),
          el('dd', { className: 'mono', text: anchor?.key_id || '—' }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('链头哈希', 'Head Hash') }),
          el('dd', { className: 'mono digest-value', text: anchor?.head_hash || '—' }),
        ),
        anchor?.error
          ? el(
              'div',
              { className: 'detail-row' },
              el('dt', { text: tr('诊断信息', 'Detail') }),
              el('dd', { className: 'mono', text: String(anchor.error) }),
            )
          : null,
      ),
    );

    const securityActionsCard = el(
      'section',
      { className: 'panel-card stack-sm' },
      el(
        'div',
        { className: 'card-header' },
        el(
          'div',
          null,
          el('h2', { text: tr('账号安全与审计快捷入口', 'Account Security & Audit Shortcuts') }),
          el('p', {
            className: 'muted-text',
            text: tr(
              '管理两步验证 (TOTP 2FA)、修改账号密码、即时校验 Cordon SHA-256 审计哈希链或导出审计日志。',
              'Manage 2FA (TOTP), update your password, verify the Cordon SHA-256 audit chain, or export NDJSON logs.',
            ),
          }),
        ),
      ),
      el(
        'div',
        { className: 'btn-group' },
        el('button', {
          type: 'button',
          className: 'btn btn-primary btn-sm',
          text: tr('🔒 管理两步验证与密码 (2FA)', '🔒 Manage 2FA & Password'),
          onClick: () => openTotpDialog?.(),
        }),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-sm',
          disabled: auditFeedback.loading,
          text: auditFeedback.loading
            ? tr('正在校验审计链…', 'Verifying Audit Chain…')
            : tr('校验 SHA-256 审计链', 'Verify SHA-256 Audit Chain'),
          onClick: async () => {
            auditFeedback = { loading: true, text: '', tone: 'info' };
            render();
            try {
              if (isAdmin && typeof verifyAdminAuditChain === 'function') {
                await verifyAdminAuditChain();
                auditFeedback = {
                  loading: false,
                  text: tr('✓ 已触发完整管理员审计链与锚点校验（详见通讯录与运维控制台）。', '✓ Full admin audit chain & anchor verification completed.'),
                  tone: 'ok',
                };
              } else {
                const res = await api('/api/audit/verify');
                const ok = Boolean(res && res.valid !== false);
                auditFeedback = {
                  loading: false,
                  text: ok
                    ? tr(
                        `✓ Cordon SHA-256 审计链校验通过（共 ${res.count ?? res.entries ?? 0} 条记录）。`,
                        `✓ Cordon SHA-256 audit chain verified (${res.count ?? res.entries ?? 0} entries).`,
                      )
                    : tr('✕ 审计链校验发现异常，请立即核查。', '✕ Audit chain verification failed.'),
                  tone: ok ? 'ok' : 'danger',
                };
              }
            } catch (err) {
              auditFeedback = {
                loading: false,
                text: `✕ ${err.message}`,
                tone: 'danger',
              };
            }
            render();
          },
        }),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-sm',
          text: tr('导出审计日志 (NDJSON)', 'Export Audit NDJSON'),
          onClick: () => exportAuditJsonl?.(),
        }),
        isAdmin
          ? el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-sm',
              text: tr('打开通讯录与企业运维', 'Open Directory & Admin Ops'),
              onClick: () => openView?.('directory'),
            })
          : null,
      ),
      auditFeedback.text
        ? el('div', {
            className: `inline-banner tone-${auditFeedback.tone}`,
            role: 'status',
            text: auditFeedback.text,
          })
        : null,
    );

    const charterCard = el(
      'section',
      { className: 'panel-card stack-sm' },
      el(
        'div',
        { className: 'card-header' },
        el(
          'div',
          null,
          el('h2', {
            text: tr(
              'V4.0 治理宪章 · 目标谁定义 · 错了谁发现 · 代价谁承担',
              'V4.0 Governance Charter · Goals · Detection · Cost',
            ),
          }),
          el('p', {
            className: 'muted-text',
            text: tr(
              'Workdeck 以三问治理约束全部个人助理、企业 Copilot 与自记经营账本能力。',
              'Workdeck governs every personal assistant, enterprise copilot, and ledger surface with three explicit accountability questions.',
            ),
          }),
        ),
        el('span', { className: 'risk-pill risk-l0', text: 'V4.0 Charter' }),
      ),
      el(
        'div',
        { className: 'wd-charter-grid' },
        el(
          'article',
          { className: 'wd-charter-item' },
          el('h3', { text: tr('1. 目标谁定义', '1. Who defines the goal?') }),
          el('p', {
            className: 'muted-text',
            text: tr(
              '仅由您本人（或明确授权的组织所有者）显式声明 G0–G5 目标。模型与 Agent 只在冻结契约内起草提案，绝不擅自改写目标或自行扩权。',
              'Only you (or authorized owners) declare G0–G5 goals. Models and agents draft proposals inside frozen contracts and never rewrite goals or escalate authority.',
            ),
          }),
        ),
        el(
          'article',
          { className: 'wd-charter-item' },
          el('h3', { text: tr('2. 错了谁发现', '2. Who catches mistakes?') }),
          el('p', {
            className: 'muted-text',
            text: tr(
              '写操作必须经本人逐项审批或 Ed25519 L2 签批，配合 SHA-256 审计链与独立防回滚锚点；自记经营账本始终标明为内部记录，不等同权威外部实收凭证。',
              'Mutations require explicit approval or Ed25519 L2 consent, verified by SHA-256 audit chains and detached anti-rollback anchors; self-recorded ledgers are never conflated with external verified receipts.',
            ),
          }),
        ),
        el(
          'article',
          { className: 'wd-charter-item' },
          el('h3', { text: tr('3. 代价谁承担', '3. Who bears the cost?') }),
          el('p', {
            className: 'muted-text',
            text: tr(
              '诚实披露成本：本机推理无云端 API 计费，但设备折旧与电费成本标记为「未知」而非「零成本」；外部 API 由对应密钥持有人承担账单；高危 L3 操作永久硬拒绝。',
              'Costs are stated honestly: local inference has no cloud API fee while hardware/power cost is marked unknown (never "free"); external API keys bill the key holder; L3 destructive operations are hard-denied.',
            ),
          }),
        ),
      ),
    );

    const systemCard = el(
      'section',
      { className: 'panel-card stack-sm' },
      el(
        'div',
        { className: 'card-header' },
        el('h2', { text: tr('系统版本与开源路线图', 'System Version & Visual Roadmap') }),
        el('span', {
          className: 'version-pill mono tabular',
          text: verInfo.version || 'Workdeck',
        }),
      ),
      el(
        'dl',
        { className: 'consent-details' },
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('Workdeck 版本', 'Workdeck Version') }),
          el('dd', {
            className: 'mono tabular',
            text: [verInfo.version || '—', verInfo.meta || ''].filter(Boolean).join(' · '),
          }),
        ),
        el(
          'div',
          { className: 'detail-row' },
          el('dt', { text: tr('许可协议', 'License') }),
          el('dd', { className: 'mono', text: 'MIT OR Apache-2.0' }),
        ),
      ),
      el(
        'div',
        { className: 'btn-group' },
        el('a', {
          className: 'btn btn-secondary btn-sm',
          href: VISUAL_ROADMAP_URL,
          target: '_blank',
          rel: 'noopener noreferrer',
          text: tr('查看 GitHub 可视化路线图 (ROADMAP.md) ↗', 'View GitHub Visual Roadmap (ROADMAP.md) ↗'),
        }),
        el('a', {
          className: 'btn btn-secondary btn-sm',
          href: '/api/openapi.json',
          target: '_blank',
          rel: 'noopener noreferrer',
          text: tr('OpenAPI 3.1 规范 ↗', 'OpenAPI 3.1 Spec ↗'),
        }),
      ),
    );

    return el(
      'div',
      { className: 'wd-settings-panel-inner stack-md' },
      el('div', { className: 'wd-security-grid' }, anchorCard, securityActionsCard),
      charterCard,
      systemCard,
    );
  }

  // ==========================================================================
  // Main Settings View Renderer (Accessible ARIA Tablist)
  // ==========================================================================

  function render() {
    const root = byId('settings-root');
    if (!root) return;

    if (loadingSettings && !settingsData) {
      replaceNodes(
        root,
        el(
          'section',
          { className: 'panel-card' },
          el('p', { className: 'muted-text', text: tr('正在读取设置中心配置…', 'Loading settings…') }),
        ),
      );
      return;
    }

    if (loadError && !settingsData) {
      replaceNodes(
        root,
        el(
          'section',
          { className: 'panel-card stack-sm' },
          el('div', { className: 'inline-banner tone-danger', role: 'alert', text: loadError }),
          el(
            'div',
            null,
            el('button', {
              type: 'button',
              className: 'btn btn-secondary btn-sm',
              text: tr('重试加载', 'Retry'),
              onClick: () => open(),
            }),
          ),
        ),
      );
      return;
    }

    const tabs = [
      { key: 'general', label: tr('基础设置', 'General') },
      { key: 'model', label: tr('AI 模型与接入', 'AI Model & Providers') },
      { key: 'company', label: tr('公司默认设置', 'Company Defaults') },
      { key: 'security', label: tr('安全与系统', 'Security & System') },
    ];

    const activateTab = (tabKey, focusTab = false) => {
      activeTab = tabKey;
      render();
      const tabBtn = byId(`settings-tab-${tabKey}`);
      if (tabBtn) {
        tabBtn.scrollIntoView({ block: 'nearest', inline: 'nearest' });
        if (focusTab) tabBtn.focus();
      }
    };

    const tablist = el(
      'div',
      {
        className: 'wd-settings-tablist',
        role: 'tablist',
        'aria-label': tr('设置中心分组标签', 'Settings sections'),
      },
      ...tabs.map((tab, idx) => {
        const selected = activeTab === tab.key;
        return el('button', {
          type: 'button',
          id: `settings-tab-${tab.key}`,
          className: 'wd-settings-tab',
          role: 'tab',
          'aria-selected': String(selected),
          tabIndex: selected ? 0 : -1,
          text: tab.label,
          onClick: () => activateTab(tab.key, false),
          onKeydown: (e) => {
            if (e.key === 'ArrowRight') {
              e.preventDefault();
              activateTab(tabs[(idx + 1) % tabs.length].key, true);
            } else if (e.key === 'ArrowLeft') {
              e.preventDefault();
              activateTab(tabs[(idx - 1 + tabs.length) % tabs.length].key, true);
            } else if (e.key === 'Home') {
              e.preventDefault();
              activateTab(tabs[0].key, true);
            } else if (e.key === 'End') {
              e.preventDefault();
              activateTab(tabs[tabs.length - 1].key, true);
            }
          },
        });
      }),
    );

    let panelContent;
    if (activeTab === 'general') panelContent = renderGeneralTab();
    else if (activeTab === 'model') panelContent = renderModelTab();
    else if (activeTab === 'company') panelContent = renderCompanyTab();
    else panelContent = renderSecurityTab();

    const tabpanel = el(
      'div',
      {
        id: `settings-panel-${activeTab}`,
        className: 'wd-settings-panel',
        role: 'tabpanel',
        'aria-labelledby': `settings-tab-${activeTab}`,
      },
      panelContent,
    );

    replaceNodes(root, el('div', { className: 'wd-settings-shell stack-md' }, tablist, tabpanel));
  }

  // ==========================================================================
  // First-Launch Onboarding Dialog (#personal-onboarding-dialog)
  // ==========================================================================

  function ensureOnboardingDialogWiring() {
    const dialog = byId('personal-onboarding-dialog');
    if (!dialog || dialog.dataset.wdWired === '1') return dialog;
    dialog.dataset.wdWired = '1';
    dialog.addEventListener('close', () => {
      dialog.returnValue = '';
      onDialogClose?.();
    });
    return dialog;
  }

  function renderOnboardingDialog() {
    const shell = byId('onboarding-dialog-shell');
    if (!shell) return;
    const dialog = byId('personal-onboarding-dialog');
    const canOverride = settingsData ? Boolean(settingsData.can_override_model) : true;
    const prefs = onboardingDraft.preferences;
    const model = onboardingDraft.model;
    const mode = normalizeProviderMode(model.provider_mode);

    const header = el(
      'header',
      { className: 'dialog-header wd-onboarding-header' },
      el(
        'div',
        { className: 'wd-onboarding-top' },
        el('span', { className: 'risk-pill risk-l0', text: tr('首次启动引导', 'First-Launch Setup') }),
        el('button', {
          type: 'button',
          className: 'btn btn-secondary btn-xs',
          'aria-label': tr('关闭向导', 'Close setup wizard'),
          text: '×',
          onClick: () => dialog?.close('dismiss'),
        }),
      ),
      el('h1', { id: 'onboarding-dialog-title', text: tr('欢迎使用 Workdeck', 'Welcome to Workdeck') }),
      el('p', {
        className: 'dialog-summary',
        text: tr(
          '两步完成工作台基础偏好与 AI 模型连接配置；后续随时可在左侧「设置」中心修改。',
          'Configure your base workspace preferences and AI model connection in two quick steps. You can update everything anytime in Settings.',
        ),
      }),
    );

    const errorBanner = onboardingDraft.error
      ? el('div', { className: 'inline-banner tone-danger', role: 'alert', text: onboardingDraft.error })
      : null;

    // Section 1: Base Preferences
    const sec1 = el(
      'section',
      { className: 'wd-onboarding-section stack-sm', 'aria-labelledby': 'ob-sec1-heading' },
      el('h2', { id: 'ob-sec1-heading', className: 'subheading', text: tr('1. 基础工作台偏好', '1. Base Preferences') }),
      el(
        'div',
        { className: 'form-row-2' },
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: 'ob-lang', text: tr('界面语言', 'Interface Language') }),
          el(
            'select',
            {
              id: 'ob-lang',
              name: 'ob_default_language',
              onChange: (e) => {
                prefs.default_language = e.target.value;
              },
            },
            el('option', {
              value: '',
              selected: prefs.default_language === '',
              text: tr('跟随公司默认', 'Follow Company Default'),
            }),
            el('option', { value: 'zh', selected: prefs.default_language === 'zh', text: '简体中文' }),
            el('option', { value: 'en', selected: prefs.default_language === 'en', text: 'English' }),
          ),
        ),
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: 'ob-currency', text: tr('默认币种', 'Default Currency') }),
          el(
            'select',
            {
              id: 'ob-currency',
              name: 'ob_default_currency',
              onChange: (e) => {
                prefs.default_currency = e.target.value;
              },
            },
            ...CURRENCIES.map((c) =>
              el('option', { value: c, selected: prefs.default_currency === c, text: c }),
            ),
          ),
        ),
      ),
      el(
        'div',
        { className: 'form-row-2' },
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: 'ob-landing', text: tr('默认首页', 'Default Landing View') }),
          el(
            'select',
            {
              id: 'ob-landing',
              name: 'ob_landing_view',
              onChange: (e) => {
                prefs.landing_view = e.target.value;
              },
            },
            ...PERSONAL_LANDING_VIEWS.map((v) =>
              el('option', {
                value: v.value,
                selected: prefs.landing_view === v.value,
                text: language() === 'zh' ? v.zh : v.en,
              }),
            ),
          ),
        ),
        el(
          'div',
          { className: 'field' },
          el('label', { htmlFor: 'ob-briefing-hour', text: tr('每日简报时间', 'Daily Briefing Hour') }),
          el(
            'select',
            {
              id: 'ob-briefing-hour',
              name: 'ob_briefing_hour',
              className: 'tabular',
              onChange: (e) => {
                prefs.briefing_hour_local = Number(e.target.value);
              },
            },
            ...Array.from({ length: 24 }, (_, hr) =>
              el('option', {
                value: String(hr),
                selected: Number(prefs.briefing_hour_local) === hr,
                text: formatHour(hr),
              }),
            ),
          ),
        ),
      ),
    );

    // Section 2: AI Model Choice
    let sec2Body;
    if (!canOverride) {
      sec2Body = el(
        'div',
        { className: 'stack-sm' },
        el('div', {
          className: 'inline-banner tone-info',
          role: 'status',
          text: tr(
            '当前工作区由管理员统一配置公司默认 AI 模型，您可直接进入工作台。',
            'Your workspace administrator manages the Company Default AI model. You are ready to enter the workspace.',
          ),
        }),
        renderCompanyDefaultSummaryCard({
          orgModel: settingsData?.org_defaults?.default_model || settingsData?.effective_model || {},
          probeState: onboardingDraft.companyProbe,
          onRerender: renderOnboardingDialog,
        }),
      );
    } else {
      let detailPanel;
      if (mode === 'company_default') {
        const obCdEnabledId = 'ob-model-company-enabled';
        detailPanel = el(
          'div',
          { className: 'stack-sm' },
          el(
            'div',
            { className: 'checkbox-field' },
            el('input', {
              id: obCdEnabledId,
              name: 'ob_company_enabled',
              type: 'checkbox',
              checked: Boolean(model.enabled),
              onChange: (e) => {
                model.enabled = e.target.checked;
              },
            }),
            el('label', {
              htmlFor: obCdEnabledId,
              text: tr(
                '启用公司默认 AI 模型推理（取消勾选则使用离线回退）',
                'Enable company default AI inference (uncheck for offline fallback)',
              ),
            }),
          ),
          renderCompanyDefaultSummaryCard({
            orgModel: settingsData?.org_defaults?.default_model || {},
            probeState: onboardingDraft.companyProbe,
            onRerender: renderOnboardingDialog,
          }),
        );
      } else if (mode === 'local_omlx') {
        detailPanel = el(
          'div',
          { className: 'stack-sm' },
          el(
            'div',
            { className: 'field' },
            el('label', { htmlFor: 'ob-omlx-url', text: tr('本机 oMLX 地址 (Base URL)', 'Local oMLX Base URL') }),
            el('input', {
              id: 'ob-omlx-url',
              name: 'ob_base_url',
              type: 'url',
              required: true,
              className: 'mono-input',
              autocomplete: 'off',
              autocorrect: 'off',
              autocapitalize: 'none',
              spellcheck: 'false',
              value: model.base_url || 'http://127.0.0.1:8000',
              placeholder: 'http://127.0.0.1:8000',
              onInput: (e) => {
                model.base_url = e.target.value;
              },
            }),
          ),
          renderModelDiscoveryAndPicker({
            idPrefix: 'ob-model',
            draft: model,
            probeState: onboardingDraft.probe,
            disabled: false,
            scope: 'personal',
            onRerender: renderOnboardingDialog,
          }),
          renderFollowDefaultsSection({
            idPrefix: 'ob-model',
            draft: model,
            disabled: false,
            onRerender: renderOnboardingDialog,
          }),
        );
      } else {
        detailPanel = el(
          'div',
          { className: 'stack-sm' },
          el(
            'div',
            { className: 'field' },
            el('span', { className: 'wd-field-title', text: tr('快捷提供商预设', 'Quick Provider Presets') }),
            renderPresetBar(model, false, () => {
              onboardingDraft.probe = { loading: false, result: null, error: '', autoProbed: true };
              renderOnboardingDialog();
            }),
          ),
          el(
            'div',
            { className: 'form-row-2' },
            el(
              'div',
              { className: 'field' },
              el('label', { htmlFor: 'ob-prov-name', text: tr('提供商名称', 'Provider Name') }),
              el('input', {
                id: 'ob-prov-name',
                name: 'ob_provider_name',
                type: 'text',
                maxlength: '80',
                value: model.provider_name || '',
                placeholder: 'OpenAI / DeepSeek / DashScope',
                onInput: (e) => {
                  model.provider_name = e.target.value;
                },
              }),
            ),
            el(
              'div',
              { className: 'field' },
              el('label', { htmlFor: 'ob-api-url', text: tr('API Base URL', 'API Base URL') }),
              el('input', {
                id: 'ob-api-url',
                name: 'ob_base_url',
                type: 'url',
                required: true,
                className: 'mono-input',
                autocomplete: 'off',
                autocorrect: 'off',
                autocapitalize: 'none',
                spellcheck: 'false',
                value: model.base_url || '',
                placeholder: 'https://api.example.com/v1',
                onInput: (e) => {
                  model.base_url = e.target.value;
                },
              }),
            ),
          ),
          renderMaskedApiKeyField({
            idPrefix: 'ob-model',
            draft: model,
            disabled: false,
            optional: false,
            onRerender: renderOnboardingDialog,
          }),
          renderModelDiscoveryAndPicker({
            idPrefix: 'ob-model',
            draft: model,
            probeState: onboardingDraft.probe,
            disabled: false,
            scope: 'personal',
            onRerender: renderOnboardingDialog,
          }),
          renderFollowDefaultsSection({
            idPrefix: 'ob-model',
            draft: model,
            disabled: false,
            onRerender: renderOnboardingDialog,
          }),
        );
      }

      sec2Body = el(
        'div',
        { className: 'stack-sm' },
        renderModeRadioCards({
          groupName: 'ob_provider_mode',
          idPrefix: 'ob-model',
          selectedMode: mode,
          allowCompanyDefault: true,
          disabled: false,
          onSelect: (nextMode) => {
            model.provider_mode = nextMode;
            if (nextMode === 'local_omlx' && !model.base_url.trim()) {
              model.base_url = 'http://127.0.0.1:8000';
            } else if (
              nextMode === 'open_ai_compatible' &&
              /^http:\/\/(127\.0\.0\.1|localhost|\[::1\])/i.test(model.base_url.trim())
            ) {
              model.base_url = '';
            }
            onboardingDraft.probe = { loading: false, result: null, error: '', autoProbed: true };
            renderOnboardingDialog();
          },
        }),
        detailPanel,
      );
    }

    const sec2 = el(
      'section',
      { className: 'wd-onboarding-section stack-sm', 'aria-labelledby': 'ob-sec2-heading' },
      el('h2', { id: 'ob-sec2-heading', className: 'subheading', text: tr('2. AI 模型接入', '2. AI Model Setup') }),
      sec2Body,
    );

    const deferBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      disabled: savingOnboarding,
      text: tr('稍后在「设置」中配置', 'Configure Later in Settings'),
      onClick: async () => {
        if (savingOnboarding) return;
        savingOnboarding = true;
        onboardingDraft.error = '';
        renderOnboardingDialog();
        try {
          const basePrefs = prefsDraftFromPublic(settingsData?.preferences);
          const updated = await api('/api/settings/personal', {
            method: 'POST',
            body: {
              preferences: {
                ...basePrefs,
                onboarding_completed: true,
              },
            },
          });
          hydrateDrafts(updated);
          onSettingsSaved?.(updated);
          dialog?.close('deferred');
          render();
          notify?.(
            tr('您可以随时在左侧「设置」中心配置偏好与 AI 模型。', 'You can configure preferences and AI models anytime in Settings.'),
            'info',
          );
        } catch (err) {
          onboardingDraft.error = err.message || tr('保存失败', 'Save failed');
        } finally {
          savingOnboarding = false;
          renderOnboardingDialog();
        }
      },
    });

    const saveBtn = el('button', {
      type: 'submit',
      className: 'btn btn-primary',
      disabled: savingOnboarding,
      text: savingOnboarding
        ? tr('正在保存…', 'Saving…')
        : tr('保存并进入工作台', 'Save & Enter Workspace'),
    });

    const formEl = el(
      'form',
      {
        id: 'onboarding-setup-form',
        className: 'stack-md',
        'aria-labelledby': 'onboarding-dialog-title',
        onSubmit: async (e) => {
          e.preventDefault();
          if (savingOnboarding) return;
          savingOnboarding = true;
          onboardingDraft.error = '';
          renderOnboardingDialog();
          try {
            const payload = {
              preferences: {
                onboarding_completed: true,
                default_currency: prefs.default_currency,
                default_language: prefs.default_language,
                landing_view: prefs.landing_view,
                desktop_notifications: prefs.desktop_notifications,
                briefing_hour_local: Number(prefs.briefing_hour_local),
              },
            };
            if (canOverride) {
              payload.model = buildModelUpdatePayload(model, true);
            }
            const updated = await api('/api/settings/personal', {
              method: 'POST',
              body: payload,
            });
            hydrateDrafts(updated);
            if (prefs.default_language === 'zh' || prefs.default_language === 'en') {
              setLanguage?.(prefs.default_language, true);
            }
            onSettingsSaved?.(updated);
            dialog?.close('completed');
            render();
            notify?.(tr('初始配置已保存，欢迎进入工作台！', 'Setup saved. Welcome to Workdeck!'), 'ok');
            if (prefs.landing_view && prefs.landing_view !== 'settings') {
              openView?.(prefs.landing_view);
            }
          } catch (err) {
            onboardingDraft.error = err.message || tr('保存配置失败', 'Failed to save configuration');
          } finally {
            savingOnboarding = false;
            renderOnboardingDialog();
          }
        },
      },
      sec1,
      sec2,
      el('div', { className: 'dialog-actions' }, deferBtn, saveBtn),
    );

    replaceNodes(shell, header, errorBanner, formEl);
  }

  function openOnboardingDialog(manualReopen = false) {
    const dialog = ensureOnboardingDialogWiring();
    if (!dialog) return;
    onboardingDraft = {
      preferences: prefsDraftFromPublic(settingsData?.preferences),
      model: modelDraftFromPublic(settingsData?.model, true, true),
      probe: { loading: false, result: null, error: '', autoProbed: false },
      companyProbe: { loading: false, result: null, error: '' },
      error: '',
    };
    if (!manualReopen) {
      onboardingDraft.model.follow_provider_defaults = true;
    }
    renderOnboardingDialog();
    dialog.returnValue = '';
    if (!dialog.open) {
      dialog.showModal();
    }

    // Auto-probe local oMLX 127.0.0.1:8000 on open when in local_omlx mode & overridable
    const canOverride = settingsData ? Boolean(settingsData.can_override_model) : true;
    if (
      canOverride &&
      normalizeProviderMode(onboardingDraft.model.provider_mode) === 'local_omlx' &&
      !onboardingDraft.probe.autoProbed
    ) {
      onboardingDraft.probe.autoProbed = true;
      if (!onboardingDraft.model.base_url.trim()) {
        onboardingDraft.model.base_url = 'http://127.0.0.1:8000';
      }
      runModelProbe(onboardingDraft.model, onboardingDraft.probe, 'personal', renderOnboardingDialog).catch(
        () => {},
      );
    }
  }

  // ==========================================================================
  // Lifecycle & Public API
  // ==========================================================================

  async function load() {
    const seq = ++loadSeq;
    const who = actor?.() || null;
    loadingSettings = true;
    loadError = '';
    if (isActive?.()) render();
    try {
      const data = await api('/api/settings');
      if (seq !== loadSeq || (who && actor?.() !== who)) return settingsData;
      hydrateDrafts(data);
      return data;
    } catch (err) {
      if (seq === loadSeq) {
        loadError = err.message || tr('加载设置失败', 'Failed to load settings');
      }
      return settingsData;
    } finally {
      if (seq === loadSeq) {
        loadingSettings = false;
        if (isActive?.()) render();
      }
    }
  }

  async function open() {
    setStatusBanner('');
    await load();
    render();
  }

  function selectTab(tabKey) {
    if (['general', 'model', 'company', 'security'].includes(tabKey)) {
      activeTab = tabKey;
      if (isActive?.()) render();
    }
  }

  function checkFirstRun() {
    const currentActor = actor?.() || '__anon__';
    if (firstRunCheckedActor === currentActor) return;
    if (!settingsData) return;
    firstRunCheckedActor = currentActor;
    // Strict rule: auto-open ONCE ONLY when !demo && !onboarding_completed
    if (settingsData.demo) return;
    if (settingsData.preferences?.onboarding_completed) return;
    if (anyModalOpen?.()) return;
    openOnboardingDialog(false);
  }

  function translate() {
    if (isActive?.()) render();
    const dialog = byId('personal-onboarding-dialog');
    if (dialog?.open) renderOnboardingDialog();
  }

  function reset() {
    loadSeq++;
    settingsData = null;
    loadingSettings = false;
    loadError = '';
    firstRunCheckedActor = null;
    generalDraft = prefsDraftFromPublic(null);
    personalModelDraft = modelDraftFromPublic(null, true, true);
    orgDraft = orgDraftFromPublic(null);
    personalProbe = { loading: false, result: null, error: '' };
    companyProbe = { loading: false, result: null, error: '' };
    orgProbe = { loading: false, result: null, error: '' };
    auditFeedback = { loading: false, text: '', tone: 'info' };
    setStatusBanner('');
    const dialog = byId('personal-onboarding-dialog');
    if (dialog?.open) dialog.close();
  }

  return {
    load,
    open,
    selectTab,
    checkFirstRun,
    openOnboardingDialog,
    translate,
    reset,
    getSettings: () => settingsData,
  };
}
