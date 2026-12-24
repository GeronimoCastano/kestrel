'use strict';

const assert = require('assert');
const path = require('path');
const Module = require('module');

// The view's renderer is pure HTML. Load the extension through the same stub
// boundary the other editor tests use, so no VS Code process is needed.
const root = path.join(__dirname, '..');
const stub = () => ({ dispose() {} });
const vscode = new Proxy({
  window: {
    createOutputChannel: () => ({ appendLine() {}, dispose() {} }),
    onDidChangeTextEditorSelection: stub,
    setStatusBarMessage: stub,
    activeTextEditor: undefined
  },
  commands: { registerCommand: stub },
  workspace: {
    getConfiguration: () => ({ get: () => undefined }),
    onDidChangeConfiguration: stub,
    onDidSaveTextDocument: stub,
    getWorkspaceFolder: () => undefined,
    textDocuments: []
  },
  languages: new Proxy({}, { get: () => stub })
}, { get: (target, name) => (name in target ? target[name] : class Stub {}) });
const load = Module._load;
Module._load = function (request, parent, isMain) {
  if (request === 'vscode') return vscode;
  return load.call(this, request, parent, isMain);
};
const extension = require(path.join(root, 'out', 'extension.js'));
Module._load = load;

const { proofStateHtml, escapeHtml, expandSymbols } = extension;

assert.strictEqual(expandSymbols('x \\in A'), 'x ∈ A');
assert.strictEqual(expandSymbols('A \\subseteq B'), 'A ⊆ B');
assert.strictEqual(expandSymbols('\\forall x : U, x \\in A'), '∀ x : U, x ∈ A');
assert.strictEqual(expandSymbols('x \\notin A'), 'x ∉ A');
assert.strictEqual(expandSymbols('A \\cup B'), 'A ∪ B');
assert.strictEqual(expandSymbols('\\larr h'), '← h');
assert.strictEqual(expandSymbols('\\leftarrow'), '←');
assert.strictEqual(expandSymbols('\\ot h'), '← h');
assert.strictEqual(expandSymbols('A \\cap B'), 'A ∩ B');
assert.strictEqual(expandSymbols('A \\compl'), 'A ᶜ');
assert.strictEqual(expandSymbols('P \\iff Q'), 'P ↔ Q');
assert.strictEqual(expandSymbols('n \\ge 1'), 'n ≥ 1');
assert.strictEqual(expandSymbols('n \\neg P'), 'n ¬ P');

assert.strictEqual(escapeHtml('<script>"&'), '&lt;script&gt;&quot;&amp;');

const empty = proofStateHtml(null);
assert(empty.includes('No theorem here'));
assert(empty.includes('by { ... }'));

const off = proofStateHtml({ disabled: true });
assert(off.includes('Proof state is off'));
assert(off.includes('kestrel.proofState.enabled'));

const solved = proofStateHtml({ theorem: 'addZeroR', goals: [], complete: true, error: null });
assert(solved.includes('addZeroR'));
assert(solved.includes('proved'));
assert(solved.includes('No goals'));

// A proof can cite imports whose own proofs are still being checked.
const waiting = proofStateHtml({ theorem: 'addZeroR', goals: [], complete: true, unproved: true });
assert(waiting.includes('checking imports') && waiting.includes('still being checked'));
assert(!waiting.includes('badge complete'));
assert(!solved.includes('still being checked'));

const admitted = proofStateHtml({ theorem: 'sketch', goals: [], complete: true, admitted: true });
assert(admitted.includes('sorry'));
assert(admitted.includes('cannot discharge a function requirement'));
assert(!admitted.includes('badge complete'));

const stale = proofStateHtml({ theorem: 't', goals: [{ variables: [], hypotheses: [], target: 'P' }], complete: false, stale: true });
assert(stale.includes('Showing the last proof state'));

const broken = proofStateHtml({ theorem: 't', goals: [], complete: true, stale: true, error: 'E_X: no' });
assert(!broken.includes('proof is complete') && !broken.includes('badge complete') && broken.includes('parse error'));

const branches = proofStateHtml({
  theorem: 'split',
  goals: [{ variables: [], hypotheses: [], target: 'n = n' }],
  cases: [
    { label: 'Zero', target: 'Zero = Zero', line: 3, column: 9, active: true },
    { label: 'Succ', target: 'Succ(k) = Succ(k)', line: 4, column: 9, active: false }
  ],
  complete: false
});
assert(branches.includes('Cases'));
assert(branches.includes('Zero'));
assert(branches.includes('Succ'));
assert(branches.includes('data-line="4"'));
assert(branches.includes('active'));
// The active row must not keep syntax colours that vanish on the theme's
// selection background.
assert(branches.includes('.case.active .case-label'));
assert(branches.includes('.case.active .case-target .symbol'));

const live = proofStateHtml({
  theorem: 'addZeroR',
  path: '/work/nat.kes',
  complete: false,
  error: null,
  goals: [
    {
      variables: [['k', 'Nat']],
      hypotheses: [['ih', 'add(k, 0) = k']],
      target: 'add(Succ(k), 0) = Succ(k)'
    },
    {
      variables: [],
      hypotheses: [],
      target: '∀ n : Nat, n = n'
    }
  ]
});
assert(live.includes('2 goals'));
assert(live.includes('Goal 1'));
const liveText = live.replace(/<[^>]+>/g, '');
assert(liveText.includes('add(Succ(k), 0) = Succ(k)'));
assert(liveText.includes('∀ n : Nat, n = n'));
assert(live.includes('symbol'), 'connectives are highlighted');
assert(live.includes('/work/nat.kes'));

