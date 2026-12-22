'use strict';
// Hovers and types in a real VS Code window: a hover is short and quick, and the
// completion list and the argument help never show together. Needs a kestrel-ui
// checkout beside this repository or in KESTREL_UI_PATH.
const fs = require('fs'), os = require('os'), path = require('path'), net = require('net');
const { spawn } = require('child_process');
const { chromium } = require('playwright-core');
const assert = require('assert');
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

(async () => {
  const repo = path.resolve(__dirname, '../../..');
  const ui = process.env.KESTREL_UI_PATH || path.resolve(repo, '../kestrel-ui');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-editing-qa-'));
  const file = path.join(root, 'app.kes');
  fs.copyFileSync(path.join(ui, 'docs/site/examples/ui/button/press.kes'), file);
  fs.mkdirSync(path.join(root, 'profile/User'), { recursive: true });
  fs.writeFileSync(path.join(root, 'profile/User/settings.json'), JSON.stringify({
    'kestrel.uiPath': ui, 'kestrel.compilerPath': process.env.KESTREL || path.join(repo, 'target/release/kestrel'),
    'workbench.startupEditor': 'none', 'editor.accessibilitySupport': 'off', 'workbench.secondarySideBar.defaultVisibility': 'hidden'
  }));
  const server = net.createServer(); await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port; await new Promise(resolve => server.close(resolve));
  const executable = process.env.VSCODE_EXECUTABLE ||
    (process.platform === 'darwin' ? '/Applications/Visual Studio Code.app/Contents/MacOS/Code' : 'code');
  const env = { ...process.env }; delete env.ELECTRON_RUN_AS_NODE;
  const child = spawn(executable, [`--user-data-dir=${root}/profile`, `--extensions-dir=${root}/extensions`,
    `--remote-debugging-port=${port}`, '--disable-workspace-trust', '--skip-welcome', '--skip-release-notes',
    `--extensionDevelopmentPath=${path.resolve(__dirname, '..')}`, root, file], { env, stdio: 'ignore' });
  let exited = false; child.on('exit', () => { exited = true; }); child.on('error', error => { console.error(error); exited = true; });
  const until = async (what, test, limit = 60000) => {
    const deadline = Date.now() + limit;
    for (;;) {
      const value = await test(); if (value) return value;
      assert(Date.now() < deadline && !exited, `${what} (see ${root})`); await pause(5);
    }
  };
  let browser;
  try {
    browser = await until('VS Code debugging connection', () => chromium.connectOverCDP(`http://127.0.0.1:${port}`).catch(() => null));
    const page = await until('the editor', async () => {
      for (const candidate of browser.contexts().flatMap(context => context.pages()))
        if (await candidate.locator('.monaco-editor .view-line').count().catch(() => 0)) return candidate;
      return null;
    });
    const key = process.platform === 'darwin' ? 'Meta' : 'Control';
    const widgets = () => page.evaluate(() => {
      const shown = node => node.getBoundingClientRect().height > 0 && getComputedStyle(node).visibility !== 'hidden';
      const text = selector => [...document.querySelectorAll(selector)].filter(shown).map(node => node.innerText).join('\n');
      return { list: text('.suggest-widget.visible'), help: text('.parameter-hints-widget.visible'), hover: text('.monaco-hover .hover-contents') };
    });
// Puts the cursor inside the first call of a function, by line and column.
    const source = fs.readFileSync(file, 'utf8').split('\n');
    const goTo = async name => {
      const line = source.findIndex(text => new RegExp(`(^|\\s)${name}\\(`).test(text));
      await page.keyboard.press('Control+KeyG');
      await page.locator('.quick-input-widget input').first().fill(`:${line + 1}:${source[line].indexOf(`${name}(`) + 2}`);
      await page.keyboard.press('Enter');
      await until('the cursor to move', async () => (await page.locator('.statusbar').innerText()).includes(`Ln ${line + 1},`), 5000);
    };

    // Hovers. The first one waits for the server to read the framework.
    const hover = async (name, expected) => {
      await page.keyboard.press('Escape');
      await goTo(name);
      const start = performance.now();
      await page.keyboard.press(`${key}+KeyK`); await page.keyboard.press(`${key}+KeyI`);
      const text = await until(`a hover on ${name}`, async () => { const now = await widgets(); return expected.test(now.hover) && now.hover; }, 8000).catch(async error => {
        await page.screenshot({ path: path.join(root, 'failure.png') });
        throw new Error(`${error.message}: ${JSON.stringify(await widgets()).slice(0, 600)}`);
      });
      return { name, ms: Math.round(performance.now() - start), lines: text.split('\n').length, text };
    };
    // VS Code asks once for each key press, and the extension may still be starting.
    await goTo('button');
    await until('the first hover', async () => {
      await page.keyboard.press(`${key}+KeyK`); await page.keyboard.press(`${key}+KeyI`); await pause(500);
      return /A button that shows/.test((await widgets()).hover);
    });
    const hovers = [];
    for (const [name, expected] of [['column', /top to bottom/], ['button', /A button that shows/], ['text', /Shows text/], ['run', /Opens a window/]]) hovers.push(await hover(name, expected));
    for (const { name, lines } of hovers) assert(lines < 40, `the hover on ${name} has ${lines} lines`);
    await hover('column', /top to bottom/);
    await page.screenshot({ path: path.join(root, '1-hover.png') });

    // Typing a call. Both widgets are read together every few milliseconds.
    await page.keyboard.press('Escape');
    await page.mouse.move(5, 5); await goTo('run');
    await page.keyboard.press('Home'); await page.keyboard.press('Enter'); await page.keyboard.press('ArrowUp');
    await page.evaluate(() => {
      window.both = []; window.states = new Set();
      const shown = node => node.getBoundingClientRect().height > 0 && getComputedStyle(node).visibility !== 'hidden';
      window.watch = setInterval(() => {
        const list = [...document.querySelectorAll('.suggest-widget.visible')].some(shown), help = [...document.querySelectorAll('.parameter-hints-widget.visible')].some(shown);
        window.states.add(`${list ? 'list' : ''}${help ? 'help' : ''}`);
        if (list && help) window.both.push(performance.now());
      }, 5);
    });
    const type = async text => { for (const letter of text) { await page.keyboard.type(letter); await pause(70); } };
    await type('let demo := button(');
    await until('the argument help of an open call', async () => /label/.test((await widgets()).help), 8000);
    await pause(300); // A second popup would follow the first.
    await page.screenshot({ path: path.join(root, '2-call.png') });
    const open = await widgets();
    await type('"Save", 1, wid');
    await until('the arguments that fit a half-written name', async () => /width/.test((await widgets()).list), 8000);
    await pause(300);
    await page.screenshot({ path: path.join(root, '3-argument.png') });
    const argument = await widgets();
    const { both, states } = await page.evaluate(() => { clearInterval(window.watch); return { both: window.both, states: [...window.states] }; });
    const span = both.length ? Math.round(both[both.length - 1] - both[0]) : 0;
    console.log(JSON.stringify({ hovers: hovers.map(({ name, ms, lines }) => ({ name, ms, lines })), states, bothSamples: both.length, bothSpan: span,
      open: { list: open.list.slice(0, 160), help: open.help.slice(0, 160) }, argument: { list: argument.list.slice(0, 160), help: argument.help.slice(0, 160) } }, null, 1));
    assert(!(open.list && open.help) && !(argument.list && argument.help), 'one popup at a time');
    assert(span < 50, `both popups showed together for ${span} ms`);

    // An item taken by index offers its own members, and the built-in ones of its type.
    const members = async (line, expected) => {
      await page.keyboard.press('Escape'); await page.keyboard.press('Escape');
      await page.keyboard.press('End'); await page.keyboard.press('Shift+Home'); await page.keyboard.press('Shift+Home');
      const start = performance.now();
      await type(line);
      const list = await until(`the members after ${line}`, async () => {
        const now = (await widgets()).list.split('\n'); return now.includes(expected) && now;
      }, 8000).catch(async error => {
        await page.screenshot({ path: path.join(root, 'failure.png') });
        throw new Error(`${error.message}: ${JSON.stringify(await widgets()).slice(0, 600)}`);
      });
      assert(!list.includes('Addable'), `general names after ${line}: ${list.slice(0, 8)}`);
      return Math.round(performance.now() - start - line.length * 70);
    };
    const index = await members('let tall := [text("a")][0].hei', 'height');
    const text = await members('let long := "a b".split(" ")[0].len', 'length');
    await page.screenshot({ path: path.join(root, '4-index.png') });
    console.log(`Members after an index: ${index} ms and ${text} ms after typing`);
    console.log(`Real VS Code editing: hovers and popups passed. Artifacts: ${root}`);
  } finally { if (browser) await browser.close().catch(() => {}); if (!exited) child.kill(); }
})().catch(error => { console.error(String(error.message || error)); process.exitCode = 1; });
