'use strict';

// The editor side of `kestrel lsp`: one server per workspace folder, normal
// VS Code providers in front of it, and the compiler-based providers as the
// fallback whenever the server is off or gone.
//
// The protocol itself lives in lsp-client.js and lsp-transport.js, which do not
// import VS Code. This file only turns their messages into editor objects.

const vscode = require('vscode');
const path = require('path');
const { resolveCompiler } = require('./compiler');
const { LanguageServerClient } = require('./lsp-client');
const { rangeFromLsp } = require('./lsp-position');
const docMath = require('./documentation');
const builtins = require('./builtins');

const selector = { language: 'kestrel' };

const SYMBOL_KINDS = {
  2: 'Module',
  3: 'Namespace',
  4: 'Package',
  5: 'Class',
  6: 'Method',
  7: 'Property',
  8: 'Field',
  9: 'Constructor',
  10: 'Enum',
  11: 'Interface',
  12: 'Function',
  13: 'Variable',
  14: 'Constant',
  15: 'String',
  16: 'Number',
  17: 'Boolean',
  18: 'Array',
  19: 'Object',
  20: 'Key',
  21: 'Null',
  22: 'EnumMember',
  23: 'Struct',
  24: 'Event',
  25: 'Operator',
  26: 'TypeParameter'
};

const COMPLETION_KINDS = {
  1: 'Text',
  2: 'Method',
  3: 'Function',
  4: 'Constructor',
  5: 'Field',
  6: 'Variable',
  7: 'Class',
  8: 'Interface',
  9: 'Module',
  10: 'Property',
  11: 'Unit',
  12: 'Value',
  13: 'Enum',
  14: 'Keyword',
  15: 'Snippet',
  16: 'Color',
  17: 'File',
  18: 'Reference',
  19: 'Folder',
  20: 'EnumMember',
  21: 'Constant',
  22: 'Struct',
  23: 'Event',
  24: 'Operator',
  25: 'TypeParameter'
};

function isLspDocument(document) {
  if (!document || document.languageId !== 'kestrel') return false;
  const scheme = (document.uri && document.uri.scheme) || 'file';
  return scheme === 'file' && !document.notebook;
}

function folderPath(folder) {
  return (folder && folder.uri && (folder.uri.fsPath || folder.uri.path)) || '';
}

