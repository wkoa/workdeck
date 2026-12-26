// SPDX-License-Identifier: MIT OR Apache-2.0
// The server owns workflow state. Never cache a user's materials in browser storage.
import { createAgentThreadWorkbench, normalizeProviderMode } from './agent_thread.js';

const id = (name) => document.getElementById(name);

function appendNodes(parent, ...nodes) {
  if (!parent) return parent;
  for (const item of nodes) {
    if (item === null || item === undefined || item === false) continue;
    if (Array.isArray(item)) {
      appendNodes(parent, ...item);
    } else {
      parent.append(item);
    }
  }
  return parent;
}

function el(tag, className, ...content) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  appendNodes(node, ...content);
  return node;
}
const box = (name, ...children) => el('div', name, ...children);
const row = (...children) => box('pd-row', ...children);
const info = (text) => el('p', 'pd-info', text);
const heading = (text) => el('h2', '', text);
const tag = (text, tone = '') => el('span', 'pd-tag ' + tone, text);
const card = (...children) => el('section', 'pd-card', ...children);
const last = (list) => list[list.length - 1];
const split = (...children) => box('pd-row pd-split', ...children);
const label = (name, text) => {
  const n = el('label', '', text);
  n.htmlFor = name;
  return n;
};

function input(name, value, max, multiline = false) {
  const field = el(multiline ? 'textarea' : 'input');
  field.id = field.name = name;
  field.value = value || '';
  field.required = true;
  field.maxLength = max;
  field.addEventListener('input', () => field.setCustomValidity(''));
  return field;
}

function choice(name, items, value) {
  const field = el('select');
  field.name = field.id = name;
  for (const [key, text] of items) field.add(new Option(text, key));
  if (value) field.value = value;
  return field;
}

function field(title, control, hint) {
  const group = box('pd-field', label(control.id, title), control);
  if (hint) {
    const help = info(hint);
    help.id = control.id + '-hint';
    control.setAttribute('aria-describedby', help.id);
    appendNodes(group, help);
  }
  return group;
}

function checkbox(name, description, checked = false) {
  const control = el('input');
  control.name = control.id = name;
  control.type = 'checkbox';
  control.checked = checked;
  return [box('pd-check', control, label(name, description)), control];
}

function details(title, ...items) {
  return el('details', 'pd-details', el('summary', '', title), ...items);
}

