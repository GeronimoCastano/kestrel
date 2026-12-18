'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const snippets = require('../snippets/kestrel.json');

test('Kestrel UI snippets cover a new app, view, list, styled button and transition', () => {
  const prefixes = new Map(Object.values(snippets).map(snippet => [snippet.prefix, snippet.body.join('\n')]));
  for (const prefix of ['kui-app', 'kui-view', 'kui-list', 'kui-button', 'kui-transition']) {
    assert.ok(prefixes.has(prefix), `missing ${prefix}`);
  }
  assert.match(prefixes.get('kui-app'), /run\(/);
  assert.match(prefixes.get('kui-app'), /ui\.on/);
  assert.match(prefixes.get('kui-view'), /function view/);
  assert.match(prefixes.get('kui-list'), /scroll\(/);
  assert.match(prefixes.get('kui-button'), /0xD0FF5AFF/);
  assert.match(prefixes.get('kui-transition'), /ui\.animate/);
});