// A type name without its arguments and its module: `std.core.List[Int]` is `List`.
function baseName(type) {
  return String(type || '').replace(/\[.*$/s, '').split('.').pop();
}

const ITERABLES = new Set(['List', 'Set', 'SortedSet', 'MutSet', 'Array', 'Map', 'MutMap', 'Lazy', 'Bytes']);

// The compiler defines its own functions in Rust, so no `///` block documents
// them and the server names them instead, such as `std.core.List.sorted`. Their
// documentation ships with the extension.
function builtinDocumentation(internal) {
  if (!internal) return '';
  const path = internal.split('.');
  const name = path.pop();
  const owner = path[path.length - 1] || '';
  const found = builtins.named(name).filter(entry => entry.documentation);
  const entry = found.find(entry => entry.receiver && baseName(entry.receiver) === owner)
    || found.find(entry => entry.receiver && baseName(entry.receiver) === 'Iterable' && ITERABLES.has(owner))
    || found.find(entry => entry.static && entry.static.toLowerCase() === owner.toLowerCase())
    || found.find(entry => !entry.receiver && (entry.module || '') === path.join('.'))
    || (owner === 'core' ? found.find(entry => !entry.receiver && !entry.static) : undefined);
  return entry ? entry.documentation : '';
}

function setupLanguageServer(context, options = {}) {
  const diagnostics = vscode.languages.createDiagnosticCollection('kestrel-lsp');
  let log = null;
  try {
    log = vscode.window.createOutputChannel('Kestrel Language Server');
  } catch (error) {
    log = null;
  }

  let client = null;
  let state = 'stopped';
  let starting = null;
  let root = '';
  const runningListeners = new Set();
  const checkedListeners = new Set();

  function setting(key, fallback) {
    try {
      const value = vscode.workspace.getConfiguration('kestrel').get(key);
      return value === undefined ? fallback : value;
    } catch (error) {
      return fallback;
    }
  }

  function appendLog(text) {
    if (log && text) log.appendLine(text);
  }

  function running() {
    return state === 'running' && client !== null;
  }

  function active(document) {
    return running() && isLspDocument(document);
  }

  function setState(next) {
    if (state === next) return;
    state = next;
    for (const listener of [...runningListeners]) {
      try {
        listener(next === 'running');
      } catch (error) {
        // A broken listener must not take the server down.
      }
    }
  }

  function clearDiagnostics() {
    if (typeof diagnostics.clear === 'function') {
      diagnostics.clear();
      return;
    }
    for (const document of vscode.workspace.textDocuments || []) {
      try {
        diagnostics.delete(document.uri);
      } catch (error) {
        // The collection may already be disposed.
      }
    }
  }

  function clearDocument(document) {
    try {
      diagnostics.delete(document.uri);
    } catch (error) {
      // The collection may already be disposed.
    }
  }

  function receiveDiagnostics(params) {
    const text = params && params.uri;
    if (!text) return;
    let uri;
    try {
      if (typeof vscode.Uri.parse === 'function') uri = vscode.Uri.parse(text);
      else if (typeof vscode.Uri.file === 'function') uri = vscode.Uri.file(text.replace(/^file:\/\//, ''));
      else return;
    } catch (error) {
      return;
    }
    diagnostics.set(uri, (params.diagnostics || []).map(toDiagnostic));
    // Published diagnostics mean a finished check, so what it inferred is new too.
    for (const listener of [...checkedListeners]) listener();
  }

  function toDiagnostic(item) {
    const range = rangeFromLsp(item.range);
    const found = new vscode.Diagnostic(
      new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character),
      item.message || '',
      severityOf(item.severity)
    );
    if (item.code !== undefined && item.code !== null) found.code = item.code;
    found.source = item.source || 'kestrel';
    return found;
  }

  function severityOf(severity) {
    const kinds = vscode.DiagnosticSeverity || {};
    switch (severity) {
      case 1: return kinds.Error;
      case 2: return kinds.Warning;
      case 3: return kinds.Information === undefined ? kinds.Warning : kinds.Information;
      case 4: return kinds.Hint === undefined ? kinds.Warning : kinds.Hint;
      default: return kinds.Error;
    }
  }

  function commandForServer() {
    return resolveCompiler(setting('compilerPath', '') || '').command;
  }

  function folderFor(document) {
    const folders = Array.isArray(vscode.workspace.workspaceFolders) ? vscode.workspace.workspaceFolders : [];
    if (!folders.length) return null;
    if (document && typeof vscode.workspace.getWorkspaceFolder === 'function') {
      try {
        const found = vscode.workspace.getWorkspaceFolder(document.uri);
        if (found) return found;
      } catch (error) {
        // Fall through to the first folder.
      }
    }
    return folders[0];
  }

  function sendOpen(document) {
    if (!client || !running() || !isLspDocument(document)) return;
    try {
      client.didOpen(document.uri.toString(), document.getText(), document.languageId, document.version || 1);
    } catch (error) {
      appendLog(`Could not open ${document.uri.toString()} in kestrel lsp: ${error.message}`);
    }
  }

  function syncOpenDocuments() {
    for (const document of vscode.workspace.textDocuments || []) sendOpen(document);
  }

  function start() {
    if (starting) return starting;
    if (!setting('useLanguageServer', true)) return Promise.resolve(false);
    const folder = folderFor(undefined);
    const nextRoot = folderPath(folder);
    if (!nextRoot) return Promise.resolve(false);
    const command = commandForServer();
    const next = new LanguageServerClient({
      command,
      root: nextRoot,
      onDiagnostics: receiveDiagnostics,
      onLog: appendLog,
      onExit: info => {
        if (client !== next) return;
        client = null;
        setState('stopped');
        clearDiagnostics();
        if (info && info.error) {
          appendLog(`kestrel lsp stopped; using the compiler directly: ${info.error.message}`);
        }
      }
    });
    client = next;
    root = nextRoot;
    state = 'starting';
    starting = next
      .start()
      .then(() => {
        starting = null;
        if (client !== next) return false;
        setState('running');
        syncOpenDocuments();
        return true;
      })
      .catch(error => {
        starting = null;
        if (client === next) client = null;
        setState('stopped');
        appendLog(`Could not start kestrel lsp at ${command}: ${error.message}`);
        return false;
      });
    return starting;
  }

  async function stop() {
    const current = client;
    client = null;
    root = '';
    setState('stopped');
    clearDiagnostics();
    if (current) {
      try {
        await current.shutdown();
      } catch (error) {
        appendLog(`Could not stop kestrel lsp cleanly: ${error.message}`);
      }
    }
  }

  async function restart() {
    await stop();
    return start();
  }

  function hoverText(contents) {
    if (!contents) return '';
    if (typeof contents === 'string') return contents;
    if (Array.isArray(contents)) return contents.map(hoverText).filter(Boolean).join('\n\n');
    if (typeof contents.value === 'string') return contents.value;
    return '';
  }

  // Server documentation is Markdown from the compiler's `///` blocks. Render
  // its TeX with the same offline MathJax images, theme colors and editor font
  // size the extension's own hover, signature and completion use.
  function markdownString(value) {
    const kind = vscode.window.activeColorTheme?.kind;
    const color = kind === 2 || kind === 3 ? '#e0e0e0' : '#333333';
    const editor = vscode.workspace.getConfiguration('editor', vscode.window.activeTextEditor?.document);
    const fontSize = editor.get('fontSize') || 14;
    const rendered = docMath.render(value, color, fontSize);
    const markdown = new vscode.MarkdownString(rendered);
    markdown.supportHtml = rendered !== value && rendered.includes('<img src="file:');
    return markdown;
  }

  // A parameter label is either text that appears in the signature's label or
  // a [start, end] pair of offsets into it; VS Code takes both shapes.
  function parameterLabel(label) {
    if (typeof label === 'string') return label;
    if (Array.isArray(label) && label.length === 2) return [label[0], label[1]];
    return '';
  }

  function signatureHelpFromServer(result) {
    if (!result || !Array.isArray(result.signatures) || !result.signatures.length) return null;
    const help = new vscode.SignatureHelp();
    help.signatures = result.signatures.map(signature => {
      const information = new vscode.SignatureInformation(signature.label || '');
      information.parameters = (signature.parameters || []).map(
        parameter => new vscode.ParameterInformation(parameterLabel(parameter.label))
      );
      if (signature.documentation) {
        information.documentation = markdownString(hoverText(signature.documentation));
      }
      if (Number.isInteger(signature.activeParameter)) information.activeParameter = signature.activeParameter;
      return information;
    });
    help.activeSignature = Number.isInteger(result.activeSignature) ? result.activeSignature : 0;
    help.activeParameter = Number.isInteger(result.activeParameter) ? result.activeParameter : 0;
    return help;
  }

  // Signature help from the server, or null when the server is off or has no
  // call to describe. The caller decides what to show in that case.
  async function signatureHelp(document, position, context) {
    if (!active(document)) return null;
    try {
      const result = await client.request('textDocument/signatureHelp', {
        textDocument: { uri: document.uri.toString() },
        position: { line: position.line, character: position.character },
        context: {
          triggerKind: (context && context.triggerKind) || 1,
          triggerCharacter: context && context.triggerCharacter,
          isRetrigger: Boolean(context && context.isRetrigger)
        }
      });
      return signatureHelpFromServer(result);
    } catch (error) {
      return null;
    }
  }

  // The items the server offers, or null when it has none. The compiler-based
  // provider answers the cases the server has no table for, such as the static
  // members of `Tensor`.
  async function completion(document, position, context) {
    if (!active(document)) return null;
    try {
      const result = await client.request('textDocument/completion', {
        textDocument: { uri: document.uri.toString() },
        position: { line: position.line, character: position.character },
        context: {
          triggerKind: context && context.triggerCharacter ? 2 : 1,
          triggerCharacter: context && context.triggerCharacter
        }
      });
      const items = (Array.isArray(result) ? result : (result && result.items) || []).map(completionItem);
      // The type before a dot, which picks the methods that the compiler defines itself.
      items.receiver = (result && result.receiver) || '';
      return items.length || items.receiver ? items : null;
    } catch (error) {
      return null;
    }
  }

  // The documentation of the highlighted item. A list holds hundreds of names,
  // and rendering a page for each one would cost more than the list itself.
  async function resolveCompletion(found) {
    const item = found.server;
    if (!item || !item.data || found.documentation || !running()) return found;
    try {
      const resolved = await client.request('completionItem/resolve', item);
      const value = hoverText(resolved && resolved.documentation);
      if (value) found.documentation = markdownString(value);
    } catch (error) {
      // The item stays usable without its documentation.
    }
    return found;
  }

  // The parameter each positional argument fills, from the checker's own
  // resolution of the call, or null when the server cannot say.
  const argumentNames = document => wholeFile('kestrel/argumentNames', document);

  // The type of every name declared without one, or null when the server cannot say.
  const bindingTypes = document => wholeFile('kestrel/bindingTypes', document);

  async function wholeFile(method, document) {
    if (!active(document)) return null;
    try {
      const found = await client.request(method, {
        textDocument: { uri: document.uri.toString() }
      });
      return Array.isArray(found) ? found : null;
    } catch (error) {
      // An older compiler has no such request.
      return null;
    }
  }

  function completionItem(item) {
    const name = COMPLETION_KINDS[item.kind] || 'Text';
    const kind = vscode.CompletionItemKind[name] === undefined
      ? vscode.CompletionItemKind.Text
      : vscode.CompletionItemKind[name];
    const found = new vscode.CompletionItem(item.label, kind);
    found.detail = item.detail;
    found.server = item;
    if (item.labelDetails) found.label = { label: item.label, ...item.labelDetails };
    if (Array.isArray(item.additionalTextEdits)) {
      found.additionalTextEdits = item.additionalTextEdits.map(edit => {
        const range = rangeFromLsp(edit.range);
        return new vscode.TextEdit(
          new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character),
          edit.newText
        );
      });
    }
    // A chosen argument ends in `name = `, where its value goes. The argument
    // hint takes over from the list there.
    if (item.data && item.data.callee) {
      found.command = { command: 'editor.action.triggerParameterHints', title: 'Show the argument' };
    }
    if (item.documentation) {
      found.documentation = markdownString(hoverText(item.documentation));
    }
    // The server names the text an item replaces: the start of a string
    // literal, an import path typed so far, or a selective-import name. The
    // editor does not guess a word when the item says what it replaces.
    if (item.textEdit && item.textEdit.range) {
      const edit = rangeFromLsp(item.textEdit.range);
      found.range = new vscode.Range(
        edit.start.line,
        edit.start.character,
        edit.end.line,
        edit.end.character
      );
      found.insertText = item.textEdit.newText;
    } else if (item.insertText) {
      found.insertText = item.insertText;
    }
    if (item.sortText) found.sortText = item.sortText;
    if (item.filterText) found.filterText = item.filterText;
    return found;
  }

  function symbolOf(item) {
    const name = SYMBOL_KINDS[item.kind] || 'Variable';
    const kind = vscode.SymbolKind[name] === undefined ? vscode.SymbolKind.Variable : vscode.SymbolKind[name];
    if (item.location) {
      const location = rangeFromLsp(item.location.range);
      const range = new vscode.Range(location.start.line, location.start.character, location.end.line, location.end.character);
      return new vscode.DocumentSymbol(item.name || '', '', kind, range, range);
    }
    const range = rangeFromLsp(item.range);
    const selection = rangeFromLsp(item.selectionRange || item.range);
    return new vscode.DocumentSymbol(
      item.name || '',
      item.detail || '',
      kind,
      new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character),
      new vscode.Range(selection.start.line, selection.start.character, selection.end.line, selection.end.character)
    );
  }

  const disposables = [];
  function register(value) {
    if (value) disposables.push(value);
    return value;
  }

  register(vscode.languages.registerHoverProvider(selector, {
    async provideHover(document, position) {
      if (!active(document)) return null;
      try {
        const result = await client.request('textDocument/hover', {
          textDocument: { uri: document.uri.toString() },
          position: { line: position.line, character: position.character }
        });
        let markdown = hoverText(result && result.contents);
        if (!markdown) return null;
        const origin = result.kestrel || {};
        // Only the signature came back, so the documentation is the extension's.
        if (/```\s*$/.test(markdown)) {
          const documentation = builtinDocumentation(origin.builtin);
          if (documentation) markdown += `\n\n${documentation}`;
        }
        if (options.referenceLink) markdown += options.referenceLink(origin.file, origin.name);
        const range = result.range ? rangeFromLsp(result.range) : null;
        return new vscode.Hover(
          markdownString(markdown),
          range ? new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character) : undefined
        );
      } catch (error) {
        return null;
      }
    }
  }));

  register(vscode.languages.registerDocumentSymbolProvider(selector, {
    async provideDocumentSymbols(document) {
      if (!active(document)) return null;
      try {
        const result = await client.request('textDocument/documentSymbol', {
          textDocument: { uri: document.uri.toString() }
        });
        const items = Array.isArray(result) ? result : [];
        return items.length ? items.map(symbolOf) : null;
      } catch (error) {
        return null;
      }
    }
  }));

  register(vscode.languages.registerDocumentFormattingEditProvider(selector, {
    async provideDocumentFormattingEdits(document, options) {
      if (!active(document)) return null;
      try {
        const result = await client.request('textDocument/formatting', {
          textDocument: { uri: document.uri.toString() },
          options: {
            tabSize: (options && options.tabSize) || 2,
            insertSpaces: options ? options.insertSpaces !== false : true
          }
        });
        if (!Array.isArray(result) || !result.length) return null;
        return result.map(edit => {
          const range = rangeFromLsp(edit.range);
          return new vscode.TextEdit(
            new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character),
            edit.newText
          );
        });
      } catch (error) {
        return null;
      }
    }
  }));

  function listen(value) {
    if (value) context.subscriptions.push(value);
  }

  listen(diagnostics);
  if (log) listen(log);
  for (const disposable of disposables) listen(disposable);

  listen(vscode.workspace.onDidOpenTextDocument(document => sendOpen(document)));
  listen(vscode.workspace.onDidChangeTextDocument(event => {
    if (!client || !running() || !isLspDocument(event.document)) return;
    try {
      client.didChange(event.document.uri.toString(), event.document.getText(), event.document.version || 1);
    } catch (error) {
      appendLog(`Could not update ${event.document.uri.toString()}: ${error.message}`);
    }
  }));
  listen(vscode.workspace.onDidCloseTextDocument(document => {
    clearDocument(document);
    if (!client || !running() || !isLspDocument(document)) return;
    try {
      client.didClose(document.uri.toString());
    } catch (error) {
      // The server will clear the list when it notices the closed input.
    }
  }));
  listen(vscode.workspace.onDidChangeConfiguration(event => {
    if (!event || typeof event.affectsConfiguration !== 'function') return;
    if (event.affectsConfiguration('kestrel.useLanguageServer') || event.affectsConfiguration('kestrel.compilerPath') || event.affectsConfiguration('kestrel.uiPath')) {
      restart();
    }
  }));
  listen(vscode.workspace.onDidChangeWorkspaceFolders ? vscode.workspace.onDidChangeWorkspaceFolders(() => {
    const next = folderPath(folderFor(undefined));
    if (next !== root) restart();
  }) : null);

  context.subscriptions.push({ dispose: () => { stop(); } });
  start();

  return {
    active,
    running,
    completion,
    resolveCompletion,
    argumentNames,
    bindingTypes,
    signatureHelp,
    onChecked(listener) {
      checkedListeners.add(listener);
      return () => checkedListeners.delete(listener);
    },
    onRunningChange(listener) {
      runningListeners.add(listener);
      return () => runningListeners.delete(listener);
    },
    restart,
    stop,
    dispose() {
      for (const disposable of disposables) {
        try {
          disposable.dispose();
        } catch (error) {
          // Already disposed.
        }
      }
      disposables.length = 0;
      runningListeners.clear();
      stop();
    }
  };
}

module.exports = { setupLanguageServer, isLspDocument, builtinDocumentation };