function download(text, name) {
  const link = el('a');
  link.download = name + '.md';
  const url = URL.createObjectURL(new Blob([text], { type: 'text/markdown;charset=utf-8' }));
  link.href = url;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function key() {
  if (crypto.randomUUID) return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 15) | 64;
  bytes[8] = (bytes[8] & 63) | 128;
  const hex = [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('');
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join('-');
}

export function createPersonalDesk({
  api,
  language,
  actor,
  isActive,
  notify,
  onNotifyPermissionChange,
  onWorkspaceSideEffect,
  openSettings,
}) {
  const root = id('pd-content');
  const actions = id('pd-actions');
  const context = id('pd-context');
  const status = id('pd-status');
  const dialog = id('pd-dialog');
  const anchorBar = id('pd-anchor-bar') || el('div', 'pd-anchor-bar');
  anchorBar.id = 'pd-anchor-bar';
  anchorBar.hidden = true;
  if (!anchorBar.parentNode) status.before(anchorBar);
  const busyNotice = id('pd-busy-status') || el('p', 'pd-busy-notice');
  busyNotice.id = 'pd-busy-status';
  busyNotice.hidden = true;
  busyNotice.setAttribute('role', 'status');
  status.before(busyNotice);
  const tr = (zh, en) => (language() === 'zh' ? zh : en);
  const ruleLabel = (rule) =>
    ({
      inline_evidence: tr('在变更旁列出验证依据', 'Show verification evidence inline'),
      risks_first: tr('优先展示待核实项', 'Show open issues first'),
      followup_checklist: tr('为待核实项生成检查清单', 'Add follow-up checklists'),
    })[rule];
  const groupName = (group) =>
    ({
      fix: tr('修复', 'Fixes'),
      feature: tr('新增', 'Features'),
      pending: tr('待核实', 'Unverified'),
    })[group];
  const modeName = (mode) =>
    ({
      rules: tr('本地规则', 'Offline rules'),
      magpie: 'Magpie',
      cli: 'Codex CLI',
    })[mode];
  const verification = (s) =>
    ({
      passed: tr('已通过', 'Passed'),
      failed: tr('未通过', 'Failed'),
      missing: tr('缺证据', 'Missing evidence'),
      conflict: tr('记录冲突', 'Conflicting records'),
    })[s];
  let view, selectedProject, selectedTask, timer, pendingConfirm;
  let generation = 0,
    loadSeq = 0,
    busy = false;
  const busyLocks = new Set();
  const project = () => view?.desk.projects.find((p) => p.id === selectedProject);
  const activeTask = () => project()?.tasks.find((t) => t.id === selectedTask);

  function message(e) {
    if (e.status === 409)
      return tr('内容或版本已变化，请刷新并重新核对。', 'The version changed. Refresh and review again.');
    if (e.status === 403)
      return tr('当前身份或环境没有这项权限。', 'Unavailable for this account or environment.');
    if (e.status === 410) return tr('确认已过期，请重新预览。', 'Confirmation expired. Review again.');
    if (e.message === 'magpie_unavailable')
      return tr('无法连接本机 Magpie。请检查应用和端口。', 'Check the local Magpie app and port.');
    if (e.status >= 500)
      return tr(
        '保存失败。请刷新核对，未确认前不要重复执行。',
        'Save failed. Refresh and check the result before retrying.',
      );
    return e.message || tr('操作未完成。', 'Action incomplete.');
  }

  // A pending action is never queued implicitly. Other controls visibly wait;
  // only controls we locked are restored, keeping independent constraints intact.
  function syncBusyUI() {
    const waiting = tr('正在处理，请等待当前操作完成后再继续。', 'Working. Wait for the current action to finish before continuing.');
    const modalNotice = id('pd-form-busy');
    busyNotice.hidden = !busy || dialog.open;
    busyNotice.textContent = busyNotice.hidden ? '' : waiting;
    if (modalNotice) {
      modalNotice.hidden = !busy;
      modalNotice.textContent = busy ? waiting : '';
    }
    for (const area of [root, actions, dialog]) {
      area.setAttribute('aria-busy', String(busy));
      if (!busy) continue;
      for (const c of area.querySelectorAll('button,input,select,textarea')) {
        if (!c.disabled) {
          busyLocks.add(c);
          c.disabled = true;
        }
      }
    }
    if (!busy) {
      for (const c of busyLocks) c.disabled = false;
      busyLocks.clear();
    }
  }

  async function guard(control, run) {
    if (!isActive()) return;
    if (busy) {
      syncBusyUI();
      return;
    }
    const token = generation;
    busy = true;
    status.textContent = '';
    const issue = id('pd-form-error');
    if (issue) issue.textContent = '';
    syncBusyUI();
    try {
      await run();
    } catch (e) {
      if (token !== generation) return;
      if (e.status === 409) {
        dialog.close();
        await load().catch(() => {});
      }
      const outlet = (dialog.open && id('pd-form-error')) || status;
      outlet.textContent = message(e);
      outlet.className = 'pd-error';
    } finally {
      if (token === generation) {
        busy = false;
        syncBusyUI();
        // A just-opened dialog may have lost its autofocus while controls
        // were disabled. Do not focus an affirmative action automatically.
        if (dialog.open && !dialog.contains(document.activeElement))
          dialog.querySelector('.pd-modal > .pd-split button')?.focus();
      }
    }
  }

  function button(text, run, kind = 'secondary') {
    const b = el('button', 'btn btn-' + kind, text);
    b.type = 'button';
    b.addEventListener('click', () => guard(b, run));
    return b;
  }
  function form(title, submit, apply) {
    const node = el('form', 'pd-stack');
    node.method = 'post';
    node.action = '/api/personal/commands';
    node.setAttribute('aria-label', title);
    const save = el('button', 'btn btn-primary', submit);
    save.type = 'submit';
    node.addEventListener('submit', (event) => {
      event.preventDefault();
      const data = new FormData(node); // Snapshot before the guard disables inputs.
      guard(save, () => apply(data));
    });
    return [node, save];
  }
  function modal(title, ...body) {
    const h = heading(title);
    h.id = 'pd-dialog-title';
    const close = el('button', 'btn btn-secondary btn-sm', tr('关闭', 'Close'));
    close.type = 'button';
    close.addEventListener('click', () => {
      if (!busy) dialog.close();
    });
    const waiting = el('p', 'pd-busy-notice');
    waiting.id = 'pd-form-busy';
    waiting.hidden = true;
    waiting.setAttribute('role', 'status');
    const error = el('p', 'pd-error');
    error.id = 'pd-form-error';
    error.setAttribute('role', 'alert');
    dialog.replaceChildren(box('pd-stack pd-modal', split(h, close), waiting, error, ...body));
    if (!dialog.open) dialog.showModal();
    syncBusyUI();
  }
  dialog.addEventListener('cancel', (event) => {
    if (busy) event.preventDefault();
  });
  dialog.addEventListener('close', () => {
    const requestId = pendingConfirm;
    pendingConfirm = null;
    if (requestId)
      api('/api/personal/confirm', { method: 'POST', body: { requestId, approved: false } }).catch(() => {});
    if (!dialog.open) dialog.replaceChildren();
    syncBusyUI();
  });

  function reset() {
    generation++;
    loadSeq++;
    busy = false;
    pendingConfirm = null;
    pause();
    scratch = query = '';
    scoped = false;
    pendingSave = null;
    resetStage5State();
    agentWorkbench?.reset();
    view = selectedProject = selectedTask = null;
    root.replaceChildren();
    actions.replaceChildren();
    anchorBar.replaceChildren();
    anchorBar.hidden = true;
    syncBusyUI();
    context.textContent = status.textContent = '';
    id('nav-badge-today').hidden = true;
    document.body.classList.remove('pd-personal');
    if (dialog.open) dialog.close();
  }
  function pause() {
    pendingInference?.abort();
    clearTimeout(timer);
    agentWorkbench?.pause();
    if (dialog.open) dialog.close();
  }
  async function load() {
    if (!isActive()) return;
    const seq = ++loadSeq,
      who = actor();
    const value = await api('/api/personal');
    if (!isActive() || who !== actor() || seq !== loadSeq) return;
    view = value;
    syncDefaultCurrencyFromView();
    if (!project()) {
      const projectId = new URLSearchParams(location.search).get('project');
      selectedProject =
        view.desk.projects.find((p) => p.id === projectId)?.id || last(view.desk.projects)?.id;
      const taskId = new URLSearchParams(location.search).get('task');
      selectedTask = project()?.tasks.find((t) => t.id === taskId)?.id;
    }
    if (!activeTask()) {
      const ordered = [...(project()?.tasks || [])].reverse();
      selectedTask = (
        ordered.find((t) => t.status === 'in_review') ||
        ordered.find((t) => !t.cancelled && t.status !== 'done') ||
        ordered[0]
      )?.id;
    }
    render();
    clearTimeout(timer);
    if (view.desk.projects.some((p) => p.tasks.some((t) => t.status === 'in_progress'))) {
      timer = setTimeout(() => {
        if (!busy && !dialog.open) open();
        else timer = setTimeout(open, 1800);
      }, 1800);
    }
  }
  async function open() {
    if (!view) {
      status.className = 'pd-info';
      status.textContent = tr('正在读取项目…', 'Loading projects…');
    }
    try {
      await load();
      if (!busy) status.textContent = '';
    } catch (e) {
      status.textContent = message(e);
      status.className = 'pd-error';
    }
  }

  async function submit(command) {
    const epoch = generation;
    const result = await api('/api/personal/commands', {
      method: 'POST',
      body: { request_id: key(), expected_revision: view.desk.revision, command },
    });
    if (epoch !== generation) throw new Error('Session changed');
    return result;
  }
  async function commit(command, feedback) {
    const result = await submit(command);
    if (result.consent) throw new Error(tr('需人工确认。', 'Human confirmation required.'));
    dialog.close();
    if (command.kind === 'project') {
      selectedProject = result.target;
      selectedTask = null;
    }
    if (command.kind === 'plan') selectedTask = result.target;
    await load();
    if (feedback) {
      status.className = 'pd-info';
      status.textContent = feedback;
    }
  }
  async function approve(command, title, description, action) {
    const result = await submit(command);
    if (!result.consent) throw new Error(tr('未收到有效确认请求。', 'Missing consent challenge.'));
    const prompt = result.consent;
    pendingConfirm = prompt.requestId;
    const approveButton = button(
      action,
      async () => {
        pendingConfirm = null;
        await api('/api/personal/confirm', {
          method: 'POST',
          body: { requestId: prompt.requestId, approved: true },
        });
        dialog.close();
        await load();
      },
      'primary',
    );
    modal(
      title,
      el('p', '', description),
      info(
        tr('本次授权有效至 ', 'Single-use permission expires at ') +
          new Date(prompt.expiresAt).toLocaleTimeString(),
      ),
      row(
        approveButton,
        button(tr('暂不授权', 'Decline'), () => dialog.close()),
      ),
    );
  }

  function newProject() {
    const name = input('pd-name', '', 90);
    const [f, save] = form(tr('项目', 'Project'), tr('创建项目', 'Create project'), () =>
      commit({ kind: 'project', name: name.value.trim() }),
    );
    appendNodes(f, field(tr('项目名称（必填）', 'Project name (required)'), name), row(save));
    modal(tr('创建私有项目', 'New private project'), f);
  }

  function composer(task, sample = false) {
    const p = project();
    const initial =
      task?.brief ||
      (sample
        ? view.sample[language()]
        : {
            ...view.sample[language()],
            title: '',
            goal: '',
            changes: [],
          });
    const name = input('pd-project-name', tr('我的项目', 'My project'), 90);
    const title = input('pd-artifact', initial.title, 140);
    const goal = input('pd-goal', initial.goal, 500, true);
    const constraints = input('pd-bounds', initial.constraints, 500);
    const acceptance = input('pd-criteria', initial.acceptance, 500);
    const list = box('pd-stack pd-inputs');
    const section = el(
      'fieldset',
      'pd-stack pd-source-set',
      el('legend', '', tr('变更与来源', 'Changes and evidence')),
    );
    let seq = 0;
    const addEntry = (item = {}) => {
      if (list.childElementCount >= 50)
        throw new Error(tr('一次最多处理 50 条。', 'Up to 50 sources per brief.'));
      const prefix = 'pd-src-' + ++seq;
      const titleField = input(prefix + '-text', item.text, 500, true);
      const ref = input(prefix + '-evidence', item.evidence, 500);
      ref.required = false;
      const code = input(prefix + '-id', item.id || 'C' + String(seq).padStart(2, '0'), 32);
      code.pattern = '[A-Za-z0-9_\\-]+';
      const group = choice(
        prefix + '-group',
        ['fix', 'feature'].map((c) => [c, groupName(c)]),
        item.group || 'feature',
      );
      const state = choice(
        prefix + '-state',
        ['missing', 'passed', 'failed', 'conflict'].map((s) => [s, verification(s)]),
        item.verification,
      );
      const itemRow = box('pd-source-item');
      const remove = button(tr('移除', 'Remove'), () => itemRow.remove());
      appendNodes(itemRow, 
        box(
          'pd-source-cols',
          field(tr('编号', 'ID'), code),
          field(tr('类别', 'Type'), group),
          field(tr('验证', 'Verification'), state),
          remove,
        ),
        field(tr('变更内容', 'Change'), titleField),
        field(tr('验证依据（可选）', 'Evidence (optional)'), ref),
      );
      itemRow.read = () => ({
        id: code.value.trim(),
        group: group.value,
        text: titleField.value.trim(),
        verification: state.value,
        evidence: ref.value.trim(),
      });
      appendNodes(list, itemRow);
    };
    initial.changes.forEach(addEntry);
    const paste = input('pd-bulk', '', 12000, true);
    paste.required = false;
    const bulk = box(
      'pd-stack',
      field(
        tr('每行一条，未填写依据时归入待核实', 'One per line. Items without evidence stay unverified.'),
        paste,
      ),
      row(
        button(tr('加入材料', 'Add lines'), () => {
          const changes = paste.value
            .split('\n')
            .map((s) => s.trim())
            .filter(Boolean);
          if (changes.length + list.childElementCount > 50 || changes.some((s) => s.length > 500))
            throw new Error(tr('最多 50 行，每行 500 字。', 'Limit 50 lines, 500 characters each.'));
          changes.forEach((text) => addEntry({ text }));
          paste.value = '';
        }),
        button(tr('添加单条', 'Add one'), () => addEntry()),
      ),
    );
    appendNodes(section, bulk, list);
    const [f, save] = form(
      tr('委派单', 'Task brief'),
      tr('保存并核对计划', 'Save and check plan'),
      async () => {
        const changes = [...list.children].map((node) => node.read());
        if (paste.value.trim())
          throw new Error(tr('请先点“加入材料”，以免漏掉输入。', 'Add the pasted lines first.'));
        if (!changes.length) throw new Error(tr('至少加入一条变更。', 'Add at least one change.'));
        if (new Set(changes.map((c) => c.id.toLowerCase())).size !== changes.length)
          throw new Error(tr('请使用不同的来源编号。', 'Use a unique ID for each source.'));
        let projectId = p?.id || project()?.id;
        if (!projectId) {
          const created = await submit({ kind: 'project', name: name.value.trim() });
          projectId = selectedProject = created.target;
          await load();
        }
        const brief = {
          language: initial.language,
          title: title.value.trim(),
          goal: goal.value.trim(),
          acceptance: acceptance.value.trim(),
          constraints: constraints.value.trim(),
          changes,
        };
        await commit(
          task ? { kind: 'edit', task_id: task.id, brief } : { kind: 'plan', project_id: projectId, brief },
        );
      },
    );
    if (!p) appendNodes(f, field(tr('新项目名称', 'New project'), name));
    appendNodes(f, 
      field(tr('交付物名称', 'Deliverable title'), title),
      field(tr('目标', 'Goal'), goal),
      section,
      field(tr('限制条件', 'Constraints'), constraints),
      field(tr('验收标准', 'Acceptance criteria'), acceptance),
      info(
        tr(
          '以上字段除依据外均需填写。只生成私有草稿，由本人验收。',
          'Required except evidence. You review a private draft.',
        ),
      ),
      row(save),
    );
    modal(task ? tr('修改委派单', 'Edit brief') : tr('新委派', 'New assignment'), f);
  }

  async function example() {
    if (!project()) {
      selectedProject = (await submit({ kind: 'project', name: tr('桌面应用', 'Desktop app') })).target;
      await load();
    }
    const brief = view.sample[language()];
    await commit({ kind: 'plan', project_id: selectedProject, brief });
  }

  function sendBack(task, run) {
    const reason = input('pd-reason', '', 500, true);
    if (governedRound(task.id)) {
      const title = tr('退回受治理草稿', 'Return governed draft');
      const [f, save] = form(title, tr('退回待执行', 'Return to backlog'), () =>
        commit({
          kind: 'return',
          run_id: run.id,
          artifact_id: run.artifact_id,
          feedback: { reason: reason.value.trim(), change: null, replay_after_acceptance: false },
        }),
      );
      appendNodes(f, 
        field(tr('退回原因（必填）', 'Reason (required)'), reason),
        info(tr('退回不签收、不改规则。重做需要有效契约和剩余次数。', 'Returning does not attest or change rules. Another run needs an active contract and an available attempt.')),
        row(save),
      );
      modal(title, f);
      return;
    }
    const available = ['inline_evidence', 'risks_first', 'followup_checklist'].filter(
      (rule) => !run.rules.includes(rule),
    );
    const options = el(
      'fieldset',
      'pd-options',
      el('legend', '', tr('下一稿怎样改？', 'How should the next draft change?')),
    );
    for (const value of [...available, '']) {
      const radio = el('input');
      radio.type = 'radio';
      radio.id = 'pd-change-' + value;
      radio.name = 'change';
      radio.value = value;
      radio.checked = !value;
      appendNodes(options, 
        box(
          'pd-check',
          radio,
          label(radio.id, ruleLabel(value) || tr('我会手动修改材料', 'I will edit the inputs')),
        ),
      );
    }
    const [remember, check] = checkbox(
      'pd-replay',
      tr('验收后用这次修改做对照试验', 'Run a comparison after I accept the next draft'),
    );
    check.disabled = true;
    options.addEventListener('change', (e) => {
      check.disabled = !e.target.value;
      if (check.disabled) check.checked = false;
    });
    const [f, save] = form(
      tr('退回修改', 'Return for changes'),
      tr('退回修改', 'Return for changes'),
      async (data) => {
        await commit(
          {
            kind: 'return',
            run_id: run.id,
            artifact_id: run.artifact_id,
            feedback: {
              reason: reason.value.trim(),
              change: data.get('change') || null,
              replay_after_acceptance: check.checked,
            },
          },
          tr(
            '已保留上一稿，可以修改材料或重新生成。',
            'Previous draft preserved. Edit the brief or run again.',
          ),
        );
      },
    );
    appendNodes(f, 
      field(tr('退回原因（必填）', 'Reason (required)'), reason),
      options,
      remember,
      info(
        tr(
          '默认只改本次。即使回放通过，也需要你再次确认才会用于后续委派。',
          'One-off by default. Successful replays still need your approval before future use.',
        ),
      ),
      row(save),
    );
    modal(task.brief.title, f);
  }

  function approveDraft(run) {
    const pending = run.draft.entries.filter((e) => e.group === 'pending').length;
    const [group, checked] = checkbox(
      'pd-check',
      tr('已逐条核对来源和验收标准', 'I checked the evidence and acceptance criteria'),
    );
    checked.required = true;
    const [f, save] = form(tr('验收', 'Review'), tr('确认验收', 'Accept draft'), () =>
      commit(
        {
          kind: 'accept',
          run_id: run.id,
          artifact_id: run.artifact_id,
          confirmed: checked.checked,
        },
        tr('已验收，文档仍为私有。', 'Accepted. Your document is still private.'),
      ),
    );
    appendNodes(f, 
      el('p', '', run.input.acceptance),
      info(
        tr(
          '其中 ' + pending + ' 条仍为待核实。本操作不会对外发布，也不启用新规则。',
          pending + ' unresolved. This does not publish anything or enable rules.',
        ),
      ),
      group,
      row(save),
    );
    modal(tr('验收第 ' + run.number + ' 稿', 'Review draft ' + run.number), f);
  }

  function preview(task) {
    const run = last(task.runs);
    const sheet = card(
      split(
        tag(taskStatus(task), task.cancelled ? '' : 'blue'),
        info(tr('本人验收 · 仅项目内可见', 'Owner review · Private')),
      ),
      heading(task.brief.title),
      el('p', '', task.brief.goal),
    );
    if (run?.feedback) {
      appendNodes(sheet, 
        box(
          'pd-note',
          el('strong', '', tr('退回原因', 'Returned because')),
          el('p', '', run.feedback.reason),
          run.feedback.change ? info(ruleLabel(run.feedback.change)) : null,
        ),
      );
    }
    if (run?.status === 'failed')
      appendNodes(sheet, 
        box(
          'pd-warning',
          tr(
            '执行未完成。请核对连接或使用本地规则。',
            'Run incomplete. Check the connection or use local rules.',
          ),
          info(run.note),
        ),
      );
    if (task.cancelled) {
      appendNodes(sheet, 
        info(tr('委派已停止，之前的结果保留在历史中。', 'Stopped. Prior results are available in history.')),
      );
      return sheet;
    }
    if (task.status === 'in_progress') {
      appendNodes(sheet, 
        info(
          tr('正在等待执行器，返回后仍需人工核对。', 'Waiting for the executor. Review is still required.'),
        ),
        button(tr('取消执行', 'Cancel run'), () => cancelTask(task)),
      );
      return sheet;
    }
    const b = task.brief;
    const steps = el(
      'ol',
      'pd-steps',
      el(
        'li',
        '',
        tr('核对 ' + b.changes.length + ' 条变更与依据。', 'Check ' + b.changes.length + ' sources.'),
      ),
      el(
        'li',
        '',
        tr(
          '按修复和新增归类。缺证据、冲突、失败项单列。',
          'Separate verified fixes and features from open issues.',
        ),
      ),
      el(
        'li',
        '',
        tr('生成 Markdown 草稿，等待本人验收。', 'Prepare a private Markdown draft for your review.'),
      ),
    );
    appendNodes(sheet, 
      steps,
      details(
        tr('查看所选材料与边界', 'Sources and limits'),
        ...b.changes.map((c) => sourceRow(c)),
        info(b.constraints),
        info(b.acceptance),
      ),
    );
    const round = currentRound();
    const contractRound = governedRound(task.id);
    const bound = Boolean(contractRound && !contractRound.closed);
    if (contractRound && !bound) {
      appendNodes(sheet, 
        info(tr('上次治理契约已结算。此委派只能在新批准的治理回合中执行。', 'The previous contract is closed. This assignment needs a newly approved governed round.')),
        row(
          button(tr('修改下轮委派单', 'Edit next brief'), () => composer(task)),
          button(tr('取消委派', 'Cancel task'), () => cancelTask(task), 'ghost'),
        ),
      );
      return sheet;
    }
    if (
      round &&
      project()?.id === view.desk.inbox.opc &&
      (!round.tasks.includes(task.id) || round.attempts.used >= round.attempts.limit)
    ) {
      appendNodes(sheet, 
        info(
          !round.tasks.includes(task.id)
            ? tr('本轮未选这项委派。结算后可加入下一轮。', 'Not in this round. Select it next round.')
            : tr('已达本轮执行上限。请先复盘。', 'Attempt limit reached. Review the round first.'),
        ),
        row(button(tr('取消委派', 'Cancel task'), () => cancelTask(task), 'ghost')),
      );
      return sheet;
    }
    const controls = row(
      button(
        run ? tr('生成下一稿', 'Run again') : tr('用本地规则生成', 'Run offline'),
        () => commit({ kind: 'start', task_id: task.id, mode: 'rules' }),
        'primary',
      ),
      bound ? null : button(tr('修改委派单', 'Edit brief'), () => composer(task)),
      button(tr('取消委派', 'Cancel task'), () => cancelTask(task), 'ghost'),
    );
    appendNodes(sheet, controls);
    if (bound) appendNodes(sheet, info(tr('执行范围已冻结：仅本地规则，无外部调用。', 'Frozen scope: offline rules only. No external calls.')));
    if (!bound && (view.connections.magpie || view.connections.cli)) {
      const tools = row();
      if (view.connections.magpie)
        appendNodes(tools, 
          button(tr('选择 Magpie 模型', 'Choose Magpie model'), async () => {
            const data = await api('/api/personal/magpie', { method: 'POST', body: {} });
            if (!data.models.length) throw new Error(tr('网关中没有可用模型。', 'No active models.'));
            const model = choice(
              'pd-model',
              data.models.map((m) => [m, m]),
            );
            modal(
              'Magpie ' + data.version,
              field(tr('模型', 'Model'), model),
              row(
                button(
                  tr('核对发送范围', 'Review data sharing'),
                  () => external(task, 'magpie', model.value),
                  'primary',
                ),
              ),
            );
          }),
        );
      if (view.connections.cli)
        appendNodes(tools, button(tr('让 Codex 只读复核', 'Check with Codex'), () => external(task, 'cli', null)));
      appendNodes(sheet, 
        details(
          tr('可选的外部复核', 'Optional external review'),
          info(
            tr(
              '外部意见会与已核实正文分开。需逐次授权。',
              'Notes stay separate from the draft. Each call needs approval.',
            ),
          ),
          tools,
        ),
      );
    }
    return sheet;
  }

  function external(task, mode, model) {
    const target = model || modeName(mode);
    return approve(
      { kind: 'start', task_id: task.id, mode, model },
      tr('确认一次外部复核', 'Approve one external review'),
      tr(
        '将本次委派单和 ' +
          task.brief.changes.length +
          ' 条材料发送给 ' +
          target +
          '。可能转发至远程服务、产生费用，当前未计量。禁止对外发布或自动验收。',
        'Send this brief and ' +
          task.brief.changes.length +
          ' sources to ' +
          target +
          '. Data may reach a remote service. Charges are unmetered. No publishing or acceptance.',
      ),
      tr('允许本次发送', 'Allow once'),
    );
  }

  function cancelTask(task) {
    modal(
      tr('停止这份委派？', 'Stop this assignment?'),
      info(
        tr(
          '已生成的稿件会保留，之后返回的结果不会覆盖它。',
          'Previous drafts stay available. Late results will not replace them.',
        ),
      ),
      row(
        button(
          tr('停止委派', 'Stop assignment'),
          () => commit({ kind: 'cancel', task_id: task.id }),
          'danger-outline',
        ),
      ),
    );
  }

  function sourceRow(c) {
    return box(
      'pd-source',
      el('strong', '', c.id),
      box('pd-lines', el('p', '', c.text), info(c.evidence || tr('未提供依据', 'No evidence'))),
      tag(verification(c.verification), c.verification === 'passed' && c.evidence.trim() ? 'green' : 'amber'),
    );
  }

  function deliverable(task, run) {
    const { entries, markdown } = run.draft;
    const pending = entries.filter((e) => e.group === 'pending').length;
    const done = run.status === 'accepted';
    const sheet = card(
      split(
        row(
          tag(taskStatus(task), done ? 'green' : 'amber'),
          info('D' + run.number + ' · ' + modeName(run.mode) + ' · v' + run.policy_version),
        ),
        button(tr('导出文稿', 'Export Markdown'), () => download(markdown, 'release-d' + run.number)),
      ),
      heading(run.input.title),
      info(
        tr(
          entries.length +
            ' 条来源，' +
            (entries.length - pending) +
            ' 条已核实，' +
            pending +
            ' 条待核实。展开任意一条查看依据。',
          entries.length +
            ' sources, ' +
            (entries.length - pending) +
            ' verified, ' +
            pending +
            ' pending. Open an entry to inspect its source.',
        ),
      ),
    );
    if (run.note)
      appendNodes(sheet, 
        details(tr('执行器复核意见 · 需自行判断', 'Executor note · unverified'), el('p', 'pd-pre', run.note)),
      );
    let previous;
    const prior = task.runs.length > 1 ? task.runs[task.runs.length - 2] : null;
    if (prior?.feedback)
      appendNodes(sheet, 
        box('pd-note', info(tr('上一稿反馈', 'Previous feedback')), el('p', '', prior.feedback.reason)),
      );
    const content = box('pd-output');
    for (const e of entries) {
      if (previous !== e.group)
        appendNodes(content, el('h3', e.group === 'pending' ? 'pd-pending' : '', groupName(e.group)));
      const c = run.input.changes.find((s) => s.id === e.source);
      const d = details(
        e.source + '   ' + e.text,
        c ? sourceRow(c) : info(tr('此来源不在委派单内。', 'This source is not in the brief.')),
      );
      d.classList.add('pd-evidence');
      appendNodes(content, d);
      if (e.proof) appendNodes(content, el('p', 'pd-extra', e.proof));
      if (e.followup) appendNodes(content, el('p', 'pd-extra pd-pending', '□ ' + e.followup));
      previous = e.group;
    }
    appendNodes(sheet, content, info(tr('验收标准 · ', 'Acceptance · ') + run.input.acceptance));
    const governed = governedRound(task.id);
    if (governed) appendNodes(sheet, governedEvidence(governed, task, run));
    if (!done)
      appendNodes(sheet, 
        row(
          governed ? null : button(tr('验收草稿', 'Review draft'), () => approveDraft(run), 'primary'),
          button(tr('退回修改', 'Return for changes'), () => sendBack(task, run)),
          button(tr('停止', 'Stop'), () => cancelTask(task), 'ghost'),
        ),
      );
    else
      appendNodes(sheet, 
        row(
          button(
            tr('用同一计划再做一次', 'Reuse plan'),
            () => commit({ kind: 'plan', project_id: project().id, brief: run.input }),
            'primary',
          ),
          button(tr('查看最终文稿', 'Read final draft'), () =>
            modal(run.input.title, el('pre', 'pd-pre', markdown)),
          ),
        ),
      );
    return sheet;
  }

  function history(task) {
    return details(
      tr('执行历史', 'Run history') + ' · ' + task.runs.length,
      ...[...task.runs].reverse().map((run) => {
        const name = {
          accepted: tr('已验收', 'Accepted'),
          returned: tr('已退回', 'Returned'),
          review: tr('待验收', 'For review'),
          failed: tr('未完成', 'Incomplete'),
          running: tr('执行中', 'Running'),
          cancelled: tr('已取消', 'Cancelled'),
        }[run.status];
        return split(
          box(
            'pd-lines',
            el('strong', '', 'D' + run.number + ' · ' + name + ' · v' + run.policy_version),
            info(new Date(run.started_at).toLocaleString()),
            run.feedback ? info(run.feedback.reason) : null,
          ),
          run.draft
            ? button(tr('查看', 'View'), () =>
                modal(run.input.title + ' · D' + run.number, el('pre', 'pd-pre', run.draft.markdown)),
              )
            : null,
        );
      }),
    );
  }

  function compare(p, trial) {
    const assessment = trial.comparison;
    const item = p.tasks.find((t) => t.runs.some((r) => r.id === trial.source_run));
    const source = item.runs.find((r) => r.id === trial.source_run);
    const rows = box('pd-output');
    for (const sample of assessment.cases) {
      const label = {
        correction: tr('本次验收', 'Correction'),
        holdout: tr('独立样本', 'Holdout'),
        history: tr('已验收历史', 'History'),
      }[sample.partition];
      const changes = Object.keys(sample.before).filter((k) => sample.before[k] !== sample.after[k]);
      const describe = changes.map((k) => (sample.after[k] ? '+ ' : '− ') + (ruleLabel(k) || k)).join(' / ');
      appendNodes(rows, 
        split(el('strong', '', label), info(describe || tr('原有检查全部保持', 'Checks unchanged'))),
      );
    }
    const before = box(
      'pd-lines',
      el('h3', '', tr('当前规则', 'Current') + ' · v' + trial.base_version),
      el('pre', 'pd-pre', trial.previous),
    );
    const after = box(
      'pd-lines',
      el('h3', '', tr('候选规则', 'Candidate')),
      el('pre', 'pd-pre', trial.preview),
    );
    const state = trial.state === 'pending';
    const actions = row();
    const regression = view.outcomes?.[p.id]?.observation === 'review_regression';
    if (state && !assessment.blockers.length && !regression) {
      appendNodes(actions, 
        button(
          tr('启用此规则', 'Enable rule'),
          () =>
            approve(
              {
                kind: 'decide',
                project_id: p.id,
                proposal_id: trial.id,
                enable: true,
              },
              tr('确认更新项目规则', 'Confirm project rule'),
              tr(
                '仅在「' +
                  p.name +
                  '」以后的委派中使用“' +
                  ruleLabel(trial.rule) +
                  '”。旧成果不变，可从版本记录回滚。',
                'Use “' +
                  ruleLabel(trial.rule) +
                  '” only for future drafts in ' +
                  p.name +
                  '. Existing work stays unchanged. You can roll back.',
              ),
              tr('确认启用', 'Confirm enable'),
            ),
          'primary',
        ),
      );
    }
    if (state)
      appendNodes(actions, 
        button(tr('重新回放', 'Replay again'), async () => {
          await commit({ kind: 'reflect', run_id: trial.source_run, rule: trial.rule });
          compare(project(), last(project().proposals));
        }),
        button(tr('忽略建议', 'Dismiss'), () =>
          commit({ kind: 'decide', project_id: p.id, proposal_id: trial.id, enable: false }),
        ),
      );
    modal(
      tr('回放对照', 'Replay comparison') + ' · ' + ruleLabel(trial.rule),
      info(
        source.input.title +
          ' · D' +
          source.number +
          ' · ' +
          tr('所有结果都由本地生成，不会重新调用模型。', 'Offline replay. No model calls.'),
      ),
      box(
        assessment.blockers.length ? 'pd-warning' : 'pd-note',
        el(
          'strong',
          '',
          tr('回放指标命中 ', 'Replay checks met ') +
            assessment.passed_before +
            ' / ' +
            assessment.checks +
            ' → ' +
            assessment.passed_after +
            ' / ' +
            assessment.checks,
        ),
        info(
          assessment.blockers.length
            ? tr('回放未改善或有退步，禁止启用。', 'No verified improvement. Activation blocked.')
            : tr(
                '纠正样本和独立样本都有改善。每组含两项强制检查和三项可选偏好，未满足的偏好不会影响验收。',
                'Gains on both correction and holdout. Two required checks and three optional preferences per case. Preferences never override acceptance.',
              ),
        ),
      ),
      rows,
      regression
        ? box(
            'pd-warning',
            tr(
              '真实首审退回比例上升，暂缓启用。请先核对现有规则。',
              'More first reviews were returned. Review the live policy before enabling another.',
            ),
          )
        : null,
      box('pd-compare', before, after),
      actions,
    );
  }

  function learning(p) {
    const area = card(split(heading(tr('项目改进', 'Project improvement')), tag('RSI', 'green')));
    if (!p) {
      appendNodes(area, 
        info(
          tr(
            '完成一次验收后，系统可以找出更好的交付方式。',
            'After the first review, compare better ways to deliver.',
          ),
        ),
        el(
          'ol',
          'pd-steps',
          el('li', '', tr('记录一次修改', 'Capture a correction')),
          el('li', '', tr('用相同材料回放比较', 'Replay the same material')),
          el('li', '', tr('由你确认，下一次才生效', 'Apply only after your approval')),
        ),
      );
      return area;
    }
    const current = last(p.versions);
    const all = p.tasks.flatMap((t) => t.runs);
    const confirmed = all.filter((r) => r.status === 'accepted' && r.policy_version === current.version);
    const returned = all.filter((r) => r.status === 'returned' && r.policy_version === current.version);
    const opened =
      activeTask()?.runs.find((r) => r.status === 'accepted' && r.policy_version === current.version) ||
      last(confirmed);
    const pending = p.proposals.filter((t) => t.state === 'pending');
    appendNodes(area, 
      split(
        el('strong', '', tr('当前规则', 'Current rules') + ' · v' + current.version),
        info(tr('只在本项目生效', 'This project only')),
      ),
    );
    if (current.rules.length)
      appendNodes(area, el('ul', 'pd-rules', ...current.rules.map((r) => el('li', '', ruleLabel(r)))));
    else
      appendNodes(area, 
        info(
          tr(
            '基础规则将缺少证据、冲突与失败项单列。',
            'Base checks separate missing, conflicting and failed evidence.',
          ),
        ),
      );
    appendNodes(area, 
      box(
        'pd-metrics',
        box('pd-lines', info(tr('本版验收', 'Accepted')), el('strong', '', String(confirmed.length))),
        box('pd-lines', info(tr('本版退回', 'Returned')), el('strong', '', String(returned.length))),
      ),
    );
    const metrics = view.outcomes?.[p.id];
    if (current.version > 1 && metrics) {
      const counts = (sample) => sample.returned + ' / ' + (sample.accepted + sample.returned);
      const regression = metrics.observation === 'review_regression';
      const summary = regression
        ? tr(
            '首审退回比例上升，已暂停启用新规则。请检查原因或回滚。',
            'More first drafts returned. Further activation is paused. Inspect or roll back.',
          )
        : metrics.observation === 'collecting'
          ? tr('样本不足，继续观察', 'Collecting first reviews')
          : tr('首审退回比例未上升', 'No increase in first-draft returns');
      appendNodes(area, 
        box(
          regression ? 'pd-warning' : 'pd-reading',
          el('strong', '', summary),
          info(
            tr('首审退回 · 上版 ', 'First reviews returned · Prior ') +
              counts(metrics.previous) +
              tr('，本版 ', ' · Current ') +
              counts(metrics.current),
          ),
          info(
            tr(
              '每版需至少 3 份不同材料。排除示例、重复输入和返工。',
              'At least 3 distinct briefs per version. Samples, repeats and revisions are excluded.',
            ),
          ),
        ),
      );
    }
    for (const idea of pending) {
      const counts = idea.comparison;
      appendNodes(area, 
        box(
          'pd-trial',
          tag(counts.blockers.length ? tr('未通过', 'Blocked') : tr('待你决定', 'Decision needed'), 'amber'),
          el('h3', '', ruleLabel(idea.rule)),
          info(
            tr(counts.cases.length + ' 组回放 · 命中指标 ', counts.cases.length + ' cases · Checks passed ') +
              counts.passed_before +
              ' → ' +
              counts.passed_after,
          ),
          button(tr('查看回放对照', 'Compare replays'), () => compare(p, idea), 'primary'),
        ),
      );
    }
    if (!pending.length) {
      if (opened && current.rules.length < 3) {
        appendNodes(area, 
          info(
            tr(
              '用已验收的草稿试验改法。对照回放全程离线，不会自动启用。',
              'Test improvements on an accepted draft. Offline replay never enables a rule.',
            ),
          ),
          button(
            tr('自动复盘', 'Find an improvement'),
            async () => {
              try {
                await commit({ kind: 'reflect', run_id: opened.id, rule: null });
                compare(project(), last(project().proposals));
              } catch (err) {
                if (err.message.includes('no further verified'))
                  notify(tr('本次没有可验证的改善。', 'No further verified gains.'), 'info');
                else throw err;
              }
            },
            'emerald',
          ),
        );
      } else
        appendNodes(area, 
          info(
            current.rules.length === 3
              ? tr(
                  '当前三条规则均已启用。继续观察验收与退回记录。',
                  'All three rules are enabled. Monitor subsequent reviews.',
                )
              : tr(
                  '验收一份使用本版规则的草稿后，即可开始复盘。',
                  'Accept a draft using this version to start a replay.',
                ),
          ),
        );
    }
    const watch = { kind: 'observe', project_id: p.id, enabled: !p.auto_replay };
    appendNodes(area, 
      details(
        tr('复盘设置', 'Replay settings') +
          ' · ' +
          (p.auto_replay ? tr('自动', 'Auto') : tr('手动', 'Manual')),
        info(
          tr(
            '自动模式只在本人验收后离线试算。有待审核建议时暂停，不自动改动规则。',
            'Auto mode compares offline after acceptance. It pauses while you review a suggestion. No automatic activation.',
          ),
        ),
        p.auto_replay
          ? button(tr('暂停自动复盘', 'Pause auto replay'), () => commit(watch))
          : button(tr('开启验收后自动复盘', 'Enable auto replay'), () =>
              approve(
                watch,
                tr('开启自动复盘', 'Enable automatic replays'),
                tr(
                  '仅在本项目验收新稿后生成改进建议。不会向外部服务发送材料，不会自行启用规则。',
                  'Suggest changes after accepting new work in this project. No external requests or automatic activation.',
                ),
                tr('确认开启', 'Confirm opt-in'),
              ),
            ),
      ),
    );
    if (p.versions.length > 1)
      appendNodes(area, 
        details(
          tr('版本记录与回滚', 'History and rollback'),
          ...[...p.versions].reverse().map((v) =>
            box(
              'pd-log',
              el('strong', '', 'v' + v.version + ' · ' + new Date(v.created_at).toLocaleDateString()),
              info(v.rules.map(ruleLabel).join(' / ') || tr('基础规则', 'Base rules')),
              v.restored_from ? info(tr('恢复自 v', 'Restored from v') + v.restored_from) : null,
              v.version < current.version && v.rules.join() !== current.rules.join()
                ? button(tr('恢复到 v', 'Restore v') + v.version, () =>
                    approve(
                      {
                        kind: 'rollback',
                        project_id: p.id,
                        version: v.version,
                      },
                      tr('确认回滚', 'Confirm rollback'),
                      tr(
                        '将 v' + v.version + ' 的规则作为新版本，保留所有历史记录。',
                        'Create a new revision using v' + v.version + ' and keep all history.',
                      ),
                      tr('确认回滚', 'Confirm rollback'),
                    ),
                  )
                : null,
            ),
          ),
        ),
      );
    if (p.proposals.some((t) => t.state !== 'pending'))
      appendNodes(area, 
        details(
          tr('历次回放', 'Past replays'),
          ...p.proposals
            .filter((t) => t.state !== 'pending')
            .reverse()
            .map((t) => button('v' + t.base_version + ' · ' + ruleLabel(t.rule), () => compare(p, t))),
        ),
      );
    return area;
  }

  function money(minor) {
    return minor == null
      ? tr('待核价', 'Unpriced')
      : new Intl.NumberFormat(language(), { style: 'currency', currency: 'USD' }).format(minor / 100);
  }

  function batch() {
    const count = input('pd-units', '10', 2),
      budget = input('pd-budget', '200', 8);
    count.type = budget.type = 'number';
    count.min = 1;
    count.max = 20;
    count.step = 1;
    budget.min = 0;
    budget.max = 1000000;
    budget.step = 0.01;
    const results = box('pd-stack');
    results.setAttribute('aria-live', 'polite');
    const [f, save] = form(tr('试算', 'Estimate'), tr('计算缺料', 'Calculate'), async () => {
      const report = await api('/api/personal/batch', {
        method: 'POST',
        body: {
          product_sku: 'VISION-BOX-V1',
          target_units: count.valueAsNumber,
          budget_minor: Math.round(100 * budget.valueAsNumber),
          currency: 'USD',
        },
      });
      const request = report.requested,
        alt = report.affordable;
      const detail = (items) =>
        items.lines.map((x) => x.sku + '   ' + x.shortfall_qty + '   ' + money(x.estimated_minor));
      const exportBatch = (items) => {
        download(
          [
            tr('# 备料草稿', '# Material draft'),
            'VISION-BOX-V1 × ' + items.target_units,
            tr('物料 / 缺口 / 估价', 'SKU / shortfall / estimate'),
            ...detail(items),
            tr('合计 ', 'Total ') + money(items.total_minor),
            tr('示例数据 · 未下单', 'Sample only · not ordered'),
          ].join('\n\n'),
          'materials-' + items.target_units,
        );
      };
      const lines = box(
        'pd-output',
        split(el('strong', '', tr('补料估价', 'Estimated purchase')), heading(money(request.total_minor))),
      );
      for (const x of request.lines)
        appendNodes(lines, 
          split(
            el('strong', '', x.sku),
            info(
              tr(
                '需求 ' + x.required_qty + ' · 现有 ' + x.available_qty + ' · 缺 ' + x.shortfall_qty,
                'Need ' + x.required_qty + ' · Have ' + x.available_qty + ' · Short ' + x.shortfall_qty,
              ),
            ),
            el('strong', '', money(x.estimated_minor)),
          ),
        );
      const controls = row();
      if (alt)
        appendNodes(controls, 
          button(
            tr('先做 ' + alt.target_units + ' 台，导出清单', 'Export list for ' + alt.target_units),
            () => exportBatch(alt),
            'primary',
          ),
        );
      if (request.total_minor != null)
        appendNodes(controls, 
          button(
            report.needs_review
              ? tr('保留原数量，导出追加申请', 'Export budget request')
              : tr('导出清单', 'Export list'),
            () =>
              report.needs_review
                ? download(
                    [
                      tr('# 追加申请草稿', '# Budget request'),
                      'VISION-BOX-V1 × ' + request.target_units,
                      ...detail(request),
                      tr('需追加 ', 'Increase by ') + money(request.total_minor - report.budget_minor),
                      tr('示例数据 · 未提交', 'Sample only · not submitted'),
                    ].join('\n\n'),
                    'budget-request',
                  )
                : exportBatch(request),
            report.needs_review ? 'secondary' : 'primary',
          ),
        );
      results.replaceChildren(
        lines,
        box(
          report.needs_review ? 'pd-warning' : 'pd-note',
          request.total_minor == null
            ? tr('单价未核实，暂停金额判断。', 'Missing prices. Cannot assess the budget.')
            : tr('预算差额 ', 'Budget remaining ') + money(report.budget_minor - request.total_minor),
          alt
            ? info(
                tr(
                  '预算内最多 ' + alt.target_units + ' 台，需 ' + money(alt.total_minor) + '。',
                  'Within budget: ' + alt.target_units + ' units for ' + money(alt.total_minor) + '.',
                ),
              )
            : null,
        ),
        controls,
      );
    });
    f.addEventListener('input', () => results.replaceChildren());
    appendNodes(f, 
      box(
        'pd-compare',
        field(tr('台数（1 至 20）', 'Units (1 to 20)'), count),
        field(tr('补料上限（美元）', 'Budget (USD)'), budget),
      ),
      row(save),
    );
    modal(
      tr('视觉盒 V1 · 备料试算', 'Vision Box V1 · Materials'),
      info(
        tr(
          '演示库存和单价，只计算缺口。不会占用库存、创建订单或入账。',
          'Demo data. No reservation, order or ledger change.',
        ),
      ),
      f,
      results,
    );
  }

  function taskStatus(t) {
    if (t.cancelled) return tr('已取消', 'Cancelled');
    if (last(t.runs)?.status === 'failed') return tr('需接手', 'Needs help');
    if (last(t.runs)?.status === 'returned') return tr('待修改', 'Returned');
    return {
      backlog: tr('待执行', 'Planned'),
      in_progress: tr('执行中', 'Running'),
      in_review: tr('待验收', 'In review'),
      done: tr('已验收', 'Accepted'),
    }[t.status];
  }

  function empty() {
    const panel = card(
      box(
        'pd-lines',
        tag(tr('发布前检查', 'Release check'), 'blue'),
        el('h2', 'pd-lead', tr('从一份发布说明开始', 'Start with a release draft')),
        info(
          tr(
            '把变更交给工作台。你核对依据，决定哪些内容能写入说明。',
            'Hand over your changes, check the evidence and decide what is ready.',
          ),
        ),
      ),
    );
    panel.classList.add('pd-welcome');
    const sample = view.sample[language()];
    const list = box('pd-demo');
    appendNodes(list, split(el('strong', '', sample.title), tag(tr('示例', 'Sample'))));
    for (const c of sample.changes) {
      const ready = c.verification === 'passed';
      appendNodes(list, 
        box(
          'pd-demo-row',
          el('span', 'pd-code', c.id),
          el('span', '', c.text),
          tag(verification(c.verification), ready ? 'green' : 'amber'),
        ),
      );
    }
    appendNodes(panel, 
      list,
      row(
        button(tr('用示例创建委派', 'Try the sample'), example, 'primary'),
        button(tr('粘贴自己的材料', 'Use my changes'), () => composer(null)),
      ),
      info(tr('试用示例无需连接模型。', 'The sample works without a model.')),
    );
    return panel;
  }

  async function workflowHealth() {
    const { workflows } = await api('/api/personal/workflows');
    modal(
      tr('内置流程复盘', 'Workflow review'),
      info(
        tr(
          '按当前流程版本汇总。每步至少 3 次记录才比较失败和人工干预比例。常规批准不计为干预。',
          'Current workflow versions only. Rate checks need three observations per step. Routine approvals are excluded.',
        ),
      ),
      ...workflows.map((w) => {
        const result = card(
          split(el('strong', '', w.sop_id), tag('v' + w.version)),
          info(
            tr(
              '执行 ' + w.runs + ' 次 · 干预 ' + w.interventions + ' 次（其中拒绝 ' + w.rejections + ' 次）',
              w.runs +
                ' runs · ' +
                w.interventions +
                ' interventions including ' +
                w.rejections +
                ' rejections',
            ),
          ),
        );
        for (const s of w.suggestions) {
          appendNodes(result, 
            box('pd-warning', el('strong', '', s.target), el('p', '', s.rationale)),
            details(tr('查看修订建议', 'Inspect suggestion'), el('pre', 'pd-pre', s.markdown_snippet)),
          );
        }
        if (!w.suggestions.length)
          appendNodes(result, 
            info(
              w.runs < 3
                ? tr('继续收集样本', 'Collecting observations')
                : tr('当前无修订建议', 'No change suggested'),
            ),
          );
        return result;
      }),
      info(
        tr(
          '这里只提供建议，无法改动正在执行的流程。',
          'Read-only suggestions. Running workflows remain unchanged.',
        ),
      ),
    );
  }

  function board() {
    // Read-only projection of the same tasks. Status follows the accepted
    // version and cannot be changed by dragging an item between lanes.
    const grid = box('pd-board');
    const lanes = [
      ['backlog', tr('待执行', 'Planned')],
      ['in_progress', tr('执行中', 'In progress')],
      ['in_review', tr('待验收', 'For review')],
      ['done', tr('已验收', 'Accepted')],
    ];
    for (const [key, name] of lanes) {
      const lane = box('pd-column');
      const entries = [];
      for (const p of view.desk.projects)
        for (const t of p.tasks) {
          if (t.cancelled || t.status !== key) continue;
          const open = button('', () => {
            selectedProject = p.id;
            selectedTask = t.id;
            dialog.close();
            render();
            id('pd-task')?.focus();
          });
          open.classList.add('pd-board-item');
          appendNodes(open, 
            el('strong', '', t.brief.title),
            info(p.name),
            info(taskStatus(t) + (t.runs.length ? ' · D' + last(t.runs).number : '')),
          );
          entries.push(open);
        }
      appendNodes(lane, split(el('h3', '', name), tag(String(entries.length))), ...entries.reverse());
      if (!entries.length) appendNodes(lane, info(tr('暂无委派', 'No assignments')));
      appendNodes(grid, lane);
    }
    modal(
      tr('我的看板', 'My board'),
      info(
        tr(
          '只显示自己的项目。状态由执行和验收结果更新。',
          'Private projects only. The run and your review determine each status.',
        ),
      ),
      grid,
    );
  }

  function addTaskLink(t, p) {
    const target = new URL(location.href);
    target.hash = 'today';
    target.search = '';
    target.searchParams.set('project', p.id);
    target.searchParams.set('task', t.id);
    const anchor = el('a', 'pd-link', tr('此委派的链接', 'Assignment link'));
    anchor.href = target.href;
    return anchor;
  }

  function decisionQueue(d) {
    const entries = [];
    for (const p of d.projects) {
      const jump = (task) => {
        selectedProject = p.id;
        selectedTask = task?.id || last(p.tasks)?.id;
        render();
      };
      for (const t of p.tasks) {
        if (t.cancelled || t.status === 'done') continue;
        const priority = t.status === 'in_review' ? 1 : t.status === 'backlog' ? 2 : 3;
        entries.push([
          priority,
          split(
            box('pd-lines', el('strong', '', t.brief.title), info(p.name)),
            button(taskStatus(t), () => jump(t)),
          ),
        ]);
      }
      for (const idea of p.proposals.filter((x) => x.state === 'pending')) {
        entries.push([
          0,
          split(
            box('pd-lines', el('strong', '', ruleLabel(idea.rule)), info(p.name)),
            button(tr('查看改进', 'Review change'), () => {
              jump(p.tasks.find((t) => t.runs.some((r) => r.id === idea.source_run)));
              compare(p, idea);
            }),
          ),
        ]);
      }
    }
    if (!entries.length) return null;
    entries.sort(([a], [b]) => a - b);
    const queue = details(
      tr('待处理和进行中', 'Open work') + ' · ' + entries.length,
      ...entries.map((row) => row[1]),
    );
    queue.classList.add('pd-queue');
    return queue;
  }

  // Keep unfinished text in this signed-in desk only, including across a poll.
  let scratch = '',
    query = '',
    scoped = false,
    pendingSave,
    pendingInference;
  const intake = (type, data = {}) => ({ kind: 'inbox', input: { type, ...data } });
  const categories = () => [
    ['note', tr('记录', 'Note')],
    ['remind', tr('提醒意图', 'Reminder request')],
    ['check', tr('待核查', 'Check')],
    ['draft', tr('待起草', 'Draft')],
  ];
  const intentName = (code) => new Map(categories()).get(code);

  const planningAvailable = () => view?.expectations != null;
  const sourceImpactAvailable = () => view?.source_impact_preview === true;
  const goalsAvailable = () => view?.goal_declarations === true;
  const datedAvailable = () => view?.dated_preview === true;
  const previewIntent = (intent) =>
    ({
      note: tr('记录', 'Note'),
      remind: tr('提醒意图', 'Reminder request'),
      check: tr('核查', 'Check'),
      delegate: tr('委派', 'Delegate'),
    })[intent] || String(intent);
  const unresolvedName = (field) =>
    ({
      intent: tr('意图类别', 'Intent'),
      time: tr('时间', 'Time'),
      object: tr('对象', 'Object'),
      criteria: tr('验收标准', 'Acceptance criteria'),
      authority: tr('授权范围', 'Authority'),
    })[field] || String(field);

  function referenceLines(ref, title) {
    if (!ref) return [title + tr(' · 无已登记引用', ' · No registered reference')];
    return [
      title + ' · ' + ref.entity.id + ' · r' + ref.revision,
      tr('可见范围：当前个人空间 ', 'Visibility: current private space ') + ref.scope,
      ref.deleted ? tr('引用已标记移除；不展示原文。', 'Reference marked deleted; text is not shown.') : '',
    ].filter(Boolean);
  }

  async function planPreview(n) {
    const epoch = generation, owner = actor(), revision = view.desk.revision;
    const result = await api('/api/personal/plan-preview', { method: 'POST', body: { note_id: n.id } });
    if (!isActive() || epoch !== generation || owner !== actor()) return;
    if (result?.read_only !== true || result.source?.entity?.id !== n.id ||
        result.source.deleted || result.desk_revision !== revision || view.desk.revision !== revision) {
      throw new Error(tr('来源或版本已变化，或无法核实只读结果。请刷新后重试。', 'Source or revision changed, or the read-only result is unverified. Refresh and retry.'));
    }
    const candidates = row(...result.candidates.map((intent) => tag(previewIntent(intent), 'blue')));
    const unresolved = el('ul', 'pd-obligation-list',
      ...result.unresolved.map((field) => el('li', '', unresolvedName(field))),
    );
    modal(
      tr('只读意图预览', 'Read-only intent preview'),
      tag(tr('未批准 · 无执行', 'Not approved · No execution'), 'amber'),
      el('p', 'pd-inbox-body', n.text),
      el('strong', '', tr('规则候选（不是指令）', 'Rule candidates (not instructions)')),
      candidates,
      info(result.preferred == null ?
        tr('未明确优先意图；多个候选或本人分类冲突均需复核。', 'No preferred intent; competing candidates or a conflicting owner label require review.') :
        tr('优先候选：', 'Preferred candidate: ') + previewIntent(result.preferred)),
      el('strong', '', tr('待本人明确', 'Needs your clarification')),
      result.unresolved.length ? unresolved : info(tr('未报告待决字段。仍不构成授权。', 'No unresolved fields reported. This still grants no authority.')),
      details(tr('来源与可见范围', 'Source and visibility'),
        ...referenceLines(result.source, tr('原文记录', 'Source note')).map(info),
        ...referenceLines(result.parent, tr('父项目', 'Parent project')).map(info),
        info(tr('上级战略目标未建模。父项目引用不传递授权。', 'Higher strategic goals are not modeled. A project reference grants no authority.')),
      ),
      info(tr('只读规则预览，不会改变分类、建任务、设置提醒、调用工具或批准任何操作。', 'Read-only rules preview. No label changes, tasks, reminders, tool calls or approvals.')),
    );
  }

  function noteEditor(n) {
    const before = n.label || n.predicted;
    const kind = choice('inbox-label', categories(), before);
    const phrase = input('inbox-phrase', '', 48);
    phrase.required = false;
    const [consent, learn] = checkbox(
      'inbox-learn',
      tr('允许这条记录参加本机复盘', 'Include this note in local evaluation'),
      n.learn,
    );
    const [editor, save] = form(tr('纠正分类', 'Correct label'), tr('保存分类', 'Save label'), async (data) => {
      // FormData predates the busy lock and omits genuinely disabled/unmounted
      // fields, so the lock cannot silently discard an authorized proposal.
      const keyword = learn.checked ? String(data.get(phrase.name) || '').trim() : '';
      if (keyword && (keyword.length < 2 || !n.text.toLowerCase().includes(keyword.toLowerCase())))
        throw new Error(
          tr('请填写原文中至少两个字的词组。', 'Use a phrase of at least two characters from the note.'),
        );
      await commit(
        intake('label', { id: n.id, intent: kind.value, learn: learn.checked, phrase: keyword || null }),
      );
    });
    const show = () => {
      phrase.disabled = !learn.checked || !!view.desk.inbox.pending || kind.value === n.predicted;
    };
    learn.onchange = kind.onchange = show;
    show();
    appendNodes(editor, info(n.text), field(tr('这件事属于', 'Category'), kind), consent);
    if (!view.desk.inbox.pending)
      appendNodes(editor, 
        field(
          tr('可选 · 提出分类规则', 'Optional · propose a rule'),
          phrase,
          tr(
            '改类并允许复盘后，可填写原文词组。留空只标注本条。',
            'After correcting and opting in, enter a phrase from this note. Leave blank for a label only.',
          ),
        ),
      );
    else
      appendNodes(editor, 
        info(tr('新的独立标注会用来核验待评规则。', 'New opt-in examples test the pending rule.')),
      );
    appendNodes(editor, 
      info(
        tr(
          '撤销标注授权或更改已有标签会停用依赖它的规则及后续版本。',
          'Withdrawing a label also removes rules that depend on it and subsequent revisions.',
        ),
      ),
      row(save),
    );
    modal(tr('核对分类', 'Review category'), editor);
  }

  function intakePanel() {
    pendingInference?.abort();
    const data = view.desk.inbox,
      profile = view.connections.local_model;
    const container = card();
    const text = input('inbox-text', scratch, 2000, true);
    text.rows = 2;
    text.placeholder = tr('周末看看这颗传感器，先核对功耗…', 'Check the sensor power rating this weekend…');
    text.addEventListener('input', () => {
      scratch = text.value;
      pendingSave = null;
    });
    const [scope, mark] = checkbox(
      'inbox-opc',
      tr('仅用于 OPC-001 自营', 'File in OPC-001'),
      scoped && !!data.opc,
    );
    mark.onchange = () => {
      scoped = mark.checked;
      pendingSave = null;
    };
    const [capture, save] = form(tr('随手记', 'Quick capture'), tr('存到收件箱', 'Save note'), async () => {
      const value = text.value.trim();
      if (!value) return;
      const epoch = generation;
      pendingSave ||= {
        request_id: key(),
        expected_revision: view.desk.revision,
        command: intake('capture', { text: value, opc: !!data.opc && mark.checked }),
      };
      const request = pendingSave;
      try {
        await api('/api/personal/commands', { method: 'POST', body: request });
      } catch (e) {
        if (e.status === 409 && pendingSave === request) pendingSave = null;
        throw e;
      }
      if (epoch !== generation) return;
      if (pendingSave === request) {
        pendingSave = null;
        scratch = '';
        scoped = false;
      }
      await load();
      status.textContent = tr(
        '已保存原文。没有设置提醒、打开链接或执行委派。',
        'Note saved. No reminder, link fetch or delegation.',
      );
      status.className = 'pd-info';
    });
    text.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !e.isComposing && !busy) {
        e.preventDefault();
        capture.requestSubmit();
      }
    });
    appendNodes(capture, 
      field(tr('先记下这件事', 'Keep a thought'), text),
      split(
        row(save, data.opc ? scope : null),
        info(tr('⌘ / Ctrl + Enter 保存', '⌘ / Ctrl + Enter to save')),
      ),
    );
    appendNodes(container, 
      split(
        heading(tr('个人收件箱', 'Personal inbox')),
        tag(profile ? profile.model : tr('本地规则', 'Local rules'), 'green'),
      ),
      capture,
    );
    if (profile)
      appendNodes(container, 
        info(
          tr(
            '仅点选后将本条交给服务器本机 oMLX。建议不会自动执行。',
            'Only a selected note is sent to oMLX on the server host. Advice only.',
          ),
        ),
      );
    if (!data.notes.length) return container;
    const filter = input('inbox-search', query, 2000);
    filter.required = false;
    filter.type = 'search';
    const entries = box('pd-inbox-list');
    const redraw = () => {
      pendingInference?.abort();
      const notes = data.notes
        .filter((n) => n.text.toLowerCase().includes(query.trim().toLowerCase()))
        .reverse();
      entries.replaceChildren();
      if (!notes.length) appendNodes(entries, info(tr('没有匹配的记录。', 'No matching notes.')));
      for (const n of notes) {
        const item = box('pd-inbox-entry');
        const meta = row(
          tag(intentName(n.label || n.predicted), n.done ? '' : 'blue'),
          info(new Date(n.at).toLocaleString()),
          n.project_id ? tag('OPC-001') : null,
        );
        if (n.done) appendNodes(meta, tag(tr('已处理', 'Handled'), 'green'));
        if (n.learn) appendNodes(meta, tag(tr('参与复盘', 'In evaluation')));
        const tools = row(
          button(n.done ? tr('重新打开', 'Reopen') : tr('标记处理', 'Mark handled'), () =>
            commit(intake('resolve', { id: n.id, done: !n.done })),
          ),
          button(tr('核对分类', 'Review category'), () => noteEditor(n)),
        );
        if (planningAvailable())
          appendNodes(tools, button(tr('查看意图预览', 'Preview intent'), () => planPreview(n)));
        if (sourceImpactAvailable())
          appendNodes(tools, button(tr('预览忘记影响', 'Preview forget impact'), () => sourceImpact('actual', n.id)));
        const response = box('pd-lines');
        if (profile) {
          const ask = el('button', 'btn btn-secondary', tr('请本机模型建议', 'Ask local model'));
          ask.type = 'button';
          response.setAttribute('role', 'status');
          ask.addEventListener('click', async () => {
            if (pendingInference || busy || !isActive()) return;
            const epoch = generation,
              revision = view.desk.revision;
            const controller = new AbortController();
            pendingInference = controller;
            const signal =
              AbortSignal.any && AbortSignal.timeout
                ? AbortSignal.any([controller.signal, AbortSignal.timeout(65000)])
                : controller.signal;
            const cancel = el('button', 'btn btn-secondary btn-sm', tr('停止等待', 'Stop waiting'));
            cancel.type = 'button';
            cancel.onclick = () => controller.abort();
            response.replaceChildren(row(info(tr('本机推理中…', 'Running locally…')), cancel));
            ask.disabled = true;
            try {
              const result = await api('/api/personal/suggest', {
                method: 'POST',
                body: { id: n.id, revision },
                signal,
              });
              if (
                signal.aborted ||
                epoch !== generation ||
                view?.desk.revision !== result.revision ||
                result.id !== n.id
              )
                return;
              response.replaceChildren(
                tag(tr('仅建议 · ', 'Suggestion · ') + intentName(result.suggestion.intent)),
                el('p', '', result.suggestion.next),
              );
            } catch (error) {
              const message =
                error.name === 'AbortError'
                  ? tr('已停止等待。', 'Stopped waiting.')
                  : error.name === 'TimeoutError'
                    ? tr('本机推理超时。', 'Local inference timed out.')
                    : tr(
                        '本机推理未完成，原文仍在。没有切换到其他模型。',
                        'Local inference unavailable. Original retained. No fallback.',
                      );
              response.replaceChildren(info(message));
            } finally {
              if (pendingInference === controller) pendingInference = null;
              ask.disabled = false;
              if (busy) syncBusyUI();
            }
          });
          appendNodes(tools, ask);
        }
        appendNodes(tools, 
          button(tr('忘记', 'Forget'), () =>
            approve(
              intake('forget', { id: n.id }),
              tr('忘记这条记录？', 'Forget this note?'),
              tr(
                '从当前收件箱移除，依赖它的规则及后续版本同时停用。独立备份需另行处理。',
                'Remove from this inbox and retire dependent rules and later versions. Independent backups remain.',
              ),
              tr('确认忘记', 'Confirm removal'),
            ),
          ),
        );
        appendNodes(item, meta, el('p', 'pd-inbox-body', n.text), tools, response);
        appendNodes(entries, item);
      }
    };
    filter.oninput = () => {
      query = filter.value;
      redraw();
    };
    redraw();
    appendNodes(container, field(tr('查找记录', 'Find a note'), filter), entries);
    return container;
  }

  function intakeReview() {
    const data = view.desk.inbox,
      candidate = data.pending,
      result = view.inbox_replay;
    const section = card(split(heading(tr('分类复盘', 'Category review')), tag('v' + data.version, 'blue')));
    const rule = last(data.rules);
    if (rule)
      appendNodes(section, 
        info(
          tr('当前规则 · ', 'Active · ') +
            (rule.project_id ? 'OPC-001 · ' : tr('个人 · ', 'Personal · ')) +
            rule.phrase +
            ' → ' +
            intentName(rule.intent),
        ),
        button(tr('撤回最近规则', 'Undo last rule'), () =>
          approve(
            intake('undo_pattern'),
            tr('恢复上一组分类规则', 'Restore earlier rules'),
            tr(
              '新记录使用上一组规则，未决候选会清除。旧记录不变。',
              'Restore the previous rules and discard any pending candidate. Existing notes stay unchanged.',
            ),
            tr('确认撤回', 'Confirm undo'),
          ),
        ),
      );
    if (!candidate)
      appendNodes(section, 
        info(
          tr(
            '在「核对分类」里纠正一次误判，选择参与复盘，提出一个要记住的词组。',
            'Correct a note, opt in and suggest a phrase to start.',
          ),
        ),
      );
    else {
      appendNodes(section, 
        el(
          'strong',
          '',
          (candidate.project_id ? 'OPC-001 · ' : tr('个人 · ', 'Personal · ')) +
            candidate.phrase +
            ' → ' +
            intentName(candidate.intent),
        ),
        info(
          tr('回放正确数 ', 'Replay matches ') +
            result.before +
            ' → ' +
            result.after +
            ' / ' +
            result.samples,
        ),
        info(
          result.ready
            ? tr(
                '新样本和原纠正均有改善，未发现历史退步。',
                'Both the correction and a new example improved without regression.',
              )
            : result.regressions
              ? tr('出现历史退步，不能启用。', 'Prior matches regressed. Blocked.')
              : tr(
                  '再记录一件含此词组的不同事情，核对分类并允许复盘。重复材料不算独立证据。',
                  'Capture a different note containing this phrase, review its label and opt in. Duplicates are blocked.',
                ),
        ),
      );
      const controls = row();
      if (result.ready)
        appendNodes(controls, 
          button(
            tr('评审分类规则', 'Review rule'),
            () =>
              approve(
                intake('decide_pattern', { enable: true }),
                tr('启用分类规则', 'Enable category rule'),
                tr(
                  '仅影响以后记录的分类，不创建提醒、不执行动作。',
                  'Apply only to future labels. No reminders or actions.',
                ),
                tr('确认应用', 'Confirm rule'),
              ),
            'primary',
          ),
        );
      appendNodes(controls, 
        button(tr('放弃候选', 'Dismiss'), () => commit(intake('decide_pattern', { enable: false }))),
      );
      appendNodes(section, controls);
    }
    return section;
  }

  const currentRound = () => {
    const recent = last(view.desk.rounds);
    return recent && !recent.closed ? recent : null;
  };

  // A carried task keeps its governance history. Never offer legacy acceptance
  // just because a newer ordinary round is active or the old contract closed.
  function governedRound(taskId) {
    return [...view.desk.rounds].reverse().find((r) => r.contract && r.tasks.includes(taskId));
  }

  function checksFor(r, taskId) {
    return view.governance?.[r.id]?.find((item) => item.task_id === taskId);
  }

  function canJoinRound(task, governed) {
    if (task.cancelled) return false;
    if (governed) return task.status === 'backlog';
    return !governedRound(task.id) && !['done', 'in_progress'].includes(task.status);
  }

  function frozenBrief(frozen) {
    const b = frozen.brief;
    return details(
      b.title,
      info(tr('委派目标：', 'Assignment goal: ') + b.goal),
      info(tr('边界：', 'Constraints: ') + b.constraints),
      info(tr('验收标准：', 'Acceptance criteria: ') + b.acceptance),
      ...b.changes.map(sourceRow),
    );
  }

  const expectationLabel = (state) =>
    ({
      omitted: tr('未列入本轮', 'Not in this round'),
      pending: tr('未签收', 'Not attested'),
      attested: tr('本人已签收', 'Owner attested'),
      cancelled: tr('观察期内取消', 'Cancelled in observation window'),
    })[state] || tr('无法核对', 'Unavailable');

  function lateTaskLabel(frozen, entry) {
    const title = view.desk.projects.find((p) => p.id === frozen.project_id)?.tasks
      .find((t) => t.id === entry.task_id)?.brief.title;
    return (title ? tr('现名：', 'Current title: ') + title + ' · ' : '') +
      entry.task_id + ' · ' + tr('登记修订 r', 'Registered at r') + entry.registered_revision;
  }

  function explicitInstant(text) {
    const value = text.trim();
    const parts = /^(\d{4})-(\d{2})-(\d{2})[Tt](\d{2}):(\d{2}):(\d{2})(?:\.\d{1,9})?([Zz]|[+-]\d{2}:\d{2})$/.exec(value);
    const [year, month, day, hour, minute, second] = parts ? parts.slice(1, 7).map(Number) : [];
    const offset = parts?.[7];
    const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    // No Date normalization, local-zone coercion or unknown-offset guess;
    // the service's strict parser still decides the canonical UTC value.
    if (!parts || month < 1 || month > 12 || day < 1 || day > days[month - 1] ||
        hour > 23 || minute > 59 || second > 59 || offset === '-00:00' ||
        (!/^[Zz]$/.test(offset) && (Number(offset.slice(1, 3)) > 23 || Number(offset.slice(4)) > 59))) {
      throw new Error(tr('请明确填写 RFC3339 时刻及 Z 或数字时差（如 +08:00）。不能只填日期或本地时间。', 'Enter an explicit RFC3339 instant with Z or a numeric offset (such as +08:00), not a date or local time alone.'));
    }
    return value;
  }

  function instantField(name) {
    const control = input(name, '', 48);
    control.placeholder = '2026-12-31T18:00:00+08:00';
    return control;
  }

  function deadlineLine(frozen) {
    return frozen.deadline ?
      tr('已登记明确日期截止（UTC）：', 'Declared explicit deadline (UTC): ') + frozen.deadline :
      tr('未登记日期截止；不是自动日历任务。', 'No declared date deadline; no automatic calendar task.');
  }

  function expectationLines(r) {
    const frozen = r.contract?.expectation;
    if (!frozen) return [];
    const report = view.expectations?.[r.id];
    const rowLabel = (entry) => {
      const observed = report?.items?.find((item) => item.task_id === entry.task_id);
      return [
        expectationLabel(observed?.status),
        ...(observed?.selected === false && observed?.status !== 'omitted' ? [expectationLabel('omitted')] : []),
        ...(observed?.ordinary_acceptance === true ?
          [tr('普通签收 · 非治理交付', 'Ordinary acceptance · Not governed delivery')] : []),
      ].join(' · ');
    };
    return [
      tr('独立期望清单', 'Independent expectation list') + ' · r' + frozen.baseline_revision,
      ...(datedAvailable() ? [deadlineLine(frozen)] : []),
      tr('父项目：', 'Parent project: ') + frozen.project_id,
      ...referenceLines(frozen.source_note, tr('目标来源', 'Goal source')),
      tr('来源引用是批准时的历史版本，不证明当前可解析或授权。', 'The source reference is the historical approved version, not proof of current resolution or authority.'),
      tr('上级战略目标未建模；父项目及来源均不增授权限。', 'Higher strategic goals are unmodeled; project and source do not grant authority.'),
      report?.cutoff_revision != null ?
        tr('结算截止修订 r', 'Settlement cutoff r') + report.cutoff_revision :
        tr('截止于结算修订，尚未结算。', 'Cutoff is the settlement revision; not settled yet.'),
      tr('未列入本轮只表示选择范围，不代表任务未完成。', 'Not in this round means outside the selection, not proof of non-completion.'),
      tr('仅核对已登记自营事项，无法发现未登记的现实遗漏。', 'Covers registered internal assignments only; unregistered real-world omissions are not observable.'),
      ...frozen.expected.map((entry) => '• ' + rowLabel(entry) + ' · ' + entry.title),
      tr('批准后新登记，不属于原清单：', 'Registered after approval, outside original list: ') +
        (report?.outside_frozen_scope?.length ?? tr('无法核对', 'Unavailable')),
      ...(report?.outside_frozen_scope || []).map((entry) => '• ' + lateTaskLabel(frozen, entry)),
    ];
  }

  function expectationPanel(r) {
    const frozen = r.contract?.expectation;
    if (!frozen) return null;
    const report = view.expectations?.[r.id];
    const list = box('pd-expectation-list');
    for (const entry of frozen.expected) {
      const item = report?.items?.find((item) => item.task_id === entry.task_id);
      appendNodes(list, split(el('span', '', entry.title),
        row(
          tag(expectationLabel(item?.status), item?.status === 'attested' ? 'green' : 'amber'),
          item?.selected === false && item?.status !== 'omitted' ? tag(expectationLabel('omitted'), 'amber') : null,
          item?.ordinary_acceptance === true ?
            tag(tr('普通签收 · 非治理交付', 'Ordinary acceptance · Not governed delivery')) : null,
        )));
    }
    return box('pd-contract-evidence pd-expectations',
      el('h3', '', tr('独立期望清单', 'Independent expectation list')),
      info(tr('批准前基线修订 r', 'Pre-approval baseline r') + frozen.baseline_revision),
      datedAvailable() ? box('pd-evidence-preview',
        info(deadlineLine(frozen)),
        info(tr('日期观察只核对登记的内部签收，不安排提醒，不替代结算截止。', 'Date observations check registered internal attestations only; no reminders, and no replacement of the settlement cutoff.')),
        button(tr('核对日期观察', 'Inspect dated observation'), () => datedEditor(r))) : null,
      report?.cutoff_revision != null ?
        info(tr('结算截止修订 r', 'Settlement cutoff r') + report.cutoff_revision) :
        info(tr('结算时固定观察截止修订，不是日历期限。', 'Closing freezes the observation cutoff revision; this is not a calendar deadline.')),
      details(tr('目标来源与父项目', 'Goal source and parent project'),
        info(tr('父项目：', 'Parent project: ') + frozen.project_id),
        ...referenceLines(frozen.source_note, tr('目标来源', 'Goal source')).map(info),
        info(tr('来源引用是批准时的历史版本，不证明当前可解析或授权。', 'The source reference is the historical approved version, not proof of current resolution or authority.')),
        sourceImpactAvailable() && frozen.source_note ?
          button(tr('查看来源当前观察', 'Inspect observed source impact'), () => sourceImpact('actual', frozen.source_note.entity.id)) : null,
        info(tr('上级战略目标未建模；父项目及来源均不增授权限。', 'Higher strategic goals are unmodeled; project and source do not grant authority.')),
      ),
      info(tr('按批准前全部未完成、未取消的自营委派冻结。未列入本轮表示范围缺口，不等于任务未完成。', 'Frozen from all unfinished, uncancelled internal assignments before approval. Not in this round is a scope gap, not proof of non-completion.')),
      info(tr('仅核对已登记自营事项，无法发现未登记的现实遗漏。', 'Covers registered internal assignments only; unregistered real-world omissions are not observable.')),
      list,
      details(
        tr('批准后新登记 · 不属于原清单：', 'Registered after approval · Outside original list: ') +
          (report?.outside_frozen_scope?.length ?? tr('无法核对', 'Unavailable')),
        info(tr('只记录批准至观察截止间新登记的委派，不回填原冻结清单；现名可能变化。', 'Records assignments registered between approval and the observation cutoff. No retroactive additions; current titles may change.')),
        ...(report?.outside_frozen_scope || []).map((entry) => info(lateTaskLabel(frozen, entry))),
      ),
    );
  }

  function contractMeta(r) {
    return box(
      'pd-contract-meta',
      tag(tr('已批准治理契约 · r', 'Approved contract · r') + r.opened, 'blue'),
      el('strong', '', tr('目标谁定义？', 'Who sets the goal?')),
      info(tr('签入账户定义并批准本轮目标：', 'Goal set and approved by account: ') + r.contract.owner),
      el('strong', '', tr('错了谁发现？', 'Who checks the result?')),
      info(tr('程序逐项核对冻结清单；同一责任人审阅具体草稿并签收。不是双人复核。', 'Rules check the frozen sources; the same accountable person inspects and attests the draft. Not a two-person review.')),
      el('strong', '', tr('代价谁承担？', 'Who bears the cost?')),
      info(tr('由目标责任人承担。次数为硬上限，人工分钟为计划值；费用未计量。', 'The goal owner. Attempts are capped; minutes are a plan. Monetary cost is unmetered.')),
      details(
        tr('查看批准时冻结的委派与来源', 'Inspect approved briefs and sources'),
        ...r.contract.frozen.map(frozenBrief),
      ),
      expectationPanel(r),
    );
  }

  function verifyDialog(r, frozen, run, reviewer) {
    const note = input('round-verify-note', '', 500, true);
    const title = tr('复核这份草稿', 'Review this artifact');
    const [f, save] = form(title, tr('核对签收', 'Review attestation'), async () => {
      if (!note.value.trim()) throw new Error(tr('请说明你核对了哪些内容。', 'Describe what you checked.'));
      const command = {
        kind: 'round',
        input: { type: 'verify', id: r.id, run_id: run.id, artifact_id: run.artifact_id, note: note.value.trim() },
      };
      await approve(
        command,
        tr('确认治理签收', 'Confirm attestation'),
        tr('契约 r', 'Contract r') + r.opened + ' · ' + frozen.brief.title +
          ' · D' + run.number + ' · ' + run.artifact_id + ' · ' + reviewer + ' · ' + note.value.trim(),
        tr('签收此草稿', 'Attest this draft'),
      );
    });
    appendNodes(f, 
      el('strong', '', frozen.brief.title),
      info(tr('冻结验收标准：', 'Frozen criteria: ') + frozen.brief.acceptance),
      info(tr('签收只确认草稿符合冻结要求，不代表每项来源已经实测，也不批准发布。', 'Attestation accepts the draft against its contract. It does not verify every source in the real world or authorize release.')),
      field(tr('本人复核说明（必填，最多 500 字）', 'Your review note (required, up to 500 characters)'), note),
      row(save),
    );
    modal(title, f);
  }

  function governedEvidence(r, task, run) {
    const signed = r.contract.attestations.find((a) => a.task_id === task.id && a.run_id === run.id && a.artifact_id === run.artifact_id);
    const frozen = r.contract.frozen.find((entry) => entry.task_id === task.id);
    const report = checksFor(r, task.id);
    const current = report?.run_id === run.id && report.artifact_id === run.artifact_id;
    const ready = !r.closed && !signed && current && report.ready === true && r.contract.owner === actor();
    const title = tr('契约核验 · r', 'Contract review · r') + r.opened;
    const content = box('pd-contract-evidence', el('h3', '', title));
    if (!frozen) {
      appendNodes(content, info(tr('缺少冻结清单，不可签收。', 'No frozen checklist. Attestation is unavailable.')));
      return content;
    }
    const labels = {
      matched: tr('与冻结来源一致', 'Matches frozen source'),
      failed: tr('与冻结来源不符', 'Does not match frozen source'),
      missing: tr('草稿遗漏', 'Absent from draft'),
      duplicate: tr('草稿重复', 'Duplicated in draft'),
    };
    const list = el('ul', 'pd-obligation-list');
    for (const c of frozen.brief.changes) {
      const check = current && report.checks?.obligations?.[c.id];
      const observed = labels[check] || tr('无核对记录', 'No check recorded');
      const unresolved = c.verification !== 'passed' || !c.evidence.trim();
      appendNodes(list, el('li', '',
        el('strong', '', c.id), el('span', '', observed),
        unresolved ? tag(tr('来源仍待核', 'Source still open'), 'amber') : null,
      ));
    }
    for (const key of (current && report.checks?.unexpected) || [])
      appendNodes(list, el('li', '', el('strong', '', key), tag(tr('清单外来源', 'Unexpected source'), 'amber')));
    const checks = details(tr('逐项对照冻结来源', 'Compare frozen sources'), list);
    appendNodes(content, 
      tag(signed ? tr('本人已签收', 'Owner attested') :
        r.closed ? tr('已结算 · 不可补签', 'Closed · no retroactive attestation') :
        ready ? tr('可由本人复核 · 尚未签收', 'Ready for owner review · not attested') :
        tr('尚不可签收', 'Not ready for attestation'), signed ? 'green' : 'amber'),
      info(tr('对照结果只说明草稿是否准确反映冻结材料，不证明来源本身的真实性。', 'Checks reflect how the draft represents frozen material, not the truth of the underlying source.')),
      checks,
    );
    if (signed)
      appendNodes(content, info(tr('签收人：', 'Attested by: ') + signed.reviewer + ' · r' + signed.revision), el('p', 'pd-pre', signed.note));
    else if (ready)
      appendNodes(content, row(button(tr('按契约复核', 'Review against contract'), () => verifyDialog(r, frozen, run, r.contract.owner), 'primary')));
    else if (r.closed)
      appendNodes(content, info(tr('本轮草稿保留作记录；可退回待执行，在新治理回合中重做。', 'This draft remains on record. Return it to the backlog to run again under a new contract.')));
    return content;
  }

  function roundEditor(own, governed = false, accounted = false) {
    const previous = last(view.desk.rounds)?.closed;
    const eligible = own.tasks.filter((t) => canJoinRound(t, governed));
    const carry = new Set(previous?.carry || []);
    const goal = input('round-goal', previous?.next?.slice(0, 160) || eligible[0]?.brief.title, 160);
    const runs = input('round-runs', '3', 2),
      minutes = input('round-minutes', '30', 5);
    const deadline = instantField('round-deadline');
    deadline.required = false;
    const choices = el(
      'fieldset',
      'pd-stack pd-source-set',
      el('legend', '', tr('本轮任务 · 选 1 至 5 项', 'Select 1–5 assignments')),
    );
    const controls = eligible.map((t, i) => {
      const [label, check] = checkbox(
        'round-' + t.id,
        (carry.has(t.id) ? tr('结转 · ', 'Carry · ') : '') + t.brief.title,
        carry.size ? carry.has(t.id) : i === 0,
      );
      appendNodes(choices, label);
      if (governed)
        appendNodes(choices, details(
          tr('将冻结：', 'To be frozen: ') + t.brief.title,
          info(t.brief.goal), info(t.brief.constraints),
          info(tr('验收标准：', 'Acceptance criteria: ') + t.brief.acceptance),
          ...t.brief.changes.map(sourceRow),
        ));
      return [t.id, check];
    });
    for (const [control, max] of [
      [runs, 30],
      [minutes, 10080],
    ]) {
      control.type = 'number';
      control.min = 1;
      control.max = max;
    }
    const expected = accounted ? own.tasks.filter((t) => t.status !== 'done' && !t.cancelled) : [];
    const notes = accounted ? view.desk.inbox.notes.filter((n) => n.project_id === own.id) : [];
    const source = choice('round-source-note', [
      ['', tr('无已登记来源', 'No registered source')],
      ...notes.map((n) => [
        n.id,
        n.text.slice(0, 65) + (n.text.length > 65 ? '…' : '') + ' · ' + new Date(n.at).toLocaleDateString(),
      ]),
    ]);
    const chosen = () => controls.filter(([, control]) => control.checked).map(([id]) => id);
    const selection = (t) => chosen().includes(t.id);
    const expectationList = box('pd-expectation-list');
    expectationList.setAttribute('aria-live', 'polite');
    const refreshExpectation = () => {
      expectationList.replaceChildren(...expected.map((t) => split(
        el('span', '', t.brief.title),
        tag(selection(t) ? tr('列入本轮', 'Selected for this round') : tr('未列入本轮', 'Not in this round'),
          selection(t) ? 'blue' : 'amber'),
      )));
    };
    if (accounted) {
      controls.forEach(([, c]) => c.addEventListener('change', refreshExpectation));
      refreshExpectation();
    }
    const name = accounted ? tr('规划含期望清单的治理回合', 'Plan round with expectations') :
      governed ? tr('规划受治理回合', 'Plan governed round') : tr('规划经营回合', 'Plan round');
    const [editor, save] = form(name, governed ? tr('核对治理契约', 'Review contract') : tr('开始本轮', 'Start round'), async () => {
      const tasks = controls.filter(([, c]) => c.checked).map(([id]) => id);
      if (!tasks.length || tasks.length > 5)
        throw new Error(tr('请选 1 至 5 项任务。', 'Pick 1–5 assignments.'));
      if (!goal.value.trim()) throw new Error(tr('请输入本轮目标。', 'Enter a goal for this round.'));
      const command = {
        kind: 'round',
        input: {
          type: accounted ? 'open_accounted' : governed ? 'open_governed' : 'open',
          goal: goal.value.trim(),
          tasks,
          attempts: Number(runs.value),
          minutes: Number(minutes.value),
        },
      };
      if (accounted) {
        command.input.source_note_id = source.value || null;
        if (datedAvailable()) command.input.deadline = deadline.value.trim() ? explicitInstant(deadline.value) : null;
      }
      if (governed) {
        const names = eligible.filter((t) => tasks.includes(t.id)).map((t) => t.brief.title).join(' / ');
        const expectationSummary = accounted ? [
          tr('批准前基线 · r', 'Pre-approval baseline · r') + view.desk.revision,
          tr('来源：', 'Source: ') + (notes.find((n) => n.id === source.value)?.id || tr('无已登记来源', 'No registered source')),
          tr('父项目：', 'Parent project: ') + own.id,
          tr('独立期望（全部未结委派）：', 'Independent expectations (all unfinished assignments): ') +
            expected.map((t) => (selection(t) ? tr('列入', 'Selected') : tr('未列入', 'Omitted')) + ' · ' + t.brief.title).join(' / '),
          tr('截止为结算修订，日期另行观察。未列入并不证明任务未完成。', 'The inventory cutoff is the settlement revision; dates are observed separately. Omission does not prove non-completion.'),
          ...(datedAvailable() ? [tr('明确日期截止：', 'Explicit date deadline: ') +
            (command.input.deadline || tr('未登记', 'None declared')) +
            tr('；不设置提醒或日程。', '; no reminders or scheduling.')] : []),
        ] : [];
        await approve(command, tr('确认冻结治理契约', 'Approve frozen contract'),
          [goal.value.trim(), names, ...expectationSummary,
            tr('执行硬上限 ', 'Hard attempt limit: ') + runs.value,
            tr('计划分钟 ', 'Planned minutes: ') + minutes.value,
            tr('你承担本轮成本。仅限离线规则；费用未计量；不授权对外操作。', 'You bear the cost. Offline rules only; money is unmetered. No external actions.'),
          ].join(' · '), tr('批准并开始', 'Approve and start'));
      } else await commit(command);
    });
    appendNodes(editor, 
      field(tr('这轮要交付什么', 'Goal'), goal),
      ...(governed ? [info(tr('当前签入账户负责目标、资源和最终签收。批准后，所选委派的目标、验收标准和来源将被冻结。', 'The signed-in account owns the goal, resources and final review. Approval freezes selected briefs, criteria and sources.'))] : []),
      choices,
      ...(accounted ? [
        field(tr('目标来源 · 可留空', 'Goal source · optional'), source,
          tr('仅可选择当前自营项目的原始记录。选择引用不等于授权；上级战略目标未建模。', 'Select a source only from the current internal project. A reference grants no authority; higher strategic goals are unmodeled.')),
        ...(datedAvailable() ? [field(tr('明确日期截止 · 可留空', 'Explicit date deadline · optional'), deadline,
          tr('RFC3339 时刻，需明确 Z 或数字时差。空白是不设期限。仅用于内部签收观察，不设置提醒。', 'RFC3339 instant with explicit Z or numeric offset. Blank means no deadline. Internal attestation observation only; no reminders.'))] : []),
        box('pd-contract-evidence',
          el('h3', '', tr('独立期望清单 · 批准前预览', 'Independent expectation list · approval preview')),
          info(tr('父项目：', 'Parent project: ') + own.id),
          info(tr('所有未完成且未取消的自营委派都会被记录，包括未选项。未列入不代表未完成。截止为结算修订。', 'All unfinished, uncancelled internal assignments are recorded, even when not selected. Omission does not prove non-completion. Cutoff is the settlement revision.')),
          info(tr('仅核对已登记自营事项，无法发现未登记的现实遗漏。', 'Covers registered internal assignments only; unregistered real-world omissions are not observable.')),
          expectationList),
      ] : []),
      box(
        'pd-switch',
        field(tr('执行次数上限', 'Attempt limit'), runs),
        field(tr('本人计划分钟', 'Planned minutes'), minutes),
      ),
      info(
        tr(
          '仅限制所选自营委派的新执行，退回重做也计次。人工时间由你在结算时填写。',
          'Limits new internal runs including retries. Log actual review time at close.',
        ),
      ),
      row(save),
    );
    modal(name, editor);
  }

  function settleRound(r, tasks) {
    const actual = input('round-actual', '', 5);
    actual.type = 'number';
    actual.min = 0;
    actual.max = 10080;
    actual.required = false;
    const lesson = input('round-lesson', '', 500, true),
      next = input('round-next', '', 300);
    const name = tr('回合复盘', 'Round review');
    const [editor, save] = form(name, tr('核对结算', 'Check results'), async () => {
      const minutes = actual.value === '' ? null : Number(actual.value);
      const infoText = [
        r.goal,
        ...tasks.map((t) => resultLabel(t) + ' · ' + t.brief.title),
        ...expectationLines(r),
        tr('实际分钟 ', 'Actual minutes ') + (minutes ?? tr('未记录', 'Unknown')),
        lesson.value,
        next.value,
      ].join(' / ');
      await approve(
        {
          kind: 'round',
          input: { type: 'close', id: r.id, actual_minutes: minutes, lesson: lesson.value, next: next.value },
        },
        tr('确认本轮结果', 'Confirm round results'),
        infoText,
        tr('确认结算', 'Close round'),
      );
    });
    appendNodes(editor, 
      el('strong', '', r.goal),
      ...tasks.map((t) => split(el('span', '', t.brief.title), tag(resultLabel(t)))),
      ...(r.contract?.expectation ? [expectationPanel(r)] : []),
      info(
        tr(
          '结转只保留未完事项，不会批准草稿、执行操作或继承授权。',
          'Carrying work forward never accepts a draft, starts a run or renews authority.',
        ),
      ),
      field(tr('本人实际分钟 · 可留空', 'Actual minutes · optional'), actual),
      field(tr('什么做得好，哪里需要改变？', 'What worked or needs to change?'), lesson),
      field(tr('下一轮目标', 'Next goal'), next),
      row(save),
    );
    modal(name, editor);
  }

  function resultLabel(t) {
    return t.cancelled
      ? tr('已取消', 'Cancelled')
      : t.status === 'done'
        ? tr('已验收', 'Accepted')
        : tr('结转', 'Carry');
  }

  const evidenceAvailable = () => view?.evidence_previews === true;
  const previewEvidenceKind = (kind) => kind === 'synthetic_fixture_only' ?
    tr('合成示例 · 不是实际业务证据', 'Synthetic fixture · Not operational evidence') :
    tr('当前空间登记记录 · 不是外部业务证据', 'Workspace records · Not external business evidence');
  const pairGapName = (code) =>
    ({
      duplicate_round: tr('同一回合不能成对比较', 'The same round cannot be compared with itself'),
      reverse_order: tr('后一轮的结算修订必须晚于前一轮', 'The after round must close later than the before round'),
      not_single_attested_delivery: tr('两轮均需分别签收一个独立交付', 'Each round needs one individually attested delivery'),
      not_distinct_material: tr('素材并非不同的独立交付', 'Material is not a distinct delivery'),
      frame_mismatch: tr('比较边界、量表或条件不一致', 'Comparison frame, rubric or conditions differ'),
      invalid_metadata: tr('比较元数据无效', 'Invalid comparison metadata'),
      duplicate_observation: tr('重复观察', 'Duplicate observation'),
      incomplete_quality: tr('核验记录不完整', 'Incomplete quality evidence'),
      quality_regression: tr('质量退步', 'Quality regression'),
      unverified_quality: tr('质量仍待核', 'Quality unverified'),
      unknown_value: tr('未记录数值', 'Value unknown'),
      basis_or_method_mismatch: tr('记录来源或计量办法不一致', 'Basis or method mismatch'),
      missing_receipt: tr('缺少记录凭据', 'Missing measurement receipt'),
      duplicate_receipt: tr('重复凭据', 'Duplicate receipt'),
      delta_out_of_range: tr('差值超出可表达范围', 'Difference out of range'),
    })[code] || String(code);
  const basisName = (basis) =>
    ({
      measured: tr('记录量', 'Recorded measurement'),
      self_reported: tr('本人填报', 'Self-reported'),
      estimated: tr('估算', 'Estimated'),
    })[basis] || String(basis);

  async function readEvidence(path, body) {
    const epoch = generation, owner = actor(), revision = view.desk.revision;
    const result = await api(path, { method: 'POST', body });
    if (!isActive() || epoch !== generation || owner !== actor()) return null;
    if (result?.read_only !== true || result.action_taken !== false ||
      !['workspace_records', 'synthetic_fixture_only', 'detached_authority_log'].includes(result.evidence_kind) ||
      view.desk.revision !== revision) {
      throw new Error(tr('无法确认只读结果或空间版本已改变。请刷新。', 'Cannot confirm a read-only response or the desk changed. Refresh.'));
    }
    return result;
  }

  function readingCard(r, title) {
    return box('pd-evidence-preview',
      el('h3', '', title),
      el('strong', '', r.goal),
      info(tr('回合：', 'Round: ') + r.round_id + ' · ' + tr('结算修订 r', 'Closed revision r') + r.closed_revision),
      tag(r.fully_attested ? tr('单项治理交付已签收', 'Single governed delivery attested') :
        tr('不满足单项签收条件', 'Single-attestation condition not met'), r.fully_attested ? 'green' : 'amber'),
      info(tr('已启动次数（登记）：', 'Starts (recorded): ') + r.attempts_used),
      info(tr('实际分钟（本人填报）：', 'Actual minutes (self-reported): ') +
        (r.actual_minutes ?? tr('未知', 'Unknown'))),
      info(tr('货币成本：未知（未计量）', 'Monetary cost: unknown (unmetered)')),
    );
  }

  function metricCard(title, metric, dimension) {
    const section = box('pd-evidence-preview', el('strong', '', title));
    if (!metric?.result) {
      appendNodes(section, tag(tr('不可比较', 'Not comparable'), 'amber'),
        info(metric?.gap ? pairGapName(metric.gap) : tr('缺记录', 'Evidence missing')));
      return section;
    }
    const r = metric.result;
    appendNodes(section, 
      tag(tr('可作描述性对照', 'Comparable for description'), 'blue'),
      info(tr('前值 / 后值：', 'Before / after: ') + r.before + ' / ' + r.after + ' ' + dimension),
      el('p', 'pd-observation-difference', tr('前值减后值：', 'Before minus after: ') + r.before_minus_after + ' ' + dimension),
      info(tr('记录依据：', 'Reading basis: ') + basisName(r.basis)),
      details(tr('比较办法与凭据', 'Method and receipts'),
        info(tr('统一办法：', 'Matched method: ') + (({
          registered_start_events: tr('已登记启动事件', 'Registered start events'),
          owner_round_minutes: tr('本人结算填报分钟', 'Owner-reported round minutes'),
        })[r.method] || r.method)),
        info(tr('群体：', 'Population: ') +
          (r.population === 'fixture' ? tr('合成示例', 'Fixture') : tr('登记记录', 'Operational records'))),
        info(tr('前凭据：', 'Before receipt: ') + r.before_receipt),
        info(tr('后凭据：', 'After receipt: ') + r.after_receipt),
      ),
    );
    return section;
  }

  async function compareRounds(before, after) {
    const value = await readEvidence('/api/personal/compare-rounds', { before_id: before, after_id: after });
    if (!value) return;
    if (value.before.round_id !== before || value.after.round_id !== after ||
        (value.scope_gap && (value.starts?.result || value.minutes?.result)) ||
        value.monetary?.result)
      throw new Error(tr('返回的回合或比较判据与预期不符。', 'Returned rounds or comparison conditions do not match the preview.'));
    modal(
      tr('可比观察 · 只读', 'Paired observations · Read-only'),
      tag(previewEvidenceKind(value.evidence_kind), 'blue'),
      info(tr('差异是登记值的描述，不是可归因节省或账单。次数与本人填报分钟不是实测费用。', 'Differences are descriptive records, not causal savings or a bill. Starts and self-reported minutes are not measured charges.')),
      ...(value.scope_gap ? [box('pd-warning',
        el('strong', '', tr('本次范围不可比较', 'Comparison scope blocked')), info(pairGapName(value.scope_gap)))] : []),
      box('pd-observation-grid',
        readingCard(value.before, tr('前一轮', 'Before round')),
        readingCard(value.after, tr('后一轮', 'After round'))),
      metricCard(tr('已启动次数', 'Attempts started'), value.starts, tr('次', 'starts')),
      metricCard(tr('本人填报分钟', 'Self-reported minutes'), value.minutes, tr('分钟', 'minutes')),
      box('pd-evidence-preview', el('strong', '', tr('货币成本', 'Monetary cost')),
        tag(tr('未知 · 不可比较', 'Unknown · Not comparable'), 'amber'),
        info(tr('没有费用计量，不把未知当作零，也不计算收费或节省金额。', 'No cost measurement. Unknown is not zero; no billing or monetary savings are calculated.'))),
      row(button(tr('返回治理证据预览', 'Back to evidence previews'), evidenceMenu)),
    );
  }

  const replayStateName = (state) =>
    ({
      insufficient_evidence: tr('证据不足', 'Insufficient evidence'),
      eligible_for_human_review_only: tr('仅可进入本人审查', 'Eligible for human review only'),
      rejected: tr('已拒绝', 'Rejected'),
    })[state] || String(state);
  const replayBlockerName = (code) =>
    ({
      synthetic_fixture_only: tr('仅合成示例，不能用于正式启用', 'Synthetic fixture only; cannot authorize live activation'),
      independent_dataset_not_approved: tr('未批准独立冻结回放数据及留样', 'Independent frozen replay data and holdouts not approved'),
      allowed_edit_not_approved: tr('未批准允许的候选变更', 'Candidate edit not approved'),
      separate_review_required: tr('需要独立的后续本人决定', 'Separate human decision required'),
      contract_drift: tr('冻结治理契约发生漂移', 'Frozen governance contract drift'),
      invalid_freeze: tr('冻结基线无效', 'Invalid frozen baseline'),
      edit_not_allowed: tr('变更不在准许范围内', 'Edit not allowed'),
      missing_history: tr('缺历史样本', 'Historical samples missing'),
      non_independent_samples: tr('样本不独立', 'Non-independent samples'),
      unknown_or_duplicate_case: tr('未知或重复样本', 'Unknown or duplicate case'),
      missing_observation: tr('缺观察', 'Observation missing'),
      input_mismatch: tr('输入版本不一致', 'Input mismatch'),
      evidence_unavailable: tr('证据不可用', 'Evidence unavailable'),
      evidence_out_of_scope: tr('证据超出范围', 'Evidence outside scope'),
      replay_failed: tr('回放失败', 'Replay failed'),
      invalid_rubric: tr('量表无效', 'Invalid rubric'),
      incomplete_or_duplicate_case: tr('样本缺失或重复', 'Incomplete or duplicate case'),
      missing_check: tr('缺必查项', 'Check missing'),
      required_failure: tr('必查项失败', 'Required check failed'),
      regression: tr('历史结果退步', 'Regression'),
      no_correction_gain: tr('未改善纠正样本', 'No correction gain'),
      no_holdout_gain: tr('未改善独立留样', 'No holdout gain'),
    })[code] || String(code);

  function replayComparison(comparison) {
    if (!comparison) return info(tr('无已核实成对回放结果，不能补造。', 'No verified paired replay results; none fabricated.'));
    const kind = {
      correction: tr('纠正样本', 'Correction'),
      holdout: tr('独立留样', 'Holdout'),
      history: tr('历史样本', 'History'),
    };
    const checkName = (key) => ({
      bounded: tr('范围约束', 'Bounded scope'),
      quality: tr('质量目标', 'Quality objective'),
    })[key] || key;
    return box('pd-evidence-preview',
      el('strong', '', tr('冻结量表成对核对', 'Paired checks on frozen rubric')),
      info(tr('通过检查数：', 'Checks passed: ') + comparison.passed_before + ' → ' +
        comparison.passed_after + ' / ' + comparison.checks),
      el('ul', 'pd-obligation-list',
        ...comparison.cases.map((c) => {
          const changes = Object.keys(c.before).filter((key) => c.before[key] !== c.after[key]);
          return el('li', '', (kind[c.partition] || c.partition) + ' · ' + c.id +
            ' · ' + (changes.length ? changes.map((key) => (c.after[key] ? '+ ' : '− ') + checkName(key)).join(' / ') :
              tr('未变', 'Unchanged')));
        })),
      ...comparison.blockers.map((reason) => info(replayBlockerName(reason))),
    );
  }

  async function improvementPreview(mode, roundId = null) {
    const command = mode === 'fixture' ? { mode } : { mode, round_id: roundId };
    const value = await readEvidence('/api/personal/improvement-preview', command);
    if (!value) return;
    if ((mode === 'actual' && value.round_id !== roundId) ||
        (mode === 'fixture' && (value.round_id != null || value.evidence_kind !== 'synthetic_fixture_only')))
      throw new Error(tr('返回的复盘依据不符。', 'Returned replay evidence does not match the selection.'));
    modal(
      tr('改进预览 · 只读', 'Improvement preview · Read-only'),
      tag(previewEvidenceKind(value.evidence_kind), 'blue'),
      tag(replayStateName(value.state), value.state === 'eligible_for_human_review_only' ? 'blue' : 'amber'),
      mode === 'fixture' ?
        info(tr('使用固定合成纠正样本、独立留样及历史案例，不读取真实业务样本。', 'Uses fixed synthetic correction, holdout and history cases; no real business samples are read.')) :
        info(tr('回合：', 'Round: ') + value.round_id + ' · ' +
          tr('目标修订 r', 'Goal revision r') + (value.goal_revision ?? tr('未知', 'Unknown'))),
      ...(mode === 'fixture' && value.fixture_context ? [
        box('pd-evidence-preview',
          el('strong', '', tr('固定合成基线', 'Fixed synthetic baseline')),
          info(tr('目标修订 r', 'Goal revision r') + value.fixture_context.goal_revision),
          info(tr('量表及评估修订：', 'Rubric and evaluation revision: ') +
            value.fixture_context.rubric + ' · r' + value.fixture_context.evaluation_revision),
          info(tr('冻结样本集修订 r', 'Frozen dataset revision r') + value.fixture_context.dataset_revision),
          info(tr('有限候选变更：', 'Bounded candidate edit: ') + (({
            presentation: tr('呈现方式', 'Presentation'),
            classification: tr('分类', 'Classification'),
            clarification_order: tr('澄清顺序', 'Clarification order'),
          })[value.fixture_context.edit_kind] || value.fixture_context.edit_kind)),
        ),
      ] : []),
      ...(value.blockers.length ? [box('pd-evidence-preview',
        el('strong', '', tr('阻断原因', 'Blockers')),
        el('ul', 'pd-obligation-list', ...value.blockers.map((reason) => el('li', '', replayBlockerName(reason)))))] : []),
      replayComparison(value.comparison),
      value.drift_check ? box('pd-evidence-preview',
        el('strong', '', tr('治理漂移负例', 'Governance drift negative case')),
        tag(replayStateName(value.drift_check.state), 'amber'),
        info(replayBlockerName(value.drift_check.reason)),
        info(tr('治理目标、授权、责任、限额或量表变化不能作为改进。', 'A changed governance goal, authority, accountability, cap or rubric is not an improvement.'))) : null,
      info(tr('预览不启用规则、不改变授权、不触发任务或调用模型。只有独立本人审查才可继续讨论；合成示例不能签收真实改进。', 'Preview changes no rules or grants, triggers no tasks and calls no model. Separate human review is needed before further consideration; a fixture cannot attest a real improvement.')),
      row(button(tr('返回治理证据预览', 'Back to evidence previews'), evidenceMenu)),
    );
  }

  const sourceStateName = (state) =>
    ({
      present_unverified: tr('加载中观察到同版本 · 未核实独立最新水位', 'Loaded version observed · Independent latest head unverified'),
      superseded: tr('加载中观察到版本已更新 · 历史版本不可当作现行许可', 'Newer loaded version observed · Historical version is not current authority'),
      withdrawn: tr('加载中观察到已登记忘记 · 不解析正文', 'Recorded forgetting observed · No body resolution'),
    })[state] || tr('当前来源状态无法核对', 'Current source state unavailable');

  function sourceTrustMeta(value) {
    if (value.trust_state === 'detached_authority_verified') {
      if (value.can_resolve === true) {
        return {
          tone: 'green',
          label: tr('独立防回滚锚点已验证 · 允许解析当前来源', 'Detached authority anchor verified · Current source resolvable'),
          note: tr('已通过独立防回滚锚点校验该来源处于现行水位。本只读观察不会修改记录、规则或扩大授权。', 'Verified against the detached anti-rollback authority anchor at the current head. This read-only observation changes no records, rules, or authority.'),
        };
      }
      return {
        tone: 'blue',
        label: tr('独立防回滚锚点已验证 · 解析已阻断', 'Detached authority anchor verified · Resolution blocked'),
        note: tr('已通过独立防回滚锚点确认该来源处于撤回或失效状态，正文解析已阻断。本只读观察不会修改记录、规则或扩大授权。', 'Verified against the detached anti-rollback authority anchor as withdrawn or unavailable; body resolution is blocked. This read-only observation changes no records, rules, or authority.'),
      };
    }
    if (value.trust_state === 'rollback_detected') {
      return {
        tone: 'danger',
        label: tr('检测到快照回滚 · 历史撤回仍受保护 · 禁止解析', 'Snapshot rollback detected · Resolution blocked'),
        note: tr('独立防回滚锚点检测到工作区快照回滚或版本落后：即使本地快照残留旧文本，解析已被强制阻断以保护历史撤回。', 'The detached authority anchor detected a snapshot rollback or stale revision: resolution is strictly blocked so historical withdrawals remain protected.'),
      };
    }
    return {
      tone: 'amber',
      label: tr('独立最新水位不可核验 · 不允许解析', 'Independent latest head unavailable · Resolution blocked'),
      note: tr('仅依据当前加载的个人工作区，并非独立、实时撤回日志。不能据此证明来源当前有效、获取正文或授予权限。', 'Based only on the loaded private workspace, not an independently verified current revocation log. This cannot establish current validity, resolve content or grant authority.'),
    };
  }

  function actualSourceImpact(value, back) {
    const present = value.observed_note_status === 'present';
    const trust = sourceTrustMeta(value);
    const loadedStateTag = value.trust_state === 'detached_authority_verified'
      ? (present
        ? tag(tr('锚点状态：现行有效记录', 'Anchored state: current record verified'), 'green')
        : tag(tr('锚点状态：已登记忘记（解析阻断）', 'Anchored state: forgetting recorded (blocked)'), 'blue'))
      : value.trust_state === 'rollback_detected'
        ? tag(tr('锚点状态：检测到快照回滚 · 解析阻断', 'Anchored state: snapshot rollback detected · Blocked'), 'danger')
        : tag(present ? tr('加载状态：存在记录（未核验最新）', 'Loaded state: record present (latest unverified)') :
          tr('加载状态：已登记忘记', 'Loaded state: forgetting recorded'), 'amber');
    return modal(
      tr('来源影响 · 只读观察', 'Source impact · Read-only observation'),
      tag(trust.label, trust.tone),
      info(trust.note),
      box('pd-evidence-preview pd-source-observation',
        el('strong', '', tr('来源元数据', 'Source metadata')),
        info(tr('来源 ID：', 'Source ID: ') + value.note_id),
        info(tr('所观察的工作区修订 r', 'Observed workspace revision r') + value.observed_at_revision),
        loadedStateTag,
        info(tr('加载中的来源修订：', 'Loaded source revision: ') +
          (value.current_revision == null ? tr('未知 / 无正文记录', 'Unknown / no text record') : 'r' + value.current_revision)),
        info(tr('已登记忘记修订：', 'Recorded forgetting revision: ') +
          (value.withdrawal_revision == null ? tr('未观察到', 'Not observed') : 'r' + value.withdrawal_revision)),
      ),
      box('pd-evidence-preview',
        el('strong', '', tr('当前加载状态下的影响估计', 'Estimated impact in loaded state')),
        info(tr('受影响的启用分类规则：', 'Affected active category rules: ') + value.affected_active_rules),
        info(value.pending_candidate_affected ?
          tr('待审分类候选可能受影响，需要重新核对；不等同于全部候选已撤回。', 'A pending category candidate may be affected and needs review; this does not mean all candidates were withdrawn.') :
          tr('当前加载状态未观察到待审分类候选影响，不证明全局无影响。', 'No pending candidate impact observed in the loaded state; this does not establish global absence of impact.')),
      ),
      box('pd-evidence-preview',
        el('strong', '', tr('关联治理回合 · 历史与当前分开', 'Linked governed rounds · History and current state separate')),
        ...(value.rounds.length ? value.rounds.map((r) => box('pd-source-impact-round',
          info(tr('回合 ID：', 'Round ID: ') + r.round_id),
          info(tr('冻结来源修订 r', 'Frozen source revision r') + r.source_revision),
          tag(sourceStateName(r.current_source_state), 'amber'),
          info(tr('历史签收记录数：', 'Historical attestations: ') + r.historical_attestations),
        )) : [info(tr('当前加载状态无关联治理回合。', 'No linked governed round in the loaded state.'))]),
        info(tr('历史签收只是既往观察，不被本预览重写，也不能充当当前许可。', 'Historical attestations are past observations. Preview neither rewrites them nor makes them current permission.')),
      ),
      info(tr('本预览没有执行忘记、删除、重新获取原文、启用规则或扩大授权。独立备份的物理擦除未经验证。', 'This preview does not forget, delete, retrieve text, enable rules or expand authority. Physical erasure of independent backups is not verified.')),
      back ? row(button(tr('返回回合历史', 'Back to round history'), back)) : null,
    );
  }

  const fixtureSourceState = (state) =>
    ({
      current: tr('合成状态：当前版本', 'Fixture state: current version'),
      superseded: tr('合成状态：已有替代版本', 'Fixture state: superseded'),
      invalidated: tr('合成状态：已失效', 'Fixture state: invalidated'),
      dependency_unavailable: tr('合成状态：依赖不可用', 'Fixture state: dependency unavailable'),
    })[state] || tr('合成状态无法核对', 'Fixture state unavailable');

  function fixtureAuditRows(entries) {
    return entries.map((entry) => box('pd-source-impact-round',
      el('strong', '', entry.reference.entity.id + ' · r' + entry.reference.revision),
      tag(fixtureSourceState(entry.state.state), 'blue'),
      info(tr('合成范围：', 'Fixture scope: ') + entry.reference.scope),
      info(tr('合成观察水位：', 'Fixture observation head: ') + entry.observed_at),
      entry.state.state === 'invalidated' ?
        info(tr('失效原因：', 'Invalidation reason: ') +
          (({ withdrawn: tr('撤回', 'Withdrawn'), expired: tr('过期', 'Expired') })[entry.state.reason] || entry.state.reason) +
          ' · ' + tr('序列 ', 'Sequence ') + entry.state.sequence) : null,
    ));
  }

  function fixtureSourceImpact(value) {
    const test = (passed, yes, no) => tag(passed === true ? yes : no, passed === true ? 'green' : 'amber');
    modal(
      tr('合成来源撤回示例 · 只读', 'Synthetic source withdrawal · Read-only'),
      tag(tr('固定合成日志 · 非真实工作区', 'Fixed synthetic journal · Not a real workspace'), 'blue'),
      info(tr('在固定合成源、派生项及独立项上运行失效传递判据。例内“当前版本”不表示任何真实来源可读或获授权。', 'Runs invalidation propagation on fixed synthetic source, descendants and independent item. A “current version” inside this fixture does not make a real source readable or authorized.')),
      box('pd-observation-grid',
        box('pd-evidence-preview',
          el('h3', '', tr('合成撤回之前', 'Before synthetic withdrawal')),
          ...fixtureAuditRows(value.before)),
        box('pd-evidence-preview',
          el('h3', '', tr('合成撤回之后', 'After synthetic withdrawal')),
          ...fixtureAuditRows(value.after)),
      ),
      box('pd-evidence-preview',
        el('strong', '', tr('合成受影响引用：', 'Affected fixture references: ') + value.affected.length),
        el('ul', 'pd-obligation-list', ...value.affected.map((r) =>
          el('li', '', r.entity.id + ' · r' + r.revision))),
      ),
      box('pd-evidence-preview',
        el('strong', '', tr('负例 · 不能恢复正文', 'Negative cases · No body recovery')),
        test(value.missing_log_rejected, tr('缺日志被拒绝', 'Missing log rejected'), tr('缺日志拒绝检查未通过', 'Missing-log rejection check failed')),
        test(value.rolled_back_log_rejected, tr('旧日志回滚被拒绝', 'Rolled-back log rejected'), tr('旧日志拒绝检查未通过', 'Rolled-back-log rejection check failed')),
        test(value.withdrawn_body_blocked, tr('撤回后正文解析被阻断', 'Body resolution blocked after withdrawal'), tr('正文阻断检查未通过', 'Body blocking check failed')),
      ),
      info(tr('只读合成演示不改真实记录、规则、授权、通知或历史签收，也不证明真实独立日志已部署。', 'A read-only synthetic demonstration changes no real records, rules, grants, notifications or historical attestations, and does not establish deployment of an independent real journal.')),
      row(button(tr('返回治理证据预览', 'Back to evidence previews'), evidenceMenu)),
    );
  }

  async function sourceImpact(mode, noteId = null, back = null) {
    const args = mode === 'fixture' ? { mode } : { mode, note_id: noteId };
    const result = await readEvidence('/api/personal/source-impact', args);
    if (!result) return;
    const actualTrustStates = ['independent_head_unavailable', 'detached_authority_verified', 'rollback_detected'];
    const actual = mode === 'actual' &&
      ['workspace_records', 'detached_authority_log'].includes(result.evidence_kind) &&
      actualTrustStates.includes(result.trust_state) &&
      result.note_id === noteId &&
      ['present', 'withdrawn'].includes(result.observed_note_status) &&
      result.observed_at_revision === view.desk.revision &&
      (result.trust_state === 'detached_authority_verified'
        ? typeof result.can_resolve === 'boolean' &&
          (result.observed_note_status !== 'withdrawn' || result.can_resolve === false)
        : result.can_resolve === false);
    const fixture = mode === 'fixture' && result.evidence_kind === 'synthetic_fixture_only' &&
      result.trust_state === 'synthetic_fixture' && result.can_resolve === false;
    if (!(actual || fixture)) {
      throw new Error(tr('无法确认来源元数据和只读限制。请刷新。', 'Cannot verify source metadata and read-only limits. Refresh.'));
    }
    if (actual) actualSourceImpact(result, back);
    else fixtureSourceImpact(result);
  }

  const goalLevelName = (level) => ({
    g0: tr('G0 价值', 'G0 Value'),
    g1: tr('G1 使命', 'G1 Mission'),
    g2: tr('G2 战略', 'G2 Strategy'),
    g3: tr('G3 阶段', 'G3 Phase'),
    g4: tr('G4 任务', 'G4 Task'),
    g5: tr('G5 行动', 'G5 Action'),
  })[level] || String(level);
  const goalEffectName = (effect) => ({
    internal_read: tr('内部读取', 'Internal read'),
    offline_draft: tr('离线起草', 'Offline drafting'),
    deterministic_check: tr('确定性核对', 'Deterministic check'),
  })[effect] || String(effect);
  const goalStateName = (state) => ({
    unmodeled: tr('尚未登记目标 · 未建模', 'No goal declarations · Unmodeled'),
    pending: tr('已登记候选 · 待本人批准', 'Candidate recorded · Awaiting owner approval'),
    recorded_confirmation: tr('已登记本人批准 · 当前性未知', 'Owner confirmation recorded · Currentness unknown'),
    stale_parent: tr('加载祖先版本不再匹配 · 不可视为批准链', 'Loaded ancestor versions no longer match · Not an approval chain'),
    stale_version: tr('加载中已有更新版本 · 历史记录', 'Newer loaded version exists · Historical record'),
    withdrawn: tr('已登记此版本撤回', 'Withdrawal of this version recorded'),
  })[state] || tr('无法核对', 'Unavailable');
  const goalRecords = () => view.desk.goals || [];
  const keyText = (key) => key.id + ' · v' + key.revision;
  const keyOf = (key) => ({ id: key.id, version: key.revision });
  const sameGoalKey = (a, b) => a?.id === b?.id && a?.revision === b?.revision && a?.scope === b?.scope;
  const goalRecord = (key) => goalRecords().find((r) => sameGoalKey(r.spec.key, key));
  function latestGoalRecords() {
    const latest = new Map();
    for (const r of goalRecords()) {
      const old = latest.get(r.spec.key.id);
      if (!old || old.spec.key.revision < r.spec.key.revision) latest.set(r.spec.key.id, r);
    }
    return latest;
  }
  function locallyConfirmedAncestor(r, latest, seen = new Set()) {
    // Only a loaded-snapshot filter for the parent picker. The server
    // rechecks declaration versions and never treats this filter as authority.
    if (!r || r.withdrawn_revision != null || r.confirmed_revision == null ||
        latest.get(r.spec.key.id) !== r || seen.has(r.spec.key.id)) return false;
    if (r.spec.level === 'g0') return r.spec.parent == null;
    seen.add(r.spec.key.id);
    return locallyConfirmedAncestor(goalRecord(r.spec.parent), latest, seen);
  }

  function goalSummary(r) {
    const spec = r.spec, bounds = spec.boundary;
    return [
      goalLevelName(spec.level) + ' · ' + keyText(spec.key),
      tr('本人登记目的：', 'Owner-declared purpose: ') + spec.purpose,
      tr('登记主体：', 'Defined by: ') + r.defined_by,
      tr('受益人：', 'Beneficiaries: ') + spec.beneficiaries.join(', '),
      tr('父目标确切版本：', 'Exact parent goal version: ') + (spec.parent ? keyText(spec.parent) : tr('无父目标', 'No parent goal')),
      ...spec.criteria.map((c) => tr('判据：', 'Criterion: ') + c.statement),
      ...(bounds ? [
        tr('声明的有限作用：', 'Declared bounded effects: ') + (bounds.effects.map(goalEffectName).join(' / ') || tr('无作用', 'No effects')),
        tr('逐目标次数上界：', 'Per-goal start cap: ') + bounds.max_starts,
        tr('人工分钟计划（软）：', 'Human-minute plan (soft): ') + (bounds.human_plan_minutes ?? tr('未登记', 'Not declared')),
        tr('成本责任人：', 'Cost owner: ') + bounds.cost_owner,
        ...bounds.data_refs.map((ref) => tr('数据引用：', 'Data reference: ') + ref.entity.id + ' · r' + ref.revision + ' · ' + ref.scope),
      ] : [tr('边界未登记', 'Boundary not declared')]),
      tr('登记事件 r', 'Declaration event r') + r.proposed_revision,
      r.confirmed_revision == null ? tr('未登记批准', 'No recorded confirmation') : tr('历史批准事件 r', 'Historical confirmation event r') + r.confirmed_revision,
      r.withdrawn_revision == null ? tr('未观察到撤回事件', 'No withdrawal event observed') : tr('历史撤回事件 r', 'Historical withdrawal event r') + r.withdrawn_revision,
      ...r.confirmed_ancestors.map((key) => tr('批准时祖先版本：', 'Ancestor version at confirmation: ') + keyText(key)),
    ];
  }

  function goalDecision(r, operation) {
    const withdrawing = operation === 'withdraw';
    // Include selected declaration and ancestor version statements. Do not
    // present a missing ancestor as a known fact or represent an L2 as a grant.
    const lines = goalSummary(r);
    const seen = new Set([r.spec.key.id]);
    let parent = r.spec.parent;
    while (parent && !seen.has(parent.id)) {
      seen.add(parent.id);
      const ancestor = goalRecord(parent);
      lines.push(tr('父链历史声明：', 'Parent-chain historical declaration: ') +
        (ancestor ? goalSummary(ancestor).join(' / ') : keyText(parent) + tr(' · 无可见记录', ' · No visible record')));
      parent = ancestor?.spec.parent;
    }
    const command = { kind: 'goal', input: { type: operation, ...keyOf(r.spec.key) } };
    return approve(command,
      withdrawing ? tr('确认撤回这版声明', 'Confirm withdrawal of this declaration') :
        tr('核对声明并确认本人决定', 'Review declaration and confirm owner decision'),
      lines.concat(withdrawing ?
        tr('撤回只登记指定版本；既往历史仍保留，子声明不取得新许可。', 'Withdrawal records this specified version only; history remains and children obtain no new permission.') :
        tr('批准只登记这版本人声明与父链版本。独立当前性不可核验，不发执行、付款、外发或联网权限。', 'Confirmation records this owner declaration and its parent versions only. Independent currentness is unavailable; no execution, billing, publication or network authority.')).join(' · '),
      withdrawing ? tr('登记本人撤回', 'Record owner withdrawal') : tr('登记本人批准', 'Record owner confirmation'));
  }

  function goalTrustMeta(trustState) {
    if (trustState === 'detached_authority_verified') {
      return {
        tone: 'green',
        label: tr('独立防回滚锚点已验证 · 未发执行权限', 'Detached authority anchor verified · No execution authorization'),
        note: tr('已通过独立防回滚锚点核验声明链水位（支持 G0–G5 / G4/G5 全链路）；声明确认仍不授予执行、付款、外发或联网权限。', 'Verified against the detached anti-rollback authority anchor (full G0–G5 / G4/G5 chain); owner confirmation still grants no execution, billing, publication, or network authority.'),
      };
    }
    if (trustState === 'rollback_detected') {
      return {
        tone: 'danger',
        label: tr('检测到快照回滚 · 解析已阻断', 'Snapshot rollback detected · Resolution blocked'),
        note: tr('独立防回滚锚点检测到工作区快照回滚：历史撤回仍受保护，当前目标链及 G4/G5 声明不可视为有效或可解析。', 'The detached authority anchor detected a snapshot rollback: historical withdrawals remain protected, and neither the current goal chain nor G4/G5 declarations may be treated as valid or resolvable.'),
      };
    }
    return {
      tone: 'amber',
      label: tr('独立当前性未知 · 未发执行权限', 'Independent currentness unknown · No execution authorization'),
      note: tr('这里只核对加载工作区的声明及历史决定。缺独立可信日志锚，历史批准不能证明当前链或数据权限。G4/G5 任务与行动声明同样不授予执行权限。', 'Reviews only loaded declarations and historical decisions. Without an independent trusted log head, past confirmation proves neither current chains nor data permissions. G4/G5 task/action declarations likewise grant no execution authority.'),
    };
  }

  function goalReportTag(report) {
    if (!report || !report.status) return null;
    if (report.status === 'reviewed_read_only') {
      const depth = Array.isArray(report.path) ? report.path.length : 0;
      return tag(
        tr(`锚点链校验通过 · 只读（${depth} 层）`, `Anchored chain verified · Read-only (${depth} levels)`),
        'green',
      );
    }
    if (report.status === 'blocked') {
      return tag(tr('锚点链校验已阻断', 'Anchored chain review blocked'), 'danger');
    }
    if (report.status === 'pending') {
      return tag(tr('锚点链校验待批准', 'Anchored chain review pending'), 'blue');
    }
    return null;
  }

  async function goalReview(key = null) {
    const epoch = generation, owner = actor(), revision = view.desk.revision;
    const value = await api('/api/personal/goal-review', { method: 'POST', body: key ? keyOf(key) : {} });
    if (!isActive() || epoch !== generation || owner !== actor()) return;
    const r = value.record;
    const allowedTrust = ['independent_head_unavailable', 'detached_authority_verified', 'rollback_detected'];
    const allowedReportStatus = value.trust_state === 'detached_authority_verified'
      ? ['unmodeled', 'pending', 'blocked', 'currentness_unknown', 'reviewed_read_only']
      : ['unmodeled', 'currentness_unknown'];
    if (value.read_only !== true || value.execution_authorization_issued !== false ||
        !allowedTrust.includes(value.trust_state) || view.desk.revision !== revision ||
        !allowedReportStatus.includes(value.report?.status) ||
        (key ? (!r || !sameGoalKey(r.spec.key, key)) : r != null)) {
      throw new Error(tr('无法核对声明或独立信任限制。请刷新。', 'Cannot verify the declaration or independent trust limits. Refresh.'));
    }
    const trust = goalTrustMeta(value.trust_state);
    const observedTag = value.trust_state === 'detached_authority_verified' && value.observed_state === 'recorded_confirmation'
      ? tag(tr('已登记本人批准 · 独立锚点已验证', 'Owner confirmation recorded · Detached anchor verified'), 'green')
      : tag(goalStateName(value.observed_state), value.trust_state === 'rollback_detected' ? 'danger' : 'amber');
    modal(
      tr('目标链核对 · 只读', 'Goal chain review · Read-only'),
      observedTag,
      tag(trust.label, trust.tone),
      value.trust_state === 'detached_authority_verified' ? goalReportTag(value.report) : null,
      info(trust.note),
      r ? box('pd-evidence-preview',
        ...goalSummary(r).map(info),
        ['g3', 'g4', 'g5'].includes(r.spec.level) ? info(tr('此候选为本人登记，不宣称是模型真实提议。', 'This candidate was owner-declared, not claimed as a real model proposal.')) : null,
      ) : info(tr('未登记真实声明；项目、备注、合成示例均不被自动提升为目标。', 'No real declaration recorded. Projects, notes and synthetic examples are not auto-promoted to goals.')),
      r ? row(
        value.observed_state === 'pending' ?
          button(tr('申请本人批准记录', 'Request owner confirmation record'), () => goalDecision(r, 'approve'), 'primary') : null,
        latestGoalRecords().get(r.spec.key.id)?.spec.key.revision === r.spec.key.revision && r.withdrawn_revision == null ?
          button(tr('撤回指定版本', 'Withdraw this version'), () => goalDecision(r, 'withdraw')) : null,
      ) : null,
      row(button(tr('返回目标声明', 'Back to goal declarations'), goalMenu)),
    );
  }

  function goalEditor(prior = null) {
    const levels = ['g0', 'g1', 'g2', 'g3', 'g4', 'g5'];
    const effects = ['internal_read', 'offline_draft', 'deterministic_check'];
    const level = choice('goal-level', levels.map((name) => [name, goalLevelName(name)]), prior?.spec.level || 'g0');
    if (prior) level.disabled = true;
    const purpose = input('goal-purpose', prior?.spec.purpose || '', 500, true);
    const criteria = input('goal-criteria', prior?.spec.criteria.map((c) => c.statement).join('\n') || '', 5010, true);
    const parent = choice('goal-parent', []);
    const starts = input('goal-starts', String(prior?.spec.boundary?.max_starts ?? 0), 2);
    starts.type = 'number';
    starts.min = 0;
    starts.max = 30;
    const minutes = input('goal-minutes', prior?.spec.boundary?.human_plan_minutes == null ? '' : String(prior.spec.boundary.human_plan_minutes), 5);
    minutes.type = 'number';
    minutes.min = 0;
    minutes.max = 10080;
    minutes.required = false;
    const effectSet = el('fieldset', 'pd-stack pd-source-set',
      el('legend', '', tr('声明中限定的作用 · 不是执行授权', 'Declared bounded effects · Not execution grants')));
    const checks = effects.map((effect) => {
      const [group, check] = checkbox('goal-effect-' + effect, goalEffectName(effect), prior?.spec.boundary?.effects.includes(effect) || false);
      appendNodes(effectSet, group);
      return [effect, check];
    });
    const latest = latestGoalRecords();
    const parentKey = (r) => r.spec.key.id + '@' + r.spec.key.revision;
    const choices = new Map([...latest.values()].map((r) => [parentKey(r), r]));
    const hint = info('');
    const selectedParent = () => choices.get(parent.value);
    const [editor, save] = form(tr('本人目标声明候选', 'Owner goal declaration candidate'), tr('保存候选 · 不批准', 'Save candidate · No approval'), async () => {
      const p = selectedParent();
      if (level.value !== 'g0' && !p) throw new Error(tr('需要已登记批准、加载版本匹配的直接父目标。', 'Select a direct parent with a recorded confirmation and matching loaded version.'));
      const statements = criteria.value.split('\n').map((c) => c.trim()).filter(Boolean);
      if (!statements.length || statements.length > 10 || statements.some((c) => c.length > 500) ||
          !purpose.value.trim() || /[\u0000-\u001f\u007f]/.test(purpose.value.trim())) {
        throw new Error(tr('请填写单条目标（最多500字），以及1–10条判据（每行最多500字）。', 'Enter one goal (up to 500 characters) and 1–10 criteria (up to 500 characters per line).'));
      }
      await commit({ kind: 'goal', input: {
        type: 'propose',
        revises: prior ? keyOf(prior.spec.key) : null,
        level: level.value,
        parent: p ? keyOf(p.spec.key) : null,
        purpose: purpose.value.trim(),
        criteria: statements,
        effects: checks.filter(([, c]) => c.checked).map(([effect]) => effect),
        max_starts: Number(starts.value),
        planned_minutes: minutes.value === '' ? null : Number(minutes.value),
      } }, tr('已登记候选。没有批准，也没有执行许可。', 'Candidate recorded. Not approved; no execution authority.'));
    });
    const updateBound = () => {
      const requiresParent = level.value !== 'g0';
      const p = selectedParent(), bounds = p?.spec.boundary;
      starts.max = bounds?.max_starts ?? 30;
      minutes.max = bounds?.human_plan_minutes ?? 10080;
      for (const [effect, control] of checks) {
        control.disabled = requiresParent && (!p || !bounds?.effects.includes(effect));
        if (control.disabled) control.checked = false;
      }
      save.disabled = requiresParent && !p;
      hint.textContent = requiresParent ?
        p ? tr('上界来自加载中的父声明；不代表现行许可，作用与上界不得超过父。', 'Caps come from the loaded parent declaration, not current permission. Effects and caps must not exceed the parent.') :
          tr('暂无符合连续层级的加载父版本。先登记并确认父层声明。', 'No matching loaded parent version. Record and confirm the preceding level first.') :
        tr('G0 不设父目标。边界只声明，不会授权执行。', 'G0 has no parent. Boundaries are declarations, not execution authority.');
    };
    const updateParents = (restore = null) => {
      const parentLevel = levels[levels.indexOf(level.value) - 1];
      parent.replaceChildren(new Option(tr('选择记录的确切版本', 'Choose an exact recorded version'), ''));
      for (const r of latest.values()) {
        if (r.spec.level === parentLevel && locallyConfirmedAncestor(r, latest))
          parent.add(new Option(r.spec.purpose + ' · ' + keyText(r.spec.key), parentKey(r)));
      }
      parent.disabled = !parentLevel;
      parent.required = !!parentLevel;
      if (restore) parent.value = restore;
      updateBound();
    };
    level.addEventListener('change', () => updateParents());
    parent.addEventListener('change', updateBound);
    updateParents(prior?.spec.parent ? prior.spec.parent.id + '@' + prior.spec.parent.revision : null);
    appendNodes(editor, 
      info(prior ? tr('登记新版本不覆盖旧审批；本版需要重新确认。', 'A new version does not replace the old approval; it needs separate confirmation.') :
        tr('由当前本人定义候选（支持 G0–G5 全链路）；G3/G4/G5 声明不构成模型真实提案或执行授权。', 'The current owner defines the candidate (full G0–G5 chain); G3/G4/G5 declarations are not real model proposals or execution grants.')),
      field(tr('层级', 'Level'), level),
      field(tr('父目标确切版本', 'Exact parent goal version'), parent),
      hint,
      field(tr('目标陈述 · 本人填写', 'Goal statement · Your input'), purpose),
      field(tr('验收判据 · 每行一条', 'Criteria · One per line'), criteria),
      effectSet,
      box('pd-switch', field(tr('逐目标次数上界 · 硬上限描述', 'Per-goal start cap · Bound declaration'), starts),
        field(tr('人工计划分钟 · 可留空', 'Planned human minutes · Optional'), minutes)),
      info(tr('受益人和成本责任人都是当前账户；数据范围限私有 OPC 项目。次数不是可消费余额；兄弟目标上界不得相加为授权。批准不会替代任何执行审批。', 'The current owner is beneficiary and cost owner; data is limited to the private OPC project. Caps are not spendable balances; sibling caps cannot be combined into authority. Confirmation never replaces execution approval.')),
      row(save),
    );
    modal(prior ? tr('登记目标新版', 'Record new goal version') : tr('登记目标候选', 'Record goal candidate'), editor);
  }

  function goalMenu() {
    const own = view.desk.projects.find((p) => p.id === view.desk.inbox.opc);
    const records = goalRecords();
    const latest = latestGoalRecords();
    const anchor = view.authority_anchor;
    const menuTrustTag = anchor?.rollback_detected
      ? tag(tr('检测到快照回滚 · 历史撤回受保护', 'Snapshot rollback detected · Withdrawals protected'), 'danger')
      : anchor?.configured && anchor?.verified
        ? tag(tr('独立防回滚锚点已验证 · 不授执行权限', 'Detached authority anchor verified · No execution grants'), 'green')
        : tag(tr('独立当前性未知 · 不授执行权限', 'Independent currentness unknown · No execution grants'), 'amber');
    modal(
      tr('本人目标声明', 'Owner goal declarations'),
      menuTrustTag,
      info(tr('支持 G0 价值、G1 使命、G2 战略、G3 阶段、G4 任务、G5 行动全链路本人声明；声明批准不自动授予执行权限。', 'Supports full G0 Value, G1 Mission, G2 Strategy, G3 Phase, G4 Task, and G5 Action owner declarations; confirmation grants no execution authority.')),
      own ? button(tr('登记目标候选', 'Record goal candidate'), () => goalEditor(), 'primary') :
        info(tr('请先通过独立入口建立私有 OPC 项目，不在这里自动创建。', 'Create a private OPC project through its separate entry first; none is created automatically here.')),
      !records.length ? box('pd-evidence-preview',
        tag(tr('尚未登记目标 · 未建模', 'No goal declarations · Unmodeled'), 'amber'),
        info(tr('项目 ID 不是目标声明。此处不自动生成上级目标。', 'A project ID is not a goal declaration. No higher goals are generated automatically.')),
        button(tr('核对未建模状态', 'Review unmodeled state'), () => goalReview()),
      ) : null,
      ...[...records].reverse().map((r) => box('pd-evidence-preview pd-goal-record',
        split(el('strong', '', goalLevelName(r.spec.level) + ' · v' + r.spec.key.revision),
          tag(latest.get(r.spec.key.id) === r ? tr('加载中的最新版本', 'Latest loaded version') : tr('历史版本', 'Historical version'))),
        el('p', '', r.spec.purpose),
        info(tr('ID：', 'ID: ') + keyText(r.spec.key)),
        r.confirmed_revision == null ? info(tr('未登记批准', 'No recorded confirmation')) :
          info(tr('历史批准事件 r', 'Historical confirmation event r') + r.confirmed_revision),
        r.withdrawn_revision != null ? info(tr('历史撤回事件 r', 'Historical withdrawal event r') + r.withdrawn_revision) : null,
        row(button(tr('核对声明版本', 'Review declaration version'), () => goalReview(r.spec.key)),
          latest.get(r.spec.key.id) === r ? button(tr('登记新版', 'Record new version'), () => goalEditor(r)) : null),
      )),
    );
  }

  const datedStateName = (state) => ({
    not_due: tr('尚未到期', 'Not yet due'),
    pending_verification: tr('记录待核验', 'Pending verification'),
    due_missing_evidence: tr('到期缺内部签收证据 · 不等于外部未完成', 'Due without internal attestation · Not proof of external non-completion'),
    on_time: tr('登记内部签收事件在截止内', 'Recorded internal attestation within deadline'),
    late_completion: tr('登记内部签收事件晚于截止', 'Recorded internal attestation after deadline'),
    conflict: tr('证据冲突或不可用', 'Conflicting or unusable evidence'),
    completion_time_unknown: tr('签收发生时间未知', 'Attestation time unknown'),
    unresolved_deadline: tr('截止日期待明确', 'Deadline unresolved'),
    no_deadline: tr('未登记日期截止', 'No date deadline declared'),
    unknown: tr('无法判定', 'Unknown'),
  })[state] || tr('无法判定', 'Unknown');

  async function datedPreview(r, instant, back = null) {
    const epoch = generation, owner = actor(), revision = view.desk.revision;
    const value = await api('/api/personal/dated-preview', { method: 'POST', body: { round_id: r.id, as_of: instant } });
    if (!isActive() || epoch !== generation || owner !== actor()) return;
    if (value.read_only !== true || value.action_taken !== false || value.round_id !== r.id ||
        value.trust_state !== 'loaded_workspace_records_only' || view.desk.revision !== revision) {
      throw new Error(tr('无法核对观察结果与只读边界。请刷新。', 'Cannot verify observation and read-only boundaries. Refresh.'));
    }
    modal(
      tr('日期观察 · 只读', 'Dated observation · Read-only'),
      tag(tr('仅加载记录 · 非独立当前证据', 'Loaded records only · Not independent current evidence'), 'amber'),
      info(tr('只观察所选内部治理签收事件；不判断现实任务是否完成、不判断外部承诺、也不调度提醒。', 'Observes only selected internal governed attestations. No claim of real-world completion, external obligations or scheduling.')),
      box('pd-evidence-preview',
        info(tr('回合：', 'Round: ') + value.round_id),
        info(tr('批准记录时刻：', 'Approval record time: ') + value.opened_at),
        info(tr('明确观察截至（UTC）：', 'Explicit as-of (UTC): ') + (value.as_of_utc ?? tr('未知', 'Unknown'))),
        info(tr('登记截止（UTC）：', 'Declared deadline (UTC): ') + (value.deadline_utc ?? tr('未登记', 'Not declared'))),
        info(tr('加载中最后记录时刻：', 'Last loaded record time: ') + value.last_recorded_at),
        value.as_of_before_approval ? tag(tr('观察早于批准，不能追认当时存在本清单。', 'Observation predates approval; does not imply the list existed then.'), 'amber') : null,
        value.as_of_after_last_record ? tag(tr('观察晚于加载中的最后记录；不推断后续现实事实。', 'Observation extends beyond the last loaded record; no later real-world facts inferred.'), 'amber') : null,
      ),
      ...value.items.map(({ title, report }) => box('pd-evidence-preview pd-dated-item',
        el('strong', '', title),
        tag(datedStateName(report.state), 'blue'),
        report.phase ? info(tr('观察相对截止：', 'Observation relative to deadline: ') +
          (({ before_deadline: tr('之前', 'Before'), at_deadline: tr('正好截止', 'At deadline'),
            after_deadline: tr('之后', 'After') })[report.phase] || tr('未知', 'Unknown'))) : null,
        info(tr('内部签收时刻（UTC）：', 'Internal attestation time (UTC): ') +
          (report.completion_utc ?
            (report.completion_utc.earliest === report.completion_utc.latest ? report.completion_utc.earliest :
              report.completion_utc.earliest + ' / ' + report.completion_utc.latest) : tr('无已核记录', 'No verified record'))),
        info(tr('签收证据数：', 'Attestation records: ') + report.completion_records.length),
        info(tr('截止后登记证据数（不证明实际迟交）：', 'Evidence recorded after deadline (not proof of late delivery): ') + report.completion_records_received_after_deadline.length),
        report.issues.length ? details(tr('观察问题代码', 'Observation issue codes'), ...report.issues.map(info)) : null,
      )),
      info(tr('改变观察时刻会产生新的只读结果，不改变过去的签收、冻结期望清单或结算修订。没有创建通知、期限任务或执行许可。', 'Changing as-of produces another read-only observation. It does not rewrite prior attestations, frozen expectations or settlement revisions. No notification, scheduled task or execution authority.')),
      row(button(tr('更改观察时刻', 'Choose another as-of'), () => datedEditor(r, back, instant))),
      back ? row(button(tr('返回回合历史', 'Back to round history'), back)) : null,
    );
  }

  function datedEditor(r, back = null, initial = '') {
    const asOf = instantField('dated-as-of');
    asOf.value = initial;
    const label = tr('核对日期观察', 'Inspect dated observation');
    const [editor, save] = form(label, tr('只读观察', 'Observe read-only'), () => datedPreview(r, explicitInstant(asOf.value), back));
    editor.action = '/api/personal/dated-preview';
    appendNodes(editor, 
      info(deadlineLine(r.contract.expectation)),
      field(tr('明确观察截至时刻', 'Explicit as-of instant'), asOf,
        tr('RFC3339 如 Z 或 +08:00。本人指定观察时刻，不自动填当前时间，不安排通知。', 'RFC3339 with Z or +08:00. You specify as-of; no automatic current time or notifications.')),
      row(save),
    );
    modal(label, editor);
  }

  function evidenceMenu() {
    const rounds = view.desk.rounds.filter((r) => r.closed && r.contract);
    const options = rounds.map((r) => [r.id, r.goal + ' · r' + r.closed.revision]);
    const before = choice('evidence-before', options, rounds.at(-2)?.id || rounds[0]?.id);
    const after = choice('evidence-after', options, last(rounds)?.id);
    const actual = choice('evidence-actual', options, last(rounds)?.id);
    modal(
      tr('治理证据预览', 'Evidence previews'),
      info(tr('仅只读核对本人已结算治理回合与合成回放，不写规则或增加执行。', 'Read-only review of your closed governed rounds and synthetic replay. No rule changes or execution.')),
      box('pd-evidence-preview', el('h3', '', tr('可比观察', 'Paired observations')),
        rounds.length < 2 ?
          info(tr('至少需要两轮不同的已结算治理回合；目前样本不足。', 'At least two distinct closed governed rounds are needed; not enough observations yet.')) :
          box('pd-stack',
            field(tr('前一回合', 'Before round'), before),
            field(tr('后一回合', 'After round'), after),
            button(tr('只读比较', 'Compare read-only'), () => compareRounds(before.value, after.value))),
      ),
      box('pd-evidence-preview', el('h3', '', tr('改进预览', 'Improvement preview')),
        rounds.length ? box('pd-stack',
          field(tr('已结算治理回合', 'Closed governed round'), actual),
          button(tr('查看实际证据缺口', 'Inspect actual evidence gaps'), () => improvementPreview('actual', actual.value)),
        ) : info(tr('没有已结算治理回合，不能预览实际证据。', 'No closed governed round for an actual evidence preview.')),
        button(tr('查看合成回放示例', 'Inspect synthetic replay'), () => improvementPreview('fixture')),
        info(tr('合成示例只演示判据与否决；不代表真实学习质量或本人验收。', 'The fixture demonstrates checks and rejection only; not real learning quality or owner acceptance.')),
      ),
      sourceImpactAvailable() ? box('pd-evidence-preview',
        el('h3', '', tr('来源影响', 'Source impact')),
        info(tr('当前来源影响可从收件箱原记录或回合历史的冻结来源打开。独立最新水位不可核验。', 'Inspect a source from its inbox record or frozen source in round history. Independent latest head is unavailable.')),
        button(tr('查看合成来源撤回示例', 'Inspect synthetic source withdrawal'), () => sourceImpact('fixture')),
      ) : null,
    );
  }

  function roundLog(own) {
    const closed = view.desk.rounds.filter((r) => r.closed);
    const parts = closed.map((r, index) => {
      const c = r.closed;
      const frozenTitle = (id) =>
        r.contract?.frozen.find((f) => f.task_id === id)?.brief.title ||
        own.tasks.find((t) => t.id === id)?.brief.title || id;
      const outcome = (key, title) => [title, ...c[key].map((id) => '• ' + frozenTitle(id))];
      const contractLines = !r.contract ? [] : [
        tr('已批准治理契约 · r', 'Approved contract · r') + r.opened,
        tr('目标及成本责任人：', 'Goal and cost owner: ') + r.contract.owner,
        tr('允许执行：仅离线规则。费用未计量。', 'Executor: offline rules only. Monetary cost unmetered.'),
        ...r.contract.frozen.map((f) => {
          const record = r.contract.attestations.find((a) => a.task_id === f.task_id);
          return [
            tr('冻结委派：', 'Frozen brief: ') + f.brief.title,
            tr('验收标准：', 'Criteria: ') + f.brief.acceptance,
            tr('来源：', 'Sources: ') + f.brief.changes.map((source) => source.id).join(', '),
            record ? [
              tr('本人已签收：', 'Owner attested: ') + record.reviewer + ' · r' + record.revision,
              tr('执行 / 草稿：', 'Run / artifact: ') + record.run_id + ' / ' + record.artifact_id,
              record.note,
            ].join('\n') : tr('无本人签收；未替代任何现实验证。', 'No owner attestation. No real-world verification implied.'),
          ].join('\n');
        }),
      ];
      return [
        tr('第 ' + (index + 1) + ' 轮', 'Round ' + (index + 1)) + ' · ' + r.goal,
        tr('执行 ', 'Runs ') + r.attempts.used + ' / ' + r.attempts.limit,
        tr('人工分钟 ', 'Minutes ') + (c.actual_minutes ?? tr('未记录', 'Unknown')) + ' / ' + r.minutes,
        ...contractLines,
        ...expectationLines(r),
        ...outcome('accepted', tr('验收', 'Accepted')),
        ...outcome('carry', tr('结转', 'Carry')),
        ...outcome('cancelled', tr('取消', 'Cancelled')),
        tr('观察 · ', 'Lesson · ') + c.lesson,
        tr('下轮 · ', 'Next · ') + c.next,
      ].join('\n');
    });
    const records = closed.map((round, index) => ({ round, text: parts[index] })).reverse();
    modal(
      tr('回合历史', 'Round history'),
      row(
        button(tr('导出复盘', 'Export reviews'), () => download(records.map((entry) => entry.text).join('\n\n'), 'OPC-001-rounds')),
        evidenceAvailable() ? button(tr('治理证据预览', 'Evidence previews'), evidenceMenu) : null,
      ),
      ...records.map(({ round, text }) => {
        const frozenSource = round.contract?.expectation?.source_note;
        return box('pd-history-record',
          el('pre', 'pd-inbox-body', text),
          row(
            sourceImpactAvailable() && frozenSource ? button(
              tr('查看来源当前观察', 'Inspect observed source impact'),
              () => sourceImpact('actual', frozenSource.entity.id, () => roundLog(own)),
            ) : null,
            datedAvailable() && round.contract?.expectation ? button(
              tr('核对日期观察', 'Inspect dated observation'), () => datedEditor(round, () => roundLog(own))) : null,
          ),
        );
      }),
    );
  }

  function operationsBoard(own) {
    const d = view.desk,
      active = currentRound(),
      prior = [...d.rounds].reverse().find((x) => x.closed);
    const lang = (a, b) => tr(a, b);
    const nodes = {
      capture: [lang('采集', 'Capture'), lang('保存一条标记为自营的记录。', 'File a note in OPC-001.')],
      classify: [
        lang('分类改进', 'Label rule'),
        lang(
          '用两条不同的自营材料复盘并确认分类规则。',
          'Confirm a label rule with two distinct internal samples.',
        ),
      ],
      plan: [lang('委派', 'Plan'), lang('准备一项自营委派。', 'Prepare an internal assignment.')],
      deliver: [lang('交付', 'Deliver'), lang('亲自验收一份自营稿件。', 'Accept an internal draft.')],
      review: [lang('复盘', 'Review'), lang('结算含已验收任务的回合。', 'Close a round with accepted work.')],
      refine: [
        lang('流程改进', 'Improve'),
        lang('回放后由本人确认启用一条项目规则。', 'Review and enable a project rule.'),
      ],
      adapt: [
        lang('持续复用', 'Reuse'),
        lang(
          '在两个回合验收不同材料，保留有效项目规则。',
          'Accept different material in two rounds with an active rule.',
        ),
      ],
    };
    const state = {
      proven: tr('已验证', 'Proven'),
      available: tr('待验证', 'Available'),
      locked: tr('待前置', 'Locked'),
    };
    const tree = box('pd-tech');
    const showNode = (x) => {
      const missing = x.missing.map((k) => nodes[k][0]).join(' · ');
      const explanation = nodes[x.key][1];
      modal(
        nodes[x.key][0],
        tag(state[x.phase]),
        el('p', '', explanation),
        info(tr('有效证据 ', 'Evidence ') + x.observed + ' / ' + x.target),
        missing ? info(tr('前置能力 · ', 'Requires · ') + missing) : null,
        info(
          tr(
            '能力由当前证据推导，撤回后会回退。不会自动增加权限。',
            'Readiness follows current evidence and grants no permissions.',
          ),
        ),
      );
    };
    const branches = [
      ['capture', 'classify'],
      ['plan', 'deliver', 'review'],
      ['refine', 'adapt'],
    ];
    const labels = [tr('记录', 'Intake'), tr('交付', 'Delivery'), tr('改进', 'Learning')];
    for (const [i, keys] of branches.entries()) {
      const trail = box('pd-trail', el('strong', '', labels[i]));
      keys.forEach((key, j) => {
        const x = view.capabilities.find((n) => n.key === key);
        const b = button(
          (x.phase === 'proven' ? '✓ ' : x.phase === 'locked' ? '○ ' : '◐ ') + nodes[key][0],
          () => showNode(x),
        );
        b.className = 'pd-node pd-' + x.phase;
        b.setAttribute('aria-label', nodes[key][0] + ' · ' + state[x.phase]);
        b.title = nodes[key][1];
        if (j) appendNodes(trail, el('span', 'pd-edge', '→'));
        appendNodes(trail, b);
      });
      appendNodes(tree, trail);
    }
    const count = view.capabilities.filter((x) => x.phase === 'proven').length;
    const boxTree = box(
      'pd-tech-box',
      split(
        heading(tr('科技树', 'Capability tree')),
        tag(count + ' / ' + view.capabilities.length + tr(' 已验证', ' proven'), 'green'),
      ),
      tree,
      info(
        tr(
          '流程改进依赖交付，持续复用还需复盘。点节点查看依据。',
          'Improvement requires delivery. Reuse also needs review. Select a node for evidence.',
        ),
      ),
    );
    const controls = row();
    if (prior) appendNodes(controls, button(tr('回合历史', 'History'), () => roundLog(own)));
    const title = active
      ? tr('第 ' + d.rounds.length + ' 轮', 'Round ' + d.rounds.length)
      : tr('下一轮', 'Next round');
    const work = box('pd-round-work', split(tag('OPC-001 · ' + title, 'blue'), controls));
    if (active) {
      const tasks = active.tasks.map((k) => own.tasks.find((t) => t.id === k));
      const r = active.attempts;
      const meter = el('progress', 'pd-target');
      meter.max = r.limit;
      meter.value = r.used;
      meter.setAttribute('aria-label', tr('本轮已用执行次数', 'Attempts used'));
      appendNodes(work, 
        heading(active.goal),
        split(
          info(tr('执行次数 ', 'Attempts ') + r.used + ' / ' + r.limit),
          info(tr('计划投入 ', 'Planned ') + active.minutes + tr(' 分钟', ' min')),
        ),
        meter,
      );
      if (active.contract) appendNodes(work, contractMeta(active));
      for (const task of tasks) {
        const link = button(task.brief.title, () => {
          selectedProject = own.id;
          selectedTask = task.id;
          render();
          id('pd-project')?.scrollIntoView({ block: 'center' });
        });
        link.className = 'pd-mission';
        appendNodes(work, split(link, tag(taskStatus(task), task.status === 'done' ? 'green' : '')));
      }
      if (r.used >= r.limit)
        appendNodes(work, 
          info(tr('执行次数已用完。仍可验收或结转。', 'No attempts left. Review or carry tasks forward.')),
        );
      const settle = button(tr('结束并复盘', 'Review round'), () => settleRound(active, tasks), 'primary');
      settle.disabled = tasks.some((t) => t.status === 'in_progress');
      if (settle.disabled)
        appendNodes(work, info(tr('请等待运行结束或取消执行。', 'Wait for the active run or cancel it.')));
      appendNodes(work, row(settle));
    } else {
      const canGovern = view.governance != null && own.tasks.some((t) => canJoinRound(t, true));
      const canPlan = own.tasks.some((t) => canJoinRound(t, false));
      const awaitingReturn = own.tasks.some((t) => !t.cancelled && t.status === 'in_review' && governedRound(t.id));
      appendNodes(work, heading(prior?.closed.next || tr('为这轮选一个交付目标', 'Choose a delivery goal')));
      if (prior)
        appendNodes(work, 
          info(
            tr('上轮验收 ', 'Last accepted ') +
              prior.closed.accepted.length +
              tr(' · 结转 ', ' · Carried ') +
              prior.closed.carry.length,
          ),
        );
      if (canGovern || canPlan) {
        appendNodes(work, row(
          canGovern && planningAvailable() ?
            button(tr('规划含期望清单的治理回合', 'Plan round with expectations'), () => roundEditor(own, true, true), 'primary') : null,
          canGovern ? button(tr('规划受治理回合', 'Plan governed round'), () => roundEditor(own, true), planningAvailable() ? 'secondary' : 'primary') : null,
          canPlan ? button(tr('规划回合', 'Plan round'), () => roundEditor(own)) : null,
        ));
        if (canGovern)
          appendNodes(work, info(tr('受治理回合会冻结目标与来源、限制执行，并要求本人复核后签收。', 'A governed round freezes scope and sources, caps runs and requires your review before acceptance.')));
        if (canGovern && planningAvailable())
          appendNodes(work, info(tr('含期望清单模式还会记录所有未列入本轮的自营委派，不增加执行权限。', 'Expectation mode also accounts for internal assignments outside the selection. No additional authority.')));
      } else
        appendNodes(work, 
          info(
            tr(
              '在自营项目下新建委派，或准备发布核查后再开始。',
              'Prepare an internal brief to start a round.',
            ),
          ),
          row(
            button(tr('新建自营委派', 'New internal brief'), () => {
              selectedProject = own.id;
              selectedTask = null;
              render();
              composer(null);
            }),
          ),
        );
      if (awaitingReturn)
        appendNodes(work, info(tr('已结算回合的待审草稿不能补签。打开草稿，退回待执行后可加入新的治理回合。', 'A carried draft cannot be attested after closing. Open it and return it to backlog before starting a new governed round.')));
    }
    return box('pd-round-board', work, boxTree);
  }

  function operatingPanel() {
    const data = view.desk.inbox;
    const panel = card(split(heading(tr('Workdeck 自营', 'Workdeck operations')), tag('OPC-001', 'blue')));
    if (evidenceAvailable())
      appendNodes(panel, button(tr('治理证据预览', 'Evidence previews'), evidenceMenu));
    if (goalsAvailable())
      appendNodes(panel, button(tr('本人目标声明', 'Owner goal declarations'), goalMenu));
    const own = view.desk.projects.find((p) => p.id === data.opc);
    if (!own) {
      appendNodes(panel, 
        info(
          tr(
            '从本次发布开始。只算自营交付，不计客户、收入或续费。',
            'Start with a release. Internal work never counts as a sale.',
          ),
        ),
        button(tr('建立自营项目', 'Start internal project'), async () => {
          selectedProject = (await submit(intake('open_opc'))).target;
          selectedTask = null;
          await load();
        }),
      );
      return panel;
    }
    const notes = data.notes.filter((n) => n.project_id === own.id);
    const accepted = own.tasks.filter((t) => last(t.runs)?.status === 'accepted');
    const review = own.tasks.filter((t) => last(t.runs)?.status === 'review');
    const remain = notes.filter((n) => !n.done);
    const current = own.tasks.find((t) => !t.cancelled && t.status !== 'done');
    const live = own.tasks.filter((t) => !t.cancelled);
    const meter = el('progress', 'pd-target');
    meter.max = Math.max(1, live.length);
    meter.value = accepted.length;
    meter.setAttribute('aria-label', tr('自营验收进度', 'Accepted internal work'));
    appendNodes(panel, 
      el('strong', '', tr('已验收 ', 'Accepted ') + accepted.length + ' / ' + live.length),
      meter,
      info(
        tr('待决定 ', 'In review ') + review.length + tr(' · 未处理记录 ', ' · Open notes ') + remain.length,
      ),
      info(tr('自营材料仅供内部复核。此处不记录营收。', 'Internal evidence only. No revenue recorded.')),
    );
    const focus = review[0] || current;
    if (focus)
      appendNodes(panel, 
        button(tr('继续 · ', 'Continue · ') + focus.brief.title, () => {
          selectedProject = own.id;
          selectedTask = focus.id;
          render();
          id('pd-project')?.scrollIntoView({ block: 'center' });
        }),
      );
    else
      appendNodes(panel, 
        button(tr('准备自营发布核查', 'Prepare internal release check'), async () => {
          selectedProject = own.id;
          selectedTask = null;
          const brief = {
            language: language(),
            title: tr('Workdeck · 发布基线复核', 'Workdeck · release baseline'),
            goal: tr(
              '区分历史验证结果和本轮尚待实测的能力。',
              'Separate prior tests from this iteration’s open checks.',
            ),
            acceptance: tr('关联版本、测试和剩余缺口。', 'Retain versions, checks and gaps.'),
            constraints: tr(
              '仅作内部核对，不发布，不计收入。',
              'Private review only. No publishing or sales.',
            ),
            changes: [
              {
                id: 'W01',
                group: 'fix',
                text: tr('10 件库存恢复回归通过', 'Ten-unit restore regression passed'),
                verification: 'passed',
                evidence:
                  '807c1b2 · operations_snapshot.rs · ten_parts_survive_a_serialized_restore_into_a_fresh_workspace',
              },
              {
                id: 'W02',
                group: 'feature',
                text: tr('旧入口与动作可见性回归通过', 'Legacy action projection regression passed'),
                verification: 'passed',
                evidence: '807c1b2 · v2::legacy_routes_and_four_entrypoint_projections_match_the_fixture',
              },
              {
                id: 'W155',
                group: 'feature',
                text: tr('本机模型离线验收与资源测试', 'Local inference and resource acceptance'),
                verification: 'missing',
                evidence: '',
              },
            ],
          };
          await commit({ kind: 'plan', project_id: own.id, brief });
          id('pd-project')?.scrollIntoView({ block: 'center' });
        }),
      );
    appendNodes(panel, 
      button(tr('查看本轮复盘', 'Review this round'), () => {
        const lines = [
          own.name,
          tr('已验收交付', 'Accepted work'),
          ...accepted.map((t) => '✓ ' + t.brief.title),
          tr('待验收', 'In review'),
          ...review.map((t) => '• ' + t.brief.title),
          tr('自营记录', 'Internal notes'),
          ...notes.map((n) => (n.done ? '✓ ' : '• ') + n.text),
        ];
        const report = lines.join('\n');
        modal(
          tr('自营复盘', 'Operations review'),
          el('pre', 'pd-inbox-body', report),
          button(tr('导出内部记录', 'Export private notes'), () => download(report, 'OPC-001')),
        );
      }),
    );
    return panel;
  }

  function renderAuthorityAnchor() {
    const anchor = view?.authority_anchor;
    anchorBar.replaceChildren();
    anchorBar.hidden = false;
    if (!anchor || !anchor.configured) {
      appendNodes(anchorBar, 
        tag(tr('未配置独立锚点', 'Unanchored local mode'), 'pd-anchor-pill'),
      );
      return;
    }
    if (anchor.rollback_detected) {
      const detailParts = [];
      if (anchor.generation != null || anchor.sequence != null) {
        detailParts.push(`g${anchor.generation ?? 0}#${anchor.sequence ?? 0}`);
      }
      if (anchor.key_id) detailParts.push(String(anchor.key_id));
      if (anchor.head_hash) detailParts.push(String(anchor.head_hash).slice(0, 16) + '…');
      if (anchor.error) detailParts.push(String(anchor.error));
      const alertBox = box(
        'pd-anchor-alert',
        el('strong', '', tr('检测到快照回滚 — 历史撤回仍受保护', 'Snapshot rollback detected — resolution blocked')),
        detailParts.length ? info(detailParts.join(' · ')) : null,
      );
      alertBox.setAttribute('role', 'alert');
      appendNodes(anchorBar, alertBox);
      return;
    }
    if (anchor.verified) {
      const gen = anchor.generation ?? 0;
      const seq = anchor.sequence ?? 0;
      const keyId = anchor.key_id || '—';
      const pill = tag(
        tr(`独立防回滚锚点 · g${gen}#${seq} · ${keyId}`, `Detached Anchor · g${gen}#${seq} · ${keyId}`),
        'green pd-anchor-pill',
      );
      const tipParts = [];
      if (anchor.scope) tipParts.push(anchor.scope);
      if (anchor.head_hash) tipParts.push(anchor.head_hash);
      if (tipParts.length) pill.title = tipParts.join(' · ');
      appendNodes(anchorBar, pill);
      return;
    }
    const errSuffix = anchor.error ? ' · ' + String(anchor.error) : '';
    appendNodes(anchorBar, 
      tag(
        tr('独立锚点校验未通过', 'Detached anchor unverified') + errSuffix,
        'amber pd-anchor-pill',
      ),
    );
  }

  // =========================================================================
  // Stage 5: Daily Personal Assistant (oMLX / API), Briefings & Reminders, OPC CRM
  // =========================================================================
  let s5Tab = 'assistant';
  let s5TaskKind = 'daily_briefing';
  let s5Instruction = '';
  let s5GoalKeyValue = '';
  let s5AttachedContexts = [];
  let s5SelectedRunId = null;
  let s5SelectedBriefingId = null;
  let s5PendingFocus = null;
  let s5LegacyToolsOpen = false;
  let s5CurrencyTouched = false;
  let s5ReminderDraft = { title: '', notes: '', due_at: '', recurrence: 'once' };
  let s5DealDraft = {
    client_name: '',
    project_title: '',
    stage: 'lead',
    quoted_major: '',
    paid_major: '0',
    currency: 'CNY',
    next_followup_at: '',
    notes: '',
    linked_goal_key: '',
  };
  let s5CashflowDraft = {
    kind: 'revenue',
    category: 'client_payment',
    amount_major: '',
    currency: 'CNY',
    deal_id: '',
    memo: '',
  };

  function resetStage5State() {
    s5Tab = 'assistant';
    s5TaskKind = 'daily_briefing';
    s5Instruction = '';
    s5GoalKeyValue = '';
    s5AttachedContexts = [];
    s5SelectedRunId = null;
    s5SelectedBriefingId = null;
    s5PendingFocus = null;
    s5LegacyToolsOpen = false;
    s5CurrencyTouched = false;
    s5ReminderDraft = { title: '', notes: '', due_at: '', recurrence: 'once' };
    s5DealDraft = {
      client_name: '',
      project_title: '',
      stage: 'lead',
      quoted_major: '',
      paid_major: '0',
      currency: 'CNY',
      next_followup_at: '',
      notes: '',
      linked_goal_key: '',
    };
    s5CashflowDraft = {
      kind: 'revenue',
      category: 'client_payment',
      amount_major: '',
      currency: 'CNY',
      deal_id: '',
      memo: '',
    };
  }

  const agentWorkbench = createAgentThreadWorkbench({
    api,
    getLang: () => language(),
    onOpenSettings: (tab) => openSettings?.(tab || 'model'),
    onWorkspaceMutated: (kind) => {
      load().catch(() => {});
      onWorkspaceSideEffect?.(kind);
    },
    getGoals: () =>
      confirmedGoalsList().map((r) => ({
        id: r.spec.key.id,
        version: r.spec.key.revision,
        level: r.spec.level,
        levelLabel: goalLevelName(r.spec.level),
        purpose: r.spec.purpose,
      })),
    notify,
  });

  function effectiveModelInfo() {
    const eff = view?.effective_model || view?.desk?.omlx || {};
    const mode = normalizeProviderMode(eff.provider_mode);
    const source = eff.source || (mode === 'company_default' ? 'company_default' : 'personal');
    const enabled = eff.enabled !== false && source !== 'unconfigured';
    const followDefaults =
      typeof eff.follow_provider_defaults === 'boolean'
        ? eff.follow_provider_defaults
        : eff.max_tokens == null && eff.temperature_pct == null;
    const modelName = (eff.model || '').trim() || tr('自动模型', 'Auto');
    const providerName = (eff.provider_name || '').trim();
    let statusTone = 'is-online';
    let labelText = '';
    if (!enabled) {
      statusTone = 'is-fallback';
      labelText = tr('离线回退模式', 'Offline fallback mode');
    } else if (source === 'company_default' || mode === 'company_default') {
      statusTone = 'is-company';
      labelText = tr(`公司默认 · ${modelName}`, `Company Default · ${modelName}`);
    } else if (mode === 'open_ai_compatible') {
      statusTone = 'is-online';
      const prefix = providerName ? `API Key (${providerName})` : 'API Key';
      labelText = `${prefix} · ${modelName}`;
    } else {
      statusTone = 'is-online';
      labelText = tr(`本机 oMLX · ${modelName}`, `Local oMLX · ${modelName}`);
    }
    return {
      enabled,
      mode,
      source,
      followDefaults,
      modelName,
      providerName,
      baseUrl: eff.base_url || '',
      maxTokens: eff.max_tokens ?? null,
      temperaturePct: eff.temperature_pct ?? null,
      statusTone,
      labelText,
    };
  }

  function syncDefaultCurrencyFromView() {
    if (s5CurrencyTouched) return;
    const prefCur = view?.preferences?.default_currency || view?.org_defaults?.default_currency || 'CNY';
    if (s5Currencies.includes(prefCur)) {
      s5DealDraft.currency = prefCur;
      s5CashflowDraft.currency = prefCur;
    }
  }

  function syncSettings(settingsPayload) {
    if (!settingsPayload || !view) return;
    if (settingsPayload.effective_model) view.effective_model = settingsPayload.effective_model;
    if (settingsPayload.preferences) view.preferences = settingsPayload.preferences;
    if (settingsPayload.org_defaults) view.org_defaults = settingsPayload.org_defaults;
    if (settingsPayload.model && view.desk) view.desk.omlx = settingsPayload.model;
    if (typeof settingsPayload.can_override_model === 'boolean') {
      view.can_override_model = settingsPayload.can_override_model;
    }
    if (typeof settingsPayload.is_admin === 'boolean') {
      view.is_admin = settingsPayload.is_admin;
    }
    syncDefaultCurrencyFromView();
    if (isActive()) render();
  }

  function formatMinorAmount(minor, currency = 'CNY') {
    const num = Number(minor) || 0;
    const sign = num < 0 ? '-' : '';
    const abs = Math.abs(Math.trunc(num));
    const major = Math.floor(abs / 100);
    const cents = String(abs % 100).padStart(2, '0');
    return `${sign}${currency} ${major.toLocaleString()}.${cents}`;
  }

  function parseMajorToMinor(raw, allowZero = false) {
    const cleaned = String(raw ?? '').trim().replace(/,/g, '');
    if (!/^\d+(?:\.\d{1,2})?$/.test(cleaned)) return null;
    const val = Number(cleaned);
    if (!Number.isFinite(val)) return null;
    const minor = Math.round(val * 100);
    if (!allowZero && minor <= 0) return null;
    if (allowZero && minor < 0) return null;
    return minor;
  }

  function toLocalDatetimeInput(dateOrIso) {
    const d = dateOrIso instanceof Date ? dateOrIso : new Date(dateOrIso);
    if (Number.isNaN(d.getTime())) return '';
    const pad = (n) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  function localDatetimeToIso(val) {
    const clean = String(val ?? '').trim();
    if (!clean) return null;
    const d = new Date(clean);
    if (Number.isNaN(d.getTime())) return null;
    return d.toISOString();
  }

  function defaultNextHourLocal() {
    const d = new Date(Date.now() + 60 * 60 * 1000);
    d.setSeconds(0, 0);
    const rem = d.getMinutes() % 5;
    if (rem) d.setMinutes(d.getMinutes() + (5 - rem));
    return toLocalDatetimeInput(d);
  }

  function confirmedGoalsList() {
    const latest = latestGoalRecords();
    const out = [];
    for (const r of latest.values()) {
      if (locallyConfirmedAncestor(r, latest)) out.push(r);
    }
    return out.sort((a, b) => a.spec.level.localeCompare(b.spec.level));
  }

  function parseGoalKeyValue(val) {
    if (!val || !val.includes('::')) return null;
    const [gid, ver] = val.split('::');
    const version = Number(ver);
    if (!gid || !Number.isInteger(version) || version < 1) return null;
    return { id: gid, version };
  }

  const s5Currencies = ['CNY', 'USD', 'EUR', 'GBP', 'JPY', 'HKD', 'SGD'];
  const s5TaskKinds = () => [
    ['daily_briefing', tr('今日简报', 'Daily Briefing')],
    ['draft_doc', tr('起草文档', 'Draft Doc')],
    ['email_reply', tr('回复邮件', 'Reply Mail')],
    ['meeting_followup', tr('会议纪要', 'Meeting Follow-up')],
    ['research_memo', tr('调研备忘', 'Research Memo')],
    ['opc_deal_proposal', tr('OPC 报价方案', 'OPC Proposal')],
    ['custom', tr('自定义', 'Custom')],
  ];
  const s5TaskKindLabel = (kind) => new Map(s5TaskKinds()).get(kind) || String(kind || 'custom');
  const s5ActionKindLabel = (kind) =>
    ({
      create_reminder: tr('创建提醒', 'Create Reminder'),
      save_doc: tr('保存工作区文档', 'Save Workspace Doc'),
      create_mail_draft: tr('生成邮件草稿', 'Create Mail Draft'),
      create_kanban_task: tr('新建看板任务', 'Create Kanban Task'),
      record_opc_cashflow: tr('记入 OPC 账本', 'Record OPC Cashflow'),
      create_calendar_event: tr('创建日程会议', 'Create Calendar Event'),
      post_channel_message: tr('发送频道消息', 'Post Channel Message'),
    })[kind] || String(kind || '');
  const s5ActionStatusMeta = (st) =>
    ({
      pending: [tr('待审批', 'Pending'), 'amber'],
      approved: [tr('已执行', 'Executed'), 'green'],
      rejected: [tr('已拒绝', 'Rejected'), ''],
      failed: [tr('执行失败', 'Failed'), 'danger'],
    })[st] || [String(st || 'pending'), ''];
  const s5RecurrenceOptions = () => [
    ['once', tr('单次', 'Once')],
    ['daily', tr('每天', 'Daily')],
    ['weekly', tr('每周', 'Weekly')],
  ];
  const s5RecurrenceLabel = (rec) => new Map(s5RecurrenceOptions()).get(rec) || String(rec || 'once');
  const s5DealStageOptions = () => [
    ['lead', tr('线索 · Lead', 'Lead')],
    ['proposal', tr('报价 · Proposal', 'Proposal')],
    ['active', tr('进行中 · Active', 'Active')],
    ['delivered', tr('已交付 · Delivered', 'Delivered')],
    ['paid', tr('已回款 · Paid', 'Paid')],
    ['lost', tr('已流失 · Lost', 'Lost')],
  ];
  const s5DealStageLabel = (st) => new Map(s5DealStageOptions()).get(st) || String(st || 'lead');
  const s5DealStageTone = (st) =>
    ({
      lead: '',
      proposal: 'amber',
      active: 'blue',
      delivered: 'blue',
      paid: 'green',
      lost: 'danger',
    })[st] || '';
  const s5CashflowCategoryOptions = () => [
    ['client_payment', tr('客户回款', 'Client Payment')],
    ['hardware_bom', tr('硬件物料 BOM', 'Hardware BOM')],
    ['cloud_compute', tr('云算力与托管', 'Cloud Compute')],
    ['software', tr('软件工具订阅', 'Software')],
    ['travel', tr('差旅交通', 'Travel')],
    ['tax', tr('税费与合规', 'Tax')],
    ['other', tr('其他', 'Other')],
  ];
  const s5CashflowCategoryLabel = (cat) => new Map(s5CashflowCategoryOptions()).get(cat) || String(cat || 'other');
  const s5ContextTypeLabel = (kind) =>
    ({
      note: tr('收件箱', 'Note'),
      mail: tr('邮件', 'Mail'),
      doc: tr('文档', 'Doc'),
      deal: tr('OPC商机', 'Deal'),
      task: tr('任务', 'Task'),
      event: tr('日程', 'Event'),
    })[kind] || kind;

  function attachContextItem(kind, itemId, itemLabel) {
    if (!kind || !itemId) return;
    if (s5AttachedContexts.some((c) => c.kind === kind && c.id === itemId)) return;
    s5AttachedContexts.push({ kind, id: String(itemId), label: String(itemLabel || itemId) });
  }

  function buildContextRefsPayload() {
    const refs = {
      note_ids: [],
      mail_ids: [],
      doc_ids: [],
      task_ids: [],
      event_ids: [],
      deal_ids: [],
    };
    for (const item of s5AttachedContexts) {
      if (item.kind === 'note') refs.note_ids.push(item.id);
      else if (item.kind === 'mail') refs.mail_ids.push(item.id);
      else if (item.kind === 'doc') refs.doc_ids.push(item.id);
      else if (item.kind === 'task') refs.task_ids.push(item.id);
      else if (item.kind === 'event') refs.event_ids.push(item.id);
      else if (item.kind === 'deal') refs.deal_ids.push(item.id);
    }
    return refs;
  }

  function describeProposedAction(act) {
    const a = act?.action;
    if (!a || !a.kind) return '';
    if (a.kind === 'create_reminder') {
      const due = a.due_at ? new Date(a.due_at).toLocaleString() : '—';
      return tr(
        `提醒「${a.title}」· 到期 ${due} (${s5RecurrenceLabel(a.recurrence)})`,
        `Reminder "${a.title}" · due ${due} (${s5RecurrenceLabel(a.recurrence)})`,
      );
    }
    if (a.kind === 'save_doc') {
      return tr(
        `保存文档「${a.title}」(${(a.markdown || '').length} 字)`,
        `Save doc "${a.title}" (${(a.markdown || '').length} chars)`,
      );
    }
    if (a.kind === 'create_mail_draft') {
      const to = Array.isArray(a.to) ? a.to.join(', ') : '';
      return tr(
        `收件人：${to} · 主题：「${a.subject}」`,
        `To: ${to} · Subject: "${a.subject}"`,
      );
    }
    if (a.kind === 'create_kanban_task') {
      return tr(
        `任务「${a.title}」· 优先级 ${a.priority || 'medium'}${a.due_date ? ' · 截止 ' + a.due_date : ''}`,
        `Task "${a.title}" · priority ${a.priority || 'medium'}${a.due_date ? ' · due ' + a.due_date : ''}`,
      );
    }
    if (a.kind === 'record_opc_cashflow') {
      const dir = a.entry_kind === 'expense' ? tr('支出', 'Expense') : tr('收入', 'Revenue');
      return `${dir} · ${s5CashflowCategoryLabel(a.category)} · ${formatMinorAmount(a.amount_minor, a.currency || 'CNY')}${a.memo ? ' · ' + a.memo : ''}`;
    }
    return '';
  }

  function renderStage5AssistantTab() {
    const assistantRuns = Array.isArray(view.desk.assistant_runs) ? view.desk.assistant_runs : [];
    const notes = Array.isArray(view.desk.inbox?.notes) ? view.desk.inbox.notes : [];
    const deals = Array.isArray(view.desk.deals) ? view.desk.deals : [];
    const confirmedGoals = confirmedGoalsList();

    // 1. Slim Single-Row Model Status Bar (full configuration lives in #settings)
    const modelInfo = effectiveModelInfo();
    const statusDot = el('span', `pd-model-dot ${modelInfo.statusTone}`);
    statusDot.setAttribute('aria-hidden', 'true');

    const modelLabelEl = el('span', 'pd-model-label', modelInfo.labelText);
    if (modelInfo.baseUrl) {
      modelLabelEl.title = modelInfo.baseUrl;
    }

    const paramPill = tag(
      modelInfo.followDefaults
        ? tr('遵循默认参数', 'Default params')
        : tr('自定义参数', 'Custom params'),
      modelInfo.followDefaults ? '' : 'blue',
    );
    if (!modelInfo.followDefaults) {
      const customDesc = [];
      if (modelInfo.maxTokens != null) customDesc.push(`max_tokens=${modelInfo.maxTokens}`);
      if (modelInfo.temperaturePct != null) {
        customDesc.push(`temp=${(modelInfo.temperaturePct / 100).toFixed(2)}`);
      }
      if (customDesc.length) paramPill.title = customDesc.join(' · ');
    }

    const settingsJumpBtn = el(
      'button',
      'btn btn-secondary btn-sm pd-model-settings-btn',
      tr('⚙ 设置模型', '⚙ Model Settings'),
    );
    settingsJumpBtn.type = 'button';
    settingsJumpBtn.addEventListener('click', () => {
      openSettings?.('model');
    });

    const modelStatusBar = box(
      'pd-model-bar',
      box('pd-model-bar-left', statusDot, modelLabelEl, paramPill),
      settingsJumpBtn,
    );

    // 2. Task Composer
    const presetBar = box('pd-s5-presets');
    presetBar.setAttribute('role', 'group');
    presetBar.setAttribute('aria-label', tr('助理任务预设', 'Assistant task presets'));
    for (const [k, lbl] of s5TaskKinds()) {
      const pbtn = el('button', 'btn btn-xs pd-s5-preset-btn', lbl);
      pbtn.type = 'button';
      pbtn.setAttribute('aria-pressed', String(s5TaskKind === k));
      pbtn.addEventListener('click', () => {
        s5TaskKind = k;
        render();
      });
      appendNodes(presetBar, pbtn);
    }

    const instrInput = input('pd-s5-instruction', s5Instruction, 16000, true);
    instrInput.rows = 3;
    instrInput.placeholder = tr(
      '描述你要本机 oMLX 助理起草、汇总或推进的任务…（⌘/Ctrl + Enter 提交）',
      'Describe what you want your local oMLX assistant to draft, summarize, or propose… (⌘/Ctrl + Enter to run)',
    );
    instrInput.addEventListener('input', () => {
      s5Instruction = instrInput.value;
    });

    const goalOptions = [['', tr('不绑定目标声明', 'No goal binding')]];
    for (const r of confirmedGoals) {
      const gval = `${r.spec.key.id}::${r.spec.key.revision}`;
      const snippet = r.spec.purpose.length > 42 ? r.spec.purpose.slice(0, 42) + '…' : r.spec.purpose;
      goalOptions.push([gval, `${goalLevelName(r.spec.level)} · ${snippet} (v${r.spec.key.revision})`]);
    }
    const goalSelect = choice('pd-s5-goal-select', goalOptions, s5GoalKeyValue);
    goalSelect.addEventListener('change', () => {
      s5GoalKeyValue = goalSelect.value;
    });

    // Context chips
    const chipsBox = box('pd-s5-chips');
    if (s5AttachedContexts.length === 0) {
      appendNodes(chipsBox, 
        info(
          tr(
            '可附加收件箱笔记、OPC 商机，或从「企业邮件 / 文档」一键交给 oMLX 助理。',
            'Attach inbox notes, OPC deals, or send any Mail/Doc straight to oMLX.',
          ),
        ),
      );
    } else {
      for (const item of s5AttachedContexts) {
        const rmBtn = el('button', 'pd-s5-chip-rm', '×');
        rmBtn.type = 'button';
        rmBtn.setAttribute(
          'aria-label',
          tr(`移除上下文 ${item.label}`, `Remove context ${item.label}`),
        );
        rmBtn.addEventListener('click', () => {
          s5AttachedContexts = s5AttachedContexts.filter(
            (c) => !(c.kind === item.kind && c.id === item.id),
          );
          render();
        });
        appendNodes(chipsBox, 
          el(
            'span',
            'pd-s5-chip',
            el('span', 'pd-s5-chip-kind', s5ContextTypeLabel(item.kind)),
            el('span', 'pd-s5-chip-label', item.label),
            rmBtn,
          ),
        );
      }
    }

    const contextPickers = box('pd-s5-picker-row');
    if (notes.length > 0) {
      const noteSelect = choice(
        'pd-s5-pick-note',
        [
          ['', tr('选择收件箱笔记…', 'Pick inbox note…')],
          ...notes.slice(0, 40).map((n) => [n.id, n.text.length > 46 ? n.text.slice(0, 46) + '…' : n.text]),
        ],
        '',
      );
      noteSelect.setAttribute('aria-label', tr('选择收件箱笔记', 'Select inbox note'));
      const addNoteBtn = el('button', 'btn btn-secondary btn-sm', tr('+ 附加笔记', '+ Attach Note'));
      addNoteBtn.type = 'button';
      addNoteBtn.addEventListener('click', () => {
        if (!noteSelect.value) return;
        const found = notes.find((n) => n.id === noteSelect.value);
        if (found) {
          attachContextItem('note', found.id, found.text.slice(0, 48));
          render();
        }
      });
      appendNodes(contextPickers, box('pd-s5-inline-pick', noteSelect, addNoteBtn));
    }
    if (deals.length > 0) {
      const dealSelect = choice(
        'pd-s5-pick-deal',
        [
          ['', tr('选择 OPC 商机…', 'Pick OPC deal…')],
          ...deals.slice(0, 40).map((dl) => [dl.id, `${dl.client_name} · ${dl.project_title}`]),
        ],
        '',
      );
      dealSelect.setAttribute('aria-label', tr('选择 OPC 商机', 'Select OPC deal'));
      const addDealBtn = el('button', 'btn btn-secondary btn-sm', tr('+ 附加商机', '+ Attach Deal'));
      addDealBtn.type = 'button';
      addDealBtn.addEventListener('click', () => {
        if (!dealSelect.value) return;
        const found = deals.find((dl) => dl.id === dealSelect.value);
        if (found) {
          attachContextItem('deal', found.id, `${found.client_name} · ${found.project_title}`);
          render();
        }
      });
      appendNodes(contextPickers, box('pd-s5-inline-pick', dealSelect, addDealBtn));
    }

    const [runForm, runBtn] = form(
      tr('委派本机 oMLX 助理任务', 'Delegate to local oMLX assistant'),
      tr('执行 oMLX 助理', 'Run oMLX Assistant'),
      async () => {
        const text = instrInput.value.trim();
        if (!text) return;
        const goalKey = parseGoalKeyValue(goalSelect.value);
        const res = await api('/api/personal/assistant/run', {
          method: 'POST',
          body: {
            kind: s5TaskKind,
            instruction: text,
            context_refs: buildContextRefsPayload(),
            goal_key: goalKey || null,
          },
        });
        const newRunId = res?.run?.id || res?.id || null;
        if (newRunId) s5SelectedRunId = newRunId;
        s5Instruction = '';
        await load();
        notify?.(tr('oMLX 助理已完成起草与提案。', 'oMLX assistant run completed.'), 'ok');
      },
    );
    runForm.action = '/api/personal/assistant/run';
    instrInput.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !e.isComposing && e.keyCode !== 229 && !busy) {
        e.preventDefault();
        runForm.requestSubmit();
      }
    });

    appendNodes(runForm, 
      el('h3', '', tr('任务委派与上下文', 'Task Composer & Context')),
      presetBar,
      field(tr('助理指令', 'Assistant instruction'), instrInput),
      field(tr('绑定已确认 G0–G5 目标（可选）', 'Bind confirmed G0–G5 goal (optional)'), goalSelect),
      box('pd-field', el('span', 'pd-s5-sublabel', tr('已附加参考上下文', 'Attached context')), chipsBox),
      contextPickers.childElementCount ? contextPickers : null,
      split(
        row(
          runBtn,
          s5AttachedContexts.length
            ? button(tr('清空上下文', 'Clear Context'), () => {
                s5AttachedContexts = [];
                render();
              })
            : null,
        ),
        info(tr('所有写操作均先生成待审提案，不自动外发或落库。', 'All side effects are proposed for your explicit approval.')),
      ),
    );
    const composerCard = box('pd-s5-subcard', runForm);

    // 3. Run Output & Action Approval Cards
    const runsOrdered = [...assistantRuns].reverse();
    let selectedRun = runsOrdered.find((r) => r.id === s5SelectedRunId) || runsOrdered[0] || null;
    if (selectedRun) s5SelectedRunId = selectedRun.id;

    const outputCard = box('pd-s5-subcard');
    if (!selectedRun) {
      appendNodes(outputCard, 
        el('h3', '', tr('助理输出与动作审批', 'Assistant Output & Action Approvals')),
        info(
          tr(
            '尚无运行记录。选择上方预设并提交任务，本机 oMLX 将输出结构化草稿与可逐项审批的执行提案。',
            'No assistant runs yet. Pick a preset above and run a task to get structured deliverables and reviewable action proposals.',
          ),
        ),
      );
    } else {
      const runPicker = choice(
        'pd-s5-run-select',
        runsOrdered.map((r) => [
          r.id,
          `${new Date(r.created_at).toLocaleTimeString()} · ${s5TaskKindLabel(r.kind)} · ${r.title}`,
        ]),
        selectedRun.id,
      );
      runPicker.addEventListener('change', () => {
        s5SelectedRunId = runPicker.value;
        render();
      });

      const metaBadges = row(
        tag(s5TaskKindLabel(selectedRun.kind), 'blue'),
        tag(selectedRun.model || 'deterministic'),
        selectedRun.fallback_deterministic
          ? tag(tr('离线确定性回退', 'Deterministic Offline Fallback'), 'amber')
          : modelInfo.mode === 'open_ai_compatible'
            ? tag(tr('外部 API 模型推理', 'External API Inference'), 'blue')
            : tag(
                tr(
                  '本机推理（无云端 API 计费；设备与电费成本：未知）',
                  'Local inference (no API fee; power/hardware cost: unknown)',
                ),
                'green',
              ),
        tag(
          `${selectedRun.prompt_tokens || 0}→${selectedRun.completion_tokens || 0} tok · ${selectedRun.elapsed_ms || 0}ms`,
          'pd-tabular',
        ),
      );
      if (selectedRun.goal_key) {
        appendNodes(metaBadges, 
          selectedRun.goal_verified
            ? tag(tr('目标链已校验', 'Goal Verified'), 'green')
            : tag(tr('目标未校验', 'Goal Unverified'), 'amber'),
        );
      }

      const deliverablePre = el('pre', 'pd-pre pd-s5-deliverable', selectedRun.markdown_body || '');
      const copyBtn = button(tr('复制文稿', 'Copy Draft'), async () => {
        if (navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(selectedRun.markdown_body || '');
          notify?.(tr('已复制助理输出。', 'Assistant output copied.'), 'ok');
        }
      });
      const exportBtn = button(tr('导出 Markdown', 'Export Markdown'), () =>
        download(selectedRun.markdown_body || '', `omlx-${selectedRun.kind}`),
      );

      appendNodes(outputCard, 
        split(
          el('h3', '', tr('助理输出与动作审批', 'Assistant Output & Action Approvals')),
          tag(tr(`共 ${runsOrdered.length} 次运行`, `${runsOrdered.length} run(s)`)),
        ),
        runsOrdered.length > 1 ? field(tr('切换历史运行', 'Switch past run'), runPicker) : null,
        el('strong', 'pd-s5-run-title', selectedRun.title),
        metaBadges,
        selectedRun.summary ? box('pd-note', el('strong', '', tr('摘要', 'Summary')), el('p', '', selectedRun.summary)) : null,
        Array.isArray(selectedRun.key_points) && selectedRun.key_points.length
          ? box(
              'pd-lines',
              el('strong', '', tr('核心要点', 'Key Points')),
              el('ul', 'pd-rules', ...selectedRun.key_points.map((pt) => el('li', '', pt))),
            )
          : null,
        Array.isArray(selectedRun.open_questions) && selectedRun.open_questions.length
          ? box(
              'pd-lines',
              el('strong', '', tr('待确认问题', 'Open Questions')),
              el('ul', 'pd-rules', ...selectedRun.open_questions.map((q) => el('li', '', q))),
            )
          : null,
        deliverablePre,
        row(copyBtn, exportBtn),
      );

      const proposed = Array.isArray(selectedRun.proposed_actions) ? selectedRun.proposed_actions : [];
      const actionsBox = box(
        'pd-s5-action-list',
        el(
          'h4',
          'pd-s5-section-sub',
          tr(`拟议动作（${proposed.length} 项）`, `Proposed Actions (${proposed.length})`),
        ),
      );
      if (proposed.length === 0) {
        appendNodes(actionsBox, info(tr('本次运行未产生需要审批的副作用动作。', 'No side-effect actions proposed in this run.')));
      } else {
        for (const act of proposed) {
          const [stLabel, stTone] = s5ActionStatusMeta(act.status);
          const tier = act.risk_tier || 'L2';
          const tierTone = tier === 'L1' ? 'blue' : 'amber';
          const detailLine = describeProposedAction(act);
          const cardEl = box(
            'pd-s5-action-card',
            split(
              row(tag(tier, tierTone), tag(s5ActionKindLabel(act.action?.kind), ''), tag(stLabel, stTone)),
              act.decided_at ? info(new Date(act.decided_at).toLocaleString()) : null,
            ),
            el('strong', '', act.summary || s5ActionKindLabel(act.action?.kind)),
            detailLine ? info(detailLine) : null,
            act.receipt_ref
              ? el('span', 'pd-code pd-s5-receipt', tr('执行回执：', 'Receipt: ') + act.receipt_ref)
              : null,
            act.error ? el('p', 'pd-error', act.error) : null,
          );
          if (act.status === 'pending') {
            const approveActBtn = button(
              tr('批准执行', 'Approve'),
              async () => {
                await api('/api/personal/assistant/action', {
                  method: 'POST',
                  body: { run_id: selectedRun.id, action_id: act.id, approve: true },
                });
                await load();
                onWorkspaceSideEffect?.(act.action?.kind);
                notify?.(tr('已批准并执行助理提案。', 'Assistant action approved and executed.'), 'ok');
              },
              'primary',
            );
            approveActBtn.classList.add('btn-sm');
            const rejectActBtn = button(
              tr('拒绝', 'Reject'),
              async () => {
                await api('/api/personal/assistant/action', {
                  method: 'POST',
                  body: { run_id: selectedRun.id, action_id: act.id, approve: false },
                });
                await load();
                notify?.(tr('已拒绝该提案。', 'Proposed action rejected.'), 'info');
              },
              'secondary',
            );
            rejectActBtn.classList.add('btn-sm');
            appendNodes(cardEl, row(approveActBtn, rejectActBtn));
          }
          appendNodes(actionsBox, cardEl);
        }
      }
      appendNodes(outputCard, actionsBox);
    }

    // Ensure streaming agent workbench is initialized and goal options stay in sync.
    agentWorkbench.ensureLoaded();
    agentWorkbench.syncGoals();

    const pendingOneShotCount = runsOrdered.reduce(
      (sum, r) => sum + (r.proposed_actions || []).filter((a) => a.status === 'pending').length,
      0,
    );
    const legacySummaryText = tr(
      `单次任务模板与历史运行（${runsOrdered.length} 次运行${pendingOneShotCount ? ` · ${pendingOneShotCount} 项待审` : ''}）`,
      `One-Shot Task Templates & Recent Runs (${runsOrdered.length} run(s)${pendingOneShotCount ? ` · ${pendingOneShotCount} pending` : ''})`,
    );
    const legacyDetails = details(legacySummaryText, box('pd-s5-two-col', composerCard, outputCard));
    legacyDetails.classList.add('pd-ag-legacy-details');
    legacyDetails.open =
      s5LegacyToolsOpen || s5AttachedContexts.length > 0 || pendingOneShotCount > 0;
    legacyDetails.addEventListener('toggle', () => {
      s5LegacyToolsOpen = legacyDetails.open;
    });

    return box(
      'pd-s5-panel-inner pd-stack',
      modelStatusBar,
      agentWorkbench.el,
      legacyDetails,
    );
  }

  function renderStage5BriefingTab() {
    const stats = view.briefing_stats || {
      overdue_reminders: 0,
      due_today_reminders: 0,
      today_events: 0,
      unread_mails: 0,
      open_tasks: 0,
      pending_approvals: 0,
      active_opc_rounds: 0,
      open_opc_deals: 0,
      due_followups: 0,
    };
    const briefings = Array.isArray(view.desk.briefings) ? view.desk.briefings : [];
    const reminders = Array.isArray(view.desk.reminders) ? view.desk.reminders : [];

    // 1. Live KPI Strip
    const kpiItems = [
      [tr('逾期提醒', 'Overdue'), stats.overdue_reminders || 0, (stats.overdue_reminders || 0) > 0 ? 'danger' : ''],
      [tr('今日提醒', 'Due Today'), stats.due_today_reminders || 0, (stats.due_today_reminders || 0) > 0 ? 'amber' : ''],
      [tr('今日日程', 'Events'), stats.today_events || 0, ''],
      [tr('未读邮件', 'Unread Mail'), stats.unread_mails || 0, ''],
      [tr('待办任务', 'Open Tasks'), stats.open_tasks || 0, ''],
      [tr('待审签批', 'Approvals'), stats.pending_approvals || 0, (stats.pending_approvals || 0) > 0 ? 'amber' : ''],
      [
        tr('待跟进 OPC', 'OPC Follow-ups'),
        `${stats.due_followups || 0} / ${stats.open_opc_deals || 0}`,
        (stats.due_followups || 0) > 0 ? 'amber' : '',
      ],
    ];
    const kpiGrid = box('pd-s5-kpi-grid');
    for (const [lbl, val, tone] of kpiItems) {
      appendNodes(kpiGrid, 
        box(
          'pd-s5-kpi-card' + (tone ? ' pd-s5-tone-' + tone : ''),
          el('span', 'pd-s5-kpi-label', lbl),
          el('strong', 'pd-s5-kpi-value pd-tabular', String(val)),
        ),
      );
    }

    // 2. Briefing Generator & Viewer
    const notifSupported = 'Notification' in window;
    const notifGranted = notifSupported && window.Notification.permission === 'granted';
    const notifBtn = button(
      notifGranted ? tr('系统提醒已开启', 'Desktop Alerts On') : tr('开启系统提醒', 'Enable Desktop Alerts'),
      async () => {
        if (!notifSupported) {
          notify?.(tr('当前浏览器不支持桌面系统通知。', 'This browser does not support desktop notifications.'), 'warn');
          return;
        }
        let perm = window.Notification.permission;
        if (perm === 'default') {
          try {
            perm = await window.Notification.requestPermission();
          } catch {
            perm = 'denied';
          }
        }
        onNotifyPermissionChange?.();
        render();
        notify?.(
          perm === 'granted'
            ? tr('已开启到期提醒桌面通知。', 'Desktop reminder notifications enabled.')
            : tr('系统通知权限被拦截，请在浏览器站点设置中放行。', 'Notification permission was denied in browser settings.'),
          perm === 'granted' ? 'ok' : 'warn',
        );
      },
      'secondary',
    );
    if (notifGranted) notifBtn.setAttribute('aria-pressed', 'true');

    const genMorningBtn = button(
      tr('生成晨报', 'Morning Briefing'),
      async () => {
        const res = await api('/api/personal/briefing/generate', {
          method: 'POST',
          body: { mode: 'morning' },
        });
        s5SelectedBriefingId = res?.briefing?.id || res?.id || null;
        await load();
        notify?.(tr('今日晨报已生成。', 'Morning briefing generated.'), 'ok');
      },
      'primary',
    );
    const genEveningBtn = button(
      tr('生成晚间复盘', 'Evening Wrap-up'),
      async () => {
        const res = await api('/api/personal/briefing/generate', {
          method: 'POST',
          body: { mode: 'evening' },
        });
        s5SelectedBriefingId = res?.briefing?.id || res?.id || null;
        await load();
        notify?.(tr('晚间复盘简报已生成。', 'Evening wrap-up generated.'), 'ok');
      },
      'secondary',
    );

    const orderedBriefings = [...briefings].reverse();
    const activeBriefing =
      orderedBriefings.find((b) => b.id === s5SelectedBriefingId) || orderedBriefings[0] || null;
    if (activeBriefing) s5SelectedBriefingId = activeBriefing.id;

    const briefingCard = box(
      'pd-s5-subcard',
      split(
        el('h3', '', tr('每日工作简报', 'Daily Executive Briefing')),
        row(genMorningBtn, genEveningBtn, notifBtn),
      ),
    );
    if (!activeBriefing) {
      appendNodes(briefingCard, 
        info(
          tr(
            '点击「生成晨报」或「生成晚间复盘」，综合日程、邮件、任务、提醒与 OPC 商机生成结构化简报。',
            'Generate a morning briefing or evening wrap-up aggregating events, mail, tasks, reminders, and OPC deals.',
          ),
        ),
      );
    } else {
      const modeMap = {
        morning: tr('晨报', 'Morning'),
        evening: tr('晚间复盘', 'Evening'),
        adhoc: tr('即时简报', 'Ad-hoc'),
      };
      if (orderedBriefings.length > 1) {
        const bSelect = choice(
          'pd-s5-briefing-select',
          orderedBriefings.map((b) => [
            b.id,
            `${b.date_ymd} · ${modeMap[b.mode] || b.mode} · ${new Date(b.created_at).toLocaleTimeString()}`,
          ]),
          activeBriefing.id,
        );
        bSelect.addEventListener('change', () => {
          s5SelectedBriefingId = bSelect.value;
          render();
        });
        appendNodes(briefingCard, field(tr('历史简报', 'Past briefings'), bSelect));
      }
      appendNodes(briefingCard, 
        row(
          tag(activeBriefing.date_ymd, 'blue'),
          tag(modeMap[activeBriefing.mode] || activeBriefing.mode),
          tag(
            activeBriefing.generated_by === 'deterministic'
              ? tr('离线确定性汇总', 'Deterministic')
              : activeBriefing.generated_by,
            activeBriefing.generated_by?.startsWith('omlx:') ? 'green' : '',
          ),
          info(new Date(activeBriefing.created_at).toLocaleString()),
        ),
        el('pre', 'pd-pre pd-s5-deliverable', activeBriefing.markdown || ''),
        row(
          button(tr('导出简报', 'Export Briefing'), () =>
            download(activeBriefing.markdown || '', `briefing-${activeBriefing.date_ymd}-${activeBriefing.mode}`),
          ),
        ),
      );
    }

    // 3. Quick Reminder Creator + List
    if (!s5ReminderDraft.due_at) s5ReminderDraft.due_at = defaultNextHourLocal();
    const remTitle = input('pd-s5-rem-title', s5ReminderDraft.title, 240);
    remTitle.placeholder = tr('例如：下午 3 点联系客户确认方案报价', 'e.g., Follow up on client proposal at 3 PM');
    remTitle.addEventListener('input', () => {
      s5ReminderDraft.title = remTitle.value;
    });

    const remDue = input('pd-s5-rem-due', '', 40);
    remDue.type = 'datetime-local';
    remDue.value = s5ReminderDraft.due_at;
    remDue.addEventListener('input', () => {
      s5ReminderDraft.due_at = remDue.value;
    });

    const remRec = choice('pd-s5-rem-rec', s5RecurrenceOptions(), s5ReminderDraft.recurrence);
    remRec.addEventListener('change', () => {
      s5ReminderDraft.recurrence = remRec.value;
    });

    const remNotes = input('pd-s5-rem-notes', s5ReminderDraft.notes, 1000);
    remNotes.required = false;
    remNotes.placeholder = tr('可选备注…', 'Optional notes…');
    remNotes.addEventListener('input', () => {
      s5ReminderDraft.notes = remNotes.value;
    });

    const [remForm, remSaveBtn] = form(
      tr('创建个人提醒', 'Create personal reminder'),
      tr('添加提醒', 'Add Reminder'),
      async () => {
        const dueIso = localDatetimeToIso(remDue.value);
        if (!dueIso) {
          throw new Error(tr('请选择有效的提醒时间。', 'Please choose a valid due date and time.'));
        }
        await api('/api/personal/reminders', {
          method: 'POST',
          body: {
            title: remTitle.value.trim(),
            notes: remNotes.value.trim(),
            due_at: dueIso,
            recurrence: remRec.value,
          },
        });
        s5ReminderDraft = { title: '', notes: '', due_at: defaultNextHourLocal(), recurrence: 'once' };
        await load();
        notify?.(tr('个人提醒已创建。', 'Reminder created.'), 'ok');
      },
    );
    remForm.action = '/api/personal/reminders';

    appendNodes(remForm, 
      el('h3', '', tr('快捷个人提醒', 'Quick Personal Reminders')),
      box(
        'pd-s5-form-grid',
        field(tr('提醒内容（必填）', 'Reminder title (required)'), remTitle),
        field(tr('到期时间', 'Due date & time'), remDue),
        field(tr('重复周期', 'Recurrence'), remRec),
      ),
      field(tr('备注（可选）', 'Notes (optional)'), remNotes),
      row(remSaveBtn),
    );

    const nowMs = Date.now();
    const activeReminders = reminders
      .filter((r) => r.status === 'pending' || r.status === 'snoozed')
      .sort((a, b) => {
        const ta = new Date(a.snoozed_until || a.due_at).getTime();
        const tb = new Date(b.snoozed_until || b.due_at).getTime();
        return ta - tb;
      });
    const closedReminders = reminders.filter((r) => r.status === 'done' || r.status === 'dismissed').reverse();

    const remList = box('pd-s5-list');
    if (activeReminders.length === 0) {
      appendNodes(remList, info(tr('当前没有待办提醒。', 'No active reminders right now.')));
    } else {
      for (const rem of activeReminders) {
        const effDue = rem.snoozed_until || rem.due_at;
        const overdue = new Date(effDue).getTime() <= nowMs;
        const doneBtn = button(
          tr('完成', 'Done'),
          async () => {
            await api(`/api/personal/reminders/${encodeURIComponent(rem.id)}`, {
              method: 'PATCH',
              body: { status: 'done' },
            });
            await load();
            notify?.(tr('提醒已标记完成。', 'Reminder marked done.'), 'ok');
          },
          'primary',
        );
        doneBtn.classList.add('btn-sm');
        const snoozeBtn = button(
          tr('推迟 30m', 'Snooze 30m'),
          async () => {
            await api(`/api/personal/reminders/${encodeURIComponent(rem.id)}`, {
              method: 'PATCH',
              body: { snooze_minutes: 30 },
            });
            await load();
            notify?.(tr('提醒已推迟 30 分钟。', 'Reminder snoozed for 30 minutes.'), 'info');
          },
          'secondary',
        );
        snoozeBtn.classList.add('btn-sm');
        const dismissBtn = button(
          tr('忽略', 'Dismiss'),
          async () => {
            await api(`/api/personal/reminders/${encodeURIComponent(rem.id)}`, {
              method: 'PATCH',
              body: { status: 'dismissed' },
            });
            await load();
            notify?.(tr('提醒已忽略。', 'Reminder dismissed.'), 'info');
          },
          'ghost',
        );
        dismissBtn.classList.add('btn-sm');

        appendNodes(remList, 
          box(
            'pd-s5-list-item' + (overdue ? ' pd-s5-overdue' : ''),
            split(
              box(
                'pd-lines',
                el('strong', '', rem.title),
                row(
                  tag(
                    (overdue ? tr('已逾期 · ', 'Overdue · ') : '') + new Date(effDue).toLocaleString(),
                    overdue ? 'danger' : 'blue',
                  ),
                  tag(s5RecurrenceLabel(rem.recurrence)),
                  rem.status === 'snoozed' ? tag(tr('已推迟', 'Snoozed'), 'amber') : null,
                ),
                rem.notes ? info(rem.notes) : null,
                rem.source_ref ? el('span', 'pd-code', rem.source_ref) : null,
              ),
              row(doneBtn, snoozeBtn, dismissBtn),
            ),
          ),
        );
      }
    }

    const remindersCard = box('pd-s5-subcard', remForm, remList);
    if (closedReminders.length > 0) {
      appendNodes(remindersCard, 
        details(
          tr(`已完成 / 已忽略提醒 (${closedReminders.length})`, `Done & Dismissed (${closedReminders.length})`),
          ...closedReminders.slice(0, 20).map((rem) =>
            split(
              el('span', '', rem.title),
              row(
                tag(rem.status === 'done' ? tr('已完成', 'Done') : tr('已忽略', 'Dismissed'), rem.status === 'done' ? 'green' : ''),
                info(new Date(rem.updated_at || rem.due_at).toLocaleString()),
              ),
            ),
          ),
        ),
      );
    }

    return box('pd-s5-panel-inner pd-stack', kpiGrid, box('pd-s5-two-col', briefingCard, remindersCard));
  }

  function openDealEditModal(deal) {
    const quotedIn = input('pd-s5-edit-quoted', (deal.quoted_minor / 100).toFixed(2), 20);
    quotedIn.inputMode = 'decimal';
    const paidIn = input('pd-s5-edit-paid', (deal.paid_minor / 100).toFixed(2), 20);
    paidIn.inputMode = 'decimal';
    const followIn = input('pd-s5-edit-followup', '', 40);
    followIn.type = 'datetime-local';
    followIn.required = false;
    followIn.value = deal.next_followup_at ? toLocalDatetimeInput(deal.next_followup_at) : '';
    const notesIn = input('pd-s5-edit-notes', deal.notes || '', 8000, true);
    notesIn.required = false;
    const stageIn = choice('pd-s5-edit-stage', s5DealStageOptions(), deal.stage);

    const [editForm, saveBtn] = form(
      tr('更新 OPC 商机', 'Update OPC deal'),
      tr('保存商机更新', 'Save Deal'),
      async () => {
        const quotedMinor = parseMajorToMinor(quotedIn.value, true);
        const paidMinor = parseMajorToMinor(paidIn.value, true);
        if (quotedMinor === null || paidMinor === null) {
          throw new Error(tr('请输入有效的非负金额（最多两位小数）。', 'Enter valid non-negative amounts (max 2 decimals).'));
        }
        const followIso = followIn.value.trim() ? localDatetimeToIso(followIn.value) : null;
        await api(`/api/personal/opc/deals/${encodeURIComponent(deal.id)}`, {
          method: 'PATCH',
          body: {
            stage: stageIn.value,
            quoted_minor: quotedMinor,
            paid_minor: paidMinor,
            next_followup_at: followIso,
            notes: notesIn.value.trim(),
          },
        });
        dialog.close();
        await load();
        notify?.(tr('OPC 商机已更新。', 'OPC deal updated.'), 'ok');
      },
    );
    appendNodes(editForm, 
      info(`${deal.client_name} · ${deal.project_title} (${deal.currency})`),
      box(
        'pd-s5-form-grid',
        field(tr('阶段', 'Stage'), stageIn),
        field(tr(`报价金额 (${deal.currency})`, `Quoted (${deal.currency})`), quotedIn),
        field(tr(`已收金额 (${deal.currency})`, `Paid (${deal.currency})`), paidIn),
      ),
      field(tr('下次跟进时间（留空清除）', 'Next follow-up (blank clears)'), followIn),
      field(tr('备注', 'Notes'), notesIn),
      row(saveBtn),
    );
    modal(tr('编辑 OPC 商机', 'Edit OPC Deal'), editForm);
  }

  function renderStage5OpcTab() {
    const deals = Array.isArray(view.desk.deals) ? view.desk.deals : [];
    const cashflow = Array.isArray(view.desk.cashflow) ? view.desk.cashflow : [];
    const summary = view.opc_summary || {
      totals_by_currency: [],
      open_deals: 0,
      overdue_followups: 0,
      cashflow_entries: cashflow.length,
      cashflow_chain_valid: true,
      omlx_runs_total: (view.desk.assistant_runs || []).length,
      omlx_tokens_total: 0,
    };
    const confirmedGoals = confirmedGoalsList();

    // 1. Multi-currency KPI Strip + Chain Verification + Honest Inference Accounting (V4.0 Charter)
    const topBadges = row(
      summary.cashflow_chain_valid
        ? tag(
            tr(
              `自记经营账本哈希链已验真 · ${summary.cashflow_entries || 0} 笔`,
              `Self-recorded ledger chain verified · ${summary.cashflow_entries || 0} entries`,
            ),
            'green',
          )
        : tag(tr('自记账本哈希链校验异常', 'Self-Recorded Ledger Chain Failed'), 'danger'),
      tag(
        tr(
          `本机推理（无云端 API 计费；设备与电费成本：未知） · ${summary.omlx_runs_total || 0} 次 / ${(summary.omlx_tokens_total || 0).toLocaleString()} tokens`,
          `Local inference (no API fee; power/hardware cost: unknown) · ${summary.omlx_runs_total || 0} runs / ${(summary.omlx_tokens_total || 0).toLocaleString()} tokens`,
        ),
        'blue pd-tabular',
      ),
      tag(tr(`进行中商机 ${summary.open_deals || 0}`, `Open Deals ${summary.open_deals || 0}`)),
      (summary.overdue_followups || 0) > 0
        ? tag(tr(`逾期跟进 ${summary.overdue_followups}`, `Overdue Follow-ups ${summary.overdue_followups}`), 'danger')
        : null,
    );

    const ledgerHonestyNotice = box(
      'pd-ledger-notice',
      el(
        'strong',
        '',
        tr(
          '自记经营账本（内部记录，不等同权威外部实收凭证）',
          'Self-recorded ledger (internal record, not verified external receipt)',
        ),
      ),
      info(
        tr(
          '下方多币种汇总与 SHA-256 哈希链条目均为本人录入的内部经营账目，用于自我核对，不构成银行回单、税务发票或权威外部实收凭证。',
          'The currency totals and SHA-256 hash-chained entries below are self-entered internal bookkeeping records and do not replace verified bank statements, invoices, or external revenue receipts.',
        ),
      ),
    );

    const currencyGrid = box('pd-s5-currency-grid');
    const totals = Array.isArray(summary.totals_by_currency) ? summary.totals_by_currency : [];
    if (totals.length === 0) {
      appendNodes(currencyGrid, 
        box(
          'pd-s5-kpi-card',
          el(
            'span',
            'pd-s5-kpi-label',
            tr(
              '自记经营账本多币种汇总（内部记录）',
              'Self-recorded ledger totals (internal record)',
            ),
          ),
          info(tr('登记商机或记入自记账本后自动按币种汇总收入、支出、净现金流与应收款。', 'Totals per currency appear automatically as you add deals or self-recorded cashflow.')),
        ),
      );
    } else {
      for (const cur of totals) {
        appendNodes(currencyGrid, 
          box(
            'pd-s5-currency-card',
            split(
              el('strong', '', cur.currency),
              tag(tr('自记汇总 · 整数分', 'Self-recorded · exact minor units')),
            ),
            box(
              'pd-s5-cur-metrics',
              box('pd-lines', el('span', 'pd-s5-kpi-label', tr('自记收入', 'Recorded Revenue')), el('strong', 'pd-tabular pd-s5-val-pos', formatMinorAmount(cur.revenue_minor, cur.currency))),
              box('pd-lines', el('span', 'pd-s5-kpi-label', tr('自记支出', 'Recorded Expense')), el('strong', 'pd-tabular', formatMinorAmount(cur.expense_minor, cur.currency))),
              box('pd-lines', el('span', 'pd-s5-kpi-label', tr('自记净额', 'Recorded Net')), el('strong', 'pd-tabular', formatMinorAmount(cur.net_minor, cur.currency))),
              box('pd-lines', el('span', 'pd-s5-kpi-label', tr('自记应收', 'Recorded Receivable')), el('strong', 'pd-tabular pd-s5-val-warn', formatMinorAmount(cur.receivable_minor, cur.currency))),
            ),
          ),
        );
      }
    }

    // 2. OPC Deals Pipeline
    const dealClient = input('pd-s5-deal-client', s5DealDraft.client_name, 160);
    dealClient.placeholder = tr('客户 / 公司名', 'Client name');
    dealClient.addEventListener('input', () => {
      s5DealDraft.client_name = dealClient.value;
    });

    const dealTitle = input('pd-s5-deal-title', s5DealDraft.project_title, 200);
    dealTitle.placeholder = tr('交付项目标题', 'Project deliverable');
    dealTitle.addEventListener('input', () => {
      s5DealDraft.project_title = dealTitle.value;
    });

    const dealStage = choice('pd-s5-deal-stage', s5DealStageOptions(), s5DealDraft.stage);
    dealStage.addEventListener('change', () => {
      s5DealDraft.stage = dealStage.value;
    });

    const dealCur = choice(
      'pd-s5-deal-currency',
      s5Currencies.map((c) => [c, c]),
      s5DealDraft.currency,
    );
    dealCur.addEventListener('change', () => {
      s5DealDraft.currency = dealCur.value;
      s5CurrencyTouched = true;
    });

    const dealQuoted = input('pd-s5-deal-quoted', s5DealDraft.quoted_major, 20);
    dealQuoted.inputMode = 'decimal';
    dealQuoted.placeholder = '12000.00';
    dealQuoted.addEventListener('input', () => {
      s5DealDraft.quoted_major = dealQuoted.value;
    });

    const dealPaid = input('pd-s5-deal-paid', s5DealDraft.paid_major, 20);
    dealPaid.inputMode = 'decimal';
    dealPaid.required = false;
    dealPaid.placeholder = '0.00';
    dealPaid.addEventListener('input', () => {
      s5DealDraft.paid_major = dealPaid.value;
    });

    const dealFollow = input('pd-s5-deal-followup', '', 40);
    dealFollow.type = 'datetime-local';
    dealFollow.required = false;
    dealFollow.value = s5DealDraft.next_followup_at;
    dealFollow.addEventListener('input', () => {
      s5DealDraft.next_followup_at = dealFollow.value;
    });

    const dealGoal = choice(
      'pd-s5-deal-goal',
      [
        ['', tr('不关联目标', 'No linked goal')],
        ...confirmedGoals.map((r) => [
          `${r.spec.key.id}::${r.spec.key.revision}`,
          `${goalLevelName(r.spec.level)} · ${r.spec.purpose.slice(0, 36)} (v${r.spec.key.revision})`,
        ]),
      ],
      s5DealDraft.linked_goal_key,
    );
    dealGoal.addEventListener('change', () => {
      s5DealDraft.linked_goal_key = dealGoal.value;
    });

    const dealNotes = input('pd-s5-deal-notes', s5DealDraft.notes, 8000);
    dealNotes.required = false;
    dealNotes.placeholder = tr('需求范围、里程碑或备注…', 'Scope, milestones, notes…');
    dealNotes.addEventListener('input', () => {
      s5DealDraft.notes = dealNotes.value;
    });

    const [dealForm, dealSaveBtn] = form(
      tr('新建 OPC 商机', 'Create OPC deal'),
      tr('新建商机', 'Add Deal'),
      async () => {
        const quotedMinor = parseMajorToMinor(dealQuoted.value, true);
        const paidMinor = dealPaid.value.trim() ? parseMajorToMinor(dealPaid.value, true) : 0;
        if (quotedMinor === null || paidMinor === null) {
          throw new Error(tr('请输入有效的报价/已收金额（最多两位小数）。', 'Enter valid quoted/paid amounts (max 2 decimals).'));
        }
        const followIso = dealFollow.value.trim() ? localDatetimeToIso(dealFollow.value) : null;
        const linkedGoalKey = parseGoalKeyValue(dealGoal.value);
        await api('/api/personal/opc/deals', {
          method: 'POST',
          body: {
            client_name: dealClient.value.trim(),
            project_title: dealTitle.value.trim(),
            stage: dealStage.value,
            quoted_minor: quotedMinor,
            paid_minor: paidMinor,
            currency: dealCur.value,
            next_followup_at: followIso,
            notes: dealNotes.value.trim(),
            linked_goal_key: linkedGoalKey || null,
          },
        });
        s5DealDraft = {
          client_name: '',
          project_title: '',
          stage: 'lead',
          quoted_major: '',
          paid_major: '0',
          currency: dealCur.value,
          next_followup_at: '',
          notes: '',
          linked_goal_key: '',
        };
        await load();
        notify?.(tr('OPC 商机已创建。', 'OPC deal created.'), 'ok');
      },
    );
    dealForm.action = '/api/personal/opc/deals';

    appendNodes(dealForm, 
      el('h3', '', tr('OPC 客户商机管线', 'OPC Client Deals Pipeline')),
      box(
        'pd-s5-form-grid',
        field(tr('客户名称', 'Client'), dealClient),
        field(tr('项目标题', 'Project Title'), dealTitle),
        field(tr('当前阶段', 'Stage'), dealStage),
        field(tr('币种', 'Currency'), dealCur),
        field(tr('报价金额', 'Quoted Amount'), dealQuoted),
        field(tr('已收金额', 'Paid Amount'), dealPaid),
      ),
      box(
        'pd-s5-form-grid',
        field(tr('下次跟进（可选）', 'Next Follow-up'), dealFollow),
        field(tr('关联目标（可选）', 'Linked Goal'), dealGoal),
      ),
      field(tr('商机备注（可选）', 'Notes (optional)'), dealNotes),
      row(dealSaveBtn),
    );

    const dealList = box('pd-s5-list');
    if (deals.length === 0) {
      appendNodes(dealList, info(tr('尚无 OPC 客户商机记录。', 'No OPC deals tracked yet.')));
    } else {
      const nowMs = Date.now();
      for (const dl of [...deals].reverse()) {
        const inlineStage = choice('pd-s5-stage-' + dl.id, s5DealStageOptions(), dl.stage);
        inlineStage.className = 'pd-s5-inline-select';
        inlineStage.setAttribute('aria-label', tr(`切换 ${dl.project_title} 阶段`, `Stage for ${dl.project_title}`));
        inlineStage.addEventListener('change', () =>
          guard(inlineStage, async () => {
            await api(`/api/personal/opc/deals/${encodeURIComponent(dl.id)}`, {
              method: 'PATCH',
              body: { stage: inlineStage.value },
            });
            await load();
            notify?.(tr('商机阶段已更新。', 'Deal stage updated.'), 'ok');
          }),
        );

        const prog = el('progress', 'pd-target');
        prog.max = Math.max(1, dl.quoted_minor || 1);
        prog.value = Math.min(dl.quoted_minor || 0, dl.paid_minor || 0);
        prog.setAttribute('aria-label', tr('回款进度', 'Payment progress'));

        const followupOverdue =
          dl.next_followup_at &&
          !['paid', 'lost'].includes(dl.stage) &&
          new Date(dl.next_followup_at).getTime() <= nowMs;
        const receivable =
          ['active', 'delivered'].includes(dl.stage)
            ? Math.max(0, (dl.quoted_minor || 0) - (dl.paid_minor || 0))
            : 0;

        const editBtn = button(tr('编辑金额/跟进', 'Edit'), () => openDealEditModal(dl), 'secondary');
        editBtn.classList.add('btn-sm');
        const toOmlxBtn = button(
          tr('✨ 交给助理', '✨ Ask Agent'),
          () => {
            const quotedStr = formatMinorAmount(dl.quoted_minor, dl.currency);
            const paidStr = formatMinorAmount(dl.paid_minor, dl.currency);
            const recvStr = formatMinorAmount(receivable, dl.currency);
            prefillContext({
              dealId: dl.id,
              label: `${dl.client_name} · ${dl.project_title}`,
              suggestedKind: 'opc_deal_proposal',
              suggestedInstruction: tr(
                `请分析客户「${dl.client_name}」的 OPC 商机「${dl.project_title}」（阶段：${s5DealStageLabel(dl.stage)}，报价 ${quotedStr}，已收 ${paidStr}${receivable > 0 ? `，应收 ${recvStr}` : ''}），调用只读工具核对相关笔记/邮件/提醒，并起草报价方案与跟进清单。`,
                `Review OPC deal "${dl.project_title}" for client "${dl.client_name}" (stage: ${s5DealStageLabel(dl.stage)}, quoted ${quotedStr}, paid ${paidStr}${receivable > 0 ? `, receivable ${recvStr}` : ''}). Use L0 read tools to check related notes/mail/reminders and draft a proposal and follow-up checklist.`,
              ),
            });
          },
          'ghost',
        );
        toOmlxBtn.classList.add('btn-sm');

        appendNodes(dealList, 
          box(
            'pd-s5-list-item',
            split(
              box(
                'pd-lines',
                el('strong', '', `${dl.client_name} · ${dl.project_title}`),
                row(
                  tag(s5DealStageLabel(dl.stage), s5DealStageTone(dl.stage)),
                  tag(
                    `${tr('已收', 'Paid')} ${formatMinorAmount(dl.paid_minor, dl.currency)} / ${formatMinorAmount(dl.quoted_minor, dl.currency)}`,
                    'pd-tabular',
                  ),
                  receivable > 0
                    ? tag(tr('应收 ', 'Receivable ') + formatMinorAmount(receivable, dl.currency), 'amber pd-tabular')
                    : null,
                ),
              ),
              row(inlineStage, editBtn, toOmlxBtn),
            ),
            prog,
            row(
              dl.next_followup_at
                ? tag(
                    tr('跟进：', 'Follow-up: ') + new Date(dl.next_followup_at).toLocaleString(),
                    followupOverdue ? 'danger' : '',
                  )
                : null,
              dl.linked_goal_key ? tag(tr('已关联目标', 'Goal Linked'), 'green') : null,
            ),
            dl.notes ? info(dl.notes) : null,
          ),
        );
      }
    }
    const dealsCard = box('pd-s5-subcard', dealForm, dealList);

    // 3. Hash-Chained Cashflow Ledger
    const cfKind = choice(
      'pd-s5-cf-kind',
      [
        ['revenue', tr('收入 · Revenue', 'Revenue')],
        ['expense', tr('支出 · Expense', 'Expense')],
      ],
      s5CashflowDraft.kind,
    );
    cfKind.addEventListener('change', () => {
      s5CashflowDraft.kind = cfKind.value;
    });

    const cfCat = choice('pd-s5-cf-category', s5CashflowCategoryOptions(), s5CashflowDraft.category);
    cfCat.addEventListener('change', () => {
      s5CashflowDraft.category = cfCat.value;
    });

    const cfAmount = input('pd-s5-cf-amount', s5CashflowDraft.amount_major, 20);
    cfAmount.inputMode = 'decimal';
    cfAmount.placeholder = '5000.00';
    cfAmount.addEventListener('input', () => {
      s5CashflowDraft.amount_major = cfAmount.value;
    });

    const cfCur = choice(
      'pd-s5-cf-currency',
      s5Currencies.map((c) => [c, c]),
      s5CashflowDraft.currency,
    );
    cfCur.addEventListener('change', () => {
      s5CashflowDraft.currency = cfCur.value;
      s5CurrencyTouched = true;
    });

    const cfDeal = choice(
      'pd-s5-cf-deal',
      [
        ['', tr('不关联商机', 'No linked deal')],
        ...deals.map((dl) => [dl.id, `${dl.client_name} · ${dl.project_title} (${dl.currency})`]),
      ],
      s5CashflowDraft.deal_id,
    );
    cfDeal.addEventListener('change', () => {
      s5CashflowDraft.deal_id = cfDeal.value;
    });

    const cfMemo = input('pd-s5-cf-memo', s5CashflowDraft.memo, 1000);
    cfMemo.required = false;
    cfMemo.placeholder = tr('收付款凭证号或说明…', 'Invoice ref or memo…');
    cfMemo.addEventListener('input', () => {
      s5CashflowDraft.memo = cfMemo.value;
    });

    const [cfForm, cfSaveBtn] = form(
      tr(
        '记入自记经营账本（内部记录，不等同权威外部实收凭证）',
        'Record to self-recorded ledger (internal record, not verified external receipt)',
      ),
      tr('记入自记账本', 'Record Entry'),
      async () => {
        const minor = parseMajorToMinor(cfAmount.value, false);
        if (minor === null) {
          throw new Error(tr('请输入大于 0 的有效金额（最多两位小数）。', 'Enter a positive amount (max 2 decimals).'));
        }
        await api('/api/personal/opc/cashflow', {
          method: 'POST',
          body: {
            kind: cfKind.value,
            category: cfCat.value,
            amount_minor: minor,
            currency: cfCur.value,
            deal_id: cfDeal.value || null,
            memo: cfMemo.value.trim(),
          },
        });
        s5CashflowDraft = {
          kind: cfKind.value,
          category: cfCat.value,
          amount_major: '',
          currency: cfCur.value,
          deal_id: '',
          memo: '',
        };
        await load();
        notify?.(tr('已追加自记经营账本 SHA-256 记录。', 'Self-recorded SHA-256 ledger entry saved.'), 'ok');
      },
    );
    cfForm.action = '/api/personal/opc/cashflow';

    appendNodes(cfForm, 
      el(
        'h3',
        '',
        tr(
          '自记经营账本（内部记录，不等同权威外部实收凭证）',
          'Self-recorded ledger (internal record, not verified external receipt)',
        ),
      ),
      box(
        'pd-s5-form-grid',
        field(tr('收支方向', 'Kind'), cfKind),
        field(tr('会计科目', 'Category'), cfCat),
        field(tr('金额（主单位）', 'Amount (major units)'), cfAmount),
        field(tr('币种', 'Currency'), cfCur),
      ),
      box(
        'pd-s5-form-grid',
        field(tr('关联商机（可选）', 'Linked Deal'), cfDeal),
        field(tr('摘要备注', 'Memo'), cfMemo),
      ),
      row(cfSaveBtn),
    );

    const dealById = new Map(deals.map((dl) => [dl.id, dl]));
    const cfList = box('pd-s5-list');
    if (cashflow.length === 0) {
      appendNodes(cfList, info(tr('暂无自记经营账本记录。', 'No self-recorded ledger entries yet.')));
    } else {
      for (const entry of [...cashflow].reverse().slice(0, 30)) {
        const linked = entry.deal_id ? dealById.get(entry.deal_id) : null;
        const hashPill = el(
          'span',
          'pd-code pd-s5-hash',
          `#${entry.sequence} · ${(entry.entry_hash || '').slice(0, 12)}…`,
        );
        hashPill.title = `prev: ${entry.prev_hash || ''}\nhash: ${entry.entry_hash || ''}`;
        appendNodes(cfList, 
          box(
            'pd-s5-list-item',
            split(
              row(
                tag(entry.kind === 'revenue' ? tr('自记收入', 'Recorded Revenue') : tr('自记支出', 'Recorded Expense'), entry.kind === 'revenue' ? 'green' : 'amber'),
                tag(s5CashflowCategoryLabel(entry.category)),
                el('strong', 'pd-tabular', formatMinorAmount(entry.amount_minor, entry.currency)),
              ),
              hashPill,
            ),
            row(
              linked ? tag(`${linked.client_name} · ${linked.project_title}`, 'blue') : null,
              entry.memo ? el('span', '', entry.memo) : null,
              info(new Date(entry.recorded_at).toLocaleString()),
            ),
          ),
        );
      }
    }
    const cashflowCard = box('pd-s5-subcard', cfForm, cfList);

    return box(
      'pd-s5-panel-inner pd-stack',
      topBadges,
      ledgerHonestyNotice,
      currencyGrid,
      box('pd-s5-two-col', dealsCard, cashflowCard),
    );
  }

  function dailyAssistantHub() {
    const tabs = [
      ['assistant', tr('AI 助理委派', 'AI Agent Desk')],
      ['briefing', tr('今日简报与提醒', 'Today Briefing & Reminders')],
      ['opc', tr('OPC 客户与自记账本', 'OPC Deals & Self-Recorded Ledger')],
    ];

    const tablist = box('pd-s5-tablist');
    tablist.setAttribute('role', 'tablist');
    tablist.setAttribute('aria-label', tr('日常自用助理与 OPC 标签页', 'Daily Assistant & OPC workspace tabs'));

    const activateTab = (tabKey, focusTab = false) => {
      s5Tab = tabKey;
      render();
      const targetTab = id('pd-s5-tab-' + tabKey);
      if (targetTab) {
        targetTab.scrollIntoView({ block: 'nearest', inline: 'nearest' });
        if (focusTab) targetTab.focus();
      }
    };

    for (const [tKey, tLabel] of tabs) {
      const selected = s5Tab === tKey;
      const btn = el('button', 'pd-s5-tab', tLabel);
      btn.type = 'button';
      btn.id = 'pd-s5-tab-' + tKey;
      btn.setAttribute('role', 'tab');
      btn.setAttribute('aria-selected', String(selected));
      btn.tabIndex = selected ? 0 : -1;
      btn.addEventListener('click', () => activateTab(tKey, false));
      btn.addEventListener('keydown', (e) => {
        const idx = tabs.findIndex(([k]) => k === tKey);
        if (e.key === 'ArrowRight') {
          e.preventDefault();
          activateTab(tabs[(idx + 1) % tabs.length][0], true);
        } else if (e.key === 'ArrowLeft') {
          e.preventDefault();
          activateTab(tabs[(idx - 1 + tabs.length) % tabs.length][0], true);
        } else if (e.key === 'Home') {
          e.preventDefault();
          activateTab(tabs[0][0], true);
        } else if (e.key === 'End') {
          e.preventDefault();
          activateTab(tabs[tabs.length - 1][0], true);
        }
      });
      appendNodes(tablist, btn);
    }

    const activePanel = box(
      'pd-s5-panel',
      s5Tab === 'assistant'
        ? renderStage5AssistantTab()
        : s5Tab === 'briefing'
          ? renderStage5BriefingTab()
          : renderStage5OpcTab(),
    );
    activePanel.id = 'pd-s5-panel-' + s5Tab;
    activePanel.setAttribute('role', 'tabpanel');
    activePanel.setAttribute('aria-labelledby', 'pd-s5-tab-' + s5Tab);

    const pendingActionsCount = (view.desk.assistant_runs || []).reduce(
      (n, r) => n + (r.proposed_actions || []).filter((a) => a.status === 'pending').length,
      0,
    );
    const overdueCount = view.briefing_stats?.overdue_reminders || 0;

    const hubModelInfo = effectiveModelInfo();
    const hub = el(
      'section',
      'pd-s5-hub',
      split(
        box(
          'pd-lines',
          (() => {
            const h = heading(tr('日常自用 · AI 助理与 OPC', 'Daily AI Assistant & OPC'));
            h.id = 'pd-s5-heading';
            return h;
          })(),
          info(
            tr(
              '本机推理（无云端 API 计费；设备与电费成本：未知）或可配置 API 模型、每日简报提醒、自记经营账本与显式人工审批闭环。',
              'Local inference (no API fee; power/hardware cost: unknown) or configured API model, daily briefings & reminders, self-recorded ledger, and explicit approval.',
            ),
          ),
        ),
        row(
          pendingActionsCount > 0
            ? tag(tr(`待审提案 ${pendingActionsCount}`, `Pending Actions ${pendingActionsCount}`), 'amber')
            : null,
          overdueCount > 0 ? tag(tr(`逾期提醒 ${overdueCount}`, `Overdue ${overdueCount}`), 'danger') : null,
          tag(
            hubModelInfo.labelText,
            hubModelInfo.enabled ? (hubModelInfo.source === 'company_default' ? 'blue' : 'green') : 'amber',
          ),
        ),
      ),
      tablist,
      activePanel,
    );
    hub.id = 'pd-stage5-hub';
    hub.setAttribute('aria-labelledby', 'pd-s5-heading');
    return hub;
  }

  function prefillContext(ctx = {}) {
    s5Tab = 'assistant';
    const useLegacy = Boolean(ctx.legacy);
    s5LegacyToolsOpen = useLegacy;
    if (ctx.mailId) attachContextItem('mail', ctx.mailId, ctx.label || ctx.mailId);
    if (ctx.docId) attachContextItem('doc', ctx.docId, ctx.label || ctx.docId);
    if (ctx.noteId) attachContextItem('note', ctx.noteId, ctx.label || ctx.noteId);
    if (ctx.dealId) attachContextItem('deal', ctx.dealId, ctx.label || ctx.dealId);
    if (ctx.taskId) attachContextItem('task', ctx.taskId, ctx.label || ctx.taskId);
    if (ctx.eventId) attachContextItem('event', ctx.eventId, ctx.label || ctx.eventId);
    if (ctx.suggestedKind) s5TaskKind = ctx.suggestedKind;
    const promptText = String(ctx.suggestedInstruction || '').trim();
    if (promptText) s5Instruction = promptText;
    if (useLegacy) {
      s5PendingFocus = 'pd-s5-instruction';
    } else {
      agentWorkbench.ensureLoaded();
      if (promptText) {
        agentWorkbench.prefillDraft(promptText, { autoFocus: true });
      }
      s5PendingFocus = null;
    }
    if (view && isActive()) {
      render();
      if (!useLegacy && promptText) {
        agentWorkbench.prefillDraft(promptText, { autoFocus: true });
      }
    }
  }

  function focusAssistant() {
    s5Tab = 'assistant';
    s5PendingFocus = null;
    if (view && isActive()) {
      render();
      const inputEl = agentWorkbench.el.querySelector('textarea.pd-ag-textarea');
      if (inputEl) {
        inputEl.scrollIntoView?.({ block: 'nearest', behavior: 'smooth' });
        inputEl.focus?.();
      }
    }
  }

  function openTab(tabKey) {
    if (['assistant', 'briefing', 'opc'].includes(tabKey)) {
      s5Tab = tabKey;
      if (view && isActive()) render();
    }
  }

  function refreshIfActive() {
    if (isActive() && !busy && !dialog.open) {
      load().catch(() => {});
    }
  }

  function render() {
    if (!view || !isActive()) return;
    const d = view.desk,
      p = project(),
      t = activeTask(),
      run = t && last(t.runs);
    const count =
      d.projects.reduce(
        (n, p) =>
          n +
          p.tasks.filter((t) => t.status === 'in_review').length +
          p.proposals.filter((x) => x.state === 'pending').length,
        0,
      ) +
      (view.briefing_stats?.overdue_reminders || 0) +
      (d.assistant_runs || []).reduce(
        (n, r) => n + (r.proposed_actions || []).filter((a) => a.status === 'pending').length,
        0,
      );
    id('nav-badge-today').hidden = !count;
    id('nav-badge-today').textContent = String(count);
    document.body.classList.toggle('pd-personal', d.preferred);
    context.textContent = view.demo
      ? tr('演示空间 · 数据仅用于试用', 'Demo workspace · Sample use only')
      : view.persistent
        ? tr(
            '个人项目 · 数据保存在当前服务器，包含在管理员备份中',
            'Private projects · Saved on this server and included in admin backups',
          )
        : tr('临时空间 · 重启后数据会清除', 'Temporary workspace · Data clears on restart');
    renderAuthorityAnchor();
    actions.replaceChildren(
      button(tr('我的看板', 'My board'), board),
      button(d.preferred ? tr('恢复消息首页', 'Open messenger first') : tr('设为首页', 'Make home'), () =>
        commit({ kind: 'prefer', personal: !d.preferred }),
      ),
      button(tr('新建项目', 'New project'), newProject),
      button(tr('新委派', 'New assignment'), () => composer(null), 'primary'),
    );
    const left = box('pd-stack'),
      right = box('pd-stack');
    appendNodes(left, intakePanel());
    appendNodes(right, operatingPanel(), intakeReview());
    if (p) {
      const select = choice(
        'pd-project',
        d.projects.map((p) => [p.id, p.name]),
        p.id,
      );
      select.addEventListener('change', () => {
        selectedProject = select.value;
        selectedTask = null;
        open();
      });
      const tasks = [...p.tasks].reverse();
      const picker = choice(
        'pd-task',
        tasks.map((t) => [t.id, taskStatus(t) + ' · ' + t.brief.title]),
        t?.id,
      );
      picker.addEventListener('change', () => {
        selectedTask = picker.value;
        render();
      });
      const fields = box('pd-switch', field(tr('项目', 'Project'), select));
      if (t) appendNodes(fields, field(tr('我的委派', 'Assignment'), picker));
      appendNodes(left, fields);
    }
    if (!t) appendNodes(left, empty());
    else {
      appendNodes(left, 
        !t.cancelled && run?.draft && ['review', 'accepted'].includes(run.status)
          ? deliverable(t, run)
          : preview(t),
      );
      if (t.runs.length) appendNodes(left, history(t));
      appendNodes(left, 
        split(
          info(tr('仅本人可访问，链接不授予权限。', 'A private link grants no extra access.')),
          addTaskLink(t, p),
        ),
      );
    }
    appendNodes(right, learning(p));
    if (view.can_review_workflows)
      appendNodes(right, button(tr('内置流程复盘', 'Workflow review'), workflowHealth));
    const queue = decisionQueue(d);
    if (queue) appendNodes(right, queue);
    if (view.demo)
      appendNodes(right, 
        card(
          heading(tr('试产与备料', 'Pilot batch')),
          info(
            tr(
              '视觉盒 V1 · 用库存和预算比较试产数量。',
              'Compare quantities against the available stock and budget.',
            ),
          ),
          row(button(tr('备料试算', 'Estimate materials'), batch)),
        ),
      );
    const describe = (action) =>
      ({
        'project.create': tr('创建项目', 'Project created'),
        'delegation.plan': tr('保存委派单', 'Brief saved'),
        'delegation.edit': tr('修改委派单', 'Brief changed'),
        'run.start': tr('生成内部草稿', 'Internal draft prepared'),
        'run.delegate': tr('发起外部复核', 'External review requested'),
        'run.cancel': tr('取消执行', 'Run cancelled'),
        'run.delivered': tr('收到复核意见', 'Review note received'),
        'run.failed': tr('等待接手', 'Needs attention'),
        'review.return': tr('退回修改', 'Draft returned'),
        'review.accept': tr('验收通过', 'Draft accepted'),
        'round.govern': tr('批准冻结治理契约', 'Governed contract approved'),
        'round.verify': tr('本人按契约签收草稿', 'Owner attested to the artifact'),
        'goal.propose': tr('登记本人目标候选', 'Owner goal candidate recorded'),
        'goal.approve': tr('登记本人批准', 'Owner confirmation recorded'),
        'goal.withdraw': tr('登记目标撤回', 'Goal withdrawal recorded'),
        'rsi.observe': tr('开启自动复盘', 'Automatic replays on'),
        'rsi.pause': tr('暂停自动复盘', 'Automatic replays paused'),
        'rsi.replay': tr('完成对照回放', 'Replay finished'),
        'rsi.enable': tr('启用新规则', 'Rule enabled'),
        'rsi.dismiss': tr('忽略建议', 'Proposal dismissed'),
        'rsi.rollback': tr('恢复历史规则', 'Prior rules restored'),
      })[action] || action;
    if (p)
      appendNodes(right, 
        details(
          tr('本项目活动', 'Project activity'),
          ...d.events
            .filter(
              (event) =>
                p.id === event.target ||
                p.tasks.some(
                  (task) => task.id === event.target || task.runs.some((r) => r.id === event.target),
                ) ||
                p.proposals.some((t) => t.id === event.target) ||
                (p.id === d.inbox.opc && (d.rounds.some((r) => r.id === event.target) ||
                  goalRecords().some((g) => g.spec.key.id === event.target))),
            )
            .slice(-12)
            .reverse()
            .map((event) =>
              info(
                new Date(event.at).toLocaleString() + ' · ' + describe(event.action.replace('personal.', '')),
              ),
            ),
        ),
      );
    const activeFocusInWorkbench =
      agentWorkbench.el.contains(document.activeElement) ? document.activeElement : null;
    const columns = box('pd-columns', left, right);
    const waiting = p?.proposals.find((x) => x.state === 'pending');
    if (waiting)
      root.replaceChildren(
        split(
          box(
            'pd-inline-decision',
            el('strong', '', tr('待你决定', 'Decision needed')),
            el('span', '', ruleLabel(waiting.rule)),
          ),
          button(tr('查看规则差异', 'Inspect rule change'), () => compare(p, waiting), 'primary'),
        ),
        columns,
      );
    else root.replaceChildren(columns);
    const own = d.projects.find((item) => item.id === d.inbox.opc);
    if (own && own.id === p?.id) root.prepend(operationsBoard(own));
    root.prepend(dailyAssistantHub());
    syncBusyUI();
    if (
      activeFocusInWorkbench &&
      agentWorkbench.el.contains(activeFocusInWorkbench) &&
      document.activeElement !== activeFocusInWorkbench
    ) {
      activeFocusInWorkbench.focus({ preventScroll: true });
    }
    if (s5PendingFocus) {
      const targetId = s5PendingFocus;
      s5PendingFocus = null;
      requestAnimationFrame(() => {
        const targetEl = id(targetId) || id('inbox-text');
        if (targetEl) {
          targetEl.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
          targetEl.focus();
        }
      });
    }
  }

  return {
    open,
    pause,
    reset,
    translate: () => {
      agentWorkbench.translate();
      render();
    },
    prefillContext,
    focusAssistant,
    openTab,
    openPilotEvidencePack: () => agentWorkbench.openPilotEvidencePack(),
    refreshIfActive,
    syncSettings,
  };
}
