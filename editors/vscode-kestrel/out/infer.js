'use strict';

// A small, conservative type reader for editor hints. It recognises the
// expressions that have one obvious Kestrel type and stays silent otherwise;
// the compiler remains the authority.

const kestrel = require('./kestrel');
const builtins = require('./builtins');
const numerical = require('./numerical');
const distributions = require('./distributions');
const kesdas = require('./kesdas');
const ml = require('./ml');
const kesnet = require('./kesnet');
const kesnetOptim = require('./kesnet_optim');
const kesnetData = require('./kesnet_data');

// Parsing and inference are pure functions of the text, and one editor request
// asks for them several times. Keep the recent answers; the open file is always
// the most recently used entry.
const CACHE_LIMIT = 4;
const bindingCache = new Map();
const loopBindingCache = new Map();
const inferredCache = new Map();
const commentCache = new Map();
const lambdaCache = new Map();

function cached(cache, key) {
  const value = cache.get(key);
  if (value === undefined) return undefined;
  cache.delete(key);
  cache.set(key, value);
  return value;
}

function remember(cache, key, value) {
  cache.set(key, value);
  if (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value);
}

const NUMBER = /^[+-]?(?:0[xX][0-9a-fA-F_]+|0[bB][01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d[\d_]*)?)$/;
const IDENTIFIER = /^[A-Za-z_][A-Za-z0-9_]*$/;

function splitTopLevel(text) {
  const parts = [];
  let start = 0;
  let round = 0;
  let square = 0;
  let curly = 0;
  let i = 0;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if (current === '(') round += 1;
    else if (current === ')') round -= 1;
    else if (current === '[') square += 1;
    else if (current === ']') square -= 1;
    else if (current === '{') curly += 1;
    else if (current === '}') curly -= 1;
    else if (current === ',' && round === 0 && square === 0 && curly === 0) {
      parts.push(text.slice(start, i));
      start = i + 1;
    }
    i += 1;
  }
  if (text.slice(start).trim() !== '') parts.push(text.slice(start));
  return parts;
}

function topLevel(text, wanted) {
  let round = 0;
  let square = 0;
  let curly = 0;
  let i = 0;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if (current === '(') round += 1;
    else if (current === ')') round -= 1;
    else if (current === '[') square += 1;
    else if (current === ']') square -= 1;
    else if (current === '{') curly += 1;
    else if (current === '}') curly -= 1;
    else if (current === wanted && round === 0 && square === 0 && curly === 0) return i;
    i += 1;
  }
  return -1;
}

function balanced(text) {
  let depth = 0;
  let i = 0;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if ('([{'.includes(current)) depth += 1;
    else if (')]}'.includes(current)) {
      depth -= 1;
      if (depth < 0) return false;
    }
    i += 1;
  }
  return depth === 0;
}

function skipString(text, start) {
  return kestrel.stringEnd(text, start);
}

// The index of the bracket that opens the one closing at `closeIndex`, or -1.
function openerOf(text, closeIndex) {
  const stack = [];
  let i = 0;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if ('([{'.includes(current)) stack.push(i);
    else if (')]}'.includes(current)) {
      const open = stack.pop();
      if (i === closeIndex) return open === undefined ? -1 : open;
    }
    i += 1;
  }
  return -1;
}

// `code` is the source without comments. `clean` also blanks the strings, so a bracket in one
// does not count.
function expressionEnd(clean, code, start) {
  let round = 0;
  let square = 0;
  let curly = 0;
  // The value may begin on the next line.
  let i = start + /^\s*/.exec(code.slice(start, start + 400))[0].length;
  while (i < clean.length) {
    const current = clean[i];
    if (current === '(') round += 1;
    else if (current === ')') round -= 1;
    else if (current === '[') square += 1;
    else if (current === ']') square -= 1;
    else if (current === '{') curly += 1;
    else if (current === '}') curly -= 1;
    else if (round === 0 && square === 0 && curly === 0 && (current === ';' || current === '\n' && !continues(code, i))) break;
    if (round < 0 || square < 0 || curly < 0) break;
    i += 1;
  }
  return i;
}

// Whether an expression goes on after a line's end: the line ends with an operator, or the
// next one starts with a member or a branch.
function continues(code, newline) {
  return /(?:\|\||&&|\?\?|\|>|≫|\\bind|==|!=|<=|>=|\*\*|[+\-*\/%@=|^&])\s*$/.test(code.slice(Math.max(0, newline - 40), newline))
    || /^\s*(?:\.(?!\.)|(?:then|else)\b|\|>|≫|\\bind\b|\?\?)/.test(code.slice(newline, newline + 400));
}

function bindings(text) {
  const hit = cached(bindingCache, text);
  if (hit !== undefined) return hit;
  const clean = kestrel.sanitize(text);
  const code = stripComments(text);
  const pattern = /\b(let|var)\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*(?::\s*([^=;\n]+?))?\s*(:=|=)/g;
  const found = [];
  let match;
  while ((match = pattern.exec(clean)) !== null) {
    const name = match[2];
    // The name follows the keyword and any `mut`. Searching the whole match would find a
    // letter inside `let` first, which moved the type hint into the keyword.
    const head = /^\b(let|var)\s+(?:mut\s+)?/.exec(match[0])[0];
    const nameStart = match.index + head.length;
    const nameEnd = nameStart + name.length;
    const rhsStart = match.index + match[0].length;
    const rhsEnd = expressionEnd(clean, code, rhsStart);
    found.push({
      name,
      nameStart,
      nameEnd,
      rhsStart,
      rhsEnd,
      annotation: match[3] ? match[3].trim() : '',
      kind: match[1]
    });
  }
  const tuplePattern = /\b(let|var)\s+(?:mut\s+)?\(([^()]*)\)\s*(?::\s*([^=;\n]+?))?\s*(:=|=)/g;
  while ((match = tuplePattern.exec(clean)) !== null) {
    const names = splitTopLevel(match[2]).map(part => part.trim()).filter(Boolean);
    if (names.length < 2 || names.some(name => !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name))) continue;
    const rhsStart = match.index + match[0].length;
    const rhsEnd = expressionEnd(clean, code, rhsStart);
    const namesStart = match.index + match[0].indexOf(match[2]);
    const namePattern = /[A-Za-z_][A-Za-z0-9_]*/g;
    let index = 0;
    let item;
    while ((item = namePattern.exec(match[2])) !== null) {
      const component = index++;
      if (item[0] === '_') continue;
      found.push({
        name: item[0],
        nameStart: namesStart + item.index,
        nameEnd: namesStart + item.index + item[0].length,
        rhsStart,
        rhsEnd,
        annotation: '',
        kind: match[1],
        component
      });
    }
  }
  remember(bindingCache, text, found);
  return found;
}

function enclosingFunction(model, offset) {
  let best = null;
  for (const fn of model.functions) {
    if (fn.start <= offset && offset <= fn.end) {
      if (!best || fn.start > best.start) best = fn;
    }
  }
  return best;
}

function functionResult(fn) {
  if (!fn.result) return '';
  return fn.result.replace(/\s+with\s+Effects\b.*$/, '').trim();
}

// A function that writes no result type has one inferred from its body, the way
// the compiler reads it: an expression body is the result, and a block body
// answers with its `return` expressions, or void when it has none. Recursion, an
// async body, and a body the editor cannot read leave the result unknown rather
// than guessed, so a hint is missing instead of wrong.
const inferredResults = new WeakMap();
const inferringResults = new Set();

// The names visible at an offset in the body: the function's parameters, the
// declarations around it, the locals before the offset, and `this` in a method.
function bodyScope(fn, model, offset) {
  const scope = new Map();
  if (model.text) {
    for (const [name, entry] of localTypes(model.text, offset, model)) {
      if (entry.type) scope.set(name, entry.type);
    }
  }
  for (const parameter of fn.parameters || []) {
    if (parameter.name && parameter.type) scope.set(parameter.name, parameter.type);
  }
  if (fn.owner) scope.set('this', fn.owner);
  addBounds(scope, fn);
  return scope;
}

// The expressions a block body returns, in source order, each with the offset
// of its first character. Strings are blanked before the scan so the word
// inside one does not count.
function returnedExpressions(body) {
  const clean = kestrel.sanitize(body);
  const expressions = [];
  const pattern = /\breturn\b/g;
  let match;
  while ((match = pattern.exec(clean)) !== null) {
    let start = match.index + match[0].length;
    let end = start;
    let depth = 0;
    while (end < clean.length) {
      const current = clean[end];
      if ('([{'.includes(current)) depth += 1;
      else if (')]}'.includes(current)) {
        if (depth === 0) break;
        depth -= 1;
      } else if (depth === 0 && (current === ';' || current === '\n')) break;
      end += 1;
    }
    const raw = body.slice(start, end);
    const expression = raw.trim();
    if (expression) expressions.push({ expression, offset: start + raw.indexOf(expression) });
  }
  return expressions;
}

function inferredResult(fn, model, depth) {
  const written = functionResult(fn);
  if (written) return written;
  if (!fn.hasBody || fn.async || !fn.bodyText || !model || !model.text) return '';
  // An imported declaration keeps offsets in its own file, so its body is not a
  // slice of this text and there is nothing here to read.
  if (model.text.slice(fn.bodyStart, fn.bodyStart + fn.bodyText.length) !== fn.bodyText) return '';
  if (depth > MAX_DEPTH) return '';
  const hit = inferredResults.get(fn);
  if (hit !== undefined) return hit;
  // A function whose body reaches itself has no settled result to show.
  if (inferringResults.has(fn)) return '';
  inferringResults.add(fn);
  try {
    const body = fn.bodyText;
    let result = '';
    if (body.trimStart().startsWith('{')) {
      const returns = returnedExpressions(body);
      if (returns.length === 0) {
        result = 'void';
      } else {
        // Each return reads the locals declared before it.
        const types = returns.map(part => infer(part.expression, model,
          bodyScope(fn, model, fn.bodyStart + part.offset), depth + 1));
        const unique = [...new Set(types)];
        result = types.every(Boolean) && unique.length === 1 && !unresolved(unique[0]) ? unique[0] : '';
      }
    } else {
      const type = infer(body.trim(), model, bodyScope(fn, model, fn.bodyStart), depth + 1);
      result = type && !unresolved(type) ? type : '';
    }
    if (result) inferredResults.set(fn, result);
    return result;
  } finally {
    inferringResults.delete(fn);
  }
}

function signatureResult(entry) {
  const colon = entry.signature.lastIndexOf(':');
  if (colon < 0) return '';
  return entry.signature.slice(colon + 1).replace(/^[\s]+/, '').trim();
}

const PLAIN_VIEW = /&(?=(?:Int|Nat|double|Bool|String|Bytes|BigInt|List|Map|Set|SortedSet)\b)/g;

function substitute(type, bindings) {
  let result = type;
  for (const [name, value] of Object.entries(bindings)) {
    result = result.replace(new RegExp(`\\b${name}\\b`, 'g'), value);
  }
  // A view of a value that copies is the value itself, so Option[&T] is Option[Int] at Int.
  return result.replace(PLAIN_VIEW, '');
}

const MAX_DEPTH = 24;
const NUMERIC = ['Int', 'double', 'BigInt'];
const ITERABLE_TYPES = ['List', 'Set', 'SortedSet', 'MutSet', 'Array', 'Lazy', 'Map', 'MutMap'];
const NAMED_ARGUMENT = /^[A-Za-z_][A-Za-z0-9_]*\s*=(?![=>])\s*/;
const OPERATOR_TOKENS = ['..=', '..', '??', '|>', '≫', '\\bind', '||', '&&', '<<', '>>', '==', '!=', '<=', '>=', '**', '=>', '->', '<', '>', '+', '-', '*', '/', '%', '@', '|', '^', '&'];
// Lowest precedence first. `pick` chooses the split point: left-associative operators split at the last one.
// A lambda reads on to the end, so a chain splits at the last step before its first lambda.
const BINARY_LEVELS = [
  { ops: ['|>', '≫', '\\bind'], pick: 'step' },
  { ops: ['||', '??'], pick: 'last' },
  { ops: ['&&'], pick: 'last' },
  { ops: ['|'], pick: 'last' },
  { ops: ['^'], pick: 'last' },
  { ops: ['&'], pick: 'last' },
  { ops: ['==', '!=', '<=', '>=', '<', '>'], pick: 'first' },
  { ops: ['..', '..=', '<<', '>>'], pick: 'first' },
  { ops: ['+', '-'], pick: 'last' },
  { ops: ['*', '/', '%', '@'], pick: 'last' },
  { ops: ['**'], pick: 'first' }
];

// Type text such as `Map[String, List[Int]]` split into its top-level arguments.
function typeArguments(type) {
  const open = type.indexOf('[');
  if (open < 0 || !type.trim().endsWith(']')) return [];
  return splitTopLevel(type.slice(open + 1, type.lastIndexOf(']')));
}

