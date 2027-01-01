'use strict';

// The members after a dot, compared with the compiler. Each name that the compiler gives a
// built-in type must be in the list, and each name in the list must exist.
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');
const { loadExtension, documentFor } = require('../test-support/harness');

const root = path.join(__dirname, '..', '..', '..');
const BINARY = path.join(root, 'target', 'release', process.platform === 'win32' ? 'kestrel.exe' : 'kestrel');
if (!fs.existsSync(BINARY)) {
  console.log('skipped the member comparison: no release binary at ' + BINARY);
  process.exit(0);
}

const TYPES = [
  'String', 'List[Int]', 'Map[String, Int]', 'Set[Int]', 'Option[Int]', 'Int', 'Nat', 'double', 'Bool', 'Bytes',
  'Array[Int]', 'Error', 'BigInt', 'Tensor[double, (2, 2)]'
];
// Operators have methods too, and the library has helpers of its own. A list shows neither.
// `T or Error` lists the last three.
const HIDDEN = new Set(['add', 'subtract', 'multiply', 'divide', 'negate', 'power', 'pick', 'splitArray', 'format',
  'rightAdd', 'rightSubtract', 'rightMultiply', 'rightDivide', 'rightPower', 'withContext', 'mapError', 'isError']);
// These need an import or a certain item type, so the program below cannot use them.
const CONDITIONAL = new Set(['toReal', 'charNgrams', 'editDistance', 'naturalKey', 'normalizedWords', 'similarity', 'sum', 'product',
  'withoutAccents']);

const { providers } = loadExtension({ compilerPath: BINARY });
const offered = new Map(TYPES.map(type => {
  const before = `function f(x : ${type}) {\n    x.`;
  const document = documentFor(`${before}\n}\n`, 'members.kes');
  const items = providers.completion.provideCompletionItems(document, document.positionAt(before.length)) || [];
  return [type, new Set(items.map(item => item.label).filter(name => /^\w+$/.test(name)))];
}));

// Any word that the compiler's sources quote or its library declares may be a method.
const words = new Set([...offered.values()].flatMap(names => [...names]));
for (const file of fs.readdirSync(path.join(root, 'src'))) {
  const text = /\.(rs|kes)$/.test(file) ? fs.readFileSync(path.join(root, 'src', file), 'utf8') : '';
  const names = file.endsWith('.rs')
    ? (/^(checker|types)/.test(file) ? text.matchAll(/"([a-z][A-Za-z0-9]*)"/g) : [])
    : (/^(prelude|methods)/.test(file) ? text.matchAll(/function (\w+)/g) : []);
  for (const match of names) words.add(match[1]);
}

const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-members-'));
const check = text => {
  const file = path.join(folder, 'members.kes');
  fs.writeFileSync(file, text);
  return spawnSync(BINARY, ['check', file], { encoding: 'utf8' }).stderr;
};
try {
  // A keyword cannot follow a dot.
  const list = [...words].sort();
  const program = (type, names) => names.map((name, i) => `function f${i}(x : ${type}) : Int {\n    x.${name}()\n    return 0\n}\n`).join('');
  const keywords = new Set([...check(program('Int', list)).matchAll(/found `(\w+)`/g)].map(match => match[1]));
  const names = list.filter(name => !keywords.has(name));
  assert(!/error\[E_(NAME|SEPARATOR|EXPECTED|EXPRESSION)\]/.test(check(program('Int', names))), 'the program parses');
  for (const type of TYPES) {
    const unknown = new Set([...check(program(type, names)).matchAll(/:(\d+):\d+: error\[E_UNKNOWN_MEMBER\]/g)]
      .map(match => names[(Number(match[1]) - 2) / 4]));
    const list = offered.get(type);
    assert.deepStrictEqual(names.filter(name => !unknown.has(name) && !list.has(name) && !HIDDEN.has(name)), [], `${type} lacks`);
    assert.deepStrictEqual([...list].filter(name => unknown.has(name) && !CONDITIONAL.has(name)), [], `${type} does not have`);
  }
  console.log('kestrel members match the compiler');
} finally {
  fs.rmSync(folder, { recursive: true, force: true });
}
