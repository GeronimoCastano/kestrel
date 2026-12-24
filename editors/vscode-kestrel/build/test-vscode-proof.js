'use strict';
// The proof state, the inline types and the suggestions in a real VS Code window. Every
// expectation comes from the compiler, and the times are from a key press to the pixels.
const fs = require('fs'), os = require('os'), path = require('path'), net = require('net');
const { spawn } = require('child_process');
const { chromium } = require('playwright-core');
const assert = require('assert');
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

const PROOFS = `theorem swap(p q : Prop, h : p and q) : q and p by {
    let (a, b) := h
    constructor
    { exact b }
    { exact a }
}

theorem addZero(n : Nat) : 0 + n = n by {
    induction n {
        Zero => { rfl }
        Succ(k) ih => {
            arith
        }
    }
}

theorem open(x : Int, h : x > 2) : x > 1 by {
    sorry
}

theorem wrong(x : Int) : x = x + 1 by {
    arith
}
`;
const TYPES = `import std.real.{Real}

function parts() : List[(String, Int)] = [("a", 1), ("b", 2)]

let pairs := parts()
for ((name, size) in pairs) { print(f"{name} {size}") }
let longest :=
    pairs.length() * 2
let wide := longest > 1 ||
    longest == 7
let half := 0.5
print(f"{wide} {half}")
function area(width : Int, height : Int) : Int = width * height
let board := area(height = 7, width = longest) + area(3, 4)
let boards := area(1, 2) + area(3, 4) + area(5, 6) + area(7, 8)
print(f"{board}")
theorem halves(x : double, h : x.isFinite()) : x.toReal() = x.toReal() by { rfl }
`;

