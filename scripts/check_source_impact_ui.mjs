// SPDX-License-Identifier: MIT OR Apache-2.0
// Synthetic private workspace E2E: source withdrawal metadata, no real destruction or external actions.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const program = process.env.WORKDECK_BIN ||
  resolve(process.env.CARGO_TARGET_DIR || join(root, 'target'), 'debug', 'workdeck-server');
const playwright = createRequire(import.meta.url)('playwright');
const browser = await playwright[process.env.UI_ENGINE || 'chromium'].launch({
  headless: true,
  executablePath: process.env.UI_BROWSER_PATH,
});
const dir = await mkdtemp(join(tmpdir(), 'source-impact-ui-'));
let child;
async function stop() {
  if (!child || child.exitCode !== null || child.signalCode) return;
  const exit = once(child, 'exit');
  child.kill();
  await exit;
}
async function start(port = '0') {
  child = spawn(program, ['--bind', '127.0.0.1:' + port, '--web-dir', join(root, 'web'), '--data-dir', dir], {
    stdio: ['ignore', 'ignore', 'pipe'],
    env: { ...process.env, WORKDECK_CODEX_EXECUTABLE: '', WORKDECK_CODEX_HOME: '' },
  });
  const deadline = setTimeout(() => child.kill(), 15000);
  try {
    for await (const line of createInterface({ input: child.stderr })) {
      const address = line.match(/listening on (http:\/\/127\.0\.0\.1:\d+)/);
      if (address) return address[1];
    }
    throw Error('Synthetic private test server did not start');
  } finally { clearTimeout(deadline); }
}
try {
  const url = await start();
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 }, locale: 'zh-CN', colorScheme: 'dark',
  });
  const errors = [], previewRequests = [];
  let checkingReadOnly = false;
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('request', (req) => {
    if (checkingReadOnly && req.method() !== 'GET' && req.method() !== 'HEAD') {
      previewRequests.push({ path: new URL(req.url()).pathname, body: req.postDataJSON() });
    }
  });
  page.setDefaultTimeout(10000);
  await page.addInitScript(() => {
    if (!localStorage.getItem('workdeck-lang')) localStorage.setItem('workdeck-lang', 'zh');
  });
  const btn = (name) => page.getByRole('button', { name, exact: true });
  const click = (name) => btn(name).first().click();
  const show = (str) => page.getByText(str, { exact: true }).first().waitFor({ state: 'visible' });
  const dialog = page.locator('#pd-dialog');
  const inspect = async () => page.evaluate(async () => {
    const r = await fetch('/api/personal');
    if (!r.ok) throw Error('Synthetic workspace unavailable');
    return r.json();
  });
  const fit = async () => assert(await page.evaluate(() =>
    [...document.querySelectorAll('#view-today, #pd-content, #pd-dialog[open]')].every(
      (n) => n.scrollWidth <= n.clientWidth + 1,
    )), 'Viewport overflow');
  const sameDesk = async (before) => assert.deepEqual((await inspect()).desk, before, 'Preview changed the desk');
  const noAction = async () => {
    assert.equal(await dialog.getByRole('button', { name: /^(忘记|确认忘记|删除|启用|批准|Forget|Delete|Enable|Approve)/ }).count(), 0);
    await fit();
  };
  const secret = '出门前带雨伞 — SYNTHETIC-PRIVATE-BODY-93F1';
  const waitHeld = async (request) => {
    let deadline;
    try {
      return await Promise.race([request, new Promise((_, reject) => {
        deadline = setTimeout(() => reject(Error('Expected intercepted request was not sent')), 10000);
      })]);
    } finally { clearTimeout(deadline); }
  };
  const noteRow = (text) => page.locator('.pd-inbox-entry').filter({ hasText: text });
  const noteButton = (text, name) => noteRow(text).getByRole('button', { name, exact: true });
  async function capture(text) {
    await page.fill('#inbox-text', text);
    await page.check('#inbox-opc');
    await click('存到收件箱');
    await show(text);
    await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
    return (await inspect()).desk.inbox.notes.find((n) => n.text === text);
  }
  async function label(text, kind, phrase = null, hold = false) {
    await noteButton(text, '核对分类').click();
    await page.selectOption('#inbox-label', kind);
    await page.check('#inbox-learn');
    if (phrase) await page.fill('#inbox-phrase', phrase);
    if (hold) {
      let resumeLabel, labelRequests = 0;
      const admitted = new Promise((resolveLabel) => { resumeLabel = resolveLabel; });
      await page.route('**/api/personal/commands', async (route) => {
        const command = route.request().postDataJSON()?.command;
        if (command?.kind === 'inbox' && command.input.type === 'label') {
          labelRequests++;
          resumeLabel(route);
          return;
        }
        await route.continue();
      });
      await click('保存分类');
      const request = await waitHeld(admitted);
      try {
        assert.equal(request.request().postDataJSON().command.input.phrase, phrase);
        await show('正在处理，请等待当前操作完成后再继续。');
        assert(await dialog.locator('#inbox-phrase').isDisabled());
        assert(await dialog.getByRole('button', { name: '保存分类', exact: true }).isDisabled());
        await dialog.getByRole('button', { name: '保存分类', exact: true }).evaluate((control) => control.click());
        assert.equal(labelRequests, 1);
      } finally { await request.continue(); }
      await page.unroute('**/api/personal/commands');
    } else await click('保存分类');
    await dialog.waitFor({ state: 'hidden' });
    await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
  }

  async function readActual(open, noteId, expectedState, before, roundId = null) {
    await open();
    await show('来源影响 · 只读观察');
    await show('独立最新水位不可核验 · 不允许解析');
    const display = await dialog.innerText();
    assert(display.includes(noteId) && display.includes('所观察的工作区修订 r'));
    assert(display.includes(expectedState), display);
    assert(display.includes('不能据此证明来源当前有效'));
    assert(display.includes('独立备份的物理擦除未经验证'));
    assert(!display.includes(secret), 'Preview must contain no source body');
    if (roundId) {
      const row = dialog.locator('.pd-source-impact-round').filter({ hasText: roundId });
      assert(await row.isVisible());
      assert((await row.innerText()).includes('历史签收记录数：1'));
    }
    await noAction();
    await sameDesk(before);
    return display;
  }

  await page.goto(url + '/#today');
  await page.fill('#auth-setup-email', 'source-impact-ui@example.invalid');
  await page.fill('#auth-setup-name', 'Synthetic Owner');
  await page.fill('#auth-setup-password', randomUUID());
  await page.locator('#auth-setup-form button[type=submit]').click();
  await click('建立自营项目');
  await page.locator('#inbox-opc').waitFor({ state: 'visible' });
  const source = await capture(secret);
  await label(secret, 'remind', '出门前', true);
  assert.equal((await inspect()).desk.inbox.pending?.phrase, '出门前', 'Busy lock discarded an enabled rule proposal');
  const support = '出门前带钥匙 — independent synthetic material';
  await capture(support);
  await label(support, 'remind');
  await click('评审分类规则');
  await click('确认应用');
  await show('撤回最近规则');
  const pendingNote = '合成新规则独立候选文字';
  await capture(pendingNote);
  await label(pendingNote, 'check', '合成新规则');
  await show('放弃候选');

  // A held actual preview must also lock the UI and must not cause a concurrent write.
  let heldResolve;
  const held = new Promise((resolveHeld) => { heldResolve = resolveHeld; });
  await page.route('**/api/personal/source-impact', (route) => heldResolve(route));
  checkingReadOnly = true;
  const beforeHeld = (await inspect()).desk;
  await noteButton(secret, '预览忘记影响').click();
  const request = await waitHeld(held);
  try {
    await show('正在处理，请等待当前操作完成后再继续。');
    assert(await btn('存到收件箱').isDisabled());
    assert(await noteButton(secret, '忘记').isDisabled());
  } finally { await request.continue(); }
  await show('来源影响 · 只读观察');
  const firstView = await dialog.innerText();
  assert(firstView.includes('受影响的启用分类规则：1'));
  assert(firstView.includes('待审分类候选可能受影响'));
  assert(firstView.includes('加载状态：存在记录（未核验最新）'));
  assert(!firstView.includes(secret));
  await noAction();
  await sameDesk(beforeHeld);
  await page.keyboard.press('Escape');
  checkingReadOnly = false;
  await page.unroute('**/api/personal/source-impact');

  // Freeze the note's version in an accounted contract and attest one synthetic delivery.
  await click('准备自营发布核查');
  await click('规划含期望清单的治理回合');
  await page.fill('#round-goal', '冻结合成来源，保留历史签收');
  await page.selectOption('#round-source-note', source.id);
  await click('核对治理契约');
  await click('批准并开始');
  await show('冻结合成来源，保留历史签收');
  await click('用本地规则生成');
  await click('按契约复核');
  await page.fill('#round-verify-note', '仅签收合成草稿，不签收源当前许可');
  await click('核对签收');
  await click('签收此草稿');
  await show('本人已签收');
  await click('结束并复盘');
  await page.fill('#round-lesson', '保留来源版本与验收历史');
  await page.fill('#round-next', '只读观察来源撤回');
  await click('核对结算');
  await click('确认结算');
  await show('只读观察来源撤回');
  const r = (await inspect()).desk.rounds.at(-1);
  const frozen = r.contract.expectation.source_note;
  assert.equal(frozen.entity.id, source.id);

  const historyImpact = async () => {
    await click('回合历史');
    await dialog.locator('.pd-history-record').filter({ hasText: source.id })
      .getByRole('button', { name: '查看来源当前观察', exact: true }).click();
  };
  checkingReadOnly = true;
  const initial = (await inspect()).desk;
  const current = await readActual(historyImpact, source.id,
    '加载中观察到同版本 · 未核实独立最新水位', initial, r.id);
  assert(current.includes('冻结来源修订 r' + frozen.revision));
  await click('返回回合历史');
  assert((await dialog.innerText()).includes('来源引用是批准时的历史版本，不证明当前可解析或授权。'));
  await page.keyboard.press('Escape');
  checkingReadOnly = false;

  await noteButton(secret, '标记处理').click();
  await noteButton(secret, '重新打开').waitFor({ state: 'visible' });
  await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
  const revised = (await inspect()).desk;
  checkingReadOnly = true;
  await readActual(historyImpact, source.id,
    '加载中观察到版本已更新 · 历史版本不可当作现行许可', revised, r.id);
  await page.keyboard.press('Escape');
  checkingReadOnly = false;

  // The existing separate L2 forget flow is the only mutation here.
  await noteButton(secret, '忘记').click();
  await click('确认忘记');
  await noteRow(secret).waitFor({ state: 'detached' });
  await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
  const forgotten = (await inspect()).desk;
  assert(!forgotten.inbox.notes.some((n) => n.id === source.id));
  assert.deepEqual(forgotten.rounds.at(-1), r, 'Forgetting cannot rewrite the historical round');
  assert.equal(forgotten.inbox.rules.length, 0);
  checkingReadOnly = true;
  const withdrawn = await readActual(historyImpact, source.id,
    '加载中观察到已登记忘记 · 不解析正文', forgotten, r.id);
  assert(withdrawn.includes('加载状态：已登记忘记'));
  assert(withdrawn.includes('已登记忘记修订：r'));
  assert(withdrawn.includes('受影响的启用分类规则：0'));
  await page.keyboard.press('Escape');
  checkingReadOnly = false;
  // An unknown ID cannot materialize any metadata; forgotten content cannot be
  // recovered by the earlier intent preview. Test the actual private HTTP routes.
  const negative = await page.evaluate(async (known) => {
    async function post(path, body) {
      const response = await fetch(path, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
      return { status: response.status, text: await response.text() };
    }
    return [
      await post('/api/personal/source-impact', { mode: 'actual', note_id: crypto.randomUUID() }),
      await post('/api/personal/plan-preview', { note_id: known }),
    ];
  }, source.id);
  assert(negative.every((n) => n.status >= 400 && !n.text.includes(secret)));
  await sameDesk(forgotten);

  await stop();
  await start(new URL(url).port);
  await page.reload();
  checkingReadOnly = true;
  await readActual(historyImpact, source.id,
    '加载中观察到已登记忘记 · 不解析正文', forgotten, r.id);
  await page.keyboard.press('Escape');
  await click('治理证据预览');
  await click('查看合成来源撤回示例');
  await show('合成来源撤回示例 · 只读');
  await show('固定合成日志 · 非真实工作区');
  await show('合成受影响引用：3');
  await show('缺日志被拒绝');
  await show('旧日志回滚被拒绝');
  await show('撤回后正文解析被阻断');
  const after = dialog.locator('.pd-evidence-preview').filter({ has: page.getByRole('heading', { name: '合成撤回之后' }) });
  assert.equal(await after.locator('.pd-source-impact-round').count(), 4);
  for (const [title, state] of [
    ['source · r1', '合成状态：已失效'],
    ['summary · r2', '合成状态：依赖不可用'],
    ['delivery · r3', '合成状态：依赖不可用'],
    ['independent · r4', '合成状态：当前版本'],
  ]) {
    const row = after.locator('.pd-source-impact-round').filter({ hasText: title });
    assert((await row.innerText()).includes(state));
  }
  await noAction();
  assert(!(await dialog.innerText()).includes(secret));
  await sameDesk(forgotten);
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1440, height: 900 });
  await click('English');
  await click('History');
  await click('Inspect observed source impact');
  await show('Source impact · Read-only observation');
  await show('Independent latest head unavailable · Resolution blocked');
  assert((await dialog.innerText()).includes('Recorded forgetting observed · No body resolution'));
  await noAction();
  assert(previewRequests.length >= 6);
  assert(previewRequests.every((req) => req.path === '/api/personal/source-impact' &&
    (req.body.mode === 'fixture' ? Object.keys(req.body).join() === 'mode' :
      req.body.mode === 'actual' && req.body.note_id === source.id &&
      Object.keys(req.body).sort().join() === 'mode,note_id')));
  await sameDesk(forgotten);
  assert.deepEqual(errors, []);
  console.log('PASS: old classification phrase preserved during delayed lock, guarded read-only impact, present/rule/possible-candidate metadata, historical version supersession and withdrawal, no content/approval, unknown-id and forgotten-body rejection, synthetic dependency propagation + missing/stale log blocking, restart and ZH/EN viewport.');
} finally {
  await browser.close();
  await stop();
  await rm(dir, { recursive: true, force: true });
}