// Text from the compiler is escaped before it reaches the webview.
const hostile = proofStateHtml({
  theorem: '<img src=x onerror=alert(1)>',
  goals: [{ variables: [], hypotheses: [['h', '<script>bad()</script>']], target: '<b>x</b>' }],
  complete: false,
  error: '<script>error()</script>'
});
assert(!hostile.includes('<img src=x'));
assert(!hostile.includes('<script>bad()'));
assert(!hostile.includes('<script>error()'));
assert(hostile.includes('&lt;script&gt;'));

// A goal without context still shows the turnstile and the target.
const bare = proofStateHtml({ theorem: 't', goals: [{ variables: [], hypotheses: [], target: 'True' }], complete: false });
assert(bare.includes('⊢'));
assert(bare.includes('True'));

// An error without a theorem is still shown, and an empty panel names no theorem.
const unavailable = proofStateHtml({ theorem: '', goals: [], error: 'The checker is unavailable: gone' });
assert(unavailable.includes('The checker is unavailable'));
assert(!unavailable.includes('No theorem here'));
assert(!empty.includes('<header>'));
assert(proofStateHtml({ theorem: 't', goals: [], error: 'E_X: no' }).includes('badge failed'));

// The footer shows the short place and keeps the whole path for a hover.
const placed = proofStateHtml({ theorem: 't', goals: [], complete: true, path: '/work/a/nat.kes', place: 'a/nat.kes:3' });
assert(placed.includes('title="/work/a/nat.kes">a/nat.kes:3<'));

// The page loads once, takes each state as a message, and a click on a case moves the cursor.
{
  const sent = [];
  let receive = null;
  const webview = {
    set html(value) { sent.push('page'); },
    onDidReceiveMessage: handler => { receive = handler; return { dispose() {} }; },
    postMessage: message => sent.push(message.body)
  };
  const view = new extension.ProofStateView({ subscriptions: [] });
  view.resolveWebviewView({ webview, visible: true });
  clearTimeout(view.timer);
  assert(receive, 'the page can answer');
  const first = { theorem: 'one', goals: [], complete: true };
  view.show(first);
  view.show({ ...first });
  assert.strictEqual(sent.length, 2, 'an unchanged state is not drawn again');
  view.show({ theorem: 'two', goals: [], complete: true });
  assert.strictEqual(sent.filter(item => item === 'page').length, 1, 'the page loads once');
  receive({ type: 'ready' });
  assert(sent[sent.length - 1].includes('two'), 'a page that VS Code loads again gets the current state');
  vscode.window.activeTextEditor = {};
  receive({ type: 'focusCase', line: 4, column: 9 });
  assert(vscode.window.activeTextEditor.selection, 'a click on a case moves the cursor');
  vscode.window.activeTextEditor = undefined;
}

console.log('kestrel proof-state tests pass');

const trusted = proofStateHtml({ theorem: 'nonlinear', goals: [], complete: true, trusted: true });
assert(trusted.includes('trusted SMT'));
assert(trusted.includes('without an independently checked certificate'));
assert(!trusted.includes('badge complete'));

const unchecked = proofStateHtml({ theorem: 'none', goals: [], complete: true, trusted: true, trustReasons: ['not checked by the proof kernel (`Empty` has no cases)'] });
assert(unchecked.includes('not checked'));
assert(!unchecked.includes('trusted SMT'));
assert(!unchecked.includes('badge complete'));


// Math mode draws each proposition as an inline SVG. The printed proposition
// stays in the drawing's label, and the setting is opt-in, so the default panel
// is unchanged.
const goal = {
  theorem: 'unionPairFamily',
  goals: [{
    variables: [['A', 'Set[U]'], ['B', 'Set[U]'], ['x', 'U']],
    hypotheses: [['h', 'x ∈ ⋃₀ {A, B}']],
    target: 'x ∈ (A ∪ B)'
  }],
  complete: false,
  error: null
};
const typeset = proofStateHtml(goal, { math: true });
assert(typeset.includes('class="k-math"'), 'a proposition is typeset');
assert(typeset.includes('aria-label="x ∈ ⋃₀ {A, B}"'), 'the printed form stays available');
assert(typeset.includes('k-type'), 'a type is typeset too');
assert(!typeset.includes('<span class="symbol">'), 'the printed operators are replaced');
assert(typeset.includes('Set'), 'the type name survives');

const printed = proofStateHtml(goal);
assert(!printed.includes('class="k-math"'), 'math mode is opt-in');
assert(printed.includes('<span class="symbol">∪</span>'), 'the printed form is the fallback');

// A user mapping reaches the panel and replaces the guessed TeX for a glyph.
const custom = proofStateHtml({
  theorem: 'custom',
  goals: [{ variables: [], hypotheses: [], target: 'a ⊕ b' }],
  complete: false,
  error: null
}, { math: true, symbols: { '⊕': '\\oplus' } });
assert(custom.includes('class="k-math"'), 'a custom glyph still typesets');
assert(custom.includes('aria-label="a ⊕ b"'), 'the printed form stays available');

// A proposition that cannot be typeset keeps the printed form rather than
// leaving an empty line.
const unreadable = proofStateHtml({
  theorem: 't',
  goals: [{ variables: [], hypotheses: [], target: 'x ∈ {A' }],
  complete: false,
  error: null
}, { math: true });
assert(unreadable.includes('k-math'), 'an unbalanced brace still draws');
