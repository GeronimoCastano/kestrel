'use strict';

const path = require('path');
const vscode = require('vscode');
const { PreviewSession } = require('./preview-session');
const { previewHtml, findSourceAnchor } = require('./preview');

// Shows a PreviewSession in a webview beside the code.
class KestrelPreviewPanel {
  constructor({ context, panel, document, root, compiler, env, onDispose }) {
    this.panel = panel;
    this.document = document;
    const view = vscode.Uri.joinPath(context.extensionUri, 'out', 'view');
    const { webview } = panel;
    webview.options = { enableScripts: true, localResourceRoots: [view] };
    this.session = new PreviewSession({
      source: document.uri.fsPath, root, compiler, env, storageRoot: context.globalStorageUri?.fsPath,
      post: message => webview.postMessage(message),
      reveal: node => this.revealSource(node),
      log: text => this.log(text)
    });
    this.subscriptions = [
      webview.onDidReceiveMessage(message => this.session.receive(message)),
      // An app reads its modules too, so saving any Kestrel file rebuilds it.
      vscode.workspace.onDidSaveTextDocument(saved => {
        if (saved.languageId === 'kestrel') this.session.rebuild();
      }),
      panel.onDidChangeViewState(() => this.session.setVisible(panel.visible)),
      panel.onDidDispose(() => {
        for (const subscription of this.subscriptions) subscription.dispose();
        if (this.output) this.output.dispose();
        this.session.dispose();
        if (onDispose) onDispose(this);
      })
    ];
    webview.html = previewHtml({
      name: path.basename(document.uri.fsPath),
      asset: file => webview.asWebviewUri(vscode.Uri.joinPath(view, file)).toString(),
      csp: `default-src 'none'; style-src ${webview.cspSource} 'unsafe-inline'; script-src ${webview.cspSource}`
    });
    this.session.rebuild();
  }

  reveal() {
    this.panel.reveal(vscode.ViewColumn.Beside, true);
  }

  // What the app prints. The channel appears with its first line.
  log(text) {
    if (!this.output) this.output = vscode.window.createOutputChannel(`Kestrel UI: ${path.basename(this.document.uri.fsPath)}`);
    this.output.append(text);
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
}

module.exports = { KestrelPreviewPanel };
