'use strict';

// What the Kestrel UI preview needs besides VS Code: where its builds live, how
// the node tree maps to the source, and the page the app is drawn on.

const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');
const nativeWindow = require('./native-window');
const { CheckDaemon } = require('./daemon');

function previewDir(source, storageRoot = os.tmpdir()) {
  const resolved = path.resolve(source);
  const base = path.basename(resolved, path.extname(resolved)).replace(/[^A-Za-z0-9_-]+/g, '-') || 'kestrel-ui';
  const hash = crypto.createHash('sha256').update(resolved).digest('hex').slice(0, 12);
  return path.join(storageRoot || os.tmpdir(), 'kestrel-ui-preview', `${base}-${hash}`);
}

function flattenTree(tree) {
  const found = [];
  const visit = node => {
    if (!node || !Array.isArray(node.frame)) return;
    const role = typeof node.role === 'string' ? node.role : '';
    const frame = node.frame;
    if (role && role !== 'group' && frame.length >= 4 && frame[2] > 0 && frame[3] > 0) {
      found.push({
        key: typeof node.key === 'string' ? node.key : '', role,
        label: typeof node.label === 'string' ? node.label : '',
        text: typeof node.text === 'string' ? node.text : '', frame: frame.slice(0, 4)
      });
    }
    for (const child of node.children || []) visit(child);
  };
  for (const element of tree && Array.isArray(tree.elements) ? tree.elements : []) visit(element);
  return found;
}

function findSourceAnchor(text, node) {
  if (!text || !node) return -1;
  const key = String(node.key || '').trim();
  if (key) {
    for (const quote of ['"', "'"]) {
      for (const pattern of [`key = ${quote}${key}${quote}`, `key=${quote}${key}${quote}`]) {
        const at = text.indexOf(pattern);
        if (at >= 0) return at;
      }
    }
  }
  for (const value of [node.label, node.text]) {
    if (!value) continue;
    for (const quote of ['"', "'"]) {
      const at = text.indexOf(quote + value + quote);
      if (at >= 0) return at;
    }
  }
  return -1;
}

// Builds one app for the preview. The compiler's server keeps the framework
// checked between builds, so a save costs the edited file.
class PreviewBuilder {
  constructor({ source, root, compiler, storageRoot, env }) {
    Object.assign(this, { source, root, compiler, env });
    this.dir = previewDir(source, storageRoot);
    this.newest = 0;
    this.server = null;
    this.alone = Promise.resolve();
  }

  // Resolves to { built, output, binary }, or to null when a newer build replaced this one.
  // `running` lists the binaries of the apps that run now, which a build must not touch.
  async build(running = []) {
    const number = ++this.newest;
    const suffix = process.platform === 'win32' ? '.exe' : '';
    // The app on screen and the one catching up use two names at most.
    const binary = [0, 1, 2].map(n => path.join(this.dir, `app-${n}${suffix}`)).find(name => !running.includes(name));
    let result;
    try {
      fs.mkdirSync(this.dir, { recursive: true });
      result = await this.withServer(binary);
    } catch (error) {
      const text = String(error.message || error);
      result = /Unknown operation/.test(text) ? await this.withoutServer(binary, number) : { built: false, output: text };
    }
    return number === this.newest && !result.cancelled ? { ...result, binary } : null;
  }

  withServer(output) {
    if (!this.server || this.server.state === 'failed') {
      this.server = new CheckDaemon(this.compiler, this.root, { env: this.env, timeoutMs: 120000 });
    }
    return this.server.build({ path: this.source, output });
  }

  // Kestrel 0.7.0 has no build request in its server. One build runs at a time, and a
  // build that a newer save replaced while it waited does not start.
  withoutServer(output, number) {
    this.alone = this.alone.then(async () => {
      if (number !== this.newest) return { cancelled: true };
      const result = await nativeWindow.buildNativeApp({
        compiler: this.compiler, root: this.root, source: this.source, output, env: this.env
      });
      return { built: result.code === 0, output: result.output };
    }).catch(error => ({ built: false, output: String(error.message || error) }));
    return this.alone;
  }

  dispose() {
    this.newest++;
    if (this.server) this.server.dispose();
  }
}

function escapeHtml(text) {
  return String(text).replace(/[&<>"']/g, ch => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch]));
}

// `asset` turns a file name in out/view into an address the page may load.
function previewHtml({ name, asset, csp = '' }) {
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
${csp ? `<meta http-equiv="Content-Security-Policy" content="${escapeHtml(csp)}">` : ''}
<meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="${escapeHtml(asset('preview.css'))}">
<title>${escapeHtml(name)}</title>
</head>
<body>
<header>
  <span id="status" role="status" data-state="busy">Building</span>
  <span class="space"></span>
  <select id="size" aria-label="Preview size">
    <option value="app">App size</option>
    <option value="fill">Fill the panel</option>
    <option value="393x852">Phone</option>
    <option value="820x1180">Tablet</option>
    <option value="1280x800">Desktop</option>
  </select>
  <button id="inspect" type="button" aria-pressed="false" title="Point at a control and click it to find it in the source">Inspect</button>
  <button id="restart" type="button" title="Start the app again from its first state">Restart</button>
</header>
<main id="stage">
  <div id="screen" hidden>
    <canvas id="app" aria-hidden="true"></canvas>
    <textarea id="keys" aria-label="${escapeHtml(name)} preview" autocomplete="off" autocapitalize="off" spellcheck="false"></textarea>
    <div id="nodes"></div>
  </div>
</main>
<section id="problem" hidden>
  <h2></h2>
  <pre></pre>
</section>
<script src="${escapeHtml(asset('preview-view.js'))}"></script>
</body>
</html>`;
}

module.exports = { PreviewBuilder, previewDir, previewHtml, flattenTree, findSourceAnchor };
