'use strict';

// Writes the editor's standard-library table as JSON for the Jupyter kernel and `kestrel lsp`.
// Regenerate after changing editors/vscode-kestrel/out/builtins.js:
//   node tools/export_builtins_metadata.js
const fs = require('fs');
const path = require('path');

const root = path.resolve(__dirname, '..');
const builtins = require(path.join(root, 'editors/vscode-kestrel/out/builtins.js'));
const standardModules = require(path.join(root, 'editors/vscode-kestrel/out/modules.js'));

const methods = {};
const statics = {};
const constructors = {};
const fields = {};
const functions = [];

function add(table, owner, entry) {
  (table[owner] ||= []).push({
    name: entry.name,
    receiver: entry.receiver || '',
    signature: entry.signature,
    parameters: entry.parameters || [],
    documentation: entry.documentation || '',
    module: entry.module || ''
  });
}

for (const entry of builtins.entries) {
  if (entry.receiver) {
    if (entry.field) {
      (fields[entry.receiver] ||= {})[entry.name] = entry.signature.slice(entry.signature.lastIndexOf(':') + 1).trim();
    } else {
      add(methods, entry.receiver, entry);
    }
  } else if (entry.static) {
    add(statics, entry.static, entry);
  } else if (entry.named) {
    add(constructors, entry.name, entry);
  } else if (!entry.type) {
    functions.push({
      name: entry.name,
      signature: entry.signature,
      parameters: entry.parameters || [],
      documentation: entry.documentation || '',
      module: entry.module || ''
    });
  }
}

// The kernel needs to know which names each standard module exports, both for
// `namespace.` completion and for qualified calls such as `linalg.inverse`.
const modules = standardModules.modules.map(module => ({
  path: module.path,
  names: module.names
}));

// The methods that the compiler defines itself, for `kestrel lsp`. A type that a file declares
// reaches the server through that file. `Iterable` has the methods of every
// collection, and `Text` those of every value that prints.
const own = {};
// What follows the name of the type itself, as in `Variable.zeros`.
const ofType = {};
for (const entry of [...builtins.entries, ...require(path.join(root, 'editors/vscode-kestrel/out/variable.js')).entries]) {
  if (entry.static && (!entry.module || entry.module === 'std.core')) {
    (ofType[entry.static] ||= []).push([entry.name, entry.signature.slice(entry.static.length + 1), entry.documentation || '']);
  }
  if (!entry.receiver || entry.field || (entry.module && entry.module !== 'std.core')) continue;
  const type = entry.receiver.replace(/\[.*/, '');
  const text = entry.signature.slice(entry.receiver.length + 1);
  (own[type] ||= []).push([entry.name, text, entry.documentation || '']);
}
const COLLECTIONS = ['List', 'Array', 'Set', 'SortedSet', 'Map', 'MutMap', 'MutSet'];
const TYPES = ['Variable', 'Int', 'Nat', 'BigInt', 'double', 'String', 'Bytes', 'Error', 'Option',
  'Atomic', 'Channel', 'Arena', 'Reader', 'Writer', ...COLLECTIONS, 'Iterable'];
const HANDLES = ['Variable', 'Bytes', 'Atomic', 'Channel', 'Arena', 'Reader', 'Writer'];
const members = {};
for (const type of TYPES.sort()) {
  // Every Iterable has the methods of a List too, unless it has its own.
  const walks = type === 'Iterable' || COLLECTIONS.includes(type);
  const shared = HANDLES.includes(type) ? [] : [...(type === 'Iterable' ? [] : own.Text), ...(walks ? [...own.Iterable, ...own.List] : [])];
  const found = new Map();
  for (const entry of [...(own[type] || []), ...shared]) if (!found.has(entry[0])) found.set(entry[0], entry);
  // A map's items are pairs, which have no sum.
  if (type === 'Map' || type === 'MutMap') for (const name of ['sum', 'product']) found.delete(name);
  members[type] = [...found.values()].sort((a, b) => (a[0] < b[0] ? -1 : 1));
  const first = new Map();
  for (const entry of ofType[type] || []) if (!first.has(entry[0])) first.set(entry[0], entry);
  if (first.size) members[`${type}.static`] = [...first.values()].sort((a, b) => (a[0] < b[0] ? -1 : 1));
}

// The functions that the compiler provides for a module, which no source declares either.
for (const module of ['std.core', 'std.fs', 'std.process', 'std.time', 'std.test', 'std.memory', 'std.json', 'std.args']) {
  const found = new Map();
  for (const entry of builtins.entries) {
    if (entry.module !== module || entry.type || entry.receiver || entry.static || !entry.parameters || found.has(entry.name)) continue;
    const at = entry.signature.startsWith(`${module}.`) ? module.length + 1 : 0;
    found.set(entry.name, [entry.name, entry.signature.slice(at), entry.documentation || '']);
  }
  members[module] = [...found.values()].sort((a, b) => (a[0] < b[0] ? -1 : 1));
}

const output = { module: 'builtins', modules, functions, constructors, statics, methods, fields };
const rows = Object.entries(members).map(([type, list]) =>
  `${JSON.stringify(type)}: [\n${list.map(entry => `  ${JSON.stringify(entry)}`).join(',\n')}\n]`);
// The compiler says which module to import for a name that a file uses without it.
// The names of `std.core` are in scope everywhere.
const exported = modules.filter(module => module.path !== 'std.core').map(module =>
  `${JSON.stringify(module.path)}: ${JSON.stringify([...new Set(standardModules.importable(module.path))].sort())}`);
const files = [
  ['editors/jupyter/kestrel_kernel/builtins_metadata.json', `${JSON.stringify(output, null, 2)}\n`],
  ['src/builtin_members.json', `{\n${rows.join(',\n')}\n}\n`],
  ['src/module_names.json', `{\n${exported.join(',\n')}\n}\n`]
];
for (const [name, text] of files) {
  const target = path.join(root, name);
  if (!process.argv.includes('--check')) {
    fs.writeFileSync(target, text);
    console.log(`Wrote ${target}`);
  } else if (!fs.existsSync(target) || fs.readFileSync(target, 'utf8') !== text) {
    console.error(`${target} is stale; run node tools/export_builtins_metadata.js`);
    process.exitCode = 1;
  } else {
    console.log(`${target} is up to date`);
  }
}