function baseName(type) {
  const match = /^(?:[A-Za-z_][A-Za-z0-9_]*\.)*([A-Za-z_][A-Za-z0-9_]*)/.exec((type || '').trim().replace(/^(?:&\s*)?(?:dyn\s+)?/, ''));
  return match ? match[1] : '';
}

// `Series or Error` is not a Series: without `?` the success branch has no methods.
function errorUnion(type) {
  return /\bor\s+Error\b/.test(type || '');
}

// A standalone capital letter is a generic variable that no argument has fixed yet.
function unresolved(type) {
  return /(^|[^A-Za-z0-9_])[A-Z](?![A-Za-z0-9_])/.test(type);
}

function resultOf(entry) {
  return signatureResult(entry).replace(/\s+with\s+Effects\b.*$/, '').trim();
}

function receiverBindings(actual, formal) {
  if (baseName(actual) !== baseName(formal)) return null;
  const actualArgs = typeArguments(actual);
  const formalArgs = typeArguments(formal);
  if (actualArgs.length !== formalArgs.length) return null;
  const values = {};
  for (const [index, formal] of formalArgs.entries()) {
    // `shape` is the tensor's dimension variable, so `Tensor[double, shape]` binds it as well.
    const name = formal.trim();
    if (/^[A-Z]$/.test(name) || name === 'shape') values[name] = actualArgs[index].trim();
    // `List[(K, V)]` applies only to a list of pairs, and binds both of their types.
    if (/^\(.*\)$/.test(name)) {
      const parts = tupleParts(actualArgs[index]);
      const names = tupleParts(name);
      if (parts.length !== names.length) return null;
      names.forEach((part, i) => { if (/^[A-Z]$/.test(part)) values[part] = parts[i]; });
    }
  }
  return values;
}

// Metadata-declared parents, such as Linear extends Module, join with the
// current document's local class chain.
function metadataParent(name) {
  for (const module of [kesnet, kesnetOptim, kesnetData]) {
    if (module.parents && module.parents[name]) return module.parents[name];
  }
  return '';
}

function typeChain(type, model) {
  const chain = [];
  let current = baseName(type);
  while (current && !chain.includes(current)) {
    chain.push(current);
    current = (model && model.classes.find(item => item.name === current)?.parent) || metadataParent(current) || '';
  }
  return chain;
}

// `Iterable[T]` stands for every collection and lazy sequence, with its element bound to T.
function matchReceiver(actual, formal) {
  if (baseName(formal) === 'Iterable') {
    const element = elementType(actual);
    return element ? { [typeArguments(formal)[0] || 'T']: element } : null;
  }
  return receiverBindings(actual, formal);
}

// The types one written list item can add: `x` its own, `..xs` the element type of xs, and
// `if c { a } else { b }` those of its branches. An unknown type is ''.
function itemTypes(item, model, scope, depth) {
  if (item.startsWith('..')) return [elementType(infer(item.slice(2), model, scope, depth))];
  const branches = conditionalBranches(item, model, scope, depth);
  return branches ? branches.map(branch => infer(branch.text, model, branch.scope, depth)) : [infer(item, model, scope, depth)];
}

// The one type of several branches. An empty list or a branch the reader does not know
// takes the type of the others, because the checker requires them to agree.
function branchType(types) {
  const known = [...new Set(types.filter(Boolean))].filter(type => !unresolved(type));
  return known.length === 1 ? known[0] : '';
}

// The two results of `if c then a else b`, or null. An `if` inside either one has its own
// `then` and `else`.
function conditionalParts(value) {
  if (!/^if\b/.test(value)) return null;
  let depth = 0;
  let open = 0;
  let then = -1;
  for (let i = 0; i < value.length; i += 1) {
    if (value[i] === '"') {
      i = skipString(value, i) - 1;
      continue;
    }
    if ('([{'.includes(value[i])) depth += 1;
    else if (')]}'.includes(value[i])) depth -= 1;
    if (depth !== 0 || !/[a-z]/.test(value[i]) || /[A-Za-z0-9_.]/.test(value[i - 1] || '')) continue;
    const word = /^\w+/.exec(value.slice(i, i + 12))[0];
    if (word === 'then') {
      open += 1;
      if (then < 0) then = i;
    } else if (word === 'else' && open > 0) {
      open -= 1;
      if (open === 0) return [value.slice(then + 4, i), value.slice(i + 4)];
    }
    i += word.length - 1;
  }
  return null;
}

// The type of each arm of `match value { pattern => result, ... }`, or null for another expression.
function matchArms(value, model, scope, depth) {
  if (!/^match\b/.test(value)) return null;
  const open = topLevelBrace(value);
  if (open < 0 || closerOf(value, open) !== value.length - 1) return null;
  const subject = infer(value.slice(5, open), model, scope, depth);
  return splitTopLevel(value.slice(open + 1, -1)).map(arm => {
    const arrow = topLevelArrow(arm);
    if (arrow < 0) return '';
    const names = new Map(scope || []);
    const pattern = arm.slice(0, arrow).replace(/\s+if\s[\s\S]*$/, '').trim();
    const whole = /^([a-z_]\w*)$/.exec(pattern);
    const part = /^(?:\w+\.)?([A-Z]\w*)\(([\s\S]*)\)$/.exec(pattern);
    if (whole) names.set(whole[1], subject.replace(/\s+or\s+Error$/, ''));
    else if (part) {
      const inner = part[1] === 'Some' && baseName(subject) === 'Option' ? typeArguments(subject)
        : part[1] === 'Error' ? ['Error']
        : model.classesByName.get(baseName(subject))?.cases?.find(item => item.name === part[1])?.fields || [];
      splitTopLevel(part[2]).forEach((name, index) => {
        if (/^\s*[a-z_]\w*\s*$/.test(name)) names.set(name.trim(), inner[index] || '');
      });
    }
    const body = arm.slice(arrow + 2).trim();
    // An arm that leaves the function gives no value.
    if (/^(?:return|break|continue|throw|panic)\b/.test(body)) return '';
    return body.startsWith('{') ? '' : infer(body, model, names, depth);
  });
}

// The branches of `if c { a } else if d { b } else { e }`, each with the names it can see, or null.
function conditionalBranches(value, model, scope, depth) {
  const branches = [];
  let rest = value;
  for (;;) {
    if (!/^if\b/.test(rest)) return null;
    const open = topLevelBrace(rest);
    const close = open < 0 ? -1 : closerOf(rest, open);
    if (close < 0) return null;
    const names = new Map(scope || []);
    const bound = /^if\s+let\s+Some\(\s*([A-Za-z_]\w*)\s*\)\s*:?=\s*([\s\S]+)$/.exec(rest.slice(0, open));
    if (bound) {
      const option = infer(bound[2], model, scope, depth);
      names.set(bound[1], baseName(option) === 'Option' ? typeArguments(option)[0] || '' : '');
    }
    branches.push({ text: rest.slice(open + 1, close), scope: names });
    rest = rest.slice(close + 1).trim();
    if (rest === '') return branches;
    if (!/^else\b/.test(rest)) return null;
    rest = rest.slice(4).trim();
    if (rest.startsWith('{') && closerOf(rest, 0) === rest.length - 1) {
      branches.push({ text: rest.slice(1, -1), scope });
      branches.complete = true;
      return branches;
    }
  }
}

// The first `{` outside round and square brackets and strings, or -1.
function topLevelBrace(text) {
  let depth = 0;
  let i = 0;
  while (i < text.length) {
    if (text[i] === '"') {
      i = skipString(text, i);
      continue;
    }
    if (text[i] === '{' && depth === 0) return i;
    if ('(['.includes(text[i])) depth += 1;
    else if (')]'.includes(text[i])) depth -= 1;
    i += 1;
  }
  return -1;
}

// `[x * 2 for x in xs]`: the element type of its value, with the loop's name in scope, or null.
function comprehensionType(item, model, scope, depth) {
  const loop = /^([\s\S]+?)\s+for\s+([A-Za-z_]\w*)\s+in\s+([\s\S]+?)(?:\s+if\s+[\s\S]+)?$/.exec(item);
  if (!loop || !balanced(loop[1]) || !balanced(loop[3])) return null;
  const items = infer(loop[3], model, scope, depth);
  const element = elementType(items) || cursorType(items, model);
  if (!element) return '';
  return infer(loop[1], model, new Map(scope || []).set(loop[2], element), depth);
}

function listType(items, model, scope, depth) {
  if (items.length === 0) return '';
  const built = items.length === 1 ? comprehensionType(items[0].trim(), model, scope, depth + 1) : null;
  if (built !== null) return built && `List[${built}]`;
  const types = items.flatMap(item => itemTypes(item.trim(), model, scope, depth + 1));
  if (!types.every(Boolean)) return '';
  const unique = [...new Set(types)];
  if (unique.length === 1) return `List[${unique[0]}]`;
  if (unique.every(type => type === 'Int' || type === 'double')) return 'List[double]';
  return '';
}

// The `=>` at bracket depth zero, or -1. A parameter's type may hold a tensor
// shape such as `(2, )`, so the arrow cannot be found by a flat pattern.
function topLevelArrow(text) {
  let depth = 0;
  let i = 0;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if ('([{'.includes(current)) depth += 1;
    else if (')]}'.includes(current)) depth -= 1;
    else if (depth === 0 && text.startsWith('=>', i)) return i;
    i += 1;
  }
  return -1;
}

// One pair of parentheses around the whole text, as in `(x : T => body)`.
function outerParens(text) {
  return text.startsWith('(') && text.endsWith(')') && openerOf(text, text.length - 1) === 0
    ? text.slice(1, -1).trim()
    : text;
}

function parseLambda(text) {
  const value = outerParens(text.trim());
  const arrow = topLevelArrow(value);
  if (arrow < 0) return null;
  const head = outerParens(value.slice(0, arrow).trim());
  const body = value.slice(arrow + 2).trim();
  // One named parameter only: `(a, b) => ...` has no single annotation to show.
  if (!body || splitTopLevel(head).length !== 1) return null;
  const match = /^([A-Za-z_][A-Za-z0-9_]*|\([^()]*\))\s*(?::\s*([\s\S]+))?$/.exec(head);
  if (!match) return null;
  return { name: match[1], annotation: match[2] ? match[2].trim() : '', body };
}

// The scope inside a lambda. `((key, value)) => ...` names the parts of its one argument.
function lambdaScope(lambda, type, scope) {
  const inner = new Map(scope || []);
  if (!lambda.name.startsWith('(')) return inner.set(lambda.name, type);
  const parts = tupleParts(type);
  splitTopLevel(lambda.name.slice(1, -1)).forEach((name, index) => inner.set(name.trim(), parts[index] || ''));
  return inner;
}

// Argument text with any `name =` prefix removed, so named calls infer like positional ones.
function argumentsOf(text) {
  return splitTopLevel(text).map(part => part.trim().replace(NAMED_ARGUMENT, '').replace(/^axis\s*:\s*/, '').trim()).filter(Boolean);
}

// The arguments of `Name(...)` when the call's own parenthesis closes the value, or null.
function constructorArgs(value, name) {
  const match = new RegExp(`^${name}\\s*\\(`).exec(value);
  if (!match || !value.endsWith(')')) return null;
  const open = match[0].length - 1;
  if (openerOf(value, value.length - 1) !== open) return null;
  return value.slice(open + 1, -1);
}

// The last `.` outside brackets and strings that is not a decimal point, or -1.
function lastMemberDot(text) {
  let depth = 0;
  let found = -1;
  let i = 0;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if ('([{'.includes(current)) depth += 1;
    else if (')]}'.includes(current)) depth -= 1;
    else if (current === '.' && depth === 0 && !(/[0-9]/.test(text[i - 1] || '') && /[0-9]/.test(text[i + 1] || ''))) found = i;
    i += 1;
  }
  return found;
}

// Operators at bracket depth zero, as { op, index }. Arrows and strings are skipped.
function topLevelOperators(value) {
  const found = [];
  let depth = 0;
  let i = 0;
  while (i < value.length) {
    const current = value[i];
    if (current === '"') {
      i = skipString(value, i);
      continue;
    }
    if ('([{'.includes(current)) depth += 1;
    else if (')]}'.includes(current)) depth -= 1;
    else if (depth === 0) {
      const token = OPERATOR_TOKENS.find(item => value.startsWith(item, i));
      if (token === '=>' || token === '->') {
        i += 2;
        continue;
      }
      if (token) {
        found.push({ op: token, index: i });
        i += token.length;
        continue;
      }
    }
    i += 1;
  }
  return found;
}

