'use strict';

// References and rename use the same declaration resolver as go-to-definition.
// A candidate text occurrence counts only when resolving that exact offset leads
// back to the target declaration, so comments, strings, shadowed locals and
// same-named members of another type do not join the edit.

const path = require('path');
const definition = require('./definition');

function normalizeTarget(target, documentFile) {
  if (!target) return null;
  return { file: path.resolve(target.file || documentFile), offset: target.offset, length: target.length };
}

function sameTarget(left, right) {
  return Boolean(left && right) && left.file === right.file && left.offset === right.offset;
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function occurrences(text, name) {
  const pattern = new RegExp(`(?<![\\p{ID_Continue}_])${escapeRegExp(name)}(?![\\p{ID_Continue}_])`, 'gu');
  const offsets = [];
  for (const match of text.matchAll(pattern)) offsets.push(match.index);
  return offsets;
}

function validRename(name) {
  return /^[\p{ID_Start}_][\p{ID_Continue}_]*$/u.test(name || '');
}

function collectReferences({ file, text, offset, model, documents }) {
  const token = definition.wordAt(text, offset);
  if (!token) return null;
  const found = definition.definitionAt(text, offset, model);
  const target = normalizeTarget(found[0], file);
  if (!target) return null;
  const references = [];
  for (const document of documents || [{ file, text, model }]) {
    for (const at of occurrences(document.text, token.word)) {
      const resolved = definition.definitionAt(document.text, at, document.model);
      if (resolved.some(candidate => sameTarget(normalizeTarget(candidate, document.file), target))) {
        references.push({ file: path.resolve(document.file), offset: at, length: token.word.length });
      }
    }
  }
  references.sort((a, b) => a.file.localeCompare(b.file) || a.offset - b.offset);
  return { name: token.word, target, references };
}

module.exports = { collectReferences, occurrences, validRename, normalizeTarget, sameTarget };
