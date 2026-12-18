'use strict';

// A replay-based Kestrel UI preview. Each pointer or text event is appended to
// the input log; a headless run replays the log into the current build and
// writes one frame. Rebuilding replays the same log into the new executable, so
// ordinary state survives a save without serialising app state.

const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawn } = require('child_process');
const nativeWindow = require('./native-window');

function scriptText(events) {
  if (!events || !events.length) return '';
  return events.map(event => JSON.stringify(event)).join('\n') + '\n';
}

function pngSize(buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length < 24) return null;
  if (buffer.readUInt32BE(0) !== 0x89504e47 || buffer.toString('ascii', 1, 4) !== 'PNG') return null;
  return { width: buffer.readUInt32BE(16), height: buffer.readUInt32BE(20) };
}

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

function runProcess(binary, env, cwd, spawnImpl, timeoutMs) {
  return new Promise((resolve, reject) => {
    const child = spawnImpl(binary, [], { cwd, env });
    let output = '';
    child.stdout.on('data', chunk => { output += chunk; });
    child.stderr.on('data', chunk => { output += chunk; });
    child.on('error', reject);
    const timer = setTimeout(() => {
      try { child.kill(); } catch (error) { /* already gone */ }
      resolve({ code: 1, output: `${output}\nPreview run timed out after ${timeoutMs} ms.` });
    }, timeoutMs);
    child.on('close', code => {
      clearTimeout(timer);
      resolve({ code: code === null ? 1 : code, output });
    });
  });
}

class PreviewRunner {
  constructor({ source, root, compiler, storageRoot, env, frames = 30, frameMs = 33, scale = 1, spawnImpl = spawn, timeoutMs = 30000 }) {
    this.source = source;
    this.root = root;
    this.compiler = compiler;
    this.env = env;
    this.frames = frames;
    this.frameMs = frameMs;
    this.scale = scale;
    this.spawnImpl = spawnImpl;
    this.timeoutMs = timeoutMs;
    this.dir = previewDir(source, storageRoot);
    const executable = process.platform === 'win32' ? '.exe' : '';
    this.output = path.join(this.dir, `preview-app${executable}`);
    this.candidate = path.join(this.dir, `preview-app-building${executable}`);
    this.scriptPath = path.join(this.dir, 'events.jsonl');
    this.snapshotPath = path.join(this.dir, 'frame.png');
    this.treePath = path.join(this.dir, 'tree.json');
  }

  async build() {
    fs.mkdirSync(this.dir, { recursive: true });
    const result = await nativeWindow.buildNativeApp({
      compiler: this.compiler, root: this.root, source: this.source, output: this.candidate,
      env: this.env, spawnImpl: this.spawnImpl, timeoutMs: 120000
    });
    if (result.code === 0) {
      fs.rmSync(this.output, { force: true });
      fs.renameSync(this.candidate, this.output);
    }
    return result;
  }

  async render(events) {
    fs.mkdirSync(this.dir, { recursive: true });
    fs.writeFileSync(this.scriptPath, scriptText(events));
    fs.rmSync(this.snapshotPath, { force: true });
    fs.rmSync(this.treePath, { force: true });
    const env = {
      ...this.env,
      KUI_HEADLESS: '1', KUI_SCRIPT: this.scriptPath, KUI_FRAME_MS: String(this.frameMs),
      KUI_FRAMES: String(this.frames), KUI_SCALE: String(this.scale), KUI_SNAPSHOT: this.snapshotPath,
      KUI_TREE: this.treePath
    };
    const run = await runProcess(this.output, env, this.root, this.spawnImpl, this.timeoutMs);
    if (run.code !== 0) throw new Error(run.output.trim() || `Preview exited with code ${run.code}.`);
    const png = fs.readFileSync(this.snapshotPath);
    const size = pngSize(png);
    if (!size) throw new Error('Preview did not write a valid PNG frame.');
    let nodes = [];
    try { nodes = flattenTree(JSON.parse(fs.readFileSync(this.treePath, 'utf8'))); } catch (error) { /* no inspector data */ }
    return { png, width: size.width, height: size.height, output: run.output, nodes };
  }
}