// Where the first lambda outside brackets has its `=>`, or -1.
function topLevelArrow(value) {
  let depth = 0;
  for (let i = 0; i < value.length; i += 1) {
    if (value[i] === '"') i = skipString(value, i) - 1;
    else if ('([{'.includes(value[i])) depth += 1;
    else if (')]}'.includes(value[i])) depth -= 1;
    else if (depth === 0 && value.startsWith('=>', i)) return i;
  }
  return -1;
}

// An operator is binary only after an operand. `-x` and `2 * -x` keep the sign as a prefix.
function isBinaryAt(value, index) {
  return /[A-Za-z0-9_)\]"]$/.test(value.slice(0, index).trimEnd());
}

function splitBinary(value) {
  const operators = topLevelOperators(value).filter(entry => isBinaryAt(value, entry.index));
  for (const level of BINARY_LEVELS) {
    const candidates = operators.filter(entry => level.ops.includes(entry.op));
    if (candidates.length === 0) continue;
    let chosen = level.pick === 'first' ? candidates[0] : candidates[candidates.length - 1];
    if (level.pick === 'step') {
      const lambda = topLevelArrow(value);
      chosen = candidates.filter(entry => lambda < 0 || entry.index < lambda).pop() || chosen;
    }
    return {
      op: chosen.op,
      left: value.slice(0, chosen.index).trim(),
      right: value.slice(chosen.index + chosen.op.length).trim()
    };
  }
  return null;
}

// Only number literals give a static shape here. A name may be a run-time value, which the checker
// types as DynTensor, so names are left unknown rather than guessed.
const DIMENSION = /^\d[\d_]*$/;

function shapeFrom(parts) {
  const dimensions = parts.map(part => part.trim());
  if (!dimensions.every(part => DIMENSION.test(part))) return '';
  return dimensions.length === 1 ? `(${dimensions[0]},)` : `(${dimensions.join(', ')})`;
}

// The shape written as a tuple argument: `(5, 6)` gives `(5, 6)`, and `(3,)` gives `(3,)`.
// The literal dimensions of a shape tuple, negatives included, or null when the
// argument is not a tuple of integer literals.
function signedDimensions(argument) {
  const value = argument.trim();
  if (!value.startsWith('(') || !value.endsWith(')') || !balanced(value.slice(1, -1))) return null;
  const parts = splitTopLevel(value.slice(1, -1)).map(part => part.trim()).filter(Boolean);
  const dimensions = parts.map(part => {
    const text = part.replace(/_/g, '');
    if (!/^-?(?:0[xX][0-9a-fA-F]+|[0-9]+)$/.test(text)) return undefined;
    try { return BigInt(text); } catch (_) { return undefined; }
  });
  return dimensions.every(dimension => dimension !== undefined) ? dimensions : null;
}

function shapeText(argument) {
  const value = argument.trim();
  if (!value.startsWith('(') || !value.endsWith(')') || !balanced(value.slice(1, -1))) return '';
  return shapeFrom(splitTopLevel(value.slice(1, -1)).map(part => part.trim()).filter(Boolean));
}

function setShape(bindings, shape) {
  if (shape) bindings.shape = shape;
  else delete bindings.shape;
}

const TENSOR = /^Tensor\[double, \((.*)\)\]$/;

function isTensorType(type) {
  return TENSOR.test(type || '') || type === 'DynTensor[double]';
}

function tensorDimensions(type) {
  const match = TENSOR.exec(type || '');
  return match ? match[1].split(',').map(part => part.trim()).filter(Boolean) : null;
}

// `a * b` keeps the shape of equal tensors, and `2.0 * a` keeps the tensor's shape. `a @ b` is 2-D matrix
// multiplication: (m, k) @ (k, n) gives (m, n). Any other combination has no type here.
function tensorOperator(op, left, right) {
  if (op === '**') return isTensorType(left) && ['Int', 'double'].includes(right) ? left : '';
  if (op === '/') return isTensorType(left) && right === 'double' ? left : '';
  if (['*', '+', '-'].includes(op)) {
    if (isTensorType(left) && right === 'double') return left;
    if (left === 'double' && isTensorType(right)) return right;
    if (!isTensorType(left) || !isTensorType(right)) return '';
    if (left === right) return left;
    if (left === 'DynTensor[double]') return right;
    if (right === 'DynTensor[double]') return left;
    return '';
  }
  if (op === '@' && isTensorType(left) && isTensorType(right)) {
    const a = tensorDimensions(left);
    const b = tensorDimensions(right);
    if (a && ![1, 2].includes(a.length) || b && ![1, 2].includes(b.length) || a?.length === 1 && b?.length === 1) return '';
    if (!a || !b) return 'DynTensor[double]';
    if (a.at(-1) !== b[0]) return '';
    return tensorType([...(a.length === 2 ? [a[0]] : []), ...(b.length === 2 ? [b[1]] : [])]);
  }
  return '';
}

function integerLiteralText(value) {
  return /^[+-]?(?:0[xX][0-9a-fA-F]+|[0-9][0-9_]*)$/.test(value.trim());
}

// An integer literal expression whose every leaf converts exactly to double, as
// the checker accepts in a double context: `1`, `-1`, `1 + 1`, `0x10 * 2`.
function exactDoubleLiteralExpression(value) {
  let text = value.trim();
  while (text.startsWith('(') && text.endsWith(')') && balanced(text.slice(1, -1))) {
    text = text.slice(1, -1).trim();
  }
  if (integerLiteralText(text)) return exactDoubleInteger(text);
  const split = splitBinary(text);
  return Boolean(split)
    && ['+', '-', '*', '/', '%', '**'].includes(split.op)
    && exactDoubleLiteralExpression(split.left)
    && exactDoubleLiteralExpression(split.right);
}

// An integer literal the checker accepts where a double is expected: the value must
// convert exactly, as `check_exact_double_literal` requires. Hex and underscores are
// allowed, and 2^128 is the compiler's upper bound.
function exactDoubleInteger(value) {
  const text = value.trim();
  if (!/^[+-]?(?:0[xX][0-9a-fA-F_]+|[0-9][0-9_]*)$/.test(text)) return false;
  try {
    const negative = text.startsWith('-');
    const digits = (negative ? text.slice(1) : text.replace(/^\+/, '')).replace(/_/g, '');
    let magnitude = BigInt(digits);
    if (magnitude >= (1n << 128n)) return false;
    if (negative) magnitude = -magnitude;
    return BigInt(Number(magnitude)) === magnitude;
  } catch (_) {
    return false;
  }
}

// An arithmetic expression built only from integer literals and the numeric operators,
// such as `1 + 2`. Each literal must still convert exactly; a name or call makes it false.
function integerLiteralExpression(value) {
  const literals = value.match(/0[xX][0-9a-fA-F_]+|\d[\d_]*/g) || [];
  if (literals.length === 0 || !literals.every(exactDoubleInteger)) return false;
  return value.replace(/0[xX][0-9a-fA-F_]+|\d[\d_]*/g, '').replace(/[+\-*/%()\s]/g, '') === '';
}

function numericResult(left, right) {
  if (left === right && NUMERIC.includes(left)) return left;
  if (['Int', 'double'].includes(left) && ['Int', 'double'].includes(right)) return 'double';
  return '';
}

// kesdas Series overloads +, -, *, /, %, **, floor division and unary minus, as well as
// + with a String. The element kind is not tracked, but the result is always a Series.
function isSeries(type) {
  return baseName(type) === 'Series' && !errorUnion(type);
}

function seriesOperator(op, left, right) {
  if (!isSeries(left) && !isSeries(right)) return '';
  if (op === '+' && isSeries(left) && right === 'String') return 'Series';
  if (!isSeries(left) && left !== 'Int' && left !== 'double') return '';
  if (!isSeries(right) && right !== 'Int' && right !== 'double') return '';
  return ['+', '-', '*', '/', '%', '**', '//'].includes(op) ? 'Series' : '';
}

function combineBinary(split, model, scope, depth) {
  const { op, left, right } = split;
  if (op === '|>') return pipeResult(left, right, model, scope, depth);
  // `m ≫ f` is the call `m.flatMap(f)`.
  if (op === '≫' || op === '\\bind') return infer(`(${left}).flatMap(${right})`, model, scope, depth + 1);
  // No type gives these two another meaning.
  if (op === '||' || op === '&&') return 'Bool';
  if (['==', '!=', '<=', '>=', '<', '>'].includes(op)) {
    return infer(left, model, scope, depth + 1) || infer(right, model, scope, depth + 1) ? 'Bool' : '';
  }
  const leftType = infer(left, model, scope, depth + 1);
  const rightType = infer(right, model, scope, depth + 1);
  if (op === '??') {
    // One layer comes off: the Error of `Option[T] or Error`, and then its None.
    const inner = errorUnion(leftType) ? leftType.replace(/\s+or\s+Error$/, '') : baseName(leftType) === 'Option' ? typeArguments(leftType)[0] || '' : '';
    return inner && !unresolved(inner) ? inner : rightType;
  }
  if (!leftType || !rightType) return '';
  if (['<<', '>>', '|', '^', '&'].includes(op) && leftType === 'Int' && rightType === 'Int') return 'Int';
  if (op === '..' || op === '..=') return leftType === 'Int' && rightType === 'Int' ? 'Lazy[Int]' : '';
  if (leftType === 'Variable' || rightType === 'Variable') {
    if (op === '@' || op === '**' || ['+', '-', '*', '/'].includes(op)) return 'Variable';
    return '';
  }
  if (isTensorType(leftType) || isTensorType(rightType)) {
    let tensorLeft = leftType;
    let tensorRight = rightType;
    if (isTensorType(tensorLeft) && ['+', '-', '*', '/'].includes(op) && integerLiteralText(right)) tensorRight = 'double';
    if (isTensorType(tensorRight) && ['+', '-', '*', '/'].includes(op) && integerLiteralText(left)) tensorLeft = 'double';
    return tensorOperator(op, tensorLeft, tensorRight);
  }
  if (op === '+' && leftType === 'String' && rightType === 'String') return 'String';
  // A List joins another List or a lazy sequence of the same items into a new List.
  if (op === '+' && [leftType, rightType].every(type => ['List', 'Lazy'].includes(baseName(type)))) {
    const items = typeArguments(leftType)[0];
    return items && items === typeArguments(rightType)[0] ? `List[${items}]` : '';
  }
  const series = seriesOperator(op, leftType, rightType);
  if (series) return series;
  if (leftType === 'Complex' || rightType === 'Complex') {
    if (op === '**') return leftType === 'Complex' && rightType === 'Int' ? 'Complex' : '';
    return ['+', '-', '*', '/'].includes(op)
      && ['Complex', 'double'].includes(leftType)
      && ['Complex', 'double'].includes(rightType)
      ? 'Complex'
      : '';
  }
  const method = OPERATOR_METHODS[op];
  const declared = method && operatorMethod(method, leftType, [right], model, scope, depth);
  if (declared) return declared;
  if (op === '*' && isVector(rightType, model, scope)) return rightType;
  return numericResult(leftType, rightType);
}

// `x * v` scales a vector: a value of a class or type parameter with `VectorSpace`.
function isVector(type, model, scope) {
  const waiting = [...(scope?.get(`[${type}]`) || []), ...kestrel.classChain(model, type).flatMap(owner => traitsOf(owner, model))];
  const seen = new Set();
  while (waiting.length > 0) {
    const trait = /^[\w.]*/.exec(waiting.shift())[0].split('.').pop();
    if (trait === 'VectorSpace') return true;
    if (seen.has(trait)) continue;
    seen.add(trait);
    waiting.push(...traitsOf(trait, model));
  }
  return false;
}

// `value |> name` calls the named function with the value, so its result type is the function's.
// A conversion name such as `double` or `Tensor` is callable here even though it is not a value.
function pipeResult(left, right, model, scope, depth) {
  const name = /^([A-Za-z_][A-Za-z0-9_]*)$/.exec(right.trim());
  if (!name) return '';
  if (['Tensor', 'Array', 'double', 'String'].includes(name[1]) && !(scope && scope.has(name[1]))) {
    return conversionResult(name[1], [left], model, scope, depth) || '';
  }
  const fn = model.functions.find(item => item.name === name[1] && !item.owner);
  if (fn) return inferredResult(fn, model, depth);
  const entry = builtins.named(name[1]).find(item => !item.receiver && !item.static);
  return entry ? resultOf(entry) : '';
}

// What a function value returns: a function by its name, as `half` in `xs.map(half)`, or an
// expression whose type is a function, as a call that returns one.
function functionValueResult(argument, model, scope, depth) {
  const name = argument.trim();
  if (/^[a-z_]\w*$/.test(name) && !(scope && scope.has(name))) {
    const named = model.functions.filter(item => item.name === name && !item.owner);
    if (named.length > 1 || named[0]?.typeParameters?.length) return '';
    if (named.length === 1) {
      const result = inferredResult(named[0], model, depth);
      return errorUnion(result) ? '' : result.replace(/\s+with\s+Effects\b.*$/, '').trim();
    }
  }
  const type = infer(name, model, scope, depth + 1);
  if (!type.startsWith('(')) return '';
  const result = /^\)\s*->\s*([\s\S]+)$/.exec(type.slice(closerOf(type, 0)));
  return result && !unresolved(result[1]) ? result[1].trim() : '';
}

