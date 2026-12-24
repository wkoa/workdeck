// SPDX-License-Identifier: MIT OR Apache-2.0
// Synthetic owner-local goal declarations and dated observations. No live goals,
// external delivery, real approvals, schedules or execution authority are implied.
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
  headless: true, executablePath: process.env.UI_BROWSER_PATH,
});
const dir = await mkdtemp(join(tmpdir(), 'owner-goals-dates-ui-'));
let child;
async function stop() {
  if (!child || child.exitCode !== null || child.signalCode) return;
  const exit = once(child, 'exit'); child.kill(); await exit;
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
  const errors = [], readRequests = [];
  let readOnly = false;
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('request', (r) => {
    if (readOnly && r.method() !== 'GET' && r.method() !== 'HEAD')
      readRequests.push({ path: new URL(r.url()).pathname, body: r.postDataJSON() });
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
  const done = async () => {
    await dialog.waitFor({ state: 'hidden' });
    await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
  };
  const sameDesk = async (before) => assert.deepEqual((await inspect()).desk, before, 'Preview/decline changed desk');
  const noExecution = async () => {
    assert.equal(await dialog.getByRole('button', { name: /^(立即执行|执行任务|支付|发布|设置提醒|授权执行|Run task|Pay|Publish|Set reminder|Authorize execution)/ }).count(), 0);
    await fit();
  };
  const goalMenu = () => click('本人目标声明');
  const goalRow = (r) => dialog.locator('.pd-goal-record').filter({ hasText: r.spec.key.id + ' · v' + r.spec.key.revision });
  const getGoal = async (id, version = null) => (await inspect()).desk.goals
    .filter((r) => r.spec.key.id === id && (version == null || r.spec.key.revision === version)).at(-1);
  async function goalReview(record) {
    await goalMenu();
    await goalRow(record).getByRole('button', { name: '核对声明版本', exact: true }).click();
    await show('目标链核对 · 只读');
    await show('独立当前性未知 · 未发执行权限');
    const text = await dialog.innerText();
    assert(text.includes(record.spec.purpose) && text.includes(record.spec.key.id));
    await noExecution();
    return text;
  }
  async function propose({ level, purpose, parent, cap, minutes, effects = [], prior = null, validateCap = false }) {
    await goalMenu();
    if (prior) await goalRow(prior).getByRole('button', { name: '登记新版', exact: true }).click();
    else {
      await click('登记目标候选');
      await page.selectOption('#goal-level', level);
    }
    if (parent) await page.selectOption('#goal-parent', parent.spec.key.id + '@' + parent.spec.key.revision);
    await page.fill('#goal-purpose', purpose);
    await page.fill('#goal-criteria', '仅合成内部材料\n不声称真实结果');
    for (const effect of ['internal_read', 'offline_draft', 'deterministic_check']) {
      const control = page.locator('#goal-effect-' + effect);
      if (effects.includes(effect)) await control.check();
      else if (!(await control.isDisabled())) await control.uncheck();
    }
    if (validateCap) {
      await page.fill('#goal-starts', String(parent.spec.boundary.max_starts + 1));
      assert(!(await page.locator('#goal-starts').evaluate((n) => n.checkValidity())));
    }
    await page.fill('#goal-starts', String(cap));
    await page.fill('#goal-minutes', String(minutes));
    await fit();
    await click('保存候选 · 不批准');
    await done();
    const records = (await inspect()).desk.goals;
    const r = records.at(-1);
    assert.equal(r.spec.purpose, purpose);
    assert.equal(r.confirmed_revision, null);
    assert.equal(r.withdrawn_revision, null);
    assert.equal(r.spec.boundary.max_starts, cap);
    if (parent) assert.deepEqual(r.spec.parent, parent.spec.key);
    if (prior) {
      assert.equal(r.spec.key.id, prior.spec.key.id);
      assert.equal(r.spec.key.revision, prior.spec.key.revision + 1);
    }
    return r;
  }
  async function approveGoal(record, accept = true) {
    const before = (await inspect()).desk;
    readOnly = true;
    assert((await goalReview(record)).includes('已登记候选 · 待本人批准'));
    await sameDesk(before);
    readOnly = false;
    await click('申请本人批准记录');
    await show('核对声明并确认本人决定');
    const summary = await dialog.innerText();
    assert(summary.includes(record.spec.purpose) && summary.includes('不发执行'));
    if (record.spec.parent) assert(summary.includes(record.spec.parent.id));
    await fit();
    await click(accept ? '登记本人批准' : '暂不授权');
    await done();
    if (!accept) await sameDesk(before);
    const r = await getGoal(record.spec.key.id, record.spec.key.revision);
    assert.equal(r.confirmed_revision != null, accept);
    return r;
  }

  await page.goto(url + '/#today');
  await page.fill('#auth-setup-email', 'owner-goals-dates-ui@example.invalid');
  await page.fill('#auth-setup-name', 'Synthetic Owner');
  await page.fill('#auth-setup-password', randomUUID());
  await page.locator('#auth-setup-form button[type=submit]').click();
  await click('建立自营项目');
  await page.locator('#inbox-opc').waitFor({ state: 'visible' });

  const empty = (await inspect()).desk;
  assert.equal((empty.goals || []).length, 0);
  await goalMenu();
  readOnly = true;
  await click('核对未建模状态');
  await show('尚未登记目标 · 未建模');
  await noExecution();
  await sameDesk(empty);
  await click('返回目标声明');
  readOnly = false;
  await click('登记目标候选');
  await page.selectOption('#goal-level', 'g1');
  assert(await btn('保存候选 · 不批准').isDisabled());
  await show('暂无符合连续层级的加载父版本。先登记并确认父层声明。');
  await page.keyboard.press('Escape');

  let g0 = await propose({ level: 'g0', purpose: '合成价值 A', cap: 5, minutes: 60,
    effects: ['internal_read', 'offline_draft', 'deterministic_check'] });
  await approveGoal(g0, false);
  g0 = await approveGoal(g0);
  let g1 = await propose({ level: 'g1', purpose: '合成使命 B', parent: g0, cap: 4, minutes: 50,
    effects: ['internal_read', 'deterministic_check'], validateCap: true });
  g1 = await approveGoal(g1);
  let g2 = await propose({ level: 'g2', purpose: '合成战略 C', parent: g1, cap: 3, minutes: 40,
    effects: ['deterministic_check'] });
  g2 = await approveGoal(g2);
  let g3 = await propose({ level: 'g3', purpose: '合成阶段 D', parent: g2, cap: 2, minutes: 30,
    effects: ['deterministic_check'] });
  g3 = await approveGoal(g3);
  assert.deepEqual(g3.confirmed_ancestors, [g0.spec.key, g1.spec.key, g2.spec.key]);
  const full = (await inspect()).desk;
  readOnly = true;
  const chain = await goalReview(g3);
  assert(chain.includes('已登记本人批准 · 当前性未知'));
  assert(chain.includes('此候选为本人登记，不宣称是模型真实提议'));
  assert(chain.includes('G4/G5'));
  await sameDesk(full);
  readOnly = false;
  await page.keyboard.press('Escape');

  // The new parent version invalidates the local observation of its old descendants,
  // while all historical decisions remain visible and only explicit owner actions
  // are accepted in this synthetic workspace.
  const freshRoot = await propose({ level: 'g0', purpose: '合成价值新版 A2', prior: g0,
    cap: 3, minutes: 45, effects: ['deterministic_check'] });
  const revised = (await inspect()).desk;
  readOnly = true;
  assert((await goalReview(g0)).includes('加载中已有更新版本 · 历史记录'));
  await page.keyboard.press('Escape');
  assert((await goalReview(g3)).includes('加载祖先版本不再匹配 · 不可视为批准链'));
  assert.equal(await btn('申请本人批准记录').count(), 0);
  await sameDesk(revised);
  readOnly = false;
  await click('撤回指定版本');
  await click('暂不授权');
  await done();
  await sameDesk(revised);
  await goalReview(g3);
  await click('撤回指定版本');
  await click('登记本人撤回');
  await done();
  const withdrawn = await getGoal(g3.spec.key.id, 1);
  assert(withdrawn.withdrawn_revision != null && withdrawn.confirmed_revision === g3.confirmed_revision);
  readOnly = true;
  assert((await goalReview(withdrawn)).includes('已登记此版本撤回'));
  await page.keyboard.press('Escape');
  readOnly = false;
  assert.equal((await getGoal(freshRoot.spec.key.id, 2)).confirmed_revision, null);

  // The goal chain is separate from all run authority. Real product entrypoints
  // below create explicitly approved synthetic accounted rounds, not goal grants.
  async function task(title) {
    await click('新委派');
    await page.fill('#pd-artifact', title);
    await page.fill('#pd-goal', '固定合成内部核对');
    await page.fill('#pd-bounds', '仅本地草稿');
    await page.fill('#pd-criteria', '逐项保留原始来源');
    await page.fill('#pd-bulk', '独立合成材料：' + title);
    await click('加入材料');
    await click('保存并核对计划');
    await show(title);
    await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
    const d = (await inspect()).desk;
    return d.projects.find((p) => p.id === d.inbox.opc).tasks.at(-1);
  }
  async function openRound(goal, tasks, deadline, invalidFirst = false) {
    await click('规划含期望清单的治理回合');
    await page.fill('#round-goal', goal);
    for (const c of await dialog.locator('input[type=checkbox]').all()) await c.uncheck();
    for (const t of tasks) await page.check('#round-' + t.id);
    if (invalidFirst) {
      const before = (await inspect()).desk;
      for (const invalid of ['2099-01-01', '2099-01-01T00:00:00-00:00',
        '2099-01-01T00:00:00.1234567890Z', '2099-02-30T00:00:00Z']) {
        await page.fill('#round-deadline', invalid);
        await click('核对治理契约');
        await show('请明确填写 RFC3339 时刻及 Z 或数字时差（如 +08:00）。不能只填日期或本地时间。');
        await sameDesk(before);
      }
    }
    if (deadline) await page.fill('#round-deadline', deadline);
    await click('核对治理契约');
    await show('确认冻结治理契约');
    assert((await dialog.innerText()).includes('不设置提醒或日程'));
    await click('批准并开始');
    await done();
    await show(goal);
    return (await inspect()).desk.rounds.at(-1);
  }
  async function attest(t) {
    await page.locator('.pd-round-work').getByRole('button', { name: t.brief.title, exact: true }).click();
    await click('用本地规则生成');
    await click('按契约复核');
    await page.fill('#round-verify-note', '仅核对合成内部草稿');
    await click('核对签收');
    await click('签收此草稿');
    await done();
    await show('本人已签收');
  }
  async function closeRound(next) {
    await click('结束并复盘');
    await page.fill('#round-lesson', '合成观察，无现实交付结论');
    await page.fill('#round-next', next);
    await click('核对结算');
    await click('确认结算');
    await done();
    await show(next);
    const d = (await inspect()).desk;
    return d.rounds.at(-1);
  }
  const onTime = await task('内部及时签收样本');
  const none = await task('内部缺证样本');
  const omitted = await task('未选观察样本');
  await openRound('未来明确合成截止', [onTime, none], '2099-01-01T12:00:00+08:00', true);
  await attest(onTime);
  const first = await closeRound('固定未来观察');
  assert.equal(first.contract.expectation.deadline, '2099-01-01T04:00:00Z');
  const lateTask = await task('内部较晚签收样本');
  await openRound('较早合成截止', [lateTask], '2000-01-01T12:00:00Z');
  await attest(lateTask);
  const late = await closeRound('固定较晚观察');
  const noTask = await task('无截止样本');
  await openRound('无日期合成回合', [noTask], null);
  const no = await closeRound('固定无期观察');
  assert.equal(no.contract.expectation.deadline ?? null, null);

  const saved = (await inspect()).desk;
  const atRevision = (rev) => saved.events.find((e) => e.revision === rev).at;
  async function historyDate(r, asOf, invalidFirst = false) {
    await click('回合历史');
    await dialog.locator('.pd-history-record').filter({ hasText: r.goal })
      .getByRole('button', { name: '核对日期观察', exact: true }).click();
    if (invalidFirst) {
      for (const invalid of ['2099-01-01', '2099-01-01T00:00:00-00:00', '2099-01-01T00:00:60Z']) {
        await page.fill('#dated-as-of', invalid);
        await click('只读观察');
        await show('请明确填写 RFC3339 时刻及 Z 或数字时差（如 +08:00）。不能只填日期或本地时间。');
      }
    }
    await page.fill('#dated-as-of', asOf);
    await click('只读观察');
    await show('日期观察 · 只读');
    await show('仅加载记录 · 非独立当前证据');
    await noExecution();
    await sameDesk(saved);
    return dialog.innerText();
  }
  const item = (name) => dialog.locator('.pd-dated-item').filter({ hasText: name });
  readOnly = true;
  let dateText = await historyDate(first, atRevision(first.closed.revision), true);
  assert((await item(onTime.brief.title).innerText()).includes('登记内部签收事件在截止内'));
  assert((await item(none.brief.title).innerText()).includes('尚未到期'));
  assert.equal(await item(omitted.brief.title).count(), 0);
  assert(dateText.includes('2099-01-01T04:00:00Z'));
  const attestedRun = first.contract.attestations[0].run_id;
  const pendingAt = saved.events.find((event) => event.action === 'personal.run.start' && event.target === attestedRun).at;
  await click('更改观察时刻');
  await page.fill('#dated-as-of', pendingAt);
  await click('只读观察');
  await show('日期观察 · 只读');
  const pendingText = await item(onTime.brief.title).innerText();
  assert(pendingText.includes('记录待核验') && pendingText.includes('签收证据数：0'), pendingText);
  await sameDesk(saved); // Later internal attestation must not backdate this observation.
  await click('更改观察时刻');
  await page.fill('#dated-as-of', '2099-01-01T12:00:00+08:00');
  await click('只读观察');
  await show('日期观察 · 只读');
  assert((await item(none.brief.title).innerText()).includes('到期缺内部签收证据 · 不等于外部未完成'));
  assert((await dialog.innerText()).includes('观察相对截止：正好截止'));
  assert((await dialog.innerText()).includes('观察晚于加载中的最后记录'));
  await page.keyboard.press('Escape');

  dateText = await historyDate(first, '2000-01-01T00:00:00Z');
  assert(dateText.includes('观察早于批准'));
  assert.equal(await dialog.locator('.pd-dated-item').count(), 0);
  await page.keyboard.press('Escape');
  dateText = await historyDate(late, atRevision(late.closed.revision));
  assert((await item(lateTask.brief.title).innerText()).includes('登记内部签收事件晚于截止'));
  assert(dateText.includes('截止后登记证据数（不证明实际迟交）：1'));
  await page.keyboard.press('Escape');
  await historyDate(no, atRevision(no.closed.revision));
  assert((await item(noTask.brief.title).innerText()).includes('未登记日期截止'));
  await page.keyboard.press('Escape');
  await sameDesk(saved);
  readOnly = false;

  // For an invalid direct API observation no client can invent a date.
  const negative = await page.evaluate(async ({ id }) => {
    const r = await fetch('/api/personal/dated-preview', { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ round_id: id, as_of: '2099-01-01' }) });
    return { status: r.status, body: await r.json() };
  }, { id: first.id });
  assert(negative.status >= 400 || (negative.body.read_only && negative.body.as_of_utc == null));
  await sameDesk(saved);

  await stop();
  await start(new URL(url).port);
  await page.reload();
  readOnly = true;
  await goalReview(withdrawn);
  await show('已登记此版本撤回');
  await page.keyboard.press('Escape');
  dateText = await historyDate(first, '2099-01-01T04:00:00Z');
  assert(dateText.includes('到期缺内部签收证据'));
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1440, height: 900 });
  await click('English');
  await click('Owner goal declarations');
  await goalRow(withdrawn).getByRole('button', { name: 'Review declaration version', exact: true }).click();
  await show('Independent currentness unknown · No execution authorization');
  await show('Withdrawal of this version recorded');
  await noExecution();
  await sameDesk(saved);
  await page.keyboard.press('Escape');
  await click('History');
  await dialog.locator('.pd-history-record').filter({ hasText: first.goal })
    .getByRole('button', { name: 'Inspect dated observation', exact: true }).click();
  await page.fill('#dated-as-of', '2099-01-01T04:00:00Z');
  await click('Observe read-only');
  await show('Loaded records only · Not independent current evidence');
  assert((await item(none.brief.title).innerText()).includes('Due without internal attestation · Not proof of external non-completion'));
  await noExecution();
  await sameDesk(saved);
  assert(readRequests.length >= 10 && readRequests.every((req) =>
    (req.path === '/api/personal/goal-review' && ['', 'id,version'].includes(Object.keys(req.body).sort().join(','))) ||
    (req.path === '/api/personal/dated-preview' && Object.keys(req.body).sort().join(',') === 'as_of,round_id')
  ), JSON.stringify(readRequests));
  assert.deepEqual(errors, []);
  console.log('PASS: unmodeled G0–G3 owner declarations, parent caps/exact versions, explicit approval/decline/withdrawal, stale ancestry, date offset/invalid/at/not-yet-due/late/no-date/historical pending, selected-only internal observations, read-only and restart ZH/EN viewport.');
} finally {
  await browser.close();
  await stop();
  await rm(dir, { recursive: true, force: true });
}
