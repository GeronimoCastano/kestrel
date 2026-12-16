'use strict';

// The editor glue: what starts, what falls back, and what restarts. The client
// module is replaced with a recording stand-in, so this test never spawns a
// process and can decide exactly when the server "dies".

const assert = require('assert');
const Module = require('module');
const path = require('path');

class FakeClient {
  static instances = [];

  constructor(options) {
    this.options = options;
    this.args = options.args || ['lsp', '--root', options.root];
    this.started = 0;
    this.shutdowns = 0;
    this.opened = [];
    this.changed = [];
    FakeClient.instances.push(this);
  }

  async start() {
    this.started += 1;
    return { capabilities: {} };
  }

  async shutdown() {
    this.shutdowns += 1;
  }

  request(method) {
    if (method === 'textDocument/hover') {
      return Promise.resolve({
        contents: { kind: 'markdown', value: '```kestrel\nfunction f() : Int\n```\n\nComputes $x^2$.' },
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 6 } }
      });
    }
    if (method === 'textDocument/completion') {
      return Promise.resolve({
        isIncomplete: false,
        items: [{
          label: 'f',
          kind: 3,
          detail: 'f() : Int',
          textEdit: { range: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } }, newText: 'f' }
        }]
      });
    }
    if (method === 'textDocument/signatureHelp') {
      return Promise.resolve({
        signatures: [{
          label: 'f : (x : Int) -> Int',
          parameters: [{ label: 'x : Int' }],
          activeParameter: 0,
          documentation: { kind: 'markdown', value: 'Computes $x^2$.' }
        }],
        activeSignature: 0,
        activeParameter: 0
      });
    }
    if (method === 'textDocument/documentSymbol') {
      return Promise.resolve([{
        name: 'f',
        kind: 12,
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 6 } },
        selectionRange: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } }
      }]);
    }
    if (method === 'textDocument/formatting') {
      return Promise.resolve([{
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } },
        newText: 'formatted'
      }]);
    }
    return Promise.resolve(null);
  }

  didOpen(...args) { this.opened.push(args); }
  didChange(...args) { this.changed.push(args); }
  didClose() {}
  notify() {}
}

class Range {
  constructor(startLine, startCharacter, endLine, endCharacter) {
    if (typeof startLine === 'object') {
      this.start = startLine;
      this.end = startCharacter;
    } else {
      this.start = { line: startLine, character: startCharacter };
      this.end = { line: endLine, character: endCharacter };
    }
  }
}

function load({ folders, configuration = {} }) {
  const providers = {};
  const callbacks = {};
  const sets = [];
  const collection = {
    set(uri, items) { sets.push({ uri, items }); },
    delete() {},
    clear() { sets.length = 0; },
    dispose() {}
  };
  const vscode = {
    Range,
    Hover: class Hover {
      constructor(contents, range) { this.contents = contents; this.range = range; }
    },
    MarkdownString: class MarkdownString {
      constructor(value) { this.value = value; }
    },
    Diagnostic: class Diagnostic {
      constructor(range, message, severity) { Object.assign(this, { range, message, severity }); }
    },
    DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2, Hint: 3 },
    CompletionItem: class CompletionItem {
      constructor(label, kind) { this.label = label; this.kind = kind; }
    },
    CompletionItemKind: new Proxy({}, { get: (target, name) => String(name) }),
    SymbolKind: new Proxy({}, { get: (target, name) => String(name) }),
    DocumentSymbol: class DocumentSymbol {
      constructor(name, detail, kind, range, selectionRange) {
        Object.assign(this, { name, detail, kind, range, selectionRange });
      }
    },
    TextEdit: class TextEdit {
      constructor(range, newText) { Object.assign(this, { range, newText }); }
    },
    SignatureHelp: class SignatureHelp {
      constructor() { this.signatures = []; this.activeSignature = 0; this.activeParameter = 0; }
    },
    SignatureInformation: class SignatureInformation {
      constructor(label) { this.label = label; this.parameters = []; }
    },
    ParameterInformation: class ParameterInformation {
      constructor(label) { this.label = label; }
    },
    Uri: { parse: value => ({ toString: () => value, scheme: 'file', fsPath: value }) },
    window: {
      createOutputChannel: () => ({ appendLine() {}, dispose() {} })
    },
    languages: new Proxy({
      createDiagnosticCollection: () => collection,
      registerHoverProvider: (selector, provider) => { providers.hover = provider; return { dispose() {} }; },
      registerCompletionItemProvider: (selector, provider) => { providers.completion = provider; return { dispose() {} }; },
      registerDocumentSymbolProvider: (selector, provider) => { providers.symbols = provider; return { dispose() {} }; },
      registerDocumentFormattingEditProvider: (selector, provider) => { providers.formatting = provider; return { dispose() {} }; }
    }, { get: (target, name) => (name in target ? target[name] : () => ({ dispose() {} })) }),
    workspace: {
      workspaceFolders: folders,
      getWorkspaceFolder: () => folders[0],
      getConfiguration: () => ({ get: key => configuration[key] }),
      onDidOpenTextDocument: () => ({ dispose() {} }),
      onDidChangeTextDocument: () => ({ dispose() {} }),
      onDidCloseTextDocument: () => ({ dispose() {} }),
      onDidChangeConfiguration: () => ({ dispose() {} }),
      onDidChangeWorkspaceFolders: callback => { callbacks.folders = callback; return { dispose() {} }; },
      textDocuments: []
    }
  };

  const clientPath = require.resolve('../out/lsp-client');
  const previousClient = require.cache[clientPath];
  require.cache[clientPath] = {
    id: clientPath,
    filename: clientPath,
    loaded: true,
    exports: { LanguageServerClient: FakeClient, startLanguageServerClient: (...args) => new FakeClient(...args).start() }
  };
  const loadModule = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === 'vscode') return vscode;
    return loadModule.call(this, request, parent, isMain);
  };
  const file = require.resolve('../out/language-server');
  delete require.cache[file];
  let languageServer;
  try {
    const module = require(file);
    languageServer = module.setupLanguageServer({ subscriptions: [] });
  } finally {
    Module._load = loadModule;
    if (previousClient) require.cache[clientPath] = previousClient;
    else delete require.cache[clientPath];
  }
  return { providers, sets, callbacks, languageServer };
}

