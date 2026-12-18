'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { scriptText, pngSize, previewDir, previewHtml, flattenTree, findSourceAnchor } = require('../out/preview');

test('preview script serialises pointer and text events as JSON lines', () => {
  assert.equal(scriptText([]), '');
  assert.equal(scriptText([{ type: 'click', x: 10, y: 20 }, { type: 'text', text: 'K' }]),
    '{"type":"click","x":10,"y":20}\n{"type":"text","text":"K"}\n');
});

test('preview reads PNG dimensions', () => {
  const bytes = Buffer.alloc(24);
  bytes.writeUInt32BE(0x89504e47, 0);
  bytes.write('PNG', 1, 'ascii');
  bytes.writeUInt32BE(480, 16);
  bytes.writeUInt32BE(300, 20);
  assert.deepEqual(pngSize(bytes), { width: 480, height: 300 });
  assert.equal(pngSize(Buffer.from('not png')), null);
});

test('preview directory is stable per file', () => {
  assert.equal(previewDir('/tmp/apps/counter.kes', '/tmp/storage'), previewDir('/tmp/apps/counter.kes', '/tmp/storage'));
  assert.notEqual(previewDir('/tmp/apps/counter.kes', '/tmp/storage'), previewDir('/tmp/apps/chat.kes', '/tmp/storage'));
});

test('preview HTML carries a nonce, the file name and the replay hint', () => {
  const html = previewHtml('a<b.kes', 'nonce-123');
  assert.match(html, /a&lt;b\.kes/);
  assert.match(html, /nonce-123/);
  assert.match(html, /replay the session/);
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
