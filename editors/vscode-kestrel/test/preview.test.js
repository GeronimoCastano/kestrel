'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { scriptText, pngSize, previewDir, previewHtml } = require('../out/preview');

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
