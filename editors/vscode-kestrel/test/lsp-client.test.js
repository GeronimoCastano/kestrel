'use strict';

// The client half of the protocol, first against a fake child process so a
// request, a notification and a death are deterministic, then against the real
// `kestrel lsp` binary when one has been built.

const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const test = require('node:test');
const { EventEmitter } = require('events');
const { PassThrough } = require('stream');
const { pathToFileURL } = require('url');
const { LanguageServerClient } = require('../out/lsp-client');
const { LspTransport } = require('../out/lsp-transport');

function delay(ms = 0) {
  return new Promise(resolve => setTimeout(resolve, ms));
}

function waitFor(predicate, timeoutMs = 10000) {
  return new Promise((resolve, reject) => {
    const started = Date.now();
    const check = () => {
      let value;
      try {
        value = predicate();
      } catch (error) {
        value = null;
      }
      if (value) return resolve(value);
      if (Date.now() - started > timeoutMs) return reject(new Error('Timed out waiting for the language server'));
      setTimeout(check, 20);
    };
    check();
  });
}

function fakeChild() {
  const child = new EventEmitter();
  child.stdin = new PassThrough();
  child.stdout = new PassThrough();
  child.stderr = new PassThrough();
  child.killed = false;
  child.kill = () => {
    child.killed = true;
    child.emit('exit', null, 'SIGKILL');
  };
  return child;
}

// A server that answers every request and can publish notifications.
function fakeServer(child) {
  const wire = new LspTransport(child.stdin, child.stdout);
  const requests = [];
  wire.onMessage(message => {
    if (message.method === 'exit') {
      child.emit('exit', 0, null);
      return;
    }
    if (message.id === undefined) return;
    requests.push(message);
    // One method stays unanswered, so a test can keep a request in flight.
    if (message.method === 'textDocument/definition') return;
    wire.send({
      jsonrpc: '2.0',
      id: message.id,
      result: { method: message.method, echo: message.params || null }
    });
  });
  return { wire, requests };
}

test('a request gets its response and a notification reaches the editor', async () => {
  let child;
  let server;
  const client = new LanguageServerClient({
    command: 'fake-kestrel',
    root: process.cwd(),
    spawn: () => {
      child = fakeChild();
      server = fakeServer(child);
      return child;
    }
  });
  const diagnostics = [];
  client.onDiagnostics = params => diagnostics.push(params);
  await client.start();
  assert.strictEqual(client.running, true);
  assert.strictEqual(server.requests[0].method, 'initialize');

  const result = await client.request('textDocument/hover', {
    textDocument: { uri: 'file:///tmp/main.kes' },
    position: { line: 0, character: 0 }
  });
  assert.deepStrictEqual(result, {
    method: 'textDocument/hover',
    echo: { textDocument: { uri: 'file:///tmp/main.kes' }, position: { line: 0, character: 0 } }
  });

  server.wire.send({
    jsonrpc: '2.0',
    method: 'textDocument/publishDiagnostics',
    params: { uri: 'file:///tmp/main.kes', diagnostics: [{ message: 'expected String', severity: 1 }] }
  });
  await waitFor(() => diagnostics.length === 1);
  assert.strictEqual(diagnostics[0].diagnostics[0].message, 'expected String');

  await client.shutdown();
  assert.strictEqual(child.killed, false);
});

test('a server that dies mid-session rejects the request in flight', async () => {
  let child;
  const exits = [];
  const client = new LanguageServerClient({
    command: 'fake-kestrel',
    root: process.cwd(),
    spawn: () => {
      child = fakeChild();
      fakeServer(child);
      return child;
    },
    onExit: info => exits.push(info)
  });
  await client.start();
  const pending = client.request('textDocument/definition', {
    textDocument: { uri: 'file:///tmp/main.kes' },
    position: { line: 0, character: 0 }
  });
  child.emit('exit', 1, null);
  await assert.rejects(pending, /exited with 1/);
  assert.strictEqual(client.running, false);
  assert.strictEqual(exits.length, 1);
  assert.strictEqual(exits[0].code, 1);
  await assert.rejects(
    client.request('textDocument/hover', { textDocument: { uri: 'file:///tmp/main.kes' } }),
    /not running/
  );
});

test('the real kestrel lsp reports a type error and shuts down cleanly', { timeout: 30000 }, async t => {
  const candidates = [
    path.resolve(__dirname, '..', '..', '..', 'target', 'debug', 'kestrel'),
    path.resolve(__dirname, '..', '..', '..', 'target', 'release', 'kestrel')
  ];
  const command = candidates.find(candidate => fs.existsSync(candidate));
  if (!command) {
    t.skip('no kestrel binary under target/; build it with cargo build');
    return;
  }

  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-lsp-'));
  const diagnostics = [];
  const exits = [];
  const client = new LanguageServerClient({
    command,
    root,
    onDiagnostics: params => diagnostics.push(params),
    onExit: info => exits.push(info)
  });
  try {
    await client.start();
    assert.strictEqual(client.running, true);
    const file = path.join(root, 'main.kes');
    const uri = pathToFileURL(file).href;
    client.didOpen(uri, 'let a : String = 1\n');

    const published = await waitFor(() => {
      const last = diagnostics.filter(item => item.uri === uri).pop();
      return last && last.diagnostics && last.diagnostics.length ? last : null;
    });
    assert.strictEqual(published.diagnostics[0].code, 'E_TYPE');
    assert.strictEqual(published.diagnostics[0].severity, 1);
    assert(published.diagnostics[0].range.start.character > 0);

    await client.shutdown();
    assert.strictEqual(client.exited, true);
    assert.strictEqual(exits.length, 1);
    assert.strictEqual(exits[0].code, 0);
  } finally {
    await client.shutdown().catch(() => {});
    fs.rmSync(root, { recursive: true, force: true });
  }
});

console.log('kestrel LSP client tests pass');
