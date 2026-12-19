'use strict';

const fs = require('fs');
const path = require('path');
const crypto = require('crypto');
const vscode = require('vscode');
const { PreviewRunner, previewHtml, findSourceAnchor } = require('./preview');

class KestrelPreviewPanel {
  constructor({ context, panel, document, root, compiler, env, onDispose }) {
    this.panel = panel;
    this.document = document;
    this.source = document.uri.fsPath;
    this.events = [];
    this.queue = Promise.resolve();
    this.disposed = false;
    this.onDispose = onDispose;
    this.runner = new PreviewRunner({
      source: this.source, root, compiler, storageRoot: context.globalStorageUri?.fsPath, env
    });
    const nonce = crypto.randomBytes(16).toString('base64');
    panel.webview.options = { enableScripts: true };
    panel.webview.html = previewHtml(path.basename(this.source), nonce);
    this.subscriptions = [
      panel.webview.onDidReceiveMessage(message => this.receive(message)),
      vscode.workspace.onDidSaveTextDocument(saved => {
        if (saved.uri.fsPath === this.source) this.enqueue(() => this.rebuild());
      }),
      panel.onDidDispose(() => this.dispose())
    ];
    this.enqueue(() => this.rebuild());
  }

  reveal() {
    this.panel.reveal(vscode.ViewColumn.Beside, true);
  }

  post(message) {
    if (!this.disposed) this.panel.webview.postMessage(message);
  }

  enqueue(task) {
    this.queue = this.queue.then(task).catch(error => {
      this.post({ type: 'error', text: String(error && error.message || error) });
    });
    return this.queue;
  }

  async rebuild() {
    if (fs.existsSync(this.runner.output)) {
      // Keep the panel responsive while the new build compiles: replay into the
      // last good binary first, then replace the frame when the build succeeds.
      this.post({ type: 'status', text: 'Rebuilding…' });
      await this.refresh();
    } else {
      this.post({ type: 'status', text: 'Building…' });
    }
    const built = await this.runner.build();
    if (built.code !== 0) {
      this.post({ type: 'error', text: built.output.trim() || 'Build failed.' });
      return;
    }
    await this.refresh();
  }

  async refresh() {
    try {
      const frame = await this.runner.render(this.events);
      this.post({ type: 'frame', image: frame.png.toString('base64'), width: frame.width, height: frame.height, nodes: frame.nodes });
    } catch (error) {
      this.post({ type: 'error', text: String(error && error.message || error) });
    }
  }

  receive(message) {
    if (!message || typeof message !== 'object') return;
    if (message.type === 'reset') {
      this.events = [];
      this.enqueue(() => this.refresh());
    } else if (message.type === 'click' && Number.isFinite(message.x) && Number.isFinite(message.y)) {
      this.events.push({ type: 'click', x: message.x, y: message.y });
      this.enqueue(() => this.refresh());
    } else if (message.type === 'text' && typeof message.text === 'string' && message.text.length) {
      this.events.push({ type: 'text', text: message.text });
      this.enqueue(() => this.refresh());
    } else if (message.type === 'key' && Number.isInteger(message.key)) {
      this.events.push({ type: 'key', key: message.key, mods: 0 });
      this.enqueue(() => this.refresh());
    }
    else if (message.type === 'inspect' && message.node) this.revealSource(message.node);
  }

  async revealSource(node) {
    const offset = findSourceAnchor(this.document.getText(), node);
    if (offset < 0) {
      vscode.window.showInformationMessage(`No source anchor found for ${node.role || 'element'}${node.key ? ` [${node.key}]` : ''}.`);
      return;
    }
    const position = this.document.positionAt(offset);
    const editor = await vscode.window.showTextDocument(this.document, { viewColumn: vscode.ViewColumn.One, preserveFocus: false });
    editor.selection = new vscode.Selection(position, position);
    editor.revealRange(new vscode.Range(position, position), vscode.TextEditorRevealType.InCenter);
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    for (const subscription of this.subscriptions) subscription.dispose();
    if (this.onDispose) this.onDispose(this);
  }
}

module.exports = { KestrelPreviewPanel };
