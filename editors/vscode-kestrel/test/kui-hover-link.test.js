'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { loadExtension } = require('../test-support/harness');

test('KUI hover links use the module page and lowercase symbol anchor', () => {
  const { extension } = loadExtension({});
  assert.equal(
    extension.kuiReferenceLink('/work/kestrel-ui/kui/ui.kes', 'Button'),
    '\n\n[Button in the Kestrel UI reference](https://geronimocastano.github.io/kestrel-ui/reference/kui/ui/#button)'
  );
  assert.match(
    extension.kuiReferenceLink('/work/kestrel-ui/kui/textedit/input.kes', 'editInput'),
    /reference\/kui\/textedit-input\/#editinput\)$/
  );
  assert.equal(extension.kuiReferenceLink('/work/app/main.kes', 'Button'), '');
});

test('KUI hovers embed posters for rendered controls only', () => {
  const { extension } = loadExtension({});
  assert.equal(extension.kuiPoster('/work/kestrel-ui/kui/ui.kes', 'Button'),
    '\n\n![Kestrel UI Button example](https://geronimocastano.github.io/kestrel-ui/assets/clips/ui-button-press.png)');
  const checkout = fs.mkdtempSync(path.join(os.tmpdir(), 'kui-hover-poster-'));
  fs.mkdirSync(path.join(checkout, 'docs/site/assets/clips'), { recursive: true });
  fs.mkdirSync(path.join(checkout, 'kui'), { recursive: true });
  fs.writeFileSync(path.join(checkout, 'docs/site/assets/clips/ui-button-press.png'), Buffer.from('fake-png'));
  try {
    assert.match(extension.kuiPoster(path.join(checkout, 'kui/ui.kes'), 'button'), /^\n\n!\[Kestrel UI button example\]\(data:image\/png;base64,/);
  } finally {
    fs.rmSync(checkout, { recursive: true, force: true });
  }
  assert.match(extension.kuiPoster('/work/kestrel-ui/kui/widgets.kes', 'slider'), /ui-slider-level\.png\)$/);
  assert.match(extension.kuiPoster('/work/kestrel-ui/kui/bindings.kes', 'input'), /ui-input-type\.png\)$/);
  assert.match(extension.kuiPoster('/work/kestrel-ui/kui/bindings.kes', 'CheckboxBinding'), /ui-checkbox-check\.png\)$/);
  assert.match(extension.kuiPoster('/work/kestrel-ui/kui/widgets.kes', 'checkbox'), /ui-checkbox-check\.png\)$/);
  assert.equal(extension.kuiPoster('/work/kestrel-ui/kui/ui.kes', 'text'), '');
  assert.equal(extension.kuiPoster('/work/app/main.kes', 'button'), '');
});
