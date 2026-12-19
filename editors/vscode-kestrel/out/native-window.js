'use strict';

// Builds and launches one Kestrel UI app as a real native window. The editor
// opens the same executable the user would get from `kestrel build`.

const crypto = require('crypto');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawn } = require('child_process');

function tempBinaryPath(source, storageRoot = os.tmpdir(), platform = process.platform) {
  const resolved = path.resolve(source);
  const base = path.basename(resolved, path.extname(resolved)).replace(/[^A-Za-z0-9_-]+/g, '-') || 'kestrel-ui';
  const hash = crypto.createHash('sha256').update(resolved).digest('hex').slice(0, 12);
  return path.join(storageRoot || os.tmpdir(), 'kestrel-ui-native', `${base}-${hash}${platform === 'win32' ? '.exe' : ''}`);
}

function buildArgs(root, source, output) {
  return ['build', '--root', root, source, '-o', output];
}

// Adds the checked-out KUI build libraries and the common Homebrew library
// directories after the user's own LIBRARY_PATH, without repeating entries.
function libraryEnv(baseEnv, roots, platform = process.platform) {
  const env = { ...baseEnv };
  const candidates = [];
  // A checkout's own engine goes before an installed one: its framework may call functions
  // that the installed engine does not have.
  for (const root of roots || []) {
    for (const relative of ['build/engine', 'build/yoga', 'build/third_party/quickjs']) {
      candidates.push(path.join(root, relative));
    }
  }
  if (platform === 'darwin') candidates.push('/opt/homebrew/lib', '/usr/local/lib');
  else if (platform === 'linux') candidates.push('/home/linuxbrew/.linuxbrew/lib');
  const values = String(env.LIBRARY_PATH || '').split(path.delimiter).filter(Boolean);
  const seen = new Set(values);
  for (const candidate of candidates) {
    if (seen.has(candidate)) continue;
    seen.add(candidate);
    values.push(candidate);
  }
  env.LIBRARY_PATH = values.join(path.delimiter);
  return env;
}

function buildNativeApp({ compiler, root, source, output, env, spawnImpl = spawn, timeoutMs = 120000 }) {
  fs.mkdirSync(path.dirname(output), { recursive: true });
  fs.rmSync(output, { force: true });
  return new Promise((resolve, reject) => {
    const child = spawnImpl(compiler, buildArgs(root, source, output), { cwd: root, env });
    let text = '';
    child.stdout.on('data', chunk => { text += chunk; });
    child.stderr.on('data', chunk => { text += chunk; });
    child.on('error', reject);
    const timer = setTimeout(() => {
      try { child.kill(); } catch (error) { /* already gone */ }
      resolve({ code: 1, output: `${text}\nTimed out after ${timeoutMs} ms.` });
    }, timeoutMs);
    child.on('close', code => {
      clearTimeout(timer);
      resolve({ code: code === null ? 1 : code, output: text });
    });
  });
}

function launchNativeApp(binary, env, spawnImpl = spawn) {
  return spawnImpl(binary, [], { env, detached: true, stdio: 'ignore' });
}

module.exports = { tempBinaryPath, buildArgs, libraryEnv, buildNativeApp, launchNativeApp };