// Fills generic variables from the receiver and from the arguments: a lambda argument fixes its
// output variable from its body, and a plain argument fixes a bare variable such as T.
function bindArguments(entry, initial, args, model, scope, depth) {
  const bindings = { ...initial };
  (entry.parameters || []).forEach((parameter, index) => {
    const argument = args[index];
    if (argument === undefined) return;
    const colon = parameter.indexOf(':');
    const declared = colon < 0 ? '' : parameter.slice(colon + 1).trim();
    // Tensor dimensions: `(Int, ...)` takes a tuple, and `Int, ...` takes the remaining numbers.
    // A dimension that is not a literal or a name makes the shape unknown, so the shape variable is dropped.
    if (declared === 'Int, ...') {
      setShape(bindings, shapeFrom(args.slice(index)));
      return;
    }
    if (declared === '(Int, ...)') {
      setShape(bindings, shapeText(argument));
      return;
    }
    if (/\bshape\b/.test(declared)) {
      const values = receiverBindings(infer(argument, model, scope, depth + 1), declared);
      for (const [key, value] of Object.entries(values || {})) {
        if (!(key in bindings)) bindings[key] = value;
      }
      return;
    }
    const arrow = declared.indexOf('->');
    if (arrow >= 0) {
      const lambda = parseLambda(argument);
      let body = '';
      if (lambda) {
        const inputText = declared.slice(0, arrow).trim().replace(/^\((.*)\)$/, '$1').trim();
        const input = (lambda.annotation || substitute(inputText, bindings)).trim();
        if (!input || unresolved(input)) return;
        body = infer(lambda.body, model, lambdaScope(lambda, input, scope), depth + 1);
      } else {
        body = functionValueResult(argument, model, scope, depth);
      }
      const output = declared.slice(arrow + 2).trim();
      // `U`, or a type that holds it, as the `List[U]` that flatMap reads.
      const read = /^[A-Z]$/.test(output) ? { [output]: body } : receiverBindings(body, output);
      for (const [key, value] of Object.entries((body && read) || {})) {
        if (!(key in bindings)) bindings[key] = value;
      }
      return;
    }
    if (!unresolved(substitute(declared, bindings))) return;
    // `T`, or a type that holds it, as the `Iterable[B]` that zip takes.
    const type = infer(argument, model, scope, depth + 1);
    const values = /^[A-Z]$/.test(declared) ? { [declared]: type } : matchReceiver(type, declared);
    for (const [key, value] of Object.entries((type && values) || {})) {
      if (!(key in bindings)) bindings[key] = value;
    }
  });
  return bindings;
}

function finish(entry, bindings) {
  const result = substitute(resultOf(entry), bindings);
  // A tensor whose dimensions are not literals has a run-time shape, which the checker calls DynTensor.
  const dynamic = result.replace(/\bTensor\[double, shape\]/g, 'DynTensor[double]');
  if (dynamic !== result && !/\bshape\b/.test(dynamic)) return dynamic;
  return unresolved(result) ? '' : result;
}

// The axes of a transpose written as a tuple of numbers, such as (1, 0, 2), or null when they are not literal.
function transposeAxes(argument) {
  const shape = shapeText(argument);
  if (!shape) return null;
  return shape.slice(1, -1).split(',').map(part => part.trim()).filter(Boolean).map(Number);
}

// `transpose()` reverses every axis, as NumPy's .T does, and `transpose((1, 0, 2))` permutes them.
// Dynamic shapes stay DynTensor, and an invalid permutation has no type here.
function transposeResult(receiver, args) {
  if (baseName(receiver) === 'DynTensor') return 'DynTensor[double]';
  const dims = tensorDimensions(receiver);
  if (!dims) return '';
  const order = args.length === 0 ? dims.map((_, index) => dims.length - 1 - index) : transposeAxes(args[0]);
  if (!order || order.length !== dims.length || new Set(order).size !== dims.length) return '';
  if (order.some(index => !Number.isInteger(index) || index < 0 || index >= dims.length)) return '';
  const shape = shapeFrom(order.map(index => dims[index]));
  return shape ? `Tensor[double, ${shape}]` : '';
}

function tensorType(dimensions) {
  if (dimensions === null) return 'DynTensor[double]';
  return `Tensor[double, (${dimensions.join(', ')}${dimensions.length === 1 ? ',' : ''})]`;
}

function literalDimension(value) {
  const text = value.trim().replace(/_/g, '');
  if (!/^(?:0[xX][0-9a-fA-F]+|[0-9]+)$/.test(text)) return null;
  try { return BigInt(text); } catch (_) { return null; }
}

function tensorIndexResult(receiver, written) {
  const dimensions = tensorDimensions(receiver);
  const indices = splitTopLevel(written).map(part => part.trim()).filter(Boolean);
  if (dimensions && indices.length !== dimensions.length) return '';
  const output = [];
  let dynamic = false;
  let sliced = false;
  for (let i = 0; i < indices.length; i += 1) {
    if (!indices[i].includes(':')) continue;
    sliced = true;
    const bounds = indices[i].split(':');
    if (bounds.length !== 2) return '';
    const [lo, hi] = bounds.map(bound => bound.trim());
    if (!lo && !hi && dimensions) { output.push(dimensions[i]); continue; }
    const low = lo ? literalDimension(lo) : 0n;
    const high = hi ? literalDimension(hi) : dimensions ? literalDimension(dimensions[i]) : null;
    if (low === null || high === null) dynamic = true;
    else if (high < low) return '';
    else output.push(String(high - low));
  }
  return sliced ? tensorType(dynamic ? null : output) : 'double';
}

// Preserve names until the builtin's parameter order is known.
function orderedArguments(raw, labels) {
  const result = [];
  let positional = 0;
  for (const argument of raw) {
    const named = /^([A-Za-z_]\w*)\s*=(?![=>])\s*([\s\S]*)$/.exec(argument) || /^(axis)\s*:\s*([\s\S]*)$/.exec(argument);
    const index = named ? labels.indexOf(named[1]) : positional++;
    if (index < 0 || index >= labels.length || result[index] !== undefined) return null;
    result[index] = named ? named[2] : argument;
  }
  return result;
}

function conversionResult(name, raw, model, scope, depth) {
  if (name === 'Tensor') {
    const args = orderedArguments(raw, raw.length === 2 ? ['values', 'shape'] : ['values']);
    if (!args || args[0] === undefined) return '';
    const source = infer(args[0], model, scope, depth + 1);
    const literal = args[0].trim();
    const list = literal.startsWith('[') && literal.endsWith(']') && balanced(literal.slice(1, -1));
    const count = list ? splitTopLevel(literal.slice(1, -1)).length : null;
    // A direct list of integer-literal expressions adopts double element by element,
    // exactly as `Tensor([0, 0])` and `Tensor([1 + 1, 2])` check. An Int variable,
    // an Array[Int] value, or an inexact literal does not.
    const items = list ? splitTopLevel(literal.slice(1, -1)).map(item => item.trim()).filter(Boolean) : [];
    const adoptable = items.length > 0 && items.every(item =>
      infer(item, model, scope, depth + 1) === 'Int' && integerLiteralExpression(item));
    if (
      source !== 'List[double]' &&
      source !== 'Array[double]' &&
      !(list && count === 0) &&
      !adoptable
    ) return '';
    if (args.length === 1) return count === null ? 'DynTensor[double]' : tensorType([String(count)]);
    const shape = shapeText(args[1]);
    if (!shape) return 'DynTensor[double]';
    const dimensions = shape.slice(1, -1).split(',').map(d => d.trim()).filter(Boolean);
    if (count !== null && dimensions.reduce((n, d) => n * BigInt(d.replace(/_/g, '')), 1n) !== BigInt(count)) return '';
    return `Tensor[double, ${shape}]`;
  }
  if (raw.length !== 1) return null;
  const args = orderedArguments(raw, [name === 'Array' ? 'values' : 'value']);
  if (!args || args[0] === undefined) return '';
  const source = infer(args[0], model, scope, depth + 1);
  if (name === 'double') return ['Int', 'Nat', 'double'].includes(source) ? 'double' : '';
  if (name === 'String') return 'String';
  if (name === 'Array') {
    const item = elementType(source);
    if (item) return `Array[${item}]`;
    return source ? methodResult(source, 'toArray', [], model, scope, depth + 1) : '';
  }
  return null;
}

function tensorFactoryResult(name, raw, model, scope, depth) {
  const labels = ['filled', 'generate'].includes(name) ? ['shape', name === 'filled' ? 'value' : 'factory']
    : ['onesLike', 'zerosLike', 'fromArray'].includes(name) ? ['source'] : ['shape'];
  const args = orderedArguments(raw, labels);
  if (!args || args.length !== labels.length || labels.some((_, index) => args[index] === undefined)) return '';
  if (name === 'fromArray') return 'DynTensor[double]';
  if (name === 'onesLike' || name === 'zerosLike') {
    const source = infer(args[0], model, scope, depth + 1);
    return isTensorType(source) ? source : '';
  }
  if (!['zeros', 'ones', 'filled', 'generate'].includes(name)) return '';
  const shape = shapeText(args[0]);
  return shape ? `Tensor[double, ${shape}]` : 'DynTensor[double]';
}

