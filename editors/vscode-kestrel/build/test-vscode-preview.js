'use strict';
// Opens the live preview in a real VS Code window, presses the app's button and inspects it.
// Needs a kestrel-ui checkout beside this repository or in KESTREL_UI_PATH.
const fs = require('fs'), os = require('os'), path = require('path'), net = require('net');
const { spawn } = require('child_process');
const { chromium } = require('playwright-core');
const assert = require('assert');
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

(async () => {
  const repo = path.resolve(__dirname, '../../..');
  const ui = process.env.KESTREL_UI_PATH || path.resolve(repo, '../kestrel-ui');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-preview-qa-'));
  fs.copyFileSync(path.join(ui, 'docs/site/examples/ui/button/press.kes'), path.join(root, 'app.kes'));
  fs.mkdirSync(path.join(root, 'profile/User'), { recursive: true });
  fs.writeFileSync(path.join(root, 'profile/User/settings.json'), JSON.stringify({
    'kestrel.uiPath': ui, 'kestrel.compilerPath': process.env.KESTREL || path.join(repo, 'target/release/kestrel')
  }));
  const server = net.createServer(); await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port; await new Promise(resolve => server.close(resolve));
  const executable = process.env.VSCODE_EXECUTABLE ||
    (process.platform === 'darwin' ? '/Applications/Visual Studio Code.app/Contents/MacOS/Code' : 'code');
  const env = { ...process.env, KESTREL_VSCODE_QA: root }; delete env.ELECTRON_RUN_AS_NODE;
  const child = spawn(executable, [`--user-data-dir=${root}/profile`, `--extensions-dir=${root}/extensions`,
    `--remote-debugging-port=${port}`, '--disable-workspace-trust', '--skip-welcome', '--skip-release-notes',
    `--extensionDevelopmentPath=${path.resolve(__dirname, '..')}`,
    `--extensionTestsPath=${path.resolve(__dirname, '../test/vscode-preview')}`, root], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  const log = fs.createWriteStream(path.join(root, 'vscode.log')); child.stdout.pipe(log); child.stderr.pipe(log);
  let exited = false; child.on('exit', () => { exited = true; }); child.on('error', error => { console.error(error); exited = true; });
  const deadline = Date.now() + 120000;
  const until = async (what, test) => {
    for (;;) {
      const value = await test(); if (value) return value;
      assert(Date.now() < deadline && !exited, `${what} (see ${root})`); await pause(100);
    }
  };
  let browser;
  try {
    browser = await until('VS Code debugging connection', () => chromium.connectOverCDP(`http://127.0.0.1:${port}`).catch(() => null));
    await until('the preview command', () => fs.existsSync(path.join(root, 'preview.ready')));
    const frame = await until('the preview panel', async () => {
      for (const page of browser.contexts().flatMap(context => context.pages()))
        for (const candidate of page.frames())
          if (await candidate.locator('#inspect').count().catch(() => 0)) return candidate;
      return null;
    });
    const state = () => frame.evaluate(() => ({ status: document.getElementById('status').dataset.state,
      text: document.getElementById('status').textContent, problem: document.getElementById('problem').innerText,
      hidden: document.getElementById('problem').hidden, shown: !document.getElementById('screen').hidden }));
    await until('the first frame', async () => {
      const now = await state(); assert(now.hidden, now.problem);
      return now.shown && now.text === 'Live';
    });
    const picture = () => frame.evaluate(() => document.getElementById('app').toDataURL());
    const button = frame.locator('#nodes button[title*="key add"]');
    await frame.locator('#inspect').click();
    await until('the button in the inspector', () => button.count());
    const box = await button.boundingBox(), app = await frame.locator('#app').boundingBox();
    const position = { x: box.x - app.x + box.width / 2, y: box.y - app.y + box.height / 2 };
    await frame.locator('#inspect').click();
    const first = await picture();
    await frame.locator('#screen').hover({ position });
    await until('the pointer cursor over the button', () => frame.evaluate(() =>
      [...document.querySelectorAll('#screen, #app, #keys')].some(node => getComputedStyle(node).cursor === 'pointer')));
    await frame.locator('#screen').click({ position });
    await until('a new frame after a press', async () => await picture() !== first);
    await frame.page().screenshot({ path: path.join(root, 'preview.png') });
    await frame.locator('#inspect').click();
    await until('the button in the inspector again', () => button.count());
    await button.click();
    fs.writeFileSync(path.join(root, 'preview.inspected'), '');
    const result = await until('the extension host result', () => fs.existsSync(path.join(root, 'api-result.json')) &&
      JSON.parse(fs.readFileSync(path.join(root, 'api-result.json'), 'utf8')));
    assert(result.passed, result.error);
    console.log(`Real VS Code preview: first frame, press and inspect passed. Artifacts: ${root}`);
  } finally { if (browser) await browser.close().catch(() => {}); if (!exited) child.kill(); log.end(); }
})().catch(error => { console.error(String(error.message || error)); process.exitCode = 1; });
