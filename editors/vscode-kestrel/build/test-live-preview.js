'use strict';
// Drives the preview page and its session in a browser without a window: real
// builds, real frames and real input, without VS Code. Needs Chrome and a
// kestrel-ui checkout beside this repository or in KESTREL_UI_PATH.
const fs = require('fs'), os = require('os'), path = require('path'), http = require('http');
const assert = require('assert');
const { chromium } = require('playwright-core');
const { PreviewSession } = require('../out/preview-session');
const { previewHtml } = require('../out/preview');
const { libraryEnv } = require('../out/native-window');

const repo = path.resolve(__dirname, '../../..');
const ui = process.env.KESTREL_UI_PATH || path.resolve(repo, '../kestrel-ui');
const compiler = process.env.KESTREL || path.join(repo, 'target/release/kestrel');
const view = path.join(__dirname, '../out/view');
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

const APP = `import kui.app.{run, Ui, ALIGN, JUSTIFY}
import kui.bindings.{TextBinding}
import kui.session.{AppRef}
import kui.ui.{Node, column, text, button, EASE_OUT}

class App {
    public var clicks : Int
    public var note : TextBinding
    new() { this.clicks = 0; this.note = TextBinding("note", "Note") }
}

function view(s : App, mut ui : Ui[App]) : Node or Error {
    let press := ui.on(a => { a.clicks += 1 })?
    column(width = ui.safeWidth, height = ui.safeHeight, fillColor = 0x0C0C11FF, gap = 20.0,
           align = ALIGN.center, justify = JUSTIFY.center, children = [
        button(f"Clicked {s.clicks}", press, key = "cta",
               width = 200.0, height = 56.0, radius = 28.0, fontSize = 18.0,
               fillColor = 0xD0FF5AFF, textColor = 0x0C0C11FF,
               hoverFillColor = 0xE4FF9AFF, hoverVisualScale = 1.06, activeVisualScale = 0.96,
               transitionMs = 200.0, ease = EASE_OUT),
        s.note.input(width = 260.0, height = 44.0, fillColor = 0x1B1D24FF, textColor = 0xFFFFFFFF,
                     fontSize = 16.0, radius = 10.0, placeholderText = "Type here"),
        text(f"Typed {s.note.value()}", key = "echo", size = 16.0, textColor = 0xFFFFFFFF),
    ])
}

run("Preview", 480, 320, App(), view, onEvent = (mut s : App, app : AppRef) => s.note.applyEvent(app))?
`;