function tensorMethodResult(receiver, name, raw, model, scope, depth) {
  if (['text', 'debug'].includes(name)) return raw.length ? '' : 'String';
  if (['rank', 'count', 'shape', 'copy', 'norm'].includes(name)) {
    if (raw.length) return '';
    return name === 'copy' ? receiver : name === 'shape' ? 'Array[Int]' : name === 'norm' ? 'double' : 'Int';
  }
  if (['sum', 'mean', 'min', 'max'].includes(name)) {
    if (!raw.length) return 'double';
    const args = orderedArguments(raw, ['axis']);
    if (!args || args.length !== 1) return '';
    const dimensions = tensorDimensions(receiver);
    const axisText = args[0].trim().replace(/_/g, '');
    const axis = /^-?(?:0[xX][0-9a-fA-F]+|[0-9]+)$/.test(axisText) ? Number(axisText) : null;
    if (dimensions && axis !== null && (!Number.isSafeInteger(axis) || axis < 0 || axis >= dimensions.length)) return '';
    if (!dimensions) return 'DynTensor[double]';
    if (dimensions.length === 1) return 'double';
    return axis === null ? 'DynTensor[double]' : tensorType(dimensions.filter((_, index) => index !== axis));
  }
  if (name === 'transpose') {
    const args = argumentsOf(raw.join(','));
    if (args.length === 1 && infer(args[0], model, scope, depth + 1) === 'Array[Int]') return 'DynTensor[double]';
    return transposeResult(receiver, args);
  }
  if (name === 'checkShape') {
    if (raw.some(argument => NAMED_ARGUMENT.test(argument))) return '';
    const shape = shapeFrom(raw);
    return (shape ? `Tensor[double, ${shape}]` : 'DynTensor[double]') + ' or Error';
  }
  if (['broadcastTo', 'reshape'].includes(name)) {
    const args = orderedArguments(raw, ['shape']);
    if (!args || args.length !== 1) return '';
    // `reshape` settles one -1 dimension from the element count, as the checker does.
    const dimensions = signedDimensions(args[0]);
    if (dimensions) {
      const missing = dimensions.filter(dimension => dimension === -1n).length;
      if (dimensions.some(dimension => dimension < -1n) || missing > 1) return '';
      // Nothing fixes a broadcast target, and the compiler refuses a -1 there.
      if (name === 'broadcastTo' && missing) return '';
      if (name === 'reshape' && missing) {
        const source = tensorDimensions(receiver);
        const literals = source && source.map(literalDimension);
        if (!literals || literals.some(dimension => dimension === null)) return 'DynTensor[double]';
        const count = literals.reduce((total, dimension) => total * dimension, 1n);
        const others = dimensions
          .filter(dimension => dimension !== -1n)
          .reduce((total, dimension) => (total === null ? null : total * dimension), 1n);
        if (others === null || others === 0n || count % others !== 0n) return '';
        const settled = dimensions.map(dimension => (dimension === -1n ? count / others : dimension).toString());
        return `Tensor[double, (${settled.join(', ')})]`;
      }
    }
    const shape = shapeText(args[0]);
    if (!shape) return 'DynTensor[double]';
    const target = shape === '()' ? [] : shape.slice(1, -1).split(',').map(p => p.trim()).filter(Boolean);
    const source = tensorDimensions(receiver);
    if (source) {
      if (name === 'broadcastTo' && (source.length > target.length || source.slice().reverse().some((d, i) => d !== '1' && d !== target[target.length - 1 - i]))) return '';
      const count = dims => dims.some(d => literalDimension(d) === 0n) ? 0n : dims.reduce((total, d) => total === null || literalDimension(d) === null ? null : total * literalDimension(d), 1n);
      if (name === 'reshape' && count(source) !== null && count(source) !== count(target)) return '';
    }
    return `Tensor[double, ${shape}]`;
  }
  if (name === 'map') {
    const args = orderedArguments(raw, ['transform']);
    if (!args || args.length !== 1) return '';
    const lambda = parseLambda(args[0]);
    if (lambda) {
      const inner = lambdaScope(lambda, 'double', scope);
      const result = infer(lambda.body, model, inner, depth + 1);
      // The checker lets an exact integer literal expression adopt double here,
      // so `map(x => 1)` and `map(x => 1 + 1)` keep the tensor type.
      const literalDouble = result === 'Int' && exactDoubleLiteralExpression(lambda.body);
      if (result && result !== 'double' && !literalDouble) return '';
    }
    return receiver;
  }
  if (['add', 'subtract', 'multiply', 'divide', 'rightAdd', 'rightSubtract', 'rightMultiply'].includes(name)) {
    const args = orderedArguments(raw, [name.startsWith('right') ? 'left' : 'other']);
    if (!args || args.length !== 1) return '';
    const other = infer(args[0], model, scope, depth + 1);
    if (name.startsWith('right') && other !== 'double') return '';
    const result = tensorOperator(name === 'divide' ? '/' : name.toLowerCase().includes('multiply') ? '*' : name.toLowerCase().includes('subtract') ? '-' : '+', receiver, other);
    return result ? receiver : '';
  }
  if (['square', 'sqrt', 'exp', 'log', 'abs', 'tanh', 'sigmoid'].includes(name)) {
    return raw.length ? '' : receiver;
  }
  if (name === 'clamp') {
    const args = orderedArguments(raw, ['lo', 'hi']);
    if (!args || args.length !== 2) return '';
    const types = args.map(argument => infer(argument, model, scope, depth + 1));
    return types.every(type => type === 'double' || type === 'Int') ? receiver : '';
  }
  if (name === 'argmax' || name === 'argmin') return raw.length ? '' : 'Int';
  if (name === 'toArray') return raw.length ? '' : 'Array[double]';
  if (name === 'toList') return raw.length ? '' : 'List[double]';
  if (name === 'concat') {
    const args = orderedArguments(raw, ['other', 'axis']);
    if (!args || args[0] === undefined) return '';
    if (!isTensorType(infer(args[0], model, scope, depth + 1))) return '';
    let axis = 0;
    if (args[1] !== undefined) {
      const written = args[1].trim().replace(/_/g, '');
      if (!/^-?(?:0[xX][0-9a-fA-F]+|[0-9]+)$/.test(written)) return 'DynTensor[double]';
      axis = Number(written);
    }
    const source = tensorDimensions(receiver);
    const target = tensorDimensions(infer(args[0], model, scope, depth + 1));
    if (!source || !target) return 'DynTensor[double]';
    if (source.length !== target.length) return '';
    if (!Number.isSafeInteger(axis) || axis < 0 || axis >= source.length) return '';
    if (source.some((dimension, index) => index !== axis && dimension !== target[index])) return '';
    const dimensions = source.slice();
    const left = literalDimension(dimensions[axis]);
    const right = literalDimension(target[axis]);
    dimensions[axis] = left === null || right === null ? null : String(left + right);
    return dimensions.some(dimension => dimension === null) ? 'DynTensor[double]' : tensorType(dimensions);
  }
  return null;
}

function methodResult(receiver, name, args, model, scope, depth, raw = args) {
  if (errorUnion(receiver)) return '';
  if (receiver.startsWith('LU[') && name === 'solve') {
    const actual = orderedArguments(raw, ['b']);
    return actual?.length === 1 && isTensorType(infer(actual[0], model, scope, depth + 1)) ? infer(actual[0], model, scope, depth + 1) : '';
  }
  const base = baseName(receiver);
  // Series.iloc is the one overloaded kesdas method whose result differs by argument:
  // a position makes a Scalar, and a List[Int] makes a Series.
  if (base === 'Series' && name === 'iloc' && args.length === 1) {
    const argument = infer(args[0], model, scope, depth + 1);
    return baseName(argument) === 'List' ? 'Series' : argument ? 'Scalar' : '';
  }
  if (model.classes.some(item => item.name === base)) {
    const fn = chooseOverload(kestrel.memberFunctions(model, receiver).filter(item => item.name === name && !item.static), args, model, scope, depth, parameter => parameter.type);
    if (fn) {
      const bindings = bindArguments({ parameters: fn.parameters.map(parameter => parameter.label) }, {}, args, model, scope, depth);
      return substitute(inferredResult(fn, model, depth), bindings);
    }
  }
  // `n.half()` from an extend block, whose function takes the receiver first.
  // A subclass has the methods that a block adds to its parent.
  for (const owner of typeChain(receiver, model)) {
    const added = chooseOverload(
      model.functions.filter(item => item.extension === owner && item.name === name && !item.static),
      ['', ...args], model, scope, depth, parameter => parameter.type
    );
    const held = added && added.parameters[0] && matchReceiver(owner === base ? receiver : owner, added.parameters[0].type);
    if (!held) continue;
    const parameters = added.parameters.slice(1).map(parameter => parameter.label);
    const bindings = bindArguments({ parameters }, held, args, model, scope, depth);
    return substitute(inferredResult(added, model, depth), bindings);
  }
  if (isTensorType(receiver)) {
    const result = tensorMethodResult(receiver, name, raw, model, scope, depth);
    if (result !== null) return result;
  }
  let candidates = builtins.methods().filter(item => item.name === name && matchReceiver(receiver, item.receiver));
  if (candidates.length === 0) {
    for (const owner of typeChain(receiver, model).slice(1)) {
      candidates = builtins.methods().filter(item => item.name === name && matchReceiver(owner, item.receiver));
      if (candidates.length > 0) break;
    }
  }
  // A no-argument overload and a one-argument overload of the same name can return
  // different types, as DataFrame.dropNa() and dropNa(subset) do. Prefer the arity
  // the call actually uses; default parameters make the fallback necessary.
  const exact = candidates.filter(entry => (entry.parameters || []).length === args.length);
  let tried = false;
  for (const entry of exact.length > 0 ? exact : candidates) {
    const actual = matchReceiver(receiver, entry.receiver)
      ? receiver
      : typeChain(receiver, model).slice(1).find(owner => matchReceiver(owner, entry.receiver));
    if (!actual) continue;
    const values = matchReceiver(actual, entry.receiver);
    // The first overload may not depend on the argument, so only a later one must.
    const open = unresolved(substitute(resultOf(entry), values));
    if (tried && !open) return '';
    tried = true;
    const result = finish(entry, bindArguments(entry, values, args, model, scope, depth));
    if (result || !open) return result;
    // `flatMap` reads a List or an Option. An argument that does not fit the one may fit the other.
  }
  const list = tried || name === 'items' ? '' : listView(receiver, model);
  return list ? methodResult(list, name, args, model, scope, depth, raw) : '';
}

// The traits of a type parameter `M` travel with the names in scope as `[M]`, which no
// name can be.
function addBounds(scope, fn) {
  for (const [parameter, traits] of Object.entries(fn.typeBounds || {})) scope.set(`[${parameter}]`, traits);
}

// The functions called `name` that the traits of a class, or of a type parameter, declare.
function traitFunctions(type, name, model, scope) {
  const waiting = [...(scope?.get(`[${type}]`) || []), ...kestrel.classChain(model, type).flatMap(owner => traitsOf(owner, model))];
  const seen = new Set();
  const found = [];
  while (waiting.length > 0) {
    const trait = waiting.shift();
    if (seen.has(trait)) continue;
    seen.add(trait);
    found.push(...model.functions.filter(item => item.owner === trait && item.name === name));
    waiting.push(...traitsOf(trait, model));
  }
  return found;
}

function traitsOf(owner, model) {
  return (model.classesByName.get(owner)?.traits || []).map(trait => /^[\w.]*/.exec(trait)[0]);
}

const OPERATOR_METHODS = { '+': 'add', '-': 'subtract', '*': 'multiply', '/': 'divide', '**': 'power' };

// The result of a method that an operator calls, for a class of this project or a type
// parameter. `Self` in a trait is the type itself.
function operatorMethod(method, type, args, model, scope, depth) {
  if (!model.classesByName.has(type) && !scope?.has(`[${type}]`)) return '';
  const own = kestrel.classChain(model, type).flatMap(owner => model.functions.filter(item => item.owner === owner && item.name === method));
  const candidates = [...own, ...traitFunctions(type, method, model, scope)].filter(item => !item.static);
  const fn = chooseOverload(candidates, args, model, scope, depth, parameter => parameter.type.replace(/\bSelf\b/g, type));
  return fn ? inferredResult(fn, model, depth).replace(/\bSelf\b/g, type) : '';
}

function staticResult(typeName, name, args, model, scope, depth, qualified = typeName) {
  for (const owner of kestrel.classChain(model, typeName)) {
    const fn = model.functions.find(item => item.owner === owner && item.name === name && item.static);
    if (fn) return inferredResult(fn, model, depth);
  }
  const added = model.functions.find(item => item.extension === typeName && item.name === name && item.static);
  if (added) return inferredResult(added, model, depth);
  const declared = traitFunctions(typeName, name, model, scope).find(item => item.static);
  if (declared) return inferredResult(declared, model, depth).replace(/\bSelf\b/g, typeName);
  for (const entry of builtins.entries.filter(item => item.static === typeName && item.name === name && builtins.staticAvailable(item, model, qualified))) {
    const result = finish(entry, bindArguments(entry, {}, args, model, scope, depth));
    if (result) return result;
  }
  return '';
}

// A generic class's constructor has the class's type arguments, read from the arguments:
// `Node(3, None, None)` for `class Node[T]` is `Node[Int]`. An argument that does not fix a
// type argument leaves the bare name, rather than a guess.
function constructedType(declared, model, args, scope, depth) {
  const names = declared.typeParameters || [];
  if (names.length === 0) return declared.name;
  const constructor = model.constructors.find(item => item.owner === declared.name);
  const entry = {
    parameters: (constructor ? constructor.parameters : []).map(parameter => `${parameter.name} : ${parameter.type}`)
  };
  const bindings = bindArguments(entry, {}, args, model, scope, depth);
  const values = names.map(name => bindings[name]);
  if (values.some(value => !value || unresolved(value))) return declared.name;
  return `${declared.name}[${values.join(', ')}]`;
}

// Whether a declared parameter can receive an argument of `actual`. This is a
// conservative match for choosing one overload: generic names and unknown
// argument types fit, and the only numeric adaptation is Int -> double/BigInt.
function parameterAccepts(declared, actual, model) {
  const wanted = (declared || '').replace(/\s*=[\s\S]*$/, '').trim();
  if (!wanted || !actual) return true;
  const base = baseName(wanted);
  const found = baseName(actual);
  if (!base || !found) return true;
  if (base === found) return true;
  if (/^[A-Z]$/.test(base) || base === 'T' || base === 'shape') return true;
  if (base === 'double' && (found === 'Int' || found === 'Nat')) return true;
  if (base === 'BigInt' && (found === 'Int' || found === 'Nat')) return true;
  if (base === 'Iterable' && ITERABLE_TYPES.includes(found)) return true;
  if (base === 'DynTensor' && found === 'Tensor') return true;
  if (base === 'Text' && model && ['String', 'Int', 'double', 'Bool', 'List', 'Map', 'Set', 'Option'].includes(found)) return true;
  return false;
}

// Among functions whose parameter count fits, prefer the one whose parameter
// types match the arguments: `sqrt(tensor)` must not take the double overload.
function chooseOverload(candidates, args, model, scope, depth, parameterOf) {
  const labelOf = parameter => typeof parameter === 'string' ? parameter : parameter.label || parameter.type || '';
  const declaredOf = parameter => typeof parameter === 'string' ? entryParameters([parameter])[0].type : parameterOf(parameter);
  const fitting = candidates.filter(candidate => {
    const parameters = candidate.parameters || [];
    const required = parameters.filter(parameter => !/=\s*[^,]*$/.test(labelOf(parameter))).length;
    return args.length >= required && args.length <= parameters.length;
  });
  if (fitting.length <= 1) return fitting[0] || candidates[0] || null;
  const actuals = args.map(argument => infer(argument, model, scope, depth + 1));
  const typed = fitting.find(candidate => (candidate.parameters || []).every((parameter, index) => {
    if (index >= actuals.length) return true;
    return parameterAccepts(declaredOf(parameter), actuals[index], model);
  }));
  return typed || fitting[0];
}

