'use strict';

// Content-Length framing is byte based, so these tests feed the transport one
// stream without any editor or compiler process behind it.

const assert = require('assert');
const { PassThrough } = require('stream');
const { LspTransport } = require('../out/lsp-transport');

function framed(message) {
  const body = Buffer.from(JSON.stringify(message), 'utf8');
  return { header: Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, 'ascii'), body };
}

function transport() {
  const input = new PassThrough();
  const output = new PassThrough();
  const wire = new LspTransport(input, output);
  const messages = [];
  const errors = [];
  wire.onMessage(message => messages.push(message));
  wire.onError(error => errors.push(error));
  return { input, output, wire, messages, errors };
}

// A header that arrives in pieces, then its body in pieces.
{
  const { input, messages } = transport();
  const { header, body } = framed({ jsonrpc: '2.0', id: 1, result: { done: true } });
  input.write(header.subarray(0, 5));
  input.write(header.subarray(5, 20));
  input.write(header.subarray(20));
  input.write(body.subarray(0, 3));
  input.write(body.subarray(3));
  assert.deepStrictEqual(messages, [{ jsonrpc: '2.0', id: 1, result: { done: true } }]);
}

// Two messages in one chunk, and a body measured in bytes rather than text
// units: the `é` and the emoji are several bytes each.
{
  const { input, messages } = transport();
  const first = framed({ jsonrpc: '2.0', method: 'textDocument/publishDiagnostics', params: { uri: 'file:///t.kes', diagnostics: [{ message: 'é😀' }] } });
  const second = framed({ jsonrpc: '2.0', id: 2, result: null });
  input.write(Buffer.concat([first.header, first.body, second.header, second.body]));
  assert.strictEqual(messages.length, 2);
  assert.strictEqual(messages[0].params.diagnostics[0].message, 'é😀');
  assert.deepStrictEqual(messages[1], { jsonrpc: '2.0', id: 2, result: null });
}

// What the transport writes is one header and one body, with the length of the
// UTF-8 body rather than of the JavaScript string.
{
  const { wire, output } = transport();
  const chunks = [];
  output.on('data', chunk => chunks.push(chunk));
  wire.send({ jsonrpc: '2.0', id: 7, result: 'é😀' });
  const written = Buffer.concat(chunks);
  const text = written.toString('utf8');
  const body = '{"jsonrpc":"2.0","id":7,"result":"é😀"}';
  assert.strictEqual(text, `Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
}

// Extra headers are ignored, and a missing Content-Length is an error rather
// than a silent hang.
{
  const { input, messages, errors } = transport();
  const body = Buffer.from(JSON.stringify({ jsonrpc: '2.0', id: 3, result: true }), 'utf8');
  input.write(Buffer.concat([
    Buffer.from('Content-Type: application/vscode-jsonrpc; charset=utf-8\r\n', 'ascii'),
    Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, 'ascii'),
    body,
    Buffer.from('Bad-Header: yes\r\n\r\n', 'ascii')
  ]));
  assert.deepStrictEqual(messages, [{ jsonrpc: '2.0', id: 3, result: true }]);
  assert.strictEqual(errors.length, 1);
  assert(errors[0].message.includes('Content-Length'));
}

console.log('kestrel LSP transport tests pass');
