'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const nativeWindow = require('../out/native-window');
const { PreviewBuilder, previewDir, previewHtml, flattenTree, findSourceAnchor } = require('../out/preview');
const { FrameReader, InputLog, wheelTicks } = require('../out/live-app');
const { PreviewSession } = require('../out/preview-session');

test('frames arrive whole however the stream is cut', () => {
  const stream = Buffer.concat([
    Buffer.from('{"type":"frame","bytes":8,"rects":[[0,0,2,1]]}\n'), Buffer.from([1, 2, 3, 10, 5, 6, 7, 8]),
    Buffer.from('{"type":"tree","tree":{"label":"ñ"}}\n{"type":"frame","bytes":0,"rects":[]}\n')
  ]);
  for (const size of [1, 7, stream.length]) {
    const messages = [];
    const reader = new FrameReader((header, pixels) => messages.push([header.type, header.tree?.label, [...pixels]]));
    for (let at = 0; at < stream.length; at += size) reader.push(stream.subarray(at, at + size));
    assert.deepEqual(messages, [['frame', undefined, [1, 2, 3, 10, 5, 6, 7, 8]], ['tree', 'ñ', []], ['frame', undefined, []]]);
  }
});

test('a replay keeps what changed the app and shortens the pauses', () => {
  const log = new InputLog();
  assert.deepEqual(log.replay(), []);
  log.record({ type: 'pointer_move', x: 1, y: 1 }, 0);
  log.record({ type: 'pointer_down', x: 2, y: 2 }, 10);
  log.record({ type: 'pointer_move', x: 3, y: 3 }, 60);
  log.record({ type: 'pointer_up', x: 4, y: 4 }, 110);
  log.record({ type: 'pointer_move', x: 5, y: 5 }, 200);
  log.record({ type: 'text', text: 'a' }, 60000);
  assert.deepEqual(log.replay(), [
    { type: 'replay' },
    { type: 'pointer_down', x: 2, y: 2 }, { type: 'wait', frames: 3 }, { type: 'pointer_move', x: 3, y: 3 },
    { type: 'wait', frames: 3 }, { type: 'pointer_up', x: 4, y: 4 },
    { type: 'wait', frames: 30 }, { type: 'text', text: 'a' },
    { type: 'wait', frames: 1 }, { type: 'pointer_move', x: 5, y: 5 },
    { type: 'replay_end' }
  ]);
  log.clear();
  assert.deepEqual(log.replay(), []);
});

test('one wheel gesture is one entry of the replay', () => {
  const log = new InputLog();
  for (let i = 0; i < 5; i++) log.record({ type: 'scroll', x: 9, y: 9, px: 0, py: -10, ...wheelTicks(0, -10) }, i * 16);
  const scrolls = log.replay().filter(event => event.type === 'scroll');
  assert.equal(scrolls.length, 1);
  assert.equal(scrolls[0].py, -50);
  // A whole number means a notch of a mouse wheel to the engine, which moves further.
  assert.ok(!Number.isInteger(scrolls[0].dy));
  assert.deepEqual(wheelTicks(0, 0), { dx: 0, dy: 0 });
});

test('an app without live frames and an app that fails say so', () => {
  const posted = [];
  const session = new PreviewSession({ source: '/tmp/app.kes', root: '/tmp', compiler: 'kestrel', post: message => posted.push(message) });
  const old = {}, broken = {};
  session.next = old;
  session.ended(old, { code: 0, output: '', frames: 0 });
  assert.match(posted.find(message => message.type === 'problem').text, /Update Kestrel UI/);
  session.app = broken;
  session.ended(broken, { code: 1, output: 'Index 4 is out of range.', frames: 9 });
  assert.equal(posted.filter(message => message.type === 'problem').pop().text, 'Index 4 is out of range.');
  session.dispose();
});

const builderIn = t => {
  const storageRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-preview-test-'));
  t.after(() => fs.rmSync(storageRoot, { recursive: true, force: true }));
  return new PreviewBuilder({ source: '/tmp/app.kes', root: '/tmp', compiler: 'kestrel', storageRoot });
};

test('a build leaves the binaries of running apps alone', async t => {
  const builder = builderIn(t);
  builder.withServer = async () => ({ built: true, output: '' });
  const first = (await builder.build()).binary;
  const second = (await builder.build([first])).binary;
  const third = (await builder.build([first, second])).binary;
  assert.equal(new Set([first, second, third]).size, 3);
  // A rebuilt app that crashed no longer runs, so its name is free. The first still runs.
  assert.equal((await builder.build([first])).binary, second);
});

test('an older compiler builds one save at a time and skips replaced ones', async t => {
  const builder = builderIn(t);
  builder.withServer = async () => { throw new Error('Unknown operation `build`.'); };
  const built = [], finish = [];
  t.mock.method(nativeWindow, 'buildNativeApp', ({ output }) => {
    built.push(output);
    return new Promise(resolve => finish.push(() => resolve({ code: 0, output: '' })));
  });
  const first = builder.build();
  while (!built.length) await new Promise(setImmediate);
  const second = builder.build(), third = builder.build();
  await new Promise(setImmediate);
  assert.equal(built.length, 1);
  finish[0]();
  while (built.length < 2) await new Promise(setImmediate);
  finish[1]();
  assert.deepEqual([await first, await second], [null, null]);
  assert.equal((await third).built, true);
  assert.equal(built.length, 2);
});

test('preview directory is stable per file', () => {
  assert.equal(previewDir('/tmp/apps/counter.kes', '/tmp/storage'), previewDir('/tmp/apps/counter.kes', '/tmp/storage'));
  assert.notEqual(previewDir('/tmp/apps/counter.kes', '/tmp/storage'), previewDir('/tmp/apps/chat.kes', '/tmp/storage'));
});

test('the preview page escapes the file name and loads only its own files', () => {
  const html = previewHtml({ name: 'a<b.kes', asset: file => `view/${file}`, csp: "default-src 'none'" });
  assert.match(html, /a&lt;b\.kes/);
  assert.doesNotMatch(html, /a<b/);
  assert.match(html, /default-src &#39;none&#39;/);
  assert.match(html, /src="view\/preview-view\.js"/);
});

test('tree flattening keeps semantic node frames and roles', () => {
  const nodes = flattenTree({ elements: [{ role: 'group', frame: [0, 0, 100, 100], children: [
    { role: 'text', label: 'Count 0', frame: [10, 10, 40, 20] },
    { role: 'button', key: 'add', label: 'Add one', frame: [20, 40, 60, 30], children: [] }
  ] }] });
  assert.equal(nodes.length, 2);
  assert.deepEqual(nodes[1].frame, [20, 40, 60, 30]);
  assert.equal(nodes[1].key, 'add');
  assert.equal(nodes[1].role, 'button');
});

test('source anchor prefers the node key and falls back to its label', () => {
  const source = 'button("Add one", add, key = "add")';
  assert.equal(findSourceAnchor(source, { key: 'add', label: 'Add one' }), source.indexOf('key = "add"'));
  assert.equal(findSourceAnchor(source, { key: 'missing', label: 'Add one' }), source.indexOf('"Add one"'));
  assert.equal(findSourceAnchor(source, { key: 'missing', label: 'missing' }), -1);
});
