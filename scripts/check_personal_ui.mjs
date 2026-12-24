// SPDX-License-Identifier: MIT OR Apache-2.0
// Optional end-to-end checks. Only the browser test driver needs Playwright.
// Run from a local checkout after building workdeck-server.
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
const browserName = process.env.UI_ENGINE || 'chromium';
const playwright = createRequire(import.meta.url)('playwright');
const engine = playwright[browserName];
const executablePath = process.env.UI_BROWSER_PATH;
const program =
  process.env.WORKDECK_BIN ||
  resolve(
    process.env.CARGO_TARGET_DIR || join(root, 'target'),
    'debug',
    process.platform === 'win32' ? 'workdeck-server.exe' : 'workdeck-server',
  );

async function start(directory, port = 0) {
  const args = ['--bind', '127.0.0.1:' + port, '--web-dir', join(directory, 'use-embedded-web-assets')];
  if (directory.endsWith('-demo')) args.push('--demo');
  else args.push('--data-dir', directory);
  const server = spawn(program, args, {
    stdio: ['ignore', 'ignore', 'pipe'],
    cwd: root,
    env: { ...process.env, WORKDECK_CODEX_EXECUTABLE: '', WORKDECK_CODEX_HOME: '' },
  });
  const reader = createInterface({ input: server.stderr });
  const deadline = setTimeout(() => server.kill(), 15000);
  try {
    for await (const line of reader) {
      const address = line.match(/listening on (http:\/\/127\.0\.0\.1:\d+)/);
      if (address) return { url: address[1], server };
    }
    throw Error('The private test server did not start');
  } finally {
    clearTimeout(deadline);
  }
}

async function stop(instance) {
  if (!instance || instance.server.exitCode !== null) return;
  const exited = once(instance.server, 'exit');
  instance.server.kill();
  await exited;
}

async function openPage(browser, url, compact = false) {
  const page = await browser.newPage({
    viewport: compact ? { width: 390, height: 844 } : { width: 1440, height: 960 },
    hasTouch: compact,
    colorScheme: compact ? 'dark' : 'light',
    locale: 'zh-CN',
  });
  page.setDefaultTimeout(8000);
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.addInitScript(() => localStorage.setItem('workdeck-lang', 'zh'));
  await page.goto(url, { waitUntil: 'domcontentloaded' });
  const click = (name) => page.getByRole('button', { name, exact: true }).first().click();
  const visible = (label) => page.getByText(label, { exact: true }).first().waitFor({ state: 'visible' });
  const fit = async () =>
    assert(
      await page.evaluate(() => {
        const areas = document.querySelectorAll('#view-today,#pd-content,#pd-dialog[open]');
        return [...areas].every((el) => el.scrollWidth <= el.clientWidth + 1);
      }),
      'private UI exceeds available width',
    );
  return { page, click, visible, fit, errors };
}

async function demo(browser, base) {
  const { page, click, visible, fit, errors } = await openPage(browser, base + '/#today');
  await click('用示例创建委派');
  await click('用本地规则生成');
  await click('退回修改');
  await page.fill('#pd-reason', '请在每一项后面列出验证依据');
  await page.check('#pd-change-inline_evidence');
  await page.check('#pd-replay');
  await page.locator('#pd-dialog button[type=submit]').click();
  await click('生成下一稿');
  await click('验收草稿');
  await page.check('#pd-check');
  await click('确认验收');
  await click('查看回放对照');
  await click('启用此规则');
  await click('暂不授权');
  await visible('当前规则 · v1');
  await click('查看回放对照');
  await click('启用此规则');
  await click('确认启用');
  await visible('当前规则 · v2');
  await page.getByText('复盘设置 · 手动', { exact: true }).click();
  await click('开启验收后自动复盘');
  await click('确认开启');
  await click('用同一计划再做一次');
  await click('用本地规则生成');
  await click('验收草稿');
  await page.check('#pd-check');
  await click('确认验收');
  await click('查看回放对照');
  await click('启用此规则');
  await click('确认启用');
  await visible('当前规则 · v3');
  await page.getByText('版本记录与回滚', { exact: true }).click();
  await click('恢复到 v1');
  await click('确认回滚');
  await visible('当前规则 · v4');
  await click('备料试算');
  await click('计算缺料');
  await visible('先做 9 台，导出清单');
  await page.keyboard.press('Escape');
  await click('内置流程复盘');
  await visible('android-panel-triage');
  await page.keyboard.press('Escape');
  await click('我的看板');
  assert.equal(await page.locator('.pd-board-item').count(), 2);
  await page.keyboard.press('Escape');
  await fit();
  await click('English');
  await visible('Current rules · v4');
  assert.deepEqual(errors, []);
  await page.close();
}

