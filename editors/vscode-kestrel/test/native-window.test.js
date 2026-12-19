'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { tempBinaryPath, buildArgs, libraryEnv, buildNativeApp } = require('../out/native-window');

test('native window output is stable per source and platform', () => {
  const first = tempBinaryPath('/tmp/apps/counter.kes', '/tmp/storage', 'darwin');
  const second = tempBinaryPath('/tmp/apps/counter.kes', '/tmp/storage', 'darwin');
  const other = tempBinaryPath('/tmp/apps/chat.kes', '/tmp/storage', 'darwin');
  assert.equal(first, second);
  assert.notEqual(first, other);
  assert.match(first, /counter-[0-9a-f]{12}$/);
  assert.match(tempBinaryPath('/tmp/apps/counter.kes', '/tmp/storage', 'win32'), /\.exe$/);
});

test('native build uses the package root and output path', () => {
  assert.deepEqual(buildArgs('/work/app', '/work/app/main.kes', '/tmp/out'), [
    'build', '--root', '/work/app', '/work/app/main.kes', '-o', '/tmp/out'
  ]);
});

test('library environment adds checkout build libraries after the existing path', () => {
  const env = libraryEnv({ LIBRARY_PATH: '/custom/lib' }, ['/work/kestrel-ui'], 'darwin');
  const parts = env.LIBRARY_PATH.split(path.delimiter);
  assert.equal(parts[0], '/custom/lib');
  assert.ok(parts.includes(path.join('/work/kestrel-ui', 'build/engine')));
  assert.ok(parts.includes(path.join('/work/kestrel-ui', 'build/yoga')));
  assert.ok(parts.includes(path.join('/work/kestrel-ui', 'build/third_party/quickjs')));
  assert.ok(parts.includes('/opt/homebrew/lib'));
  // The framework of a checkout needs the engine of that checkout, not an installed one.
  assert.ok(parts.indexOf(path.join('/work/kestrel-ui', 'build/engine')) < parts.indexOf('/opt/homebrew/lib'));
});

test('native build reports compiler failures', async () => {
  const EventEmitter = require('node:events');
  const child = new EventEmitter();
  child.stdout = new EventEmitter();
  child.stderr = new EventEmitter();
  child.kill = () => {};
  const result = await buildNativeApp({
    compiler: 'kestrel', root: '/tmp', source: '/tmp/a.kes', output: '/tmp/kestrel-ui-native-a', env: {},
    spawnImpl: () => {
      setImmediate(() => {
        child.stderr.emit('data', 'error: missing main');
        child.emit('close', 1);
      });
      return child;
    }
  });
  assert.equal(result.code, 1);
  assert.match(result.output, /missing main/);
});
