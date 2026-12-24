// SPDX-License-Identifier: MIT OR Apache-2.0
// Exercise the actual owner UI and local server with synthetic data only.
// WORKDECK_BIN=<built workdeck-server> [UI_BROWSER_PATH=...] node scripts/check_governed_ui.mjs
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
const program = process.env.WORKDECK_BIN || resolve(process.env.CARGO_TARGET_DIR || join(root, 'target'), 'debug', 'workdeck-server');
const playwright = createRequire(import.meta.url)('playwright');
const browser = await playwright[process.env.UI_ENGINE || 'chromium'].launch({headless: true, executablePath: process.env.UI_BROWSER_PATH});
const dir = await mkdtemp(join(tmpdir(), 'governed-ui-'));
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
    env: {...process.env, WORKDECK_CODEX_EXECUTABLE: '', WORKDECK_CODEX_HOME: ''},
  });
  const deadline = setTimeout(() => child.kill(), 15000);
  try {
    const lines = createInterface({input: child.stderr});
    for await (const line of lines) {
      const address = line.match(/listening on (http:\/\/127\.0\.0\.1:\d+)/);
      if (address) return address[1];
    }
    throw Error('Private test server did not start');
  } finally { clearTimeout(deadline); }
}
try {
  const url = await start();
  const page = await browser.newPage({viewport: {width: 390, height: 844}, locale: 'zh-CN', colorScheme: 'dark'});
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.setDefaultTimeout(8500);
  await page.addInitScript(() => { if (!localStorage.getItem('workdeck-lang')) localStorage.setItem('workdeck-lang', 'zh'); });
  const btn = (name) => page.getByRole('button', {name, exact: true});
  const click = (name) => btn(name).first().click();
  const show = (text) => page.getByText(text, {exact: true}).first().waitFor({state: 'visible'});
  const absent = async (name) => assert.equal(await btn(name).count(), 0, 'Should not offer ' + name);
  const fit = async () => assert(await page.evaluate(() =>
    [...document.querySelectorAll('#view-today, #pd-content, #pd-dialog[open]')].every((n) => n.scrollWidth <= n.clientWidth + 1)),
    'Viewport overflow');
  const plan = async (goal, confirm = true) => {
    await click('规划受治理回合');
    await page.locator('#round-goal').fill(goal);
    await page.locator('#round-runs').fill('1');
    await click('核对治理契约');
    await show('确认冻结治理契约');
    await fit();
    await click(confirm ? '批准并开始' : '暂不授权');
    await page.locator('#pd-dialog').waitFor({state: 'hidden'});
    if (confirm) await show(goal);
  };
  const close = async (goal, next, actual) => {
    await click('结束并复盘');
    if (actual !== null) await page.fill('#round-actual', actual);
    await page.fill('#round-lesson', goal);
    await page.fill('#round-next', next);
    await click('核对结算');
    await click('确认结算');
    await show(next);
  };
  await page.goto(url + '/#today');
  await page.fill('#auth-setup-email', 'ui-owner@example.invalid');
  await page.fill('#auth-setup-name', 'UI Owner');
  await page.fill('#auth-setup-password', randomUUID());
  await page.locator('#auth-setup-form button[type=submit]').click();
  await click('建立自营项目');
  await click('准备自营发布核查');
  await show('规划回合'); // Legacy control is still available for a never-governed assignment.
  await plan('尚未批准的合约', false);
  await show('规划受治理回合');
  await plan('核对第一次冻结材料');
  await show('目标谁定义？');
  await show('错了谁发现？');
  await show('代价谁承担？');
  await absent('修改委派单');
  await click('用本地规则生成');
  await show('可由本人复核 · 尚未签收');
  await show('执行次数 1 / 1');
  await absent('验收草稿');
  await page.getByText('逐项对照冻结来源', {exact:true}).click();
  assert.equal(await page.locator('.pd-obligation-list li').count(), 3);
  await show('来源仍待核');
  await fit();
  // Closing cannot silently accept the product. Carry it without signing, then return it.
  await close('保留未签草稿', '重做后再核对', null);
  await show('已结算 · 不可补签');
  await absent('按契约复核');
  await absent('验收草稿');
  await absent('规划回合');
  await click('退回修改');
  await page.fill('#pd-reason', '合约已结束；新回合重做');
  await click('退回待执行');
  await show('规划受治理回合');
  await absent('规划回合');
  await absent('生成下一稿');
  await plan('在新契约下重做');
  await click('生成下一稿');
  await show('按契约复核');
  await click('按契约复核');
  assert.equal(await page.locator('#round-verify-note').evaluate((n) => n.checkValidity()), false);
  await page.fill('#round-verify-note', '核对三项冻结来源，W155 仍待实测。');
  await click('核对签收');
  await click('暂不授权');
  await show('可由本人复核 · 尚未签收');
  await click('按契约复核');
  await page.fill('#round-verify-note', '仅确认草稿准确标示来源及待核项。');
  await click('核对签收');
  await click('签收此草稿');
  await show('本人已签收');
  await show('已验收 1 / 1');
  await close('内部草稿已核对', '下一次留存实测证据', '0');
  await stop();
  await start(new URL(url).port);
  await page.reload();
  await show('本人已签收');
  await click('回合历史');
  const history = await page.locator('#pd-dialog').innerText();
  assert(history.includes('无本人签收') && history.includes('仅确认草稿准确标示来源及待核项。'));
  assert(history.includes('W155') && history.includes('0 / 30') && history.includes('未记录 / 30'));
  await fit();
  await page.keyboard.press('Escape');
  await page.setViewportSize({width: 1440, height: 900});
  await click('English');
  await show('Owner attested');
  await click('History');
  assert((await page.locator('#pd-dialog').innerText()).includes('Monetary cost unmetered'));
  await fit();
  assert.deepEqual(errors, []);
  console.log('PASS: governed open/decline, frozen sources, capped run, unsigned carry, return, no downgrade, re-open, artifact-specific owner review/decline/accept, settlement, restart, ZH/EN and viewport checks.');
} finally {
  await browser.close();
  await stop();
  await rm(dir, {recursive: true, force: true});
}
