'use strict';

// Where the Kestrel UI framework lives for a workspace outside kestrel-ui.
// The compiler reads KESTREL_LIBRARY_PATH; the extension's own hover and
// completion model reads the same list, so both agree on `kui.app`.

const fs = require('fs');
const path = require('path');

function isFile(file) {
  try {
    return fs.statSync(file).isFile();
  } catch (error) {
    return false;
  }
}

// A Kestrel UI checkout (holding kui/app.kes), or its kui folder. Older
// checkouts that still call the folder framework/ are accepted too.
function moduleFolder(folder) {
  for (const name of ['kui', 'framework']) {
    if (isFile(path.join(folder, name, 'app.kes'))) return name;
  }
  return '';
}

function frameworkRoot(folder) {
  if (!folder) return '';
  const resolved = path.resolve(folder);
  if (moduleFolder(resolved)) return resolved;
  if (['kui', 'framework'].includes(path.basename(resolved)) && isFile(path.join(resolved, 'app.kes'))) {
    return path.dirname(resolved);
  }
  return '';
}

function fromSetting(value) {
  const trimmed = typeof value === 'string' ? value.trim() : '';
  if (!trimmed) return '';
  return frameworkRoot(trimmed) || path.resolve(trimmed);
}

function envRoots(env = process.env) {
  return String(env.KESTREL_LIBRARY_PATH || '')
    .split(path.delimiter)
    .filter(Boolean)
    .map(fromSetting)
    .filter(Boolean);
}

// Find a kestrel-ui checkout from the workspace upward, or as a sibling.
function discover(folders) {
  for (const start of folders) {
    if (!start) continue;
    let folder = path.resolve(start);
    for (;;) {
      if (moduleFolder(folder)) return folder;
      const sibling = path.join(folder, 'kestrel-ui');
      if (moduleFolder(sibling)) return sibling;
      const parent = path.dirname(folder);
      if (parent === folder) break;
      folder = parent;
    }
  }
  return '';
}

// The explicit setting wins, then an existing environment value, then a
// nearby checkout. An explicit value may also name a plain library root.
function rootsFor(value, folders, env = process.env) {
  const configured = String(value || '')
    .split(path.delimiter)
    .filter(Boolean)
    .map(fromSetting)
    .filter(Boolean);
  if (configured.length) return configured;
  const existing = envRoots(env);
  if (existing.length) return existing;
  const found = discover(folders);
  return found ? [found] : [];
}

function configure(value, folders, env = process.env) {
  const roots = rootsFor(value, folders, env);
  if (roots.length) env.KESTREL_LIBRARY_PATH = roots.join(path.delimiter);
  else delete env.KESTREL_LIBRARY_PATH;
  return roots;
}

function libraryRootFor(file, env = process.env) {
  const resolved = path.resolve(file);
  for (const root of envRoots(env)) {
    if (resolved === root || resolved.startsWith(root + path.sep)) return root;
  }
  return '';
}

module.exports = { frameworkRoot, fromSetting, envRoots, discover, rootsFor, configure, libraryRootFor };
