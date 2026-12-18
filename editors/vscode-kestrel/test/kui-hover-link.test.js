'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { loadExtension } = require('../test-support/harness');

test('KUI hover links use the module page and lowercase symbol anchor', () => {
  const { extension } = loadExtension({});
  assert.equal(
    extension.kuiReferenceLink('/work/kestrel-ui/kui/ui.kes', 'Button'),
    '\n\n[KUI reference: Button](https://geronimocastano.github.io/kestrel-ui/reference/kui/ui/#button)'
  );
  assert.match(
    extension.kuiReferenceLink('/work/kestrel-ui/kui/textedit/input.kes', 'editInput'),
    /reference\/kui\/textedit-input\/#editinput\)$/
  );
  assert.equal(extension.kuiReferenceLink('/work/app/main.kes', 'Button'), '');
});
