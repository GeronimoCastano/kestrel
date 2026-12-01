'use strict';

// Position conversion for the language server.
//
// The protocol counts lines from zero and columns in UTF-16 code units, which is
// what VS Code and JavaScript strings use. The compiler counts both from one and
// columns in characters, so an emoji earlier on a line shifts every column after
// it. These functions are the only place that converts between the two.

function lineAt(text, line) {
  if (line < 0) return '';
  let start = 0;
  for (let index = 0; index < line; index += 1) {
    const next = text.indexOf('\n', start);
    if (next < 0) return '';
    start = next + 1;
  }
  const end = text.indexOf('\n', start);
  return text.slice(start, end < 0 ? text.length : end);
}

// A compiler position (`line` and `column` both from one, column in characters)
// as an LSP or VS Code position (both from zero, column in UTF-16 units).
function positionFromCompiler(text, line, column) {
  const lineIndex = Math.max(0, (Number(line) || 1) - 1);
  const content = lineAt(text, lineIndex);
  const characters = Math.max(0, (Number(column) || 1) - 1);
  let units = 0;
  let seen = 0;
  for (const character of content) {
    if (seen >= characters) break;
    units += character.length;
    seen += 1;
  }
  return { line: lineIndex, character: units };
}

// The inverse: an LSP or VS Code position as the compiler's one-based line and
// character column. A position inside a surrogate pair stays before that
// character, because the compiler has no column there.
function compilerPosition(text, position) {
  const lineIndex = Math.max(0, (position && position.line) || 0);
  const character = Math.max(0, (position && position.character) || 0);
  const content = lineAt(text, lineIndex);
  let units = 0;
  let column = 0;
  for (const value of content) {
    if (units + value.length > character) break;
    units += value.length;
    column += 1;
  }
  return { line: lineIndex + 1, column: column + 1 };
}

function offsetAt(text, position) {
  const line = Math.max(0, (position && position.line) || 0);
  let start = 0;
  for (let index = 0; index < line; index += 1) {
    const next = text.indexOf('\n', start);
    if (next < 0) return text.length;
    start = next + 1;
  }
  const end = text.indexOf('\n', start);
  const length = (end < 0 ? text.length : end) - start;
  return start + Math.min(Math.max(0, (position && position.character) || 0), length);
}

function positionAt(text, offset) {
  const length = Math.max(0, Math.min(Number(offset) || 0, text.length));
  let line = 0;
  let start = 0;
  for (;;) {
    const next = text.indexOf('\n', start);
    if (next < 0 || next >= length) break;
    line += 1;
    start = next + 1;
  }
  return { line, character: length - start };
}

// A server range as a VS Code range. Both already count the same way, so this
// only drops negative values that a broken server could send.
function rangeFromLsp(range) {
  const start = {
    line: Math.max(0, (range && range.start && range.start.line) || 0),
    character: Math.max(0, (range && range.start && range.start.character) || 0)
  };
  const end = {
    line: Math.max(0, (range && range.end && range.end.line) || start.line),
    character: Math.max(0, (range && range.end && range.end.character) || start.character)
  };
  return { start, end };
}

module.exports = {
  positionFromCompiler,
  compilerPosition,
  offsetAt,
  positionAt,
  rangeFromLsp,
  lineAt
};
