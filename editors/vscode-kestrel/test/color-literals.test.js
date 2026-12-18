'use strict';

// Hexadecimal color swatches: which literals the scan finds, which text a swatch
// covers, and how a picked color is written back into the source.

const assert = require('assert');
const { findColorLiterals, hexLiteral } = require('../out/color-literals');
const { loadExtension, documentFor } = require('../test-support/harness');

// The four spellings the framework's color() accepts, in source order.
{
  const text = 'let fill := color("#6366F1")\nlet edge := color("#fff")\n'
    + 'let tint := color("#00000080")\nlet short := color("#abcd")\n';
  const found = findColorLiterals(text);
  assert.deepStrictEqual(found.map(item => text.slice(item.start, item.end)), ['#6366F1', '#fff', '#00000080', '#abcd']);
  assert.deepStrictEqual(
    found.map(({ red, green, blue, alpha }) => [red, green, blue, alpha]),
    [[99, 102, 241, 255], [255, 255, 255, 255], [0, 0, 0, 128], [170, 187, 204, 221]]
  );
}

// A comment is never a color, a string that is not hexadecimal is not one
// either, and a string ends at its line break.
{
  const text = '// fill := "#123456"\n'
    + 'let name := "#hello"\n'
    + 'let bad := "#12345\n'
    + 'let ok := "#AABBCC" // "#001122"\n';
  const found = findColorLiterals(text);
  assert.deepStrictEqual(found.map(item => text.slice(item.start, item.end)), ['#AABBCC']);
}

// An escaped quote does not end the string it sits in.
{
  const text = 'let a := "x\\"y" ++ "#FFF"\n';
  const found = findColorLiterals(text);
  assert.deepStrictEqual(found.map(item => text.slice(item.start, item.end)), ['#FFF']);
}

// hexLiteral writes #RRGGBB when the color is opaque and #RRGGBBAA otherwise,
// clamping and rounding each channel.
{
  assert.strictEqual(hexLiteral(99, 102, 241), '#6366F1');
  assert.strictEqual(hexLiteral(0, 0, 0, 128), '#00000080');
  assert.strictEqual(hexLiteral(255, 255, 255, 255), '#FFFFFF');
  assert.strictEqual(hexLiteral(300, -5, 12.4), '#FF000C');
}

// The editor gets one swatch over the digits, and a picked color is written
// back over those digits as a literal.
{
  const { providers } = loadExtension();
  const text = 'let fill := color("#6366F1")\n';
  const document = documentFor(text, 'colors.kes');
  const colors = providers.color.provideDocumentColors(document);
  assert.strictEqual(colors.length, 1);
  assert.strictEqual(document.getText(colors[0].range), '#6366F1');
  const [red, green, blue, alpha] = [colors[0].color.red, colors[0].color.green, colors[0].color.blue, colors[0].color.alpha]
    .map(channel => Math.round(channel * 255));
  assert.deepStrictEqual([red, green, blue, alpha], [99, 102, 241, 255]);
  const [presentation] = providers.color.provideColorPresentations(colors[0].color, {
    document,
    range: colors[0].range
  });
  assert.strictEqual(presentation.label, '#6366F1');
}

// 0xRRGGBBAA is the integer form the UI builders take. It gets the same
// swatch, and a picked color is written back in the integer form.
{
  const text = 'let a := 0xD0FF5AFF\nlet b := 0x11223344\nlet short := 0xD0FF5A\n'
    + 'let inside := foo0xD0FF5AFF\nlet quoted := "0xD0FF5AFF"\n// 0x11223344\n';
  const found = findColorLiterals(text);
  assert.deepStrictEqual(found.map(item => text.slice(item.start, item.end)), ['0xD0FF5AFF', '0x11223344']);
  assert.deepStrictEqual(
    found.map(({ red, green, blue, alpha }) => [red, green, blue, alpha]),
    [[208, 255, 90, 255], [17, 34, 51, 68]]
  );

  const { providers } = loadExtension();
  const document = documentFor('let fill := 0xD0FF5AFF\n', 'colors.kes');
  const colors = providers.color.provideDocumentColors(document);
  assert.strictEqual(colors.length, 1);
  assert.strictEqual(document.getText(colors[0].range), '0xD0FF5AFF');
  assert.deepStrictEqual(
    [colors[0].color.red, colors[0].color.green, colors[0].color.blue, colors[0].color.alpha]
      .map(channel => Math.round(channel * 255)),
    [208, 255, 90, 255]
  );
  const [presentation] = providers.color.provideColorPresentations(colors[0].color, {
    document,
    range: colors[0].range
  });
  assert.strictEqual(presentation.label, '0xD0FF5AFF');
}

console.log('kestrel color swatch tests pass');