function callResult(name, args, model, scope, depth) {
  const fn = chooseOverload(
    model.functions.filter(item => item.name === name && !item.owner),
    args, model, scope, depth,
    parameter => parameter.type
  );
  if (fn) {
    const result = genericResult(fn, args, model, scope, depth);
    return fn.async && result ? `Task[${result}]` : result;
  }
  const declared = model.classes.find(type => type.name === name);
  if (declared) return constructedType(declared, model, args, scope, depth);
  const candidate = chooseOverload(
    builtins.named(name).filter(item => !item.receiver && !item.static && !item.type && builtins.available(item, model)),
    args, model, scope, depth,
    parameter => parameter.type
  );
  if (!candidate) {
    // A standard library record without type arguments, such as http.Response.
    const record = builtins.named(name).find(item => item.type && item.fields && builtins.available(item, model));
    return record && !record.signature.includes('[') ? name : '';
  }
  const result = finish(candidate, bindArguments(candidate, {}, args, model, scope, depth));
  if (result) return result;
  // If the matching overload cannot fix its generics, try the other entries in
  // order; an unknown signature still yields no type rather than a wrong one.
  for (const entry of builtins.named(name).filter(item => !item.receiver && !item.static && !item.type && builtins.available(item, model))) {
    if (entry === candidate) continue;
    const fallback = finish(entry, bindArguments(entry, {}, args, model, scope, depth));
    if (fallback) return fallback;
  }
  return '';
}

// The result of a call with the function's type parameters replaced by what the arguments
// give them. A parameter that no argument settles leaves the result unknown.
function genericResult(fn, args, model, scope, depth) {
  const result = inferredResult(fn, model, depth);
  const names = (fn.typeParameters || []).filter(name => new RegExp(`\\b${name}\\b`).test(result));
  if (names.length === 0) return result;
  const found = {};
  (fn.parameters || []).forEach((parameter, index) => {
    const type = parameter.type || '';
    if (args[index] === undefined || !names.some(name => new RegExp(`\\b${name}\\b`).test(type)) || /->/.test(type)) return;
    const actual = infer(args[index], model, scope, depth + 1);
    if (!actual) return;
    const parts = names.includes(type) ? { [type]: actual } : receiverBindings(actual, type) || {};
    for (const [name, value] of Object.entries(parts)) if (names.includes(name) && !(name in found)) found[name] = value;
  });
  return names.every(name => name in found) ? result.replace(/\b\w+\b/g, word => found[word] || word) : '';
}

// `Stack[String]()` and `Queue[Int]()` name their type arguments, so the type is known without a binding.
function explicitConstructorResult(callee, model) {
  const match = /^([A-Z][A-Za-z0-9_]*)\s*\[([\s\S]+)\]$/.exec(callee);
  if (!match) return '';
  const name = match[1];
  const declared = model.classes.find(type => type.name === name);
  const builtin = builtins.named(name).some(item => !item.receiver && !item.static && item.signature.startsWith(`${name}[`))
    || builtins.methods().some(item => item.receiver.startsWith(`${name}[`));
  if (!declared && !builtin) return '';
  return `${name}[${splitTopLevel(match[2]).map(part => part.trim()).join(', ')}]`;
}

function fieldResult(receiver, name, model) {
  if (errorUnion(receiver)) return '';
  if (name === 'T' && isTensorType(receiver)) return transposeResult(receiver, []);
  const kesdasField = kesdas.fieldTypes.get(`${baseName(receiver)}.${name}`);
  if (kesdasField) return kesdasField;
  const mlField = ml.fieldTypes.get(`${baseName(receiver)}.${name}`);
  if (mlField) return mlField;
  const kesnetField = kesnet.fieldTypes.get(`${baseName(receiver)}.${name}`)
    || kesnetOptim.fieldTypes.get(`${baseName(receiver)}.${name}`)
    || kesnetData.fieldTypes.get(`${baseName(receiver)}.${name}`);
  if (kesnetField) return kesnetField;
  if (baseName(receiver) === 'Complex' && (name === 're' || name === 'im')) return 'double';
  const distribution = distributions.byName.get(baseName(receiver));
  if (distribution) {
    const parameter = distribution.params.find(([parameter]) => parameter === name);
    if (parameter) return parameter[1];
  }
  const numericalField = numerical.fieldResult(receiver, name, splitTopLevel);
  if (numericalField !== null) return numericalField;
  if (!model.classes.some(item => item.name === baseName(receiver))) {
    const record = builtins.named(baseName(receiver)).find(entry => entry.type && entry.fields);
    const field = record && record.fields.find(item => item.name === name);
    if (field) {
      const names = typeArguments(record.signature.replace(/^record\s+/, ''));
      const values = typeArguments(receiver);
      return field.type.replace(/\b[A-Z]\w*\b/g, word => (names.includes(word) ? values[names.indexOf(word)] || word : word));
    }
  }
  for (const view of kestrel.typeViews(model, receiver)) {
    const field = view.declaration.fields.find(item => item.name === name);
    if (field) return field.type.replace(/\b[A-Za-z_]\w*\b/g, word => view.bindings[word] || word);
  }
  for (const owner of typeChain(receiver, model)) {
    const info = model.classes.find(item => item.name === owner);
    const field = info && info.fields.find(item => item.name === name);
    if (field) return field.type;
    const metadataField = kesnet.fieldTypes.get(`${owner}.${name}`)
      || kesnetOptim.fieldTypes.get(`${owner}.${name}`)
      || kesnetData.fieldTypes.get(`${owner}.${name}`);
    if (metadataField) return metadataField;
  }
  return '';
}

// Postfix forms read the value left to right: `a[i]`, `a.name`, `a.name(...)` and `f(...)`.
// Returns null when the value has none of these shapes.
function numericalResult(module, name, raw, model, scope, depth) {
  return numerical.result(module, name, raw, {
    ordered: orderedArguments, infer: expression => infer(expression, model, scope, depth + 1),
    dimensions: tensorDimensions, tensor: tensorType, isTensor: isTensorType
  });
}

function distributionSampleResult(receiverText, raw, model, scope, depth) {
  const match = /^(?:[A-Za-z_]\w*\.)?([A-Z][A-Za-z0-9_]*)$/.exec(receiverText);
  if (!match || (scope && scope.has(receiverText))) return null;
  const distribution = distributions.byName.get(match[1]);
  if (!distribution) return null;
  let shape = null;
  const positional = [];
  for (const argument of raw) {
    const named = /^([A-Za-z_]\w*)\s*=(?!=)\s*([\s\S]+)$/.exec(argument);
    if (named) {
      if (named[1] === 'shape') shape = named[2].trim();
      continue;
    }
    positional.push(argument);
  }
  let offset = 0;
  if (positional.length) {
    const first = infer(positional[0], model, scope, depth + 1);
    if (first && baseName(first) === 'Rng') offset = 1;
  }
  if (shape === null && positional.length > offset + distribution.params.length) {
    shape = positional[offset + distribution.params.length];
  }
  if (shape === null) return distribution.discrete ? 'Int' : 'double';
  const literal = literalDimension(shape);
  if (literal !== null) return tensorType([literal]);
  const dimensions = shape.startsWith('(') && shape.endsWith(')')
    ? splitTopLevel(shape.slice(1, -1)).map(part => literalDimension(part))
    : null;
  if (dimensions && dimensions.every(value => value !== null)) return tensorType(dimensions);
  return 'DynTensor[double]';
}

// The value written in one call argument, without a `name =` prefix.
function argumentValue(text) {
  const named = /^([A-Za-z_][A-Za-z0-9_]*)\s*=(?![=>])\s*([\s\S]*)$/.exec(text.trim());
  return (named ? named[2] : text).trim();
}

// Parameters of a builtin entry, such as `value : T`, split into name and type.
function entryParameters(parameters) {
  return (parameters || []).map(text => {
    const label = text.trim();
    const colon = label.indexOf(':');
    if (colon < 0) return { name: '', type: label, label };
    return {
      name: label.slice(0, colon).trim(),
      type: label.slice(colon + 1).replace(/\s*=\s*[\s\S]*$/, '').trim(),
      label
    };
  });
}

function chooseCallEntry(entries, supplied) {
  const exact = entries.filter(entry => (entry.parameters || []).length === supplied);
  return (exact.length === 1 ? exact[0] : null) || (entries.length === 1 ? entries[0] : null);
}

// The declared parameter list of the callable behind `callee`, for a partial call.
// Returns null when the callable is not a function, method, static or constructor
// whose signature the editor can read.
function callSignature(callee, raw, model, scope, depth) {
  const supplied = raw.length;
  const dot = lastMemberDot(callee);
  if (dot < 0) {
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(callee) || (scope && scope.has(callee))) return null;
    const fn = model.functions.find(item => item.name === callee && !item.owner);
    if (fn) return { name: callee, params: fn.parameters || [], result: inferredResult(fn, model, depth) };
    const constructor = model.constructors.find(item => item.name === callee);
    if (constructor) return { name: callee, params: constructor.parameters || [], result: callee };
    const entry = chooseCallEntry(
      builtins.named(callee).filter(item => !item.receiver && !item.static && builtins.available(item, model)),
      supplied
    );
    if (entry) return { name: callee, params: entryParameters(entry.parameters), result: resultOf(entry), entry };
    return null;
  }
  const receiverText = callee.slice(0, dot).trim();
  const name = callee.slice(dot + 1).trim();
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return null;
  const module = builtins.moduleForReceiver(model, receiverText);
  if (module) {
    const entry = chooseCallEntry(
      builtins.named(name).filter(item => item.module === module && !item.receiver),
      supplied
    );
    if (entry) return { name, params: entryParameters(entry.parameters), result: resultOf(entry), entry };
    return null;
  }
  if (/^[A-Z][A-Za-z0-9_]*$/.test(receiverText) && !(scope && scope.has(receiverText))) {
    const entry = chooseCallEntry(
      builtins.named(name).filter(item => item.static === receiverText),
      supplied
    );
    if (entry) return { name, params: entryParameters(entry.parameters), result: resultOf(entry), entry };
    const fn = model.functions.find(item => item.owner === receiverText && item.name === name);
    if (fn) return { name, params: fn.parameters || [], result: inferredResult(fn, model, depth) };
    return null;
  }
  const receiver = infer(receiverText, model, scope, depth + 1);
  if (!receiver || errorUnion(receiver)) return null;
  const base = baseName(receiver);
  const fn = model.functions.find(item => item.owner === base && item.name === name);
  if (fn) return { name, params: fn.parameters || [], result: inferredResult(fn, model, depth) };
  const entry = chooseCallEntry(
    builtins.methods().filter(item => item.name === name && matchReceiver(receiver, item.receiver)),
    supplied
  );
  if (entry) return { name, params: entryParameters(entry.parameters), result: resultOf(entry), entry };
  const list = listView(receiver, model);
  const shared = list && chooseCallEntry(
    builtins.methods().filter(item => item.name === name && matchReceiver(list, item.receiver)),
    supplied
  );
  if (shared) return { name, params: entryParameters(shared.parameters), result: resultOf(shared), entry: shared };
  return null;
}

// A call with `_` leaves a function waiting for its open slots, not the call's
// result: `add(1.0, _)` is `(b : double) -> double`. An unknown signature gives
// an empty type rather than a wrong result type.
function partialCallResult(callee, raw, model, scope, depth) {
  // The checker treats `double`, `Tensor`, `Array` and `String` as conversion
  // syntax, not as callables that can leave a slot open; do not invent a type
  // for a call the compiler refuses.
  if (/^(?:Tensor|Array|double|String)$/.test(callee) && !(scope && scope.has(callee))) return '';
  const signature = callSignature(callee, raw, model, scope, depth);
  if (!signature) return '';
  // Tensor calls are checked by a dedicated path that does not accept open
  // slots, so the editor must not claim a partial the compiler rejects.
  if (signature.entry
    && (signature.entry.static === 'Tensor'
      || /^(?:Dyn)?Tensor\b/.test(signature.entry.receiver || ''))) return '';
  const supplied = new Map();
  let position = 0;
  for (const argument of raw) {
    const named = /^([A-Za-z_][A-Za-z0-9_]*)\s*=(?![=>])\s*([\s\S]*)$/.exec(argument.trim());
    if (named) {
      const index = signature.params.findIndex(parameter => parameter.name === named[1]);
      if (index >= 0) supplied.set(index, named[2].trim());
    } else {
      while (supplied.has(position)) position += 1;
      if (position < signature.params.length) supplied.set(position, argument.trim());
      position += 1;
    }
  }
  const holes = [];
  signature.params.forEach((_, index) => {
    if (supplied.get(index) === '_') holes.push(index);
  });
  if (holes.length === 0) return null;
  const ordered = signature.params.map((_, index) => supplied.get(index));
  const bindings = bindArguments({ parameters: signature.params.map(parameter => parameter.label) }, {}, ordered, model, scope, depth);
  const remaining = [];
  for (const index of holes) {
    const type = substitute(signature.params[index].type, bindings);
    if (!type || unresolved(type)) return '';
    remaining.push(signature.params[index].name ? `${signature.params[index].name} : ${type}` : type);
  }
  const result = substitute(signature.result, bindings).replace(/\s+with\s+Effects\b.*$/, '').trim();
  if (!result || unresolved(result)) return '';
  return `(${remaining.join(', ')}) -> ${result}`;
}

