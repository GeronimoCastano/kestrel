'use strict';

// The protocol counts lines from zero and columns in UTF-16 code units; the
// compiler counts both from one and columns in characters. These tests pin the
// difference an emoji makes to every column after it.

const assert = require('assert');
const {
  positionFromCompiler,
  compilerPosition,
  offsetAt,
  positionAt,
  rangeFromLsp
} = require('../out/lsp-position');

const plain = 'let a : String = 1\nlet b := 2\n';
assert.deepStrictEqual(positionFromCompiler(plain, 1, 18), { line: 0, character: 17 });
assert.deepStrictEqual(positionFromCompiler(plain, 2, 9), { line: 1, character: 8 });

// A surrogate pair is one compiler column and two protocol columns.
const emoji = 'let label := "😀"; let a : String = 1\n';
assert.strictEqual(emoji.indexOf('1'), 36);
assert.deepStrictEqual(positionFromCompiler(emoji, 1, 36), { line: 0, character: 36 });
assert.deepStrictEqual(positionFromCompiler(emoji, 1, 15), { line: 0, character: 14 });
assert.deepStrictEqual(compilerPosition(emoji, { line: 0, character: 36 }), { line: 1, column: 36 });

// A position inside a surrogate pair stays before the character that contains
// it, because the compiler has no column there.
assert.deepStrictEqual(compilerPosition(emoji, { line: 0, character: 15 }), { line: 1, column: 15 });

// Round trips hold on every character boundary.
for (const [line, column] of [[1, 1], [1, 14], [1, 15], [1, 36], [2, 1]]) {
  const position = positionFromCompiler(`${emoji}x`, line, column);
  assert.deepStrictEqual(compilerPosition(`${emoji}x`, position), { line, column });
}

assert.deepStrictEqual(offsetAt(plain, { line: 0, character: 4 }), 4);
assert.deepStrictEqual(offsetAt(plain, { line: 1, character: 4 }), 23);
assert.deepStrictEqual(positionAt(plain, 23), { line: 1, character: 4 });
assert.deepStrictEqual(positionAt(plain, plain.length), { line: 2, character: 0 });

// A server range cannot be negative, and a missing end follows the start.
assert.deepStrictEqual(rangeFromLsp({ start: { line: 2, character: 3 }, end: { line: 2, character: 5 } }), {
  start: { line: 2, character: 3 },
  end: { line: 2, character: 5 }
});
assert.deepStrictEqual(rangeFromLsp({ start: { line: -1, character: -2 } }), {
  start: { line: 0, character: 0 },
  end: { line: 0, character: 0 }
});

console.log('kestrel LSP position tests pass');