const browser = await engine.launch({ executablePath, headless: true });
const dir = await mkdtemp(join(tmpdir(), 'personal-ui-'));
let instance;
try {
  instance = await start(dir + '-demo');
  await demo(browser, instance.url);
  await stop(instance);
  instance = await start(dir);
  const { page, click, visible, fit, errors } = await openPage(browser, instance.url, true);
  await page.locator('#auth-setup-form').waitFor({ state: 'visible' });
  assert(await page.locator('#auth-setup-org').isHidden());
  await page.uncheck('#auth-personal');
  assert(await page.locator('#auth-setup-org').isVisible());
  await page.check('#auth-personal');
  await page.fill('#auth-setup-email', 'alice@example.com');
  await page.fill('#auth-setup-name', 'Alice');
  await page.fill('#auth-setup-password', randomUUID());
  await page.locator('#auth-setup-form button[type=submit]').click();
  await click('粘贴自己的材料');
  await page.fill('#pd-project-name', 'Example');
  await page.fill('#pd-artifact', '发布说明 X');
  await page.fill('#pd-goal', '核实已选材料');
  await page.fill('#pd-bulk', '修复数据导出\n新快捷键 <b>试用</b>');
  await click('加入材料');
  await page.selectOption('#pd-src-1-group', 'fix');
  await page.selectOption('#pd-src-1-state', 'passed');
  await page.fill('#pd-src-1-evidence', '验收通过');
  await fit();
  await click('保存并核对计划');
  await click('用本地规则生成');
  await visible('退回修改');
  assert.equal(await page.locator('.pd-evidence b').count(), 0);
  await click('验收草稿');
  await page.check('#pd-check');
  await click('确认验收');
  await click('自动复盘');
  await click('启用此规则');
  await click('确认启用');
  await visible('当前规则 · v2');
  await fit();
  const port = new URL(instance.url).port;
  await stop(instance);
  instance = await start(dir, port);
  await page.reload({ waitUntil: 'domcontentloaded' });
  await visible('当前规则 · v2');
  await visible('查看最终文稿');
  await fit();
  const note = async (text) => {
    await page.fill('#inbox-text', text);
    await click('存到收件箱');
    await visible(text);
  };
  await note('出门前带雨伞');
  await click('核对分类');
  await page.selectOption('#inbox-label', 'remind');
  await page.check('#inbox-learn');
  await page.fill('#inbox-phrase', '出门前');
  await click('保存分类');
  await visible('回放正确数 0 → 1 / 1');
  assert.equal(await page.getByRole('button', { name: '评审分类规则' }).count(), 0);
  await note('出门前带钥匙');
  await click('核对分类');
  await page.selectOption('#inbox-label', 'remind');
  await page.check('#inbox-learn');
  await click('保存分类');
  await visible('回放正确数 0 → 2 / 2');
  await click('评审分类规则');
  await click('确认应用');
  await visible('撤回最近规则');
  await note('出门前带电脑');
  await page.locator('.pd-inbox-entry').first().getByText('提醒意图').waitFor();
  await click('建立自营项目');
  await page.check('#inbox-opc');
  await note('出门前做产品复盘');
  await page.locator('.pd-inbox-entry').first().getByText('记录', { exact: true }).waitFor();
  await click('查看本轮复盘');
  assert(!(await page.locator('#pd-dialog').innerText()).includes('带雨伞'));
  await page.keyboard.press('Escape');
  await click('准备自营发布核查');
  await click('规划回合');
  await page.fill('#round-runs', '1');
  await click('开始本轮');
  await visible('执行次数 0 / 1');
  await fit();
  await click('用本地规则生成');
  await visible('已验收 0 / 1');
  await click('验收草稿');
  await page.check('#pd-check');
  await click('确认验收');
  await visible('已验收 1 / 1');
  await visible('执行次数 1 / 1');
  await click('结束并复盘');
  await page.fill('#round-actual', '35');
  await page.fill('#round-lesson', '核对历史证据');
  await page.fill('#round-next', '下一轮复测新的材料');
  await click('核对结算');
  await click('确认结算');
  await visible('下一轮复测新的材料');
  await click('复盘 · 已验证');
  await page.keyboard.press('Escape');
  await fit();
  if (process.env.WORKDECK_TEST_LOCAL === '1') {
    await note('周末提醒我检查离线收件箱。');
    await click('请本机模型建议');
    await page
      .locator('.pd-inbox-entry')
      .first()
      .getByText(/^仅建议/)
      .waitFor({ timeout: 65000 });
    console.log('Local inference returned a typed, non-executing suggestion');
  }
  await page.reload();
  await visible('已验收 1 / 1');
  await click('回合历史');
  assert((await page.locator('#pd-dialog').innerText()).includes('35 / 30'));
  await page.keyboard.press('Escape');
  await visible('撤回最近规则');
  await click('撤回最近规则');
  await click('确认撤回');
  await page.getByText('撤回最近规则').waitFor({ state: 'hidden' });
  await page.fill('#inbox-search', '带雨伞');
  assert.equal(await page.locator('.pd-inbox-entry').count(), 1);
  await click('忘记');
  await click('确认忘记');
  await visible('没有匹配的记录。');
  await fit();
  console.log('Inbox, opt-in evaluation, OPC isolation, acceptance, rollback and removal passed');
  await page.goto(instance.url + '/#docs', { waitUntil: 'domcontentloaded' });
  await page.locator('#view-docs').waitFor({ state: 'visible' });
  assert(await page.locator('#view-today').isHidden());
  assert.deepEqual(errors, []);
  console.log(
    browserName +
      ': private release, two generations, explicit consent, rollback, estimates, persistent mobile and deep links passed',
  );
} finally {
  await browser.close();
  await stop(instance);
  await rm(dir, { recursive: true, force: true });
}
