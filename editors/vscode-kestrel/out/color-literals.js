'use strict';

// Hexadecimal color literals in Kestrel source: the four spellings that the UI
// framework's `color` function accepts (#RGB, #RGBA, #RRGGBB and #RRGGBBAA) and
// the 0xRRGGBBAA integer literals the UI builders take. This file does not import
// VS Code, so the scan can be tested on its own.

const HEX_COLOR = /^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;
const HEX_INTEGER = /^0[xX]([0-9a-fA-F]{8})(?![0-9a-fA-F])/;

// Every color literal in `text`, in source order. A string ends at its closing
// quote or at a line break, as the lexer reads it, and a `//` comment is
// skipped whole, so a note that quotes a color gets no swatch. `start` and
// `end` are offsets of the text between the quotes, so a swatch covers the
// digits and a picked color rewrites only them.
function findColorLiterals(text) {
  const found = [];
  let i = 0;
  while (i < text.length) {
    const ch = text[i];
    if (ch === '/' && text[i + 1] === '/') {
      while (i < text.length && text[i] !== '\n' && text[i] !== '\r') i += 1;
    } else if (ch === '0' && (text[i + 1] === 'x' || text[i + 1] === 'X')) {
      const match = HEX_INTEGER.exec(text.slice(i));
      const before = i === 0 ? '' : text[i - 1];
      if (match && !/[0-9A-Za-z_]/.test(before)) {
        const hex = match[1];
        const channel = offset => parseInt(hex.slice(offset, offset + 2), 16);
        found.push({
          start: i,
          end: i + match[0].length,
          red: channel(0),
          green: channel(2),
          blue: channel(4),
          alpha: channel(6)
        });
        i += match[0].length;
      } else {
        i += 1;
      }
    } else if (ch === '"') {
      let end = i + 1;
      while (end < text.length && text[end] !== '"' && text[end] !== '\n' && text[end] !== '\r') {
        end += text[end] === '\\' ? 2 : 1;
      }
      if (end < text.length && text[end] === '"') {
        const literal = colorOf(text.slice(i + 1, end), i + 1);
        if (literal) found.push(literal);
        i = end + 1;
      } else {
        i = end;
      }
    } else {
      i += 1;
    }
  }
  return found;
}

// The color a string's contents name, or null when they are not a color.
function colorOf(content, start) {
  if (!HEX_COLOR.test(content)) return null;
  const digits = content.slice(1);
  // A short form repeats each digit: #F80 is #FF8800.
  const hex = digits.length <= 4 ? [...digits].map(digit => digit + digit).join('') : digits;
  const channel = offset => parseInt(hex.slice(offset, offset + 2), 16);
  return {
    start,
    end: start + content.length,
    red: channel(0),
    green: channel(2),
    blue: channel(4),
    alpha: hex.length === 8 ? channel(6) : 255
  };
}

// The literal a color picker writes: #RRGGBB, or #RRGGBBAA when it is not
// opaque. Channels are 0 to 255; fractions are rounded.
function hexLiteral(red, green, blue, alpha = 255) {
  const channel = value => Math.max(0, Math.min(255, Math.round(value))).toString(16).padStart(2, '0').toUpperCase();
  const opaque = Math.round(alpha) >= 255;
  return `#${channel(red)}${channel(green)}${channel(blue)}${opaque ? '' : channel(alpha)}`;
}

// The integer literal a color picker writes: always 0xRRGGBBAA.
function intLiteral(red, green, blue, alpha = 255) {
  const channel = value => Math.max(0, Math.min(255, Math.round(value))).toString(16).padStart(2, '0').toUpperCase();
  return `0x${channel(red)}${channel(green)}${channel(blue)}${channel(alpha)}`;
}

module.exports = { findColorLiterals, hexLiteral, intLiteral };