const folder = { uri: { fsPath: '/tmp/project', path: '/tmp/project' }, name: 'project' };
const document = {
  languageId: 'kestrel',
  uri: { scheme: 'file', fsPath: '/tmp/project/main.kes', toString: () => 'file:///tmp/project/main.kes' },
  version: 1,
  getText: () => 'function f() : Int = 1\n'
};

function tick() {
  return new Promise(resolve => setImmediate(resolve));
}

(async () => {
  // The setting is on and a folder exists: the server starts with that folder.
  {
    const { providers, languageServer } = load({ folders: [folder] });
    await tick();
    assert.strictEqual(FakeClient.instances.length, 1);
    const client = FakeClient.instances[0];
    assert.strictEqual(client.started, 1);
    assert.strictEqual(client.options.root, '/tmp/project');
    assert.deepStrictEqual(client.args, ['lsp', '--root', '/tmp/project']);
    assert.strictEqual(languageServer.active(document), true);

    // The language server answers through the normal VS Code providers.
    const hover = await providers.hover.provideHover(document, { line: 0, character: 1 });
    assert.strictEqual(hover.contents.value.includes('function f'), true);
    assert.strictEqual(hover.contents.value.includes('.svg'), true, 'server hover renders MathJax images');
    assert.strictEqual(hover.contents.supportHtml, true, 'rendered hover enables its image markup');
    const completions = await languageServer.completion(document, { line: 0, character: 1 });
    assert.strictEqual(completions[0].label, 'f');
    const symbols = await providers.symbols.provideDocumentSymbols(document);
    assert.strictEqual(symbols[0].name, 'f');

    // A server completion replaces the range it names, not just the text after the cursor.
    assert.strictEqual(completions[0].insertText, 'f');
    assert.deepStrictEqual(completions[0].range.start, { line: 0, character: 0 });
    assert.deepStrictEqual(completions[0].range.end, { line: 0, character: 1 });

    // No server items means no answer, so the compiler-based provider fills in.
    const answer = client.request.bind(client);
    client.request = (method, params) => (method === 'textDocument/completion'
      ? Promise.resolve({ isIncomplete: false, items: [] })
      : answer(method, params));
    assert.strictEqual(await languageServer.completion(document, { line: 0, character: 1 }), null);
    client.request = answer;

    // Signature help is the server's checked signature, with its active parameter.
    const help = await languageServer.signatureHelp(document, { line: 0, character: 2 });
    assert.strictEqual(help.signatures[0].label, 'f : (x : Int) -> Int');
    assert.strictEqual(help.signatures[0].parameters[0].label, 'x : Int');
    assert.strictEqual(help.signatures[0].documentation.value.includes('.svg'), true, 'server signature documentation renders MathJax images');
    assert.strictEqual(help.signatures[0].documentation.supportHtml, true);
    assert.strictEqual(help.activeSignature, 0);
    assert.strictEqual(help.activeParameter, 0);
    const edits = await providers.formatting.provideDocumentFormattingEdits(document, { tabSize: 2, insertSpaces: true });
    assert.strictEqual(edits[0].newText, 'formatted');

    languageServer.dispose();
    assert.strictEqual(client.shutdowns, 1);
  }

  // A different workspace folder restarts the server against that folder.
  {
    const folders = [folder];
    const { callbacks, languageServer } = load({ folders });
    await tick();
    const first = FakeClient.instances[FakeClient.instances.length - 1];
    folders[0] = { uri: { fsPath: '/tmp/other', path: '/tmp/other' }, name: 'other' };
    callbacks.folders({});
    for (let index = 0; index < 50 && FakeClient.instances.length === FakeClient.instances.indexOf(first) + 1; index += 1) await tick();
    const second = FakeClient.instances[FakeClient.instances.length - 1];
    assert.notStrictEqual(second, first, 'a new client started');
    assert.strictEqual(second.options.root, '/tmp/other');
    assert.strictEqual(first.shutdowns, 1, 'the old client shut down');
    languageServer.dispose();
  }

  // A dead server leaves the editor to the compiler providers.
  {
    const { providers, sets, languageServer } = load({ folders: [folder] });
    await tick();
    const client = FakeClient.instances[FakeClient.instances.length - 1];
    const states = [];
    languageServer.onRunningChange(active => states.push(active));
    client.options.onExit({ error: new Error('kestrel lsp exited') });
    await tick();
    assert.deepStrictEqual(states, [false]);
    assert.strictEqual(languageServer.active(document), false);
    assert.strictEqual(await providers.hover.provideHover(document, { line: 0, character: 1 }), null);
    assert.strictEqual(await languageServer.signatureHelp(document, { line: 0, character: 1 }), null);
    assert.strictEqual(sets.length, 0, 'diagnostics were cleared');
  }

  // With the setting off nothing starts.
  {
    const before = FakeClient.instances.length;
    const { languageServer } = load({ folders: [folder], configuration: { useLanguageServer: false } });
    await tick();
    assert.strictEqual(FakeClient.instances.length, before);
    assert.strictEqual(languageServer.active(document), false);
    languageServer.dispose();
  }

  console.log('kestrel language server glue tests pass');
})();
