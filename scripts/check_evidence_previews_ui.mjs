// SPDX-License-Identifier: MIT OR Apache-2.0
// Synthetic private workspace E2E: no real approvals, provider calls, billing or policy changes.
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
const dir = await mkdtemp(join(tmpdir(), 'evidence-previews-ui-'));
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
  let checkingReadOnly = false;
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('request', (req) => {
    if (checkingReadOnly && req.method() !== 'GET' && req.method() !== 'HEAD')
      previewRequests.push({ path: new URL(req.url()).pathname, method: req.method(), body: req.postDataJSON() });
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
    const res = await fetch('/api/personal');
    if (!res.ok) throw Error('Private desk unavailable');
    return res.json();
  });
  const fit = async () => assert(await page.evaluate(() =>
    [...document.querySelectorAll('#view-today, #pd-content, #pd-dialog[open]')].every(
      (n) => n.scrollWidth <= n.clientWidth + 1,
    )), 'Viewport overflow');
  const compareMenu = () => click('治理证据预览');
  const back = () => click('返回治理证据预览');
  const closePreview = () => page.keyboard.press('Escape');
  const sameDesk = async (before) => assert.deepEqual((await inspect()).desk, before, 'Read-only preview changed desk');
  const noApproval = async () => {
    assert.equal(await dialog.getByRole('button', { name: /(启用|批准|缴费|Enable|Approve|Pay)/ }).count(), 0);
    await fit();
  };
  const compare = async (before, after) => {
    await page.selectOption('#evidence-before', before.id);
    await page.selectOption('#evidence-after', after.id);
    await click('只读比较');
    await show('可比观察 · 只读');
    await noApproval();
    return dialog.innerText();
  };
  const fixture = async () => {
    await click('查看合成回放示例');
    await show('改进预览 · 只读');
    await show('仅可进入本人审查');
    await show('治理漂移负例');
    await show('已拒绝');
    const text = await dialog.innerText();
    assert(text.includes('合成示例 · 不是实际业务证据'));
    assert(text.includes('独立留样'));
    assert(text.includes('通过检查数：4 → 6 / 6'), text);
    assert(text.includes('固定合成基线') && text.includes('量表及评估修订：v1 · r1') &&
      text.includes('冻结样本集修订 r1') && text.includes('有限候选变更：澄清顺序'));
    assert(text.includes('冻结治理契约发生漂移'));
    assert(text.includes('预览不启用规则'));
    await noApproval();
  };

  async function governed({ name, source, actual, retry = false, planned = '30', settle = true }) {
    await click('新委派');
    await page.fill('#pd-artifact', name);
    await page.fill('#pd-goal', '固定合成验证目标');
    await page.fill('#pd-bounds', '本地草稿、禁止对外发布');
    await page.fill('#pd-criteria', '准确保留来源及验收范围');
    await page.fill('#pd-bulk', source);
    await click('加入材料');
    await page.selectOption('#pd-src-1-state', 'passed');
    await page.fill('#pd-src-1-evidence', '合成证据 · ' + source);
    await click('保存并核对计划');
    await show(name);
    const d = (await inspect()).desk;
    const t = d.projects.find((x) => x.id === d.inbox.opc).tasks.at(-1);
    await click('规划受治理回合');
    await page.fill('#round-goal', '固定合成观察目标');
    await page.fill('#round-runs', '3');
    await page.fill('#round-minutes', planned);
    // Clear any previous carried tasks and scope exactly one synthetic delivery.
    for (const box of await dialog.locator('input[type=checkbox]').all()) await box.uncheck();
    await page.check('#round-' + t.id);
    await click('核对治理契约');
    await click('批准并开始');
    await dialog.waitFor({ state: 'hidden' });
    await show('固定合成观察目标');
    if (settle) {
      await click('用本地规则生成');
      if (retry) {
        await click('退回修改');
        await page.fill('#pd-reason', '合成重做');
        await click('退回待执行');
        await click('生成下一稿');
      }
      await show('可由本人复核 · 尚未签收');
      await click('按契约复核');
      await page.fill('#round-verify-note', '合成测试仅核对冻结来源');
      await click('核对签收');
      await click('签收此草稿');
      await page.locator('#pd-dialog').waitFor({ state: 'hidden' });
      await show('本人已签收');
    }
    await click('结束并复盘');
    if (actual !== null) await page.fill('#round-actual', String(actual));
    await page.fill('#round-lesson', '合成 E2E 观察值，不用于商业证明');
    await page.fill('#round-next', '下一条独立合成记录');
    await click('核对结算');
    await click('确认结算');
    await dialog.waitFor({ state: 'hidden' });
    await show('下一条独立合成记录');
    return (await inspect()).desk.rounds.at(-1);
  }

  await page.goto(url + '/#today');
  await page.fill('#auth-setup-email', 'paired-evidence-ui@example.invalid');
  await page.fill('#auth-setup-name', 'Synthetic Owner');
  await page.fill('#auth-setup-password', randomUUID());
  await page.locator('#auth-setup-form button[type=submit]').click();
  await compareMenu();
  await show('至少需要两轮不同的已结算治理回合；目前样本不足。');
  checkingReadOnly = true;
  const empty = (await inspect()).desk;
  await fixture();
  await sameDesk(empty);
  checkingReadOnly = false;
  await closePreview();

  // Reproduce the independently reported live UX race under a held command:
  // keep user text, visibly disable competing controls, and never queue
  // an unapproved capture behind project creation.
  const scratchText = '合成并发等待 · 保留未提交文字';
  await page.fill('#inbox-text', scratchText);
  let heldResolve, capturedRequests = 0;
  const held = new Promise((resolveHeld) => { heldResolve = resolveHeld; });
  await page.route('**/api/personal/commands', async (route) => {
    const command = route.request().postDataJSON()?.command;
    if (command?.kind === 'inbox' && command.input.type === 'open_opc') {
      heldResolve(route);
      return; // Continue only after observing disabled controls.
    }
    if (command?.kind === 'inbox' && command.input.type === 'capture') capturedRequests++;
    await route.continue();
  });
  await click('建立自营项目');
  const openRequest = await held;
  try {
    await show('正在处理，请等待当前操作完成后再继续。');
    assert(await btn('存到收件箱').isDisabled());
    assert(await page.locator('#inbox-text').isDisabled());
    assert(await btn('新委派').isDisabled());
    await btn('存到收件箱').evaluate((control) => control.click());
    assert.equal(capturedRequests, 0);
    assert.equal(await page.locator('#inbox-text').inputValue(), scratchText);
  } finally {
    await openRequest.continue();
  }
  await page.locator('#inbox-opc').waitFor({ state: 'visible' });
  await page.locator('#pd-busy-status').waitFor({ state: 'hidden' });
  assert.equal(await page.locator('#inbox-text').inputValue(), scratchText);
  assert(!(await btn('存到收件箱').isDisabled()));
  assert.equal(capturedRequests, 0);
  await click('存到收件箱');
  await show(scratchText);
  assert.equal(capturedRequests, 1);
  await page.unroute('**/api/personal/commands');
  const first = await governed({ name: '合成记录 A', source: '独立合成材料 A', actual: 20, retry: true });
  const second = await governed({ name: '合成记录 B', source: '独立合成材料 B', actual: 15 });
  const zero = await governed({ name: '合成记录 C', source: '独立合成材料 C', actual: 0 });
  const unknown = await governed({ name: '合成记录 D', source: '独立合成材料 D', actual: null });
  const mismatch = await governed({ name: '合成记录 E', source: '独立合成材料 E', actual: 7, planned: '31' });
  const repeat = await governed({ name: '合成记录 F', source: '独立合成材料 A', actual: 6 });
  const pending = await governed({ name: '合成记录 G', source: '独立合成材料 G', actual: null, settle: false });

  const saved = (await inspect()).desk;
  checkingReadOnly = true;
  await compareMenu();
  let result = await compare(first, second);
  assert(result.includes('当前空间登记记录 · 不是外部业务证据'));
  assert(result.includes('前值减后值：1 次'), result);
  assert(result.includes('前值减后值：5 分钟'));
  assert(result.includes('本人填报') && result.includes('货币成本：未知（未计量）'));
  assert(result.includes('不是可归因节省或账单'));
  await sameDesk(saved);
  await back();
  result = await compare(first, zero);
  assert(result.includes('前值 / 后值：20 / 0 分钟') && result.includes('前值减后值：20 分钟'));
  await back();
  result = await compare(first, unknown);
  assert(result.includes('实际分钟（本人填报）：未知'));
  assert(result.includes('未记录数值'));
  assert(result.includes('前值减后值：1 次'), result);
  assert(!result.includes('前值减后值：20 分钟'));
  await back();
  for (const [a, b, reason] of [
    [first, first, '同一回合不能成对比较'],
    [second, first, '后一轮的结算修订必须晚于前一轮'],
    [first, mismatch, '比较边界、量表或条件不一致'],
    [first, repeat, '素材并非不同的独立交付'],
    [first, pending, '两轮均需分别签收一个独立交付'],
  ]) {
    result = await compare(a, b);
    assert(result.includes('本次范围不可比较') && result.includes(reason), reason);
    assert(!result.includes('前值减后值：'), 'Blocked comparison must not show a difference');
    await back();
  }
  await page.selectOption('#evidence-actual', first.id);
  await click('查看实际证据缺口');
  await show('证据不足');
  await show('未批准独立冻结回放数据及留样');
  await show('未批准允许的候选变更');
  await show('需要独立的后续本人决定');
  await noApproval();
  await back();
  await fixture();
  await closePreview();
  await sameDesk(saved);
  checkingReadOnly = false;

  await stop();
  await start(new URL(url).port);
  await page.reload();
  await compareMenu();
  checkingReadOnly = true;
  result = await compare(first, second);
  assert(result.includes('前值减后值：5 分钟'));
  await back();
  await fixture();
  await closePreview();
  await sameDesk(saved);
  await page.setViewportSize({ width: 1440, height: 900 });
  await click('English');
  await click('Evidence previews');
  await page.selectOption('#evidence-actual', first.id);
  await click('Inspect actual evidence gaps');
  await show('Insufficient evidence');
  assert((await dialog.innerText()).includes('Independent frozen replay data and holdouts not approved'));
  await noApproval();
  assert(previewRequests.length >= 12);
  assert(previewRequests.every((r) => {
    const keys = Object.keys(r.body).sort().join(',');
    return r.method === 'POST' &&
      ((r.path === '/api/personal/compare-rounds' && keys === 'after_id,before_id') ||
      (r.path === '/api/personal/improvement-preview' &&
        ((r.body.mode === 'fixture' && keys === 'mode') ||
         (r.body.mode === 'actual' && keys === 'mode,round_id'))));
  }), JSON.stringify(previewRequests));
  await sameDesk(saved);
  assert.deepEqual(errors, []);
  console.log('PASS: delayed command visible lock and explicit capture, empty/fixture/actual gaps, paired starts + reported minutes, zero vs unknown, duplicate/reverse/frame/material/unattested rejections, no mutation or executable action, drift rejection, restart, ZH/EN and viewport.');
} finally {
  await browser.close();
  await stop();
  await rm(dir, { recursive: true, force: true });
}