(async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-live-preview-'));
  const source = path.join(root, 'app.kes');
  fs.writeFileSync(source, process.env.KESTREL_PREVIEW_APP ? fs.readFileSync(process.env.KESTREL_PREVIEW_APP) : APP);
  const env = libraryEnv({ ...process.env, KESTREL_LIBRARY_PATH: ui }, [ui]);

  // The page gets the session's messages as a stream: the length of the JSON, the JSON, the pixels.
  let stream = null;
  const posted = [];
  const post = ({ pixels, ...message }) => {
    posted.push(message);
    const json = Buffer.from(JSON.stringify({ ...message, length: pixels ? pixels.length : 0 }));
    const head = Buffer.alloc(4);
    head.writeUInt32LE(json.length);
    stream.write(Buffer.concat(pixels ? [head, json, pixels] : [head, json]));
  };
  const shim = `window.acquireVsCodeApi = () => ({ postMessage: message => window.toHost(message) });
    (async () => {
      const reader = (await fetch('/messages')).body.getReader();
      let held = new Uint8Array(0);
      const take = async count => {
        const parts = [held]; let size = held.length;
        while (size < count) { const { value, done } = await reader.read(); if (done) return null; parts.push(value); size += value.length; }
        const all = new Uint8Array(size); let at = 0;
        for (const part of parts) { all.set(part, at); at += part.length; }
        held = all.subarray(count);
        return all.slice(0, count);
      };
      for (;;) {
        const head = await take(4); if (!head) return;
        const message = JSON.parse(new TextDecoder().decode(await take(new DataView(head.buffer).getUint32(0, true))));
        if (message.length) message.pixels = await take(message.length);
        else if (message.header) message.pixels = new Uint8Array(0);
        window.dispatchEvent(new MessageEvent('message', { data: message }));
      }
    })();`;
  const server = http.createServer((request, response) => {
    if (request.url === '/messages') {
      response.writeHead(200, { 'content-type': 'application/octet-stream' });
      response.flushHeaders();
      stream = response;
    } else if (request.url === '/') {
      response.writeHead(200, { 'content-type': 'text/html' });
      response.end(previewHtml({ name: 'app.kes', asset: file => `/${file}` }).replace('<script', `<script>${shim}</script><script`));
    } else {
      const file = path.join(view, path.basename(request.url));
      response.writeHead(fs.existsSync(file) ? 200 : 404, { 'content-type': file.endsWith('.css') ? 'text/css' : 'text/javascript' });
      response.end(fs.existsSync(file) ? fs.readFileSync(file) : '');
    }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));

  let revealed = null;
  const session = new PreviewSession({
    source, root, compiler, env, storageRoot: root, post, reveal: node => { revealed = node; },
    log: text => process.env.KESTREL_PREVIEW_LOG && process.stdout.write(text)
  });
  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || 'chrome', headless: true });
  const page = await browser.newPage({ viewport: { width: 700, height: 560 }, deviceScaleFactor: 2 });
  page.on('pageerror', error => { console.error('page:', error.message); process.exitCode = 1; });
  const until = async (what, test, limit = 60000) => {
    const deadline = Date.now() + limit;
    for (;;) {
      const value = await test();
      if (value) return value;
      const problem = posted.filter(message => message.type === 'problem').pop();
      assert(Date.now() < deadline, `${what}${problem && problem.title ? `: ${problem.title}\n${problem.text}` : ''}`);
      await pause(10);
    }
  };
  // The node tree, so a check reads what the app shows and not its pixels.
  const nodes = async () => {
    const seen = posted.filter(message => message.type === 'nodes').length;
    session.receive({ type: 'inspect', on: true });
    const list = await until('the node tree', () => posted.filter(message => message.type === 'nodes').slice(seen).pop());
    session.receive({ type: 'inspect', on: false });
    return list.nodes;
  };
  // The question goes to the app directly, so it can arrive before a click that is still on its
  // way through the browser.
  const shows = text => until(`the app shows ${text}`, async () =>
    (await nodes()).some(node => node.label === text || node.text === text), 3000);
  const frames = () => posted.filter(message => message.type === 'frame');
  const status = () => page.locator('#status').textContent();

  try {
    await page.exposeFunction('toHost', message => session.receive(message));
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    const started = Date.now();
    session.rebuild();
    await until('the first frame', () => frames().length);
    const opened = Date.now() - started;
    await page.locator('#app').waitFor({ state: 'visible' });
    assert.equal(await status(), 'Live');
    const { width, height, size } = frames()[0].header;
    assert.deepEqual([width, height], size.map(value => value * 2), 'the frame has a pixel for each pixel of the display');
    await page.screenshot({ path: path.join(root, '1-open.png') });
    if (process.env.KESTREL_PREVIEW_APP) { console.log(`Opened in ${opened} ms: ${root}`); return; }

    await pause(500);
    let before = frames().length;
    await pause(500);
    assert.equal(frames().length, before, 'an app at rest sends nothing');

    const button = (await nodes()).find(node => node.key === 'cta');
    const box = await page.locator('#app').boundingBox();
    const middle = node => [box.x + node.frame[0] + node.frame[2] / 2, box.y + node.frame[1] + node.frame[3] / 2];
    before = frames().length;
    await page.mouse.move(...middle(button));
    await until('the pointer cursor', async () => await page.locator('#screen').evaluate(node => node.style.cursor) === 'pointer', 5000);
    await pause(400);
    const hover = frames().slice(before);
    assert(hover.length > 5, `the hover transition is drawn, not skipped: ${hover.length} frames`);
    assert(hover.every(frame => frame.header.bytes < width * height * 2), 'a hover sends the button, not the window');
    await page.screenshot({ path: path.join(root, '2-hover.png') });

    for (let i = 0; i < 3; i++) await page.mouse.click(...middle(button));
    await shows('Clicked 3');

    const field = (await nodes()).find(node => node.key === 'note');
    await page.mouse.click(...middle(field));
    await page.keyboard.type('Hola');
    await page.keyboard.press('Backspace');
    await page.keyboard.type('ñ!');
    await shows('Typed Holñ!');
    assert.equal(await page.locator('#screen').evaluate(node => node.style.cursor), 'text');

    // A save keeps the app's state, and the old app stays on screen during the build.
    fs.writeFileSync(source, fs.readFileSync(source, 'utf8').replace('Clicked', 'Pressed'));
    const saved = Date.now();
    session.rebuild();
    assert.equal(posted[posted.length - 1].text, 'Rebuilding');
    before = frames().length;
    await page.mouse.move(box.x + 5, box.y + 5);
    await page.mouse.move(...middle(button));
    await until('the app that is being replaced still answers', () => frames().length > before, 2000);
    await until('the rebuilt app', () => session.app && !session.next && posted.filter(message => message.text === 'Live').length === 2);
    const rebuilt = Date.now() - saved;
    await shows('Pressed 3');
    await shows('Typed Holñ!');
    await page.screenshot({ path: path.join(root, '3-rebuilt.png') });

    // An error in the source keeps the running app and shows the message.
    const good = fs.readFileSync(source, 'utf8');
    fs.writeFileSync(source, good.replace('a.clicks += 1', 'a.clicks += missing'));
    await session.rebuild();
    assert.match(await page.locator('#problem pre').textContent(), /missing/);
    await page.screenshot({ path: path.join(root, '4-error.png') });
    const now = await page.locator('#app').boundingBox();
    await page.mouse.click(now.x + button.frame[0] + 100, now.y + button.frame[1] + 28);
    await shows('Pressed 4');
    fs.writeFileSync(source, good);
    await session.rebuild();
    await until('the app without the error', () => session.app && !session.next);
    assert(await page.locator('#problem').isHidden());

    // Inspect points at a control and reports it; Phone gives the app a phone's size.
    await page.locator('#inspect').click();
    await page.locator('#nodes button[title*="key cta"]').click();
    assert.equal(revealed.key, 'cta');
    await page.screenshot({ path: path.join(root, '5-inspect.png') });
    await page.locator('#inspect').click();
    await page.locator('#size').selectOption('393x852');
    await until('the phone size', () => String(frames().pop().header.size) === '393,852');
    await page.screenshot({ path: path.join(root, '6-phone.png') });

    await page.locator('#restart').click();
    await until('the app from its first state', () => session.app && !session.next);
    await shows('Pressed 0');
    console.log(`Live preview passed. First build and frame ${opened} ms, save to new frame ${rebuilt} ms. Screenshots: ${root}`);
  } finally {
    session.dispose();
    await browser.close();
    server.close();
    server.closeAllConnections();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