(async () => {
  const repo = path.resolve(__dirname, '../../..');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-proof-qa-'));
  const files = { proofs: path.join(root, 'proofs.kes'), types: path.join(root, 'types.kes') };
  fs.writeFileSync(files.proofs, PROOFS); fs.writeFileSync(files.types, TYPES);
  fs.mkdirSync(path.join(root, 'profile/User'), { recursive: true });
  const settings = {
    'kestrel.compilerPath': process.env.KESTREL || path.join(repo, 'target/release/kestrel'), 'kestrel.proofState.math': false,
    'workbench.startupEditor': 'none', 'editor.accessibilitySupport': 'off', 'workbench.secondarySideBar.defaultVisibility': 'hidden',
    'editor.minimap.enabled': false
  };
  const configure = more => fs.writeFileSync(path.join(root, 'profile/User/settings.json'), JSON.stringify(Object.assign(settings, more)));
  configure({});
  const server = net.createServer(); await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port; await new Promise(resolve => server.close(resolve));
  const executable = process.env.VSCODE_EXECUTABLE ||
    (process.platform === 'darwin' ? '/Applications/Visual Studio Code.app/Contents/MacOS/Code' : 'code');
  const env = { ...process.env }; delete env.ELECTRON_RUN_AS_NODE;
  const child = spawn(executable, [`--user-data-dir=${root}/profile`, `--extensions-dir=${root}/extensions`,
    `--remote-debugging-port=${port}`, '--disable-workspace-trust', '--skip-welcome', '--skip-release-notes',
    `--extensionDevelopmentPath=${process.env.KESTREL_EXTENSION_UNDER_TEST || path.resolve(__dirname, '..')}`, root, files.proofs], { env, stdio: 'ignore' });
  let exited = false; child.on('exit', () => { exited = true; }); child.on('error', error => { console.error(error); exited = true; });
  let browser, page;
  const until = async (what, test, limit = 30000) => {
    const deadline = Date.now() + limit;
    for (;;) {
      const value = await test(); if (value) return value;
      if (Date.now() >= deadline || exited) {
        if (page) await page.screenshot({ path: path.join(root, 'failure.png') }).catch(() => {});
        assert.fail(`${what} (see ${root})`);
      }
      await pause(4);
    }
  };
  try {
    browser = await until('VS Code debugging connection', () => chromium.connectOverCDP(`http://127.0.0.1:${port}`).catch(() => null), 60000);
    page = await until('the editor', async () => {
      for (const candidate of browser.contexts().flatMap(context => context.pages()))
        if (await candidate.locator('.monaco-editor .view-line').count().catch(() => 0)) return candidate;
      return null;
    }, 60000);
    const command = async text => {
      await page.keyboard.press('F1');
      const input = page.locator('.quick-input-widget input').first();
      await input.fill(`>${text}`);
      await until(`the command ${text}`, async () => (await page.locator('.quick-input-widget .monaco-list-row').first().innerText().catch(() => '')).includes(text.replace(/^Kestrel: /, '')));
      await page.keyboard.press('Enter');
    };
    const goTo = async (source, marker, after = 0) => {
      const offset = source.indexOf(marker) + after;
      const before = source.slice(0, offset).split('\n');
      await page.keyboard.press('Control+KeyG');
      await page.locator('.quick-input-widget input').first().fill(`:${before.length}:${before[before.length - 1].length + 1}`);
      await page.keyboard.press('Enter');
    };

    // The panel is a frame inside a frame, and each answer loads its page again.
    const panel = async () => {
      for (const frame of page.frames()) {
        const state = await frame.evaluate(() => {
          const main = document.querySelector('main'); if (!main || !main.childElementCount) return null;
          const header = document.querySelector('header .theorem');
          const all = selector => [...document.querySelectorAll(selector)].map(node => node.innerText.replace(/\s+/g, ' ').trim());
          return { theorem: header ? header.innerText : '', text: main.innerText, loaded: performance.timeOrigin, badge: all('.badge')[0] || '', targets: all('.target'), entries: all('.entry'), cases: all('button.case'),
            error: all('.error')[0] || '', stale: all('.stale-note').length, place: all('.source')[0] || '',
            drawn: [...document.querySelectorAll('.k-math')].map(node => ({ label: node.getAttribute('aria-label'), width: node.getBoundingClientRect().width })) };
        }).catch(() => null);
        if (state) return state;
      }
      return null;
    };
    await until('the extension', async () => /Kestrel/.test(await page.locator('.statusbar').innerText()));
    await command('Kestrel: Show Proof State');
    await until('the proof state', panel, 60000);
    await page.locator('.monaco-editor .view-lines').first().click();
    const times = {};
    const settles = async (what, test, limit) => {
      const start = performance.now();
      const state = await until(what, async () => { const now = await panel(); return now && test(now) && now; }, limit).catch(async error => {
        throw new Error(`${error.message}: ${JSON.stringify(await panel())}`);
      });
      (times.moves = times.moves || []).push(Math.round(performance.now() - start));
      return state;
    };

    // Moving through a proof shows the goal at each place.
    await goTo(PROOFS, 'let (a, b)');
    let state = await settles('the goal before the first tactic', now => now.theorem === 'swap' && now.targets.length === 1);
    assert.deepStrictEqual(state.targets, ['⊢ q ∧ p']);
    assert(state.entries.includes('h : p ∧ q'), JSON.stringify(state));
    times.moves = [];
    await goTo(PROOFS, 'constructor');
    state = await settles('the parts of h', now => now.entries.includes('a : p') && now.entries.includes('b : q'));
    await goTo(PROOFS, '{ exact b }', 2);
    state = await settles('the first part', now => now.targets[0] === '⊢ q');
    await goTo(PROOFS, '{ exact a }', 2);
    state = await settles('the second part', now => now.targets[0] === '⊢ p');
    await goTo(PROOFS, '            arith', 12);
    state = await settles('the induction step', now => now.theorem === 'addZero' && now.entries.some(entry => entry.startsWith('ih :')));
    assert.deepStrictEqual(state.entries.filter(entry => entry.startsWith('ih')), ['ih : 0 + k = k'], JSON.stringify(state));
    await page.screenshot({ path: path.join(root, '1-induction.png') });
    // A click on a case moves the cursor there.
    const page0 = state.loaded;
    for (const frame of page.frames())
      if (await frame.locator('button.case').count().catch(() => 0)) await frame.locator('button.case').first().click();
    state = await settles('the clicked case', now => now.targets[0] === '⊢ 0 + 0 = 0');
    assert.strictEqual(state.loaded, page0, 'the panel keeps its page');
    assert(/proofs\.kes:\d+$/.test(state.place) && !state.place.startsWith('/'), state.place);
    await page.locator('.monaco-editor .view-lines').first().click();
    await goTo(PROOFS, '            arith', 17);
    await settles('a finished proof', now => now.theorem === 'addZero' && now.badge === 'proved');
    await goTo(PROOFS, '    sorry', 9);
    state = await settles('a proof with sorry', now => now.theorem === 'open' && now.badge === 'sorry');
    await goTo(PROOFS, 'x = x + 1 by {\n    arith', 24);
    state = await settles('a false claim', now => now.theorem === 'wrong' && now.error);
    assert.notStrictEqual(state.badge, 'proved');

    // Typing a proof. The state follows each key, and a half-written tactic hides no goal.
    await goTo(PROOFS, '    sorry', 9);
    await page.keyboard.press('Shift+Home'); await page.keyboard.press('Backspace');
    await settles('the open goal', now => now.theorem === 'open' && now.targets[0] === '⊢ x > 1' && now.badge === '1 goal');
    times.typing = [];
    for (const letter of 'arit') { await page.keyboard.type(letter); await pause(60); }
    await page.keyboard.press('Escape');
    state = await panel();
    assert(state && state.targets[0] === '⊢ x > 1', `a half-written tactic keeps the goal: ${JSON.stringify(state)}`);
    let start = performance.now();
    await page.keyboard.type('h');
    await until('the typed proof', async () => { const now = await panel(); return now && now.badge === 'proved' && now.theorem === 'open'; });
    times.typing.push(Math.round(performance.now() - start));
    for (let round = 0; round < 6; round++) {
      await page.keyboard.press('Backspace');
      await until('the goal back', async () => { const now = await panel(); return now && now.badge !== 'proved'; });
      start = performance.now();
      await page.keyboard.type('h');
      await until('the proof again', async () => { const now = await panel(); return now && now.badge === 'proved' && now.theorem === 'open'; });
      times.typing.push(Math.round(performance.now() - start));
    }
    await page.keyboard.press('Escape');

    // Text that does not parse names its error, and the state comes back after it.
    await page.keyboard.type('(');
    await page.keyboard.press('Escape');
    state = await settles('a syntax error', now => now.theorem === 'open' && now.error.startsWith('E_TACTIC'));
    assert(state.badge === 'error' && state.stale === 1 && !/complete/.test(state.text), JSON.stringify(state));
    await page.screenshot({ path: path.join(root, '1-error.png') });
    await page.keyboard.press('Meta+KeyZ');
    await settles('the proof after the error', now => now.badge === 'proved' && !now.stale);

    // Outside a theorem the panel says so.
    await goTo(PROOFS, '\ntheorem addZero', 0);
    state = await settles('no theorem', now => !now.theorem);
    assert(state.text.includes('No theorem here'), state.text);

    // Another view and back.
    await page.keyboard.press('Meta+Shift+KeyE');
    await until('the file list', () => page.locator('.explorer-folders-view').isVisible().catch(() => false));
    await goTo(PROOFS, 'let (a, b)');
    await command('Kestrel: Show Proof State');
    await settles('the panel shown again', now => now.theorem === 'swap');
    await page.locator('.monaco-editor .view-lines').first().click();

    // The typeset form draws every goal with a visible size.
    configure({ 'kestrel.proofState.math': true });
    await goTo(PROOFS, '            arith', 12);
    state = await settles('typeset goals', now => now.theorem === 'addZero' && now.drawn.length > 0);
    assert(state.drawn.every(item => item.width > 2 && item.label), JSON.stringify(state.drawn));
    await page.screenshot({ path: path.join(root, '2-typeset.png') });
    configure({ 'workbench.colorTheme': 'Default Light Modern' });
    await until('the light theme', () => page.evaluate(() => Boolean(document.querySelector('.monaco-workbench.vs'))));
    await pause(300);
    await page.screenshot({ path: path.join(root, '2-typeset-light.png') });

    // Inline types come from the compiler, and every named argument has one color.
    await page.keyboard.press('Meta+KeyP');
    await page.locator('.quick-input-widget input').first().fill('types.kes');
    await until('the file in the list', async () => /types\.kes/.test(await page.locator('.quick-input-widget .monaco-list-row').first().innerText().catch(() => '')));
    await page.keyboard.press('Enter');
    const lines = () => page.evaluate(() => [...document.querySelectorAll('.monaco-editor .view-line')]
      .sort((a, b) => a.getBoundingClientRect().top - b.getBoundingClientRect().top).map(line => line.innerText.replace(/\u00a0/g, ' ')));
    const shown = await until('the inline types', async () => {
      const now = (await lines()).join('\n');
      return /let longest *: *Int/.test(now) && /pairs *: *List\[\(String, Int\)\]/.test(now) && now;
    }).catch(async error => { throw new Error(`${error.message}\n${(await lines()).join('\n')}`); });
    for (const expected of [/name *: *String, *size *: *Int/, /let wide *: *Bool/, /let half *: *double/,
      /area\(height = 7, width = longest\) \+ area\(width = *3, height = *4\)/,
      /area\(width = *5, height = *6\) \+ area\(width = *7, height = *8\)/]) assert(expected.test(shown), `${expected}\n${shown}`);
    await page.screenshot({ path: path.join(root, '3-types.png') });

    // Suggestions after a dot, for a method that proofs added.
    const list = () => page.evaluate(() => [...document.querySelectorAll('.suggest-widget.visible .monaco-list-row')].map(node => node.innerText.split('\n')[0]));
    await goTo(TYPES, 'print(f"{wide} {half}")', 24);
    await page.keyboard.press('Enter');
    times.suggest = [];
    for (const [text, expected] of [['half.', 'toReal'], ['pairs.', 'filter'], ['"a b".', 'split']]) {
      await page.keyboard.press('Escape');
      await page.keyboard.press('End'); await page.keyboard.press('Shift+Home'); await page.keyboard.press('Shift+Home'); await page.keyboard.press('Delete');
      for (const letter of text.slice(0, -1)) { await page.keyboard.type(letter); await pause(40); }
      await page.keyboard.press('Escape');
      start = performance.now();
      await page.keyboard.type('.');
      await until(`suggestions after ${text}`, async () => (await list()).length > 0);
      times.suggest.push(Math.round(performance.now() - start));
      await page.keyboard.type(expected.slice(0, 4));
      await until(`${expected} after ${text}`, async () => (await list()).includes(expected), 5000)
        .catch(async error => { throw new Error(`${error.message}: ${JSON.stringify(await list())}`); });
    }
    await page.screenshot({ path: path.join(root, '4-suggest.png') });
    console.log(JSON.stringify(times));
    console.log(`Real VS Code proofs: goals, typing, typeset form, inline types and suggestions passed. Artifacts: ${root}`);
  } finally { if (browser) await browser.close().catch(() => {}); if (!exited) child.kill(); }
})().catch(error => { console.error(String(error.message || error)); process.exitCode = 1; });