function escapeHtml(text) {
  return String(text).replace(/[&<>"']/g, ch => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch]));
}

function previewHtml(filename, nonce) {
  return [
    '<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">',
    '<style>',
    ':root { color-scheme: dark; }',
    'body { margin:0; min-height:100vh; display:flex; flex-direction:column; background:radial-gradient(circle at 50% 0%,#1a1e28,#090b10 62%); color:#eceee5; font-family:var(--vscode-font-family,Inter,system-ui,sans-serif); }',
    'header { display:flex; align-items:center; gap:9px; padding:11px 14px; border-bottom:1px solid #252a34; background:rgba(10,12,17,.78); }',
    '.dot { width:8px; height:8px; border-radius:50%; background:#d0ff5a; box-shadow:0 0 14px rgba(208,255,90,.55); flex:none; }',
    '.title { font-size:12px; font-weight:600; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }',
    '.status { margin-left:auto; color:#aeb4c0; font-size:11px; }',
    'button { border:1px solid #343a47; border-radius:7px; padding:4px 9px; background:#161a22; color:#eceee5; font:inherit; font-size:11px; cursor:pointer; }',
    'button:hover { border-color:#d0ff5a; color:#d0ff5a; }',
    'main { flex:1; display:flex; align-items:center; justify-content:center; padding:22px; }',
    '.device { width:min(100%,720px); padding:10px; border:1px solid #2a2f3a; border-radius:20px; background:#171a21; box-shadow:0 28px 80px rgba(0,0,0,.6), inset 0 1px rgba(255,255,255,.08); }',
    '.screen { position:relative; border-radius:12px; overflow:hidden; background:#0d0c11; }',
    'button[aria-pressed="true"] { border-color:#d0ff5a; color:#d0ff5a; }',
    '.hotspot { position:absolute; margin:0; padding:0; border:2px solid transparent; border-radius:6px; background:transparent; pointer-events:none; cursor:pointer; transition:background-color 120ms ease,border-color 120ms ease; }',
    '.screen.inspect .hotspot { pointer-events:auto; }',
    '.screen.inspect .hotspot:hover,.screen.inspect .hotspot:focus { border-color:#d0ff5a; background:rgba(208,255,90,.14); outline:none; }',
    'img { display:block; width:100%; height:auto; cursor:crosshair; user-select:none; -webkit-user-drag:none; }',
    '#error { display:none; margin:0 16px 12px; padding:10px 12px; border:1px solid rgba(255,107,107,.45); border-radius:10px; background:rgba(255,107,107,.1); color:#ffb3b3; font:12px/1.45 var(--vscode-editor-font-family,ui-monospace,monospace); white-space:pre-wrap; max-height:30vh; overflow:auto; }',
    '#error.show { display:block; }',
    '.hint { padding:0 16px 14px; text-align:center; color:#858b98; font-size:11px; }',
    '</style></head><body>',
    '<header><span class="dot"></span><span class="title">', escapeHtml(filename), '</span><span class="status" id="status">Starting…</span><button id="inspect" type="button" aria-pressed="false">Inspect</button><button id="reset" type="button">Reset</button></header>',
    '<main><div class="device"><div class="screen"><img id="frame" alt="Kestrel UI preview" draggable="false"><div id="hotspots"></div></div></div></main>',
    '<pre id="error"></pre>',
    '<div class="hint">Click the app to interact · type to enter text · saves rebuild and replay the session</div>',
    '<script nonce="', escapeHtml(nonce), '">',
    'const vscode = acquireVsCodeApi();',
    'const img = document.getElementById("frame");',
    'const status = document.getElementById("status");',
    'const error = document.getElementById("error");',
    'const screen = document.querySelector(".screen");',
    'const hotspots = document.getElementById("hotspots");',
    'const inspectButton = document.getElementById("inspect");',
    'let hasFrame = false; let inspecting = false; let nodes = [];',
    'function drawHotspots() {',
    '  hotspots.replaceChildren();',
    '  if (!hasFrame || !img.naturalWidth || !img.naturalHeight) return;',
    '  for (const node of nodes) {',
    '    if (!node || !Array.isArray(node.frame) || node.frame.length < 4) continue;',
    '    const box = document.createElement("button"); box.type = "button"; box.className = "hotspot";',
    '    box.title = (node.role || "element") + (node.label ? " · " + node.label : "") + (node.key ? " [" + node.key + "]" : "");',
    '    box.style.left = (node.frame[0] / img.naturalWidth * 100) + "%";',
    '    box.style.top = (node.frame[1] / img.naturalHeight * 100) + "%";',
    '    box.style.width = (node.frame[2] / img.naturalWidth * 100) + "%";',
    '    box.style.height = (node.frame[3] / img.naturalHeight * 100) + "%";',
    '    box.addEventListener("click", event => { event.stopPropagation(); vscode.postMessage({ type: "inspect", node }); });',
    '    hotspots.appendChild(box);',
    '  }',
    '}',
    'img.addEventListener("load", drawHotspots);',
    'inspectButton.addEventListener("click", () => {',
    '  inspecting = !inspecting; screen.classList.toggle("inspect", inspecting);',
    '  inspectButton.setAttribute("aria-pressed", String(inspecting));',
    '  inspectButton.textContent = inspecting ? "Inspecting" : "Inspect";',
    '});',
    'window.addEventListener("message", event => {',
    '  const message = event.data;',
    '  if (!message) return;',
    '  if (message.type === "frame") {',
    '    nodes = Array.isArray(message.nodes) ? message.nodes : [];',
    '    img.src = "data:image/png;base64," + message.image; hasFrame = true; drawHotspots();',
    '    status.textContent = "Live"; error.classList.remove("show");',
    '  } else if (message.type === "status") { status.textContent = message.text; }',
    '  else if (message.type === "error") { error.textContent = message.text; error.classList.add("show"); status.textContent = "Needs attention"; }',
    '});',
    'img.addEventListener("click", event => {',
    '  if (!hasFrame || !img.naturalWidth) return;',
    '  const rect = img.getBoundingClientRect();',
    '  vscode.postMessage({ type: "click", x: (event.clientX - rect.left) / rect.width * img.naturalWidth, y: (event.clientY - rect.top) / rect.height * img.naturalHeight });',
    '});',
    'const KEY_CODES = { Backspace: 8, Delete: 127, ArrowLeft: 1073741904, ArrowRight: 1073741903, Home: 1073741898, End: 1073741901, Enter: 13, Escape: 27 };',
    'window.addEventListener("keydown", event => {',
    '  if (event.metaKey || event.ctrlKey || event.altKey) return;',
    '  if (Object.prototype.hasOwnProperty.call(KEY_CODES, event.key)) { event.preventDefault(); vscode.postMessage({ type: "key", key: KEY_CODES[event.key] }); }',
    '  else if (event.key.length === 1) { event.preventDefault(); vscode.postMessage({ type: "text", text: event.key }); }',
    '});',
    'document.getElementById("reset").addEventListener("click", () => vscode.postMessage({ type: "reset" }));',
    '</script></body></html>'
  ].join('\n');
}

module.exports = { PreviewRunner, scriptText, pngSize, previewDir, previewHtml, flattenTree, findSourceAnchor };