function postfixResult(value, model, scope, depth) {
  if (value.endsWith(']')) {
    const open = openerOf(value, value.length - 1);
    if (open <= 0) return null;
    const receiver = infer(value.slice(0, open), model, scope, depth + 1);
    if (receiver === 'Variable') return 'Variable';
    if (isTensorType(receiver)) return tensorIndexResult(receiver, value.slice(open + 1, -1));
    if (baseName(receiver) === 'String') return 'String';
    // `xs[a:b]` is a part of the same kind; a slice of an Array is refused.
    if (topLevel(value.slice(open + 1, -1), ':') >= 0) return ['List', 'Bytes'].includes(baseName(receiver)) ? receiver : '';
    if (receiver.startsWith('(') && receiver.endsWith(')') && balanced(receiver.slice(1, -1))) {
      const index = literalDimension(value.slice(open + 1, -1));
      const parts = splitTopLevel(receiver.slice(1, -1)).map(part => part.trim());
      return index === null ? '' : parts[Number(index)] || '';
    }
    return ['Array', 'List'].includes(baseName(receiver)) ? typeArguments(receiver)[0] || '' : '';
  }
  if (value.endsWith(')')) {
    const open = openerOf(value, value.length - 1);
    if (open < 0) return null;
    const callee = value.slice(0, open).trim();
    const raw = splitTopLevel(value.slice(open + 1, -1)).map(part => part.trim()).filter(Boolean);
    const args = argumentsOf(value.slice(open + 1, -1));
    if (raw.some(argument => argumentValue(argument) === '_')) {
      return partialCallResult(callee, raw, model, scope, depth);
    }
    const dot = lastMemberDot(callee);
    if (dot >= 0) {
      const receiverText = callee.slice(0, dot).trim();
      const name = callee.slice(dot + 1).trim();
      if (!/^[A-Za-z_]\w*$/.test(name)) return '';
      if (name === 'sample') {
        const probability = distributionSampleResult(receiverText, raw, model, scope, depth);
        if (probability !== null) return probability;
      }
      const module = builtins.moduleForReceiver(model, receiverText);
      if (module && !(scope && scope.has(receiverText))) {
        const result = numericalResult(module, name, raw, model, scope, depth);
        if (result !== null) return result;
        if (module === 'std.complex' && name === 'Complex') return 'Complex';
        // A namespace import exposes constructors and functions: kesdas.DataFrame(...)
        // and kesdas.readCsv(...), without listing the names in the import.
        const typeEntry = builtins.named(name).find(entry => entry.type && entry.module === module);
        const constructor = builtins.named(name).find(entry => entry.named && entry.module === module);
        if (typeEntry && constructor) return name;
        const functionEntry = chooseOverload(
          builtins.named(name).filter(entry => !entry.receiver && !entry.static && entry.module === module && entry.signature.includes('(')),
          args, model, scope, depth,
          parameter => parameter.type
        );
        if (functionEntry) {
          const qualifiedResult = finish(functionEntry, bindArguments(functionEntry, {}, args, model, scope, depth));
          if (qualifiedResult) return qualifiedResult;
        }
      }
      const qualifiedClass = receiverText.split('.');
      if (qualifiedClass.length === 2) {
        const ownerModule = builtins.moduleForReceiver(model, qualifiedClass[0]);
        const owner = qualifiedClass[1];
        if (ownerModule) {
          const member = builtins.named(name).find(entry => entry.static === owner && entry.module === ownerModule);
          if (member) {
            const qualifiedResult = finish(member, bindArguments(member, {}, args, model, scope, depth));
            if (qualifiedResult) return qualifiedResult;
          }
          return staticResult(owner, name, args, model, scope, depth, receiverText);
        }
      }
      if (receiverText === 'Tensor' && !(scope && scope.has(receiverText))) return tensorFactoryResult(name, raw, model, scope, depth);
      const enumcase = model.classes.find(type => type.name === receiverText && type.kind === 'enum'
        && type.cases.some(variant => variant.name === name));
      if (enumcase && !(scope && scope.has(receiverText))) return enumcase.name;
      const staticField = !(scope && scope.has(receiverText))
        && model.classes.find(type => type.name === receiverText)
          ?.fields.find(field => field.static && field.name === name);
      if (staticField) return staticField.type;
      if (/^[A-Z][A-Za-z0-9_]*$/.test(receiverText) && !(scope && scope.has(receiverText))) return staticResult(receiverText, name, args, model, scope, depth);
      const receiver = infer(receiverText, model, scope, depth + 1);
      return receiver ? methodResult(receiver, name, args, model, scope, depth, raw) : '';
    }
    if (/^[A-Za-z_]\w*$/.test(callee)) {
      const module = builtins.moduleForName(model, callee);
      if (module && !(scope && scope.has(callee))) {
        const result = numericalResult(module, callee, raw, model, scope, depth);
        if (result !== null) return result;
      }
      if (['Tensor', 'Array', 'double', 'String'].includes(callee) && !(scope && scope.has(callee)) && !model.classes.some(c => c.name === callee)) {
        const result = conversionResult(callee, raw, model, scope, depth);
        if (result !== null) return result;
      }
      return callResult(callee, args, model, scope, depth);
    }
    return explicitConstructorResult(callee, model);
  }
  const dot = lastMemberDot(value);
  if (dot >= 0) {
    const name = value.slice(dot + 1).trim();
    if (/^[A-Za-z_]\w*$/.test(name)) {
      const receiverText = value.slice(0, dot).trim();
      const enumcase = model.classes.find(type => type.name === receiverText && type.kind === 'enum'
        && type.cases.some(variant => variant.name === name));
      if (enumcase && !(scope && scope.has(receiverText))) return enumcase.name;
      const staticField = !(scope && scope.has(receiverText))
        && model.classes.find(type => type.name === receiverText)
          ?.fields.find(field => field.static && field.name === name);
      if (staticField) return staticField.type;
      const receiver = infer(receiverText, model, scope, depth + 1);
      return receiver ? fieldResult(receiver, name, model) : '';
    }
  }
  return null;
}

// `x : Int => x * 2` has the type `(Int) -> Int`. A lambda without an annotation has no type of its own.
function lambdaType(lambda, model, scope, depth) {
  if (!lambda.annotation) return '';
  const inner = lambdaScope(lambda, lambda.annotation, scope);
  const body = infer(lambda.body, model, inner, depth + 1);
  return body ? `(${lambda.annotation}) -> ${body}` : '';
}

function infer(expression, model, scope, depth = 0) {
  if (depth > MAX_DEPTH) return '';
  let value = expression.trim().replace(/;$/, '').trim();
  while (
    value.startsWith('(') &&
    value.endsWith(')') &&
    balanced(value.slice(1, -1)) &&
    splitTopLevel(value.slice(1, -1)).length === 1
  ) {
    value = value.slice(1, -1).trim();
  }
  if (!value) return '';
  const quote = /^[fr]?"/.exec(value);
  if (quote && skipString(value, quote[0].length - 1) === value.length && value.endsWith('"')) return 'String';
  if (NUMBER.test(value)) return /[.eE]/.test(value) && !/^0[xX]/.test(value) ? 'double' : 'Int';
  if (value === 'true' || value === 'false') return 'Bool';
  if (value === 'None') return 'Option[T]';
  const lambda = parseLambda(value);
  if (lambda) return lambdaType(lambda, model, scope, depth);
  const conditional = conditionalParts(value);
  if (conditional) return branchType(conditional.map(branch => infer(branch, model, scope, depth + 1)));
  const arms = matchArms(value, model, scope, depth + 1);
  if (arms) return branchType(arms);
  const branches = conditionalBranches(value, model, scope, depth + 1);
  if (branches) {
    const types = branches.map(branch => infer(branch.text, model, branch.scope, depth + 1));
    return branches.complete && types.every(type => type === types[0]) ? types[0] : '';
  }
  if (value.startsWith('[') && value.endsWith(']') && balanced(value.slice(1, -1))) {
    return listType(splitTopLevel(value.slice(1, -1)), model, scope, depth);
  }
  if (value.startsWith('(') && value.endsWith(')') && balanced(value.slice(1, -1))) {
    const parts = splitTopLevel(value.slice(1, -1)).map(part => infer(part, model, scope, depth + 1));
    if (parts.length > 0 && parts.every(Boolean)) return `(${parts.join(', ')})`;
  }
  const mapArgs = constructorArgs(value, 'Map');
  if (mapArgs !== null) {
    const pairs = splitTopLevel(mapArgs).map(part => {
      const arrow = topLevel(part, '=');
      if (arrow < 0 || part[arrow + 1] !== '>') return null;
      const key = part.slice(0, arrow).trim();
      const item = part.slice(arrow + 2).trim();
      return [infer(key, model, scope, depth + 1), infer(item, model, scope, depth + 1)];
    });
    if (pairs.length > 0 && pairs.every(pair => pair && pair[0] && pair[1])) {
      const keys = [...new Set(pairs.map(pair => pair[0]))];
      const values = [...new Set(pairs.map(pair => pair[1]))];
      if (keys.length === 1 && values.length === 1) return `Map[${keys[0]}, ${values[0]}]`;
    }
    return '';
  }
  for (const constructor of ['List', 'Set', 'SortedSet']) {
    const args = constructorArgs(value, constructor);
    if (args === null) continue;
    const parts = splitTopLevel(args);
    const types = parts.map(part => infer(part, model, scope, depth + 1)).filter(Boolean);
    if (types.length > 0 && types.length === parts.length) {
      const unique = [...new Set(types)];
      if (unique.length === 1) return `${constructor}[${unique[0]}]`;
    }
    return '';
  }
  if (IDENTIFIER.test(value)) {
    if (scope && scope.has(value)) return scope.get(value);
    const constant = model.constants.find(entry => entry.name === value && entry.type);
    if (constant) return constant.type;
    const entry = builtins.named(value).find(item => !item.receiver);
    if (entry) return signatureResult(entry) === '' ? '' : entry.signature.slice(entry.signature.indexOf(':') + 1).trim();
    return '';
  }
  const split = splitBinary(value);
  if (split) return combineBinary(split, model, scope, depth);
  if (value.startsWith('-')) {
    const inner = infer(value.slice(1), model, scope, depth + 1);
    if (NUMERIC.includes(inner) || isTensorType(inner) || inner === 'Complex' || inner === 'Series') return inner;
    return operatorMethod('negate', inner, [], model, scope, depth);
  }
  const task = /^(await|async)\s+([\s\S]+)$/.exec(value);
  if (task) {
    const inner = infer(task[2], model, scope, depth + 1);
    if (task[1] === 'await') return baseName(inner) === 'Task' ? typeArguments(inner)[0] || '' : '';
    return !inner || baseName(inner) === 'Task' ? inner : `Task[${inner}]`;
  }
  if (value.startsWith('!')) return infer(value.slice(1), model, scope, depth + 1) === 'Bool' ? 'Bool' : '';
  if (value.endsWith('?')) {
    const inner = infer(value.slice(0, -1), model, scope, depth + 1);
    if (/\s+or\s+Error$/.test(inner)) return inner.replace(/\s+or\s+Error$/, '');
    if (baseName(inner) === 'Option') return typeArguments(inner)[0] || '';
    return '';
  }
  const postfix = postfixResult(value, model, scope, depth);
  return postfix === null ? '' : postfix;
}

// The index of the bracket that closes the one opening at `openIndex`, or -1.
function closerOf(text, openIndex) {
  let depth = 0;
  let i = openIndex;
  while (i < text.length) {
    const current = text[i];
    if (current === '"') {
      i = skipString(text, i);
      continue;
    }
    if ('([{'.includes(current)) depth += 1;
    else if (')]}'.includes(current)) {
      depth -= 1;
      if (depth === 0) return i;
    }
    i += 1;
  }
  return -1;
}

