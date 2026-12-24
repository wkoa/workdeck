// SPDX-License-Identifier: MIT OR Apache-2.0
// Synthetic local-only user entrypoint test; no real approvals, customers or publication.
// WORKDECK_BIN=<built server> [UI_BROWSER_PATH=...] node scripts/check_goal_expectations_ui.mjs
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
const dir = await mkdtemp(join(tmpdir(), 'goal-expectations-ui-'));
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
    throw Error('Private test server did not start');
  } finally { clearTimeout(deadline); }
}

try {
  const url = await start();
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    locale: 'zh-CN',
    colorScheme: 'dark',
  });
  const errors = [], previewRequests = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('request', (r) => {
    if (r.url().endsWith('/api/personal/plan-preview')) {
      previewRequests.push({ method: r.method(), data: r.postDataJSON() });
    }
  });
  page.setDefaultTimeout(9000);
  await page.addInitScript(() => {
    if (!localStorage.getItem('workdeck-lang')) localStorage.setItem('workdeck-lang', 'zh');
  });
  const btn = (name) => page.getByRole('button', { name, exact: true });
  const click = (name) => btn(name).first().click();
  const show = (text) => page.getByText(text, { exact: true }).first().waitFor({ state: 'visible' });
  const dialog = page.locator('#pd-dialog');
  const inspect = async () =>
    page.evaluate(async () => {
      const res = await fetch('/api/personal');
      if (!res.ok) throw Error('Private desk unavailable');
      return res.json();
    });
  const fit = async () => assert(await page.evaluate(() =>
    [...document.querySelectorAll('#view-today, #pd-content, #pd-dialog[open]')].every(
      (n) => n.scrollWidth <= n.clientWidth + 1,
    )), 'Viewport overflow');
  const capture = async (text, scoped = false) => {
    await page.fill('#inbox-text', text);
    if (scoped) await page.check('#inbox-opc');
    await click('存到收件箱');
    await show(text);
    return (await inspect()).desk.inbox.notes.find((n) => n.text === text);
  };
  const preview = async (note) => {
    const before = await inspect();
    await page.locator('.pd-inbox-entry').filter({ hasText: note.text })
      .getByRole('button', { name: '查看意图预览', exact: true }).click();
    await show('只读意图预览');
    assert((await dialog.innerText()).includes('未批准 · 无执行'));
    await dialog.getByText('来源与可见范围', { exact: true }).click();
    assert((await dialog.innerText()).includes(note.id));
    assert.deepEqual((await inspect()).desk, before.desk, 'Planning preview must not mutate the desk');
    await fit();
    return dialog.innerText();
  };
  const add = async (title) => {
    await click('新委派');
    await page.fill('#pd-artifact', title);
    await page.fill('#pd-goal', '仅供本地试验');
    await page.fill('#pd-bounds', '禁止外发');
    await page.fill('#pd-criteria', '原样保留待核来源');
    await page.fill('#pd-bulk', '独立合成材料');
    await click('加入材料');
    await click('保存并核对计划');
    await show(title);
  };
  const choose = async (task) => {
    await page.locator('.pd-round-work').getByRole('button', { name: task.brief.title, exact: true }).click();
  };
  const close = async (next) => {
    await click('结束并复盘');
    await page.fill('#round-lesson', '保存实际选择与未决项；仅合成试验');
    await page.fill('#round-next', next);
    await click('核对结算');
    await click('确认结算');
    await show(next);
  };

  await page.goto(url + '/#today');
  await page.fill('#auth-setup-email', 'expectations-ui@example.invalid');
  await page.fill('#auth-setup-name', 'Synthetic Owner');
  await page.fill('#auth-setup-password', randomUUID());
  await page.locator('#auth-setup-form button[type=submit]').click();
  await click('建立自营项目');
  await page.locator('#inbox-opc').waitFor({ state: 'visible' });
  const personal = await capture('提醒我核对私有版本');
  const personalPreview = await preview(personal);
  assert(personalPreview.includes('父项目 · 无已登记引用'));
  assert(personalPreview.includes('待本人明确') && personalPreview.includes('不会改变分类'));
  assert(personalPreview.includes('未明确优先意图'));
  for (const field of ['意图类别', '时间', '对象', '验收标准', '授权范围'])
    assert(personalPreview.includes(field), 'Unresolved field: ' + field);
  await page.keyboard.press('Escape');
  const scoped = await capture('提醒我核对自营传感器功耗', true);
  const scopedPreview = await preview(scoped);
  assert(scopedPreview.includes(scoped.project_id));
  assert(scopedPreview.includes('待本人明确'));
  assert(scopedPreview.includes('上级战略目标未建模'));
  await page.keyboard.press('Escape');
  assert.deepEqual(previewRequests, [
    { method: 'POST', data: { note_id: personal.id } },
    { method: 'POST', data: { note_id: scoped.id } },
  ]);

  await click('准备自营发布核查');
  await add('第二项 · 保留待决');
  await add('第三项 · 取消');
  await add('第四项 · 未选');
  await add('第五项 · 已有普通草稿');
  await click('用本地规则生成');
  await show('退回修改');
  await add('第六项 · 未选取消');
  const own = (await inspect()).desk.projects.find((p) => p.id === scoped.project_id);
  assert.equal(own.tasks.length, 6);
  const [first, second, third, fourth, ordinary, outsideCancelled] = own.tasks;

  async function plan(approve) {
    await click('规划含期望清单的治理回合');
    await page.fill('#round-goal', '选择前三项，观察全部六项');
    await page.fill('#round-runs', '1');
    const options = await page.locator('#round-source-note option').evaluateAll((els) => els.map((n) => n.value));
    assert(options.includes('') && options.includes(scoped.id) && !options.includes(personal.id));
    await page.selectOption('#round-source-note', scoped.id);
    for (const t of [first, second, third]) await page.check('#round-' + t.id);
    await page.uncheck('#round-' + fourth.id);
    const omitted = dialog.locator('.pd-expectation-list .pd-split').filter({ hasText: fourth.brief.title });
    assert((await omitted.innerText()).includes('未列入本轮'));
    await fit();
    await click('核对治理契约');
    await show('确认冻结治理契约');
    assert((await dialog.innerText()).includes(scoped.id));
    assert((await dialog.innerText()).includes(fourth.brief.title));
    await fit();
    await click(approve ? '批准并开始' : '暂不授权');
    await dialog.waitFor({ state: 'hidden' });
  }
  const original = (await inspect()).desk;
  await plan(false);
  assert.deepEqual((await inspect()).desk, original, 'Declining cannot create an expectation ledger');
  await plan(true);
  await show('独立期望清单');
  await page.getByText('目标来源与父项目', { exact: true }).click();
  assert((await page.locator('.pd-expectations').innerText()).includes(scoped.id));
  const status = async (t, label) => {
    await page.locator('.pd-expectations .pd-expectation-list .pd-split')
      .filter({ hasText: t.brief.title }).getByText(label, { exact: true }).waitFor();
  };
  await status(first, '未签收');
  await status(fourth, '未列入本轮');
  await add('第七项 · 批准后登记');
  await show('批准后新登记 · 不属于原清单：1');
  await page.getByText('批准后新登记 · 不属于原清单：1', { exact: true }).click();
  assert((await page.locator('.pd-expectations').innerText()).includes('第七项 · 批准后登记'));
  await choose(first);
  await click('用本地规则生成');
  await show('可由本人复核 · 尚未签收');
  await status(first, '未签收');
  await click('按契约复核');
  await page.fill('#round-verify-note', '仅对合成草稿的冻结清单进行复核');
  await click('核对签收');
  await click('签收此草稿');
  await status(first, '本人已签收');
  await choose(third);
  await click('取消委派');
  await click('停止委派');
  await status(third, '观察期内取消');
  await status(second, '未签收');
  await status(fourth, '未列入本轮');
  await page.selectOption('#pd-task', ordinary.id);
  await click('验收草稿');
  await page.check('#pd-check');
  await click('确认验收');
  await status(ordinary, '未列入本轮');
  await status(ordinary, '普通签收 · 非治理交付');
  await page.selectOption('#pd-task', outsideCancelled.id);
  await click('取消委派');
  await click('停止委派');
  await status(outsideCancelled, '观察期内取消');
  await status(outsideCancelled, '未列入本轮');
  await close('历史范围固定');
  const firstRound = (await inspect()).desk.rounds[0];
  const before = (await inspect()).expectations[firstRound.id];
  assert.equal(before.cutoff_revision, firstRound.closed.revision);
  assert.deepEqual(Object.fromEntries(before.items.map((e) => [e.task_id, e.status])), {
    [first.id]: 'attested', [second.id]: 'pending', [third.id]: 'cancelled', [fourth.id]: 'omitted',
    [ordinary.id]: 'omitted', [outsideCancelled.id]: 'cancelled',
  });
  assert.equal(before.items.find((e) => e.task_id === ordinary.id).ordinary_acceptance, true);
  assert.equal(before.items.find((e) => e.task_id === outsideCancelled.id).selected, false);
  const late = (await inspect()).desk.projects.find((p) => p.id === own.id)
    .tasks.find((t) => t.brief.title === '第七项 · 批准后登记');
  assert.deepEqual(before.outside_frozen_scope.map((e) => e.task_id), [late.id]);
  await add('第八项 · 结算后登记');
  assert.deepEqual((await inspect()).expectations[firstRound.id], before);
  // An omitted assignment can later finish in a separate legacy round. The original
  // expectation snapshot must remain omitted, not be retroactively rewritten.
  await click('规划回合');
  await page.check('#round-' + fourth.id);
  await click('开始本轮');
  await choose(fourth);
  await click('用本地规则生成');
  await click('验收草稿');
  await page.check('#pd-check');
  await click('确认验收');
  await close('保持首轮截止修订');
  assert.deepEqual((await inspect()).expectations[firstRound.id], before);
  await page.locator('.pd-inbox-entry').filter({ hasText: scoped.text })
    .getByRole('button', { name: '忘记', exact: true }).click();
  await click('确认忘记');
  assert(!(await inspect()).desk.inbox.notes.some((n) => n.id === scoped.id));
  await stop();
  await start(new URL(url).port);
  await page.reload();
  await click('回合历史');
  const history = await dialog.innerText();
  assert(history.includes('独立期望清单') && history.includes(scoped.id));
  assert(history.includes('未列入本轮 · ' + fourth.brief.title));
  assert(history.includes('结算截止修订 r' + before.cutoff_revision));
  assert(history.includes('批准后新登记，不属于原清单：1'));
  assert(history.includes(late.id));
  assert(!history.includes(scoped.text), 'History must not retain the note text');
  await fit();
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1440, height: 900 });
  await click('English');
  await click('History');
  assert((await dialog.innerText()).includes('Independent expectation list'));
  await fit();
  assert.deepEqual(errors, []);
  console.log('PASS: read-only source/reference preview, private/OPC scope, plan decline, all expected/selected rows, attestation/pending/cancelled/omitted including independent selection and ordinary acceptance, post-approval registrations and historic cutoff unaffected by later acceptance or new assignments, note forgetting, restart, ZH/EN and viewport.');
} finally {
  await browser.close();
  await stop();
  await rm(dir, { recursive: true, force: true });
}
