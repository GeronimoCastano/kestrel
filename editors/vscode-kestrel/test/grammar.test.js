'use strict';

const assert = require('assert');
const grammar = require('../syntaxes/kestrel.tmLanguage.json');

const includes = grammar.patterns.map(pattern => pattern.include).filter(Boolean);
assert(includes.includes('#variables'));
assert(includes.includes('#method-calls'));
assert(includes.includes('#parameter-names'));
assert(grammar.repository['method-calls'].patterns[0].captures['1'].name === 'entity.name.function.kestrel');
assert.deepStrictEqual(grammar.repository.variables.patterns[0], {
  name: 'variable.other.kestrel',
  match: '\\b[a-z_][A-Za-z0-9_]*\\b'
});

// Both `f"…"` and `f"""…"""` read their text and interpolations from one shared rule.
const strings = grammar.repository.strings.patterns;
const fstrings = strings.filter(pattern => pattern.name === 'string.interpolated.kestrel');
assert.deepStrictEqual(fstrings.map(pattern => pattern.begin), ['f"""', 'f"']);
for (const fstring of fstrings) {
  assert.deepStrictEqual(fstring.patterns, [{ include: '#format-body' }]);
}
// A block form comes before the one-line form that shares its first characters.
const begins = strings.map(pattern => pattern.begin);
assert(begins.indexOf('"""') < begins.indexOf('"'));
assert(begins.indexOf('r"""') < begins.indexOf('r"'));
const interpolation = grammar.repository['format-body'].patterns.find(pattern => pattern.name === 'meta.interpolation.kestrel');
assert(interpolation);
assert(interpolation.patterns.some(pattern => pattern.include === 'source.kestrel'));
assert(interpolation.beginCaptures);
assert(interpolation.endCaptures);

// Reserved words that read as keywords, including the logical ones used in `Int or Error`.
const control = new RegExp(grammar.repository.keywords.patterns[0].match);
for (const word of ['otherwise', 'or', 'and', 'not', 'iff', 'while']) {
  assert(control.test(word), `${word} is a control keyword`);
}

// `opaque`, `quotient`, `choose` and `unique` are words only where their forms begin.
const declared = grammar.repository.declarations.patterns.map(pattern => new RegExp(pattern.match));
const declares = text => declared.some(expression => expression.test(text));
for (const text of ['opaque type Point', 'opaque function mid(a : Point) : Point', 'quotient Week = Int by near {', 'choose k : Int, n = 2 * k', 'exists unique x : Int, x = 1']) {
  assert(declares(text), `${text} is a declaration`);
}
for (const text of ['opaque := 7', 'quotient := 7', 'choose(a, b)', 'unique(xs)']) {
  assert(!declares(text), `${text} uses an ordinary name`);
}

// Task and error words are keywords only where they start an expression, so `taskReady` stays a valid name.
const contextual = new RegExp(grammar.repository.keywords.patterns[1].match);
for (const text of ['await work', 'async compute(1)', 'cancel task', 'taskReady task', 'propagate {', 'try {', 'finally {']) {
  assert(contextual.test(text), `${text} starts with a keyword`);
}
for (const text of ['let taskReady := 1', 'taskReady)', 'propagate(x)', 'awaited']) {
  assert(!contextual.test(text), `${text} has no contextual keyword`);
}

// A borrowed trait object is one type token, `&dyn Area`, wherever it appears in a type.
const types = grammar.repository.types.patterns;
const borrowedDyn = new RegExp(types[0].match);
assert.strictEqual(borrowedDyn.exec('s2 : &dyn Area) : &dyn Area {')[0], '&dyn Area');
assert.strictEqual(new RegExp(types[1].match).exec('List[Box[dyn Shape]]')[0], 'dyn Shape');
// A borrowed named type after a colon or an arrow is a type, but bitwise `&` is still an operator.
const borrowedName = new RegExp(types[2].match);
assert.strictEqual(borrowedName.exec('x : &Point) : &Point')[0], ' &Point');
assert.strictEqual(borrowedName.exec('if a & MASK > 0 {'), null);

// The reverse-rewrite arrow is an operator, alongside the other set and logic glyphs.
const operators = new RegExp(grammar.repository.operators.patterns[0].match);
for (const glyph of ['←', '→', '∈', '⋃', '⋂']) {
  assert(operators.test(glyph), `${glyph} is an operator`);
}
const operatorScopes = grammar.repository.operators.patterns.map(pattern => new RegExp(pattern.match));
for (const operator of ['==', '!=', '&&', '||', '!']) {
  const pattern = operatorScopes.findIndex(expression => expression.test(operator));
  assert(pattern >= 0, `${operator} is highlighted`);
  assert.strictEqual(
    grammar.repository.operators.patterns[pattern].name,
    'keyword.operator.kestrel',
    `${operator} uses the operator scope`
  );
}

// The attributes that change what a declaration means are their own token, and
// the specific rule runs before the catch-all annotation rule.
assert(includes.includes('#attributes'));
assert(includes.indexOf('#attributes') < includes.indexOf('#annotations'));
const attributes = grammar.repository.attributes.patterns;
const attribute = new RegExp(attributes[0].match);
for (const word of ['@test', '@skip', '@property', '@bench', '@override', '@simp']) {
  assert(attribute.test(word), `${word} is an attribute`);
}
assert(!attribute.test('@documented'), 'an unknown attribute falls through to the annotation rule');

console.log('kestrel grammar tests pass');

// Value declarations and constants use the same theme scope as ordinary variables.
const valueDeclaration = grammar.repository.declarations.patterns.find(pattern => pattern.captures?.['3']?.name === 'variable.other.kestrel');
for (const source of ['let X := 1', 'let X_c := 1', 'let lower := 1']) {
  assert(new RegExp(valueDeclaration.match).test(source), source);
}
const constant = grammar.repository.constants.patterns[0];
assert.strictEqual(constant.name, 'variable.other.kestrel');
for (const name of ['PI', 'E']) assert(new RegExp(constant.match).test(name));
const constantDeclaration = grammar.repository.declarations.patterns.find(pattern => pattern.match.startsWith('\\b(const)'));
assert.strictEqual(constantDeclaration.captures['2'].name, 'variable.other.kestrel');