// `for (let x in items)` binds x to the element type of items; `for (let x : T in items)` states it.
function loopBindings(text, clean) {
  const hit = cached(loopBindingCache, text);
  if (hit !== undefined) return hit;
  const found = [];
  const pattern = /\bfor\s*\(\s*(?:(?:let|var)\s+(?:mut\s+)?)?(?:([A-Za-z_][A-Za-z0-9_]*)\s*(?::\s*([^=;()]+?))?|\(([^()]*)\))\s+in\s+/g;
  let match;
  while ((match = pattern.exec(clean)) !== null) {
    const open = clean.indexOf('(', match.index);
    const close = closerOf(clean, open);
    if (close < 0) continue;
    const head = /^\bfor\s*\(\s*(?:(?:let|var)\s+(?:mut\s+)?)?/.exec(match[0])[0];
    const add = (name, nameStart, component) => found.push({
      name,
      nameStart,
      nameEnd: nameStart + name.length,
      rhsStart: match.index + match[0].length,
      rhsEnd: close,
      annotation: match[2] ? match[2].trim() : '',
      kind: 'loop',
      component,
      text: text.slice(match.index + match[0].length, close)
    });
    if (match[1]) add(match[1], match.index + head.length, undefined);
    // `for ((key, value) in pairs)` names the parts of each tuple.
    else for (const [component, part] of [...match[3].matchAll(/[^,]+/g)].entries()) {
      const name = /^\s*([A-Za-z_][A-Za-z0-9_]*)\s*$/.exec(part[0]);
      if (name) add(name[1], match.index + head.length + 1 + part.index + part[0].indexOf(name[1]), component);
    }
  }
  remember(loopBindingCache, text, found);
  return found;
}

// The element type of an iterable such as List[Int], Array[Int] or Lazy[Int]. A map gives pairs.
function elementType(type) {
  const args = typeArguments(type || '');
  if (!ITERABLE_TYPES.includes(baseName(type))) return '';
  return args.length === 2 ? `(${args.map(arg => arg.trim()).join(', ')})` : args.length === 1 ? args[0] : '';
}

// The List whose methods an Iterable has beside its own, as in `xs.map(f).sorted()`.
function listView(type, model) {
  if (!type || ['List', 'Option', 'String'].includes(baseName(type))) return '';
  const element = elementType(type) || cursorType(type, model);
  return element ? `List[${element}]` : '';
}

// The element type of a type of the program or of a library that has Iterable: what the
// cursor from its `items` gives.
function cursorType(type, model) {
  if (!type || ITERABLE_TYPES.includes(baseName(type))) return '';
  const next = infer('value.items().next()', model, new Map([['value', type]]));
  return baseName(next) === 'Option' ? typeArguments(next)[0] : '';
}

// The names visible at an offset: the enclosing function's parameters, and `this` in a method.
function scopeAt(model, offset, scope) {
  const local = new Map(scope);
  const fn = enclosingFunction(model, offset);
  if (fn) {
    for (const parameter of fn.parameters || []) {
      if (parameter.name && parameter.type) local.set(parameter.name, parameter.type);
    }
    if (fn.owner) local.set('this', fn.owner);
    addBounds(local, fn);
  }
  return local;
}

// The source with each // comment blanked out. String literals are kept, so their types still read.
function stripComments(text) {
  const hit = cached(commentCache, text);
  if (hit !== undefined) return hit;
  let result = '';
  let i = 0;
  while (i < text.length) {
    if (text[i] === '"') {
      const end = skipString(text, i);
      result += text.slice(i, end);
      i = end;
      continue;
    }
    if (text.startsWith('//', i)) {
      while (i < text.length && text[i] !== '\n') {
        result += ' ';
        i += 1;
      }
      continue;
    }
    result += text[i];
    i += 1;
  }
  remember(commentCache, text, result);
  return result;
}

// The parts of a tuple type such as `(String, Int)`, or none for another type.
function tupleParts(type) {
  return type.startsWith('(') && type.endsWith(')') && balanced(type.slice(1, -1))
    ? splitTopLevel(type.slice(1, -1)).map(part => part.trim())
    : [];
}

function inferredBindings(text, model, until = Infinity) {
  // Asking through the end of the file is a full pass, so it can be cached and
  // every later provider call becomes a filter.
  if (until >= text.length) until = Infinity;
  const hit = cached(inferredCache, text);
  if (hit !== undefined) {
    // A full answer is already known; a prefix is just a slice. This is what a
    // completion at the cursor asks for, so it does not pay for later bindings.
    return until === Infinity ? hit : hit.filter(binding => binding.nameStart < until);
  }
  const clean = kestrel.sanitize(text);
  const code = stripComments(text);
  const result = [];
  const scope = new Map();
  const found = [...bindings(text), ...loopBindings(text, clean)].sort((a, b) => a.nameStart - b.nameStart);
  for (const binding of found) {
    // Names after the cursor cannot affect its scope.
    if (binding.nameStart >= until) break;
    const local = scopeAt(model, binding.nameStart, scope);
    let inferred = '';
    if (!binding.annotation) {
      if (binding.kind === 'loop') {
        const iterable = infer(binding.text, model, local);
        const element = elementType(iterable) || cursorType(iterable, model);
        inferred = binding.component === undefined ? element : tupleParts(element)[binding.component] || '';
      } else {
        const end = expressionEnd(clean, code, binding.rhsStart);
        const source = code.slice(binding.rhsStart, end);
        if (binding.component !== undefined) {
          // `let (a, b) := pair` names the components of the right side's tuple type.
          inferred = tupleParts(infer(source, model, local))[binding.component] || '';
        } else {
          inferred = infer(source, model, local);
        }
      }
    }
    const type = binding.annotation || inferred;
    const { text: _text, ...entry } = binding;
    result.push({ ...entry, type });
    // An unknown type must not leave an older name's type in place.
    if (type) scope.set(binding.name, type);
    else scope.delete(binding.name);
  }
  // A prefix is not the whole answer, so only a full pass is cached.
  if (until === Infinity) remember(inferredCache, text, result);
  return result;
}

// The expression written before the member dot at `offset`: `[1, 2, 3]` in `[1, 2, 3].ma`, or
// `[1, 2].map(f)` in `[1, 2].map(f).`. Brackets are matched and string literals are kept whole.
// Returns '' when no member dot is being typed.
function memberReceiverExpression(text, offset) {
  // Comments are blanked so a dot inside one cannot start a chain, but strings
  // are kept because an argument such as `col("v")` is part of the receiver.
  const source = stripComments(text);
  const dot = /\.\s*[A-Za-z0-9_]*$/.exec(source.slice(0, offset));
  if (!dot) return '';
  const end = dot.index;
  let depth = 0;
  // A dot may sit on its own indented line after a call.
  let i = end - 1;
  while (i >= 0 && /\s/.test(source[i])) i -= 1;
  while (i >= 0) {
    const current = text[i];
    if (current === '"') {
      const open = source.lastIndexOf('"', i - 1);
      if (open < 0) break;
      i = open - 1;
      continue;
    }
    if (')]}'.includes(current)) depth += 1;
    else if ('([{'.includes(current)) {
      if (depth === 0) break;
      depth -= 1;
    } else if (depth === 0 && current === '?') {
      // `df.col("x")?` and `groupBy("k")?.` keep the unwrapped value as the receiver.
    } else if (depth === 0 && !/[A-Za-z0-9_.]/.test(current)) {
      // Whitespace is part of the receiver only when the chain continues after it,
      // as in `node.next()\n    .next()`. A new statement starts otherwise.
      if (/\s/.test(current)) {
        let before = i;
        while (before >= 0 && /\s/.test(source[before])) before -= 1;
        let after = i + 1;
        while (after < end && /\s/.test(source[after])) after += 1;
        if (after < end && source[after] === '.') {
          i = before;
          continue;
        }
      }
      break;
    }
    i -= 1;
  }
  return source.slice(i + 1, end).trim();
}

// The type of an expression written at `offset`, with the names and parameters visible there.
function typeAt(text, offset, model, expression, known) {
  const types = new Map();
  if (known) {
    for (const [name, entry] of known) types.set(name, entry.type);
  } else {
    for (const [name, entry] of localTypes(text, offset, model)) types.set(name, entry.type);
  }
  return infer(expression, model, scopeAt(model, offset, types));
}

// Lambdas are the one place where the editor knows a parameter's type from its
// call. Finding them used to re-scan and re-parse the whole file for every
// hint; the brackets and the lambda facts are now computed once per text.
function bracketFacts(text) {
  const clean = kestrel.sanitize(text);
  const length = clean.length;
  const closing = new Int32Array(length);
  closing.fill(-1);
  const enclosing = new Int32Array(length);
  enclosing.fill(-1);
  const stack = [];
  for (let i = 0; i < length; i += 1) {
    enclosing[i] = stack.length ? stack[stack.length - 1] : -1;
    const current = clean[i];
    if (current === '(' || current === '[' || current === '{') {
      stack.push(i);
    } else if (current === ')' || current === ']' || current === '}') {
      const opening = current === ')' ? '(' : current === ']' ? '[' : '{';
      for (let j = stack.length - 1; j >= 0; j -= 1) {
        if (clean[stack[j]] === opening) {
          closing[stack[j]] = i;
          stack.length = j;
          break;
        }
      }
    }
  }
  return { clean, closing, enclosing };
}

function lambdaFacts(text) {
  const hit = cached(lambdaCache, text);
  if (hit !== undefined) return hit;
  const { clean, closing, enclosing } = bracketFacts(text);
  const pattern = /(\([^()]*\)|[A-Za-z_]\w*(?:\s*:\s*[A-Za-z_]\w*)?)\s*=>/g;
  const found = [];
  let match;
  while ((match = pattern.exec(clean)) !== null) {
    const open = enclosing[match.index];
    if (open < 0 || clean[open] !== '(') continue;
    // An incomplete call has no closer yet. Its lambda parameters are still
    // visible at the cursor, so treat the call as reaching the end of the file.
    const close = closing[open] < 0 ? Number.MAX_SAFE_INTEGER : closing[open];
    // The callee is the identifier directly before the call's opening parenthesis.
    let end = open - 1;
    while (end >= 0 && /\s/.test(clean[end])) end -= 1;
    let start = end + 1;
    while (start > 0 && /[A-Za-z0-9_]/.test(clean[start - 1])) start -= 1;
    const callee = clean.slice(start, end + 1);
    let dot = start - 1;
    while (dot >= 0 && /\s/.test(clean[dot])) dot -= 1;
    const method = dot >= 0 && clean[dot] === '.';
    let receiver = '';
    if (method) {
      let receiverEnd = dot;
      while (receiverEnd > 0 && /\s/.test(clean[receiverEnd - 1])) receiverEnd -= 1;
      let receiverStart = receiverEnd;
      while (receiverStart > 0 && /[A-Za-z0-9_]/.test(clean[receiverStart - 1])) receiverStart -= 1;
      receiver = clean.slice(receiverStart, receiverEnd);
    }
    found.push({ name: match[1], start: match.index, end: close, callee, method, receiver });
  }
  remember(lambdaCache, text, found);
  return found;
}

function tensorCallbackTypes(text, offset, model, types, facts) {
  for (const fact of facts || lambdaFacts(text)) {
    // The parameter is visible only inside the call that receives the lambda.
    if (!(fact.start < offset && offset <= fact.end)) continue;
    let expected = '';
    if (fact.method && fact.callee === 'generate' && fact.receiver === 'Tensor') expected = 'Int';
    if (fact.method && fact.callee === 'map') {
      const known = types.get(fact.receiver);
      if (known && isTensorType(known.type)) expected = 'double';
    }
    if (!expected) continue;
    for (const parameter of splitTopLevel(fact.name.replace(/^\((.*)\)$/, '$1'))) {
      const declaration = /^\s*([A-Za-z_]\w*)(?:\s*:\s*(.+))?\s*$/.exec(parameter);
      if (declaration) types.set(declaration[1], { type: declaration[2] || expected, kind: 'parameter' });
    }
  }
}

function localTypes(text, offset, model) {
  const types = new Map();
  for (const binding of kestrel.proofBindings(text, offset, model)) types.set(binding.name, binding);
  const fn = enclosingFunction(model, offset);
  if (fn) {
    for (const parameter of fn.parameters) {
      if (parameter.name && parameter.type) types.set(parameter.name, { type: parameter.type, kind: 'parameter' });
    }
  }
  for (const binding of inferredBindings(text, model, offset)) {
    if (binding.nameStart < offset && binding.type) {
      types.set(binding.name, { type: binding.type, kind: 'binding' });
    }
  }
  tensorCallbackTypes(text, offset, model, types, lambdaFacts(text));
  return types;
}

module.exports = { typeChain, metadataParent,
  bindings,
  loopBindings,
  inferredBindings,
  infer,
  inferredResult,
  localTypes,
  enclosingFunction,
  splitTopLevel,
  topLevel,
  memberReceiverExpression,
  scopeAt,
  typeAt
};
