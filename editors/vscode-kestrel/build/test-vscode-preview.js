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
    const state = () => frame.evaluate(() => ({ status: document.getElementById('status').textContent,
      error: document.getElementById('error').textContent, image: document.getElementById('frame').src,
      nodes: [...document.querySelectorAll('.hotspot')].map(node => node.title) }));
    const live = what => until(what, async () => {
      const now = await state(); assert(now.status !== 'Needs attention', now.error);
      return now.status === 'Live' && now.nodes.length ? now : null;
    });
    const first = await live('the first frame');
    const button = first.nodes.findIndex(title => title.includes('[add]'));
    assert(button >= 0, `the button is in the inspector: ${first.nodes.join(', ')}`);
    const box = await frame.locator('.hotspot').nth(button).boundingBox();
    const image = await frame.locator('#frame').boundingBox();
    await frame.locator('#frame').click({ position: { x: box.x - image.x + box.width / 2, y: box.y - image.y + box.height / 2 } });
    const second = await until('a new frame after a press', async () => { const now = await live('a frame'); return now.image !== first.image ? now : null; });
    assert(second.nodes.length, 'the inspector still has the controls');
    await frame.page().screenshot({ path: path.join(root, 'preview.png') });
    await frame.locator('#inspect').click();
    await frame.locator('.hotspot').nth(button).click();
    fs.writeFileSync(path.join(root, 'preview.inspected'), '');
    const result = await until('the extension host result', () => fs.existsSync(path.join(root, 'api-result.json')) &&
      JSON.parse(fs.readFileSync(path.join(root, 'api-result.json'), 'utf8')));
    assert(result.passed, result.error);
    console.log(`Real VS Code preview: first frame, press and inspect passed. Artifacts: ${root}`);
  } finally { if (browser) await browser.close().catch(() => {}); if (!exited) child.kill(); log.end(); }
})().catch(error => { console.error(String(error.message || error)); process.exitCode = 1; });
