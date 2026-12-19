'use strict';
// Runs inside a real extension host; build/test-vscode-preview.js drives the preview panel.
const fs = require('fs');
const path = require('path');
const assert = require('assert');
const vscode = require('vscode');
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

exports.run = async function () {
  const root = process.env.KESTREL_VSCODE_QA;
  const result = { passed: false };
  try {
    const document = await vscode.workspace.openTextDocument(path.join(root, 'app.kes'));
    await vscode.window.showTextDocument(document, vscode.ViewColumn.One);
    await vscode.commands.executeCommand('kestrel.ui.openPreview');
    fs.writeFileSync(path.join(root, 'preview.ready'), '');
    const inspected = path.join(root, 'preview.inspected');
    const anchor = document.getText().indexOf('key = "add"');
    const selected = () => vscode.window.visibleTextEditors.some(editor =>
      editor.document === document && document.offsetAt(editor.selection.active) === anchor);
    while (!fs.existsSync(inspected)) await pause(50);
    for (let i = 0; i < 100 && !selected(); i++) await pause(50);
    assert(selected(), 'inspecting the button moves the editor to its key');
    result.passed = true;
  } catch (error) { result.error = String(error && error.stack || error); }
  fs.writeFileSync(path.join(root, 'api-result.json'), JSON.stringify(result));
};
