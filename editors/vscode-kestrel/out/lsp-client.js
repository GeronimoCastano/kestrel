'use strict';

// A JSON-RPC client for `kestrel lsp`. It owns the child process and the
// Content-Length transport, and it does not import VS Code, so a test can run it
// against the real compiler or against a fake child process.

const { spawn } = require('child_process');
const path = require('path');
const { pathToFileURL } = require('url');
const { LspTransport } = require('./lsp-transport');

const CLIENT_CAPABILITIES = {
  workspace: {
    workspaceFolders: true,
    configuration: false
  },
  textDocument: {
    synchronization: {
      dynamicRegistration: false,
      willSave: false,
      didSave: false
    },
    completion: {
      dynamicRegistration: false,
      completionItem: {
        snippetSupport: false,
        documentationFormat: ['markdown', 'plaintext']
      }
    },
    hover: {
      dynamicRegistration: false,
      contentFormat: ['markdown', 'plaintext']
    },
    documentSymbol: {
      dynamicRegistration: false,
      hierarchicalDocumentSymbolSupport: true
    },
    formatting: {
      dynamicRegistration: false
    }
  }
};

class LanguageServerClient {
  constructor(options = {}) {
    this.command = options.command;
    this.root = options.root;
    this.args = options.args || ['lsp', '--root', options.root];
    this.spawnProcess = options.spawn || spawn;
    this.onDiagnostics = options.onDiagnostics || (() => {});
    this.onExit = options.onExit || (() => {});
    this.onLog = options.onLog || (() => {});
    this.child = null;
    this.transport = null;
    this.pending = new Map();
    this.nextId = 1;
    this.running = false;
    this.exited = false;
    this.closing = false;
    this.resolveExit = null;
    this.exitPromise = new Promise(resolve => { this.resolveExit = resolve; });
  }

  async start() {
    if (this.child || this.exited) return this;
    const child = this.spawnProcess(this.command, this.args, {
      cwd: this.root,
      env: process.env,
      stdio: ['pipe', 'pipe', 'pipe']
    });
    this.child = child;
    this.transport = new LspTransport(child.stdout, child.stdin);
    if (child.stdin && typeof child.stdin.on === 'function') {
      child.stdin.on('error', () => {});
    }
    this.transport.onMessage(message => this.receive(message));
    this.transport.onError(error => this.log(`Protocol error: ${error.message}`));
    if (child.stderr && typeof child.stderr.on === 'function') {
      child.stderr.on('data', chunk => this.log(String(chunk).trimEnd()));
    }
    child.on('error', error => this.died(error));
    child.on('exit', (code, signal) => this.died(null, code, signal));

    const root = path.resolve(this.root);
    const result = await this.request('initialize', {
      processId: process.pid,
      clientInfo: { name: 'kestrel-vscode' },
      rootPath: root,
      rootUri: pathToFileURL(root).href,
      capabilities: CLIENT_CAPABILITIES,
      workspaceFolders: [{ uri: pathToFileURL(root).href, name: path.basename(root) }]
    });
    this.running = true;
    this.notify('initialized', {});
    return result;
  }

  request(method, params) {
    if (!this.transport || this.exited) {
      return Promise.reject(new Error('kestrel lsp is not running'));
    }
    const id = this.nextId;
    this.nextId += 1;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { method, resolve, reject });
      this.transport.send({ jsonrpc: '2.0', id, method, params });
    });
  }

  notify(method, params) {
    if (!this.transport || this.exited) return false;
    return this.transport.send({ jsonrpc: '2.0', method, params });
  }

  receive(message) {
    if (!message || typeof message !== 'object') return;
    if (message.id !== undefined && (message.result !== undefined || message.error !== undefined)) {
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.error) {
        const error = new Error(message.error.message || 'kestrel lsp rejected the request');
        error.code = message.error.code;
        pending.reject(error);
      } else {
        pending.resolve(message.result);
      }
      return;
    }
    if (message.method === 'textDocument/publishDiagnostics') {
      this.onDiagnostics(message.params || {});
      return;
    }
    if (message.method && this.onLog) this.log(`Ignoring ${message.method}`);
  }

  didOpen(uri, text, languageId = 'kestrel', version = 1) {
    return this.notify('textDocument/didOpen', {
      textDocument: { uri, languageId, version, text }
    });
  }

  didChange(uri, text, version) {
    return this.notify('textDocument/didChange', {
      textDocument: { uri, version },
      contentChanges: [{ text }]
    });
  }

  didClose(uri) {
    return this.notify('textDocument/didClose', { textDocument: { uri } });
  }

  async shutdown(timeoutMs = 3000) {
    if (!this.child || this.exited) {
      this.dispose();
      return;
    }
    this.closing = true;
    try {
      await this.request('shutdown', null);
    } catch (error) {
      // A server that already stopped has nothing to answer; `exit` follows below.
    }
    this.notify('exit', undefined);
    const exited = await Promise.race([
      this.exitPromise.then(() => true),
      new Promise(resolve => setTimeout(() => resolve(false), timeoutMs))
    ]);
    if (!exited && this.child) {
      this.child.kill();
      await this.exitPromise;
    }
    this.dispose();
  }

  dispose() {
    if (this.transport) {
      this.transport.dispose();
      this.transport = null;
    }
    this.child = null;
    this.running = false;
    for (const [id, pending] of this.pending) {
      this.pending.delete(id);
      pending.reject(new Error('kestrel lsp stopped before answering'));
    }
  }

  died(error, code, signal) {
    if (this.exited) return;
    this.exited = true;
    this.running = false;
    if (this.transport) {
      this.transport.dispose();
      this.transport = null;
    }
    const reason = error || new Error(`kestrel lsp exited${code === null || code === undefined ? '' : ` with ${code}`}${signal ? ` (${signal})` : ''}`);
    for (const [id, pending] of this.pending) {
      this.pending.delete(id);
      pending.reject(reason);
    }
    if (!this.closing) this.log(reason.message);
    this.resolveExit();
    this.onExit({ code, signal, error: reason });
  }

  log(text) {
    if (text) this.onLog(text);
  }
}

function startLanguageServerClient(options) {
  const client = new LanguageServerClient(options);
  return client.start().then(() => client);
}

module.exports = { LanguageServerClient, startLanguageServerClient, CLIENT_CAPABILITIES };
