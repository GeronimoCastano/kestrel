'use strict';
// Regenerate editor/Jupyter declarations from the standard library's Kestrel sources.
const fs = require('fs');
const path = require('path');
const root = path.resolve(__dirname, '..');
const reader = require(path.join(root, 'editors/vscode-kestrel/out/kestrel'));
const entries = [], moduleMap = new Map();
const moduleSource = fs.readFileSync(path.join(root, 'src/modules.rs'), 'utf8');
const sources = [...moduleSource.matchAll(/"(std\.[\w.]+)"\s*,\s*"kestrel_std_[^"]+"\s*,\s*include_str!\("([^"]+)"\)/g)].map(m => [m[1], m[2]]);
sources.push(['std.core', 'prelude.kes'], ['std.core', 'methods.kes']);
function add(entry) {
  entry.parameters ||= [];
  entry.documentation ||= '';
  entries.push(entry);
  if (entry.module && !entry.receiver && !entry.static) {
    const names = moduleMap.get(entry.module) || new Set(); names.add(entry.name); moduleMap.set(entry.module, names);
  }
}
function scopeEnd(text, start) {
  let depth = 1, at = start + 1;
  for (; at < text.length && depth; at++) { if (text[at] === '{') depth++; if (text[at] === '}') depth--; }
  return at;
}
function closing(text, open) {
  let depth = 0;
  for (let at = open; at < text.length; at++) { if (text[at] === '(') depth++; if (text[at] === ')' && --depth === 0) return at; }
  return text.length;
}
// A completion list shows one paragraph, where the lines of an example would run together.
function prose(text) { return text.replace(/:\s*```[\s\S]*?```/g, '.').replace(/```[\s\S]*?```/g, '').replace(/\s+/g, ' ').trim(); }
// The `///` lines above a declaration, past any `@` lines between them.
function docAbove(text, at) {
  const lines = text.slice(0, text.lastIndexOf('\n', at) + 1).split('\n').slice(0, -1);
  while (lines.length && /^\s*@/.test(lines.at(-1))) lines.pop();
  const found = [];
  while (lines.length && /^\s*\/\/\//.test(lines.at(-1))) found.unshift(lines.pop().replace(/^\s*\/\/\/ ?/, ''));
  return prose(found.join('\n'));
}
for (const [module, file] of sources) {
  const text = fs.readFileSync(path.join(root, 'src', file), 'utf8');
  const clean = reader.sanitize(text);
  const extensions = [...clean.matchAll(/\bextend\s+(\w+)\s*\{/g)].map(m => ({ owner: m[1], start: m.index, end: scopeEnd(clean, m.index + m[0].length - 1) }));
  // A record's header ends at its closing parenthesis; methods may follow in braces.
  const records = [];
  for (const m of clean.matchAll(/\brecord\s+([A-Z]\w*)[^\n{]*\)\s*\{/g)) {
    records.push({ owner: m[1], start: m.index, end: scopeEnd(clean, m.index + m[0].length - 1) });
  }
  const model = reader.parseDocument(text);
// A class that the module keeps, and that no public declaration mentions, never reaches a program.
  const shown = clean.split('\n').filter(line => /^\s*public\b/.test(line)).join('\n');
  const hidden = new Set([...clean.matchAll(/^(?:mutable\s+)?(?:class|record|enum)\s+([A-Z]\w*)/gm)].map(m => m[1])
    .filter(name => !new RegExp(`\\b${name}\\b`).test(shown)));
  for (const f of model.functions) {
    const prefix = clean.slice(clean.lastIndexOf('\n', f.start) + 1, f.start);
    if (!/\bpublic\b/.test(prefix)) continue;
    const ext = extensions.find(e => e.start < f.start && f.start < e.end);
    const record = records.find(r => r.start < f.start && f.start < r.end);
    const parameters = f.parameters.slice(ext ? 1 : 0).map(p => p.label);
    const receiver = ext ? f.parameters[0]?.type || ext.owner : record ? record.owner : (!f.static ? f.owner : '');
    const header = text.slice(f.start, f.paramsOpen).replace(/\s+/g, ' ').replace(/^function\s+/, '').trim();
    // No program can name a class that its module keeps, so its methods are no news.
    if (receiver && hidden.has(receiver.replace(/\[.*/, ''))) continue;
    const entry = { name: f.name, signature: `${receiver || (f.static ? f.owner : module)}.${header}(${parameters.join(', ')}) : ${f.result || 'void'}`, parameters, module };
    if (receiver) entry.receiver = receiver;
    else if (f.static) entry.static = f.owner;
    else entry.gated = module !== 'std.core';
    entry.documentation = prose(f.documentation || '');
    add(entry);
  }
  // An import can name a theorem, which no program calls.
  for (const m of clean.matchAll(/^public\s+theorem\s+([A-Za-z]\w*)/gm)) {
    const names = moduleMap.get(module) || new Set(); names.add(m[1]); moduleMap.set(module, names);
  }
  for (const m of clean.matchAll(/\bpublic\s+(class|enum|record|trait)\s+([A-Z]\w*)(\[[^\n{]*?\])?/g)) {
    const entry = { name: m[2], type: true, module, gated: module !== 'std.core', signature: `${m[1]} ${m[2]}${m[3] || ''}` };
    entry.documentation = docAbove(text, m.index);
    const open = m.index + m[0].length;
    if (m[1] === 'record' && clean[open] === '(') {
      const declared = reader.parseParameters(text.slice(open + 1, closing(clean, open)).replace(/^\s*\/\/.*$/gm, ''));
      entry.fields = declared.map(field => ({ name: field.name, type: field.type }));
    }
    add(entry);
  }
}
// What the compiler provides has no declaration with a doc string. `/3` names the form with three parameters.
const provided = {
  'std.fs.readFile': 'The text of a UTF-8 file.',
  'std.fs.readBytes': 'The bytes of a file.',
  'std.fs.readBytes/3': 'At most `count` bytes of a file, from the byte `start` on.',
  'std.fs.size': 'The size of a file in bytes.',
  'std.fs.modified': 'When the file was last written, in seconds since 1970.',
  'std.fs.realPath': 'The absolute path without links, `.` and `..`. The file must exist.',
  'std.fs.writeFile': 'Writes a text to a file and replaces what was there.',
  'std.fs.appendFile': 'Adds a text to the end of a file, or creates the file.',
  'std.fs.writeBytes': 'Writes bytes to a file and replaces what was there.',
  'std.fs.appendBytes': 'Adds bytes to the end of a file, or creates the file.',
  'std.fs.exists': 'Whether there is a file or folder at the path.',
  'std.fs.isDir': 'Whether the path is a folder.',
  'std.fs.listDir': 'The names in a folder, without `.` and `..`.',
  'std.fs.createDirs': 'Creates a folder and the folders above it. One that is there already is no error.',
  'std.fs.remove': 'Removes a file or an empty folder.',
  'std.fs.rename': 'Gives a file or folder another name or place.',
  'std.fs.copy': 'Copies a file and replaces what was there.',
  'std.fs.tempDir': 'Creates a new empty folder for temporary files and gives its path.',
  'std.process.args': 'The words that the program was given.',
  'std.process.env': 'The value of an environment variable, or None when it is not set.',
  'std.process.cwd': 'The folder that the program runs in.',
  'std.process.exit': 'Ends the program with this status. 0 means success.',
  'std.process.run': 'Runs a command line through the shell and gives its exit status and output. For a value from outside the program, pass a list of words, which needs no shell.',
  'std.time.now': 'Seconds since 1970, for dates and timestamps.',
  'std.time.monotonic': 'Nanoseconds from a fixed point, to measure how long something takes.',
  'std.time.sleep': 'Waits this many seconds.',
  'std.test.assertError': 'Fails when the value is not an error.',
  'std.test.assertTrue': 'Fails when the condition does not hold.',
  'std.test.assertFalse': 'Fails when the condition holds.',
  'std.test.assertNotEq': 'Fails when the two values are equal.',
  'std.test.assertNear': 'Fails when the two numbers differ by more than `tolerance`.',
  'std.json.encode': 'The value as JSON. `snakeCase` writes the field `userName` as `user_name`.',
  'std.json.decode': 'Reads a value of a type of your own from JSON. An unknown field is an Error, unless `ignoreUnknown` is set.',
  'std.json.schema': 'The JSON Schema of a type of your own.',
  'std.args.read': 'Fills a record from the words that the program was given. `--help` prints the help and ends the program.',
  'std.args.decode': 'Fills a record from a list of words, as `args.read` does with those of the program.',
  'std.args.help': 'The help text for a record of options.',
  'std.memory.swap': 'Exchanges the values of two places without a copy.',
  'std.memory.replace': 'Puts a value in a place and gives the one that was there.',
  'String.slice': 'The characters from `start` up to `end`, as Unicode code points. A negative index counts from the end.',
  'String.reversed': 'The characters in reverse order. Use `graphemes` to keep accents and emoji together.',
  'String.ord': 'The Unicode code point of the first character.',
  'String.byteLength': 'How many bytes the text has in UTF-8.',
  'String.byteAt': 'The byte at a byte index.',
  'String.byteSlice': 'The text between two byte indexes, which must not lie inside a character.',
  'String.lines': 'The lines, without their line breaks.',
  'String.words': 'The parts between white space.',
  'String.padStart': 'The text with `fill` in front, until it has `width` characters. `fill` is one character.',
  'String.padEnd': 'The text with `fill` behind it, until it has `width` characters. `fill` is one character.',
  'String.bytes': 'The UTF-8 bytes of the text.',
  'String.nextCharBoundary': 'The byte index where the next character begins.',
  'String.nextGraphemeBoundary': 'The byte index where the next character begins, as a reader sees characters.',
  'Bytes.length': 'How many bytes there are.',
  'Bytes.isEmpty': 'Whether there are no bytes.',
  'Bytes.get': 'The byte at an index, or None outside.',
  'Bytes.at': 'The byte at an index. An index outside stops the program.',
  'Bytes.slice': 'The bytes from `start` up to `end`.',
  'Bytes.concat': 'These bytes followed by the others.',
  'Bytes.index': 'Where a part first occurs, or None.',
  'Bytes.index/2': 'Where a part first occurs at or after `from`, or None.',
  'Bytes.toList': 'The bytes as a List of numbers from 0 to 255.',
  'Bytes.toHex': 'The bytes as pairs of hex digits.',
  'Bytes.decodeUtf8': 'The bytes as text, or an Error when they are not UTF-8.',
  'Error.message': 'The words of the error for a person, such as `no such file`.',
  'Error.text': 'The error as an f-string shows it, with its case.',
  'Error.context': 'The same error with words in front, such as `saving`.',
  'Error.cause': 'The error as it was before `context`, or None.',
  'CPointer.readText': 'A copy of the text behind the pointer, up to the NUL that ends it.',
  'CPointer.readText/1': 'A copy of this many bytes behind the pointer, as text.',
  'CPointer.readBytes': 'A copy of this many bytes behind the pointer.',
  'CConstPointer.readText': 'A copy of the text behind the pointer, up to the NUL that ends it.',
  'CConstPointer.readText/1': 'A copy of this many bytes behind the pointer, as text.',
  'CConstPointer.readBytes': 'A copy of this many bytes behind the pointer.',
};
function describe(name, parameters) {
  const text = provided[`${name}/${parameters.length}`] || provided[name];
  if (!text) throw new Error(`${name} needs a description in \`provided\``);
  return text;
}
function native(module, name, parameters, result, effects = false) {
  add({ module, name, gated: true, parameters, documentation: describe(`${module}.${name}`, parameters), signature: `${module}.${name}(${parameters.join(', ')}) : ${result}${effects ? ' with Effects' : ''}` });
}
for (const [name, params, result] of [
 ['readFile',['path : String'],'String or Error'], ['readBytes',['path : String'],'Bytes or Error'],
 ['readBytes',['path : String','start : Int','count : Int'],'Bytes or Error'], ['size',['path : String'],'Int or Error'], ['modified',['path : String'],'double or Error'], ['realPath',['path : String'],'String or Error'],
 ...['writeFile','appendFile'].map(n=>[n,['path : String','text : String'],'void or Error']),
 ...['writeBytes','appendBytes'].map(n=>[n,['path : String','data : Bytes'],'void or Error']),
 ...['exists','isDir'].map(n=>[n,['path : String'],'Bool']),
 ['listDir',['path : String'],'List[String] or Error'], ...['createDirs','remove'].map(n=>[n,['path : String'],'void or Error']),
 ...['rename','copy'].map(n=>[n,['source : String','destination : String'],'void or Error']), ['tempDir',[],'String or Error']]) native('std.fs',name,params,result,true);
for (const [name, params, result] of [['args',[],'List[String]'],['env',['name : String'],'Option[String]'],['cwd',[],'String'],['exit',['code : Int'],'void'],['run',['command : String'],'(Int, String) or Error']]) native('std.process',name,params,result,true);
for (const [name, params, result] of [['now',[],'double'],['monotonic',[],'Int'],['sleep',['seconds : double'],'void']]) native('std.time',name,params,result,true);
for (const [name, params, result] of [['assertError',['value : T'],'void'],['assertTrue',['value : Bool'],'void'],['assertFalse',['value : Bool'],'void'],['assertNotEq',['a : T','b : T'],'void'],['assertNear',['a : double','b : double','tolerance : double'],'void']]) native('std.test',name,params,result);
// The compiler writes these from a type, so their modules hold no declaration of them. A program
// calls them through the module, as in `json.decode(text)`, and cannot import one by name.
const written = entries.length;
for (const [name, params, result] of [['encode',['value : T','snakeCase : Bool = false'],'String'],['decode',['text : String','ignoreUnknown : Bool = false','snakeCase : Bool = false'],'T or Error'],['schema',['snakeCase : Bool = false'],'JsonSchema[T]']]) native('std.json',name,params,result);
native('std.args','read',[],'T or Error',true); native('std.args','decode',['words : List[String]'],'T or Error'); native('std.args','help',['value : T','program : String = ""'],'String');
for (const entry of entries.slice(written)) entry.qualified = true;
function method(receiver,name,parameters,result) { add({receiver,name,parameters,documentation:describe(`${receiver}.${name}`,parameters),signature:`${receiver}.${name}(${parameters.join(', ')}) : ${result}`,module:'std.core'}); }
for(const [name,params,result] of [['slice',['start : Int','end : Int'],'String'],['reversed',[],'String'],['ord',[],'Int'],['byteLength',[],'Int'],['byteAt',['at : Int'],'Int'],['byteSlice',['start : Int','end : Int'],'String'],['lines',[],'List[String]'],['words',[],'List[String]'],['padStart',['width : Int','fill : String = " "'],'String'],['padEnd',['width : Int','fill : String = " "'],'String'],['bytes',[],'Bytes'],['nextCharBoundary',['at : Int'],'Int'],['nextGraphemeBoundary',['at : Int'],'Int']]) method('String',name,params,result);
for(const [name,params,result] of [['length',[],'Int'],['isEmpty',[],'Bool'],['get',['at : Int'],'Option[Int]'],['at',['at : Int'],'Int'],['slice',['start : Int','end : Int'],'Bytes'],['concat',['other : Bytes'],'Bytes'],['index',['part : Bytes'],'Option[Int]'],['index',['part : Bytes','from : Int'],'Option[Int]'],['toList',[],'List[Int]'],['toHex',[],'String'],['decodeUtf8',[],'String or Error']]) method('Bytes',name,params,result);
method('Error','message',[],'String'); method('Error','text',[],'String'); method('Error','context',['words : String'],'Error'); method('Error','cause',[],'Option[Error]');
native('std.memory','swap',['mut a : T','mut b : T'],'void'); native('std.memory','replace',['mut place : T','move value : T'],'T');
for (const pointer of ['CPointer','CConstPointer']) { method(pointer,'readText',[],'String'); method(pointer,'readText',['length : Int'],'String'); method(pointer,'readBytes',['length : Int'],'Bytes'); }
// `std.process` and `std.fs` also hand on what their companion modules declare.
for (const entry of entries) for (const [part, whole] of [['std.process.programs','std.process'],['std.fs.files','std.fs']]) if (entry.module === part) {
  entry.module = whole; entry.signature = entry.signature.replace(part + '.', whole + '.');
}
for (const [part, whole] of [['std.process.programs','std.process'],['std.fs.files','std.fs']]) {
  for (const name of moduleMap.get(part) || []) moduleMap.get(whole).add(name);
  moduleMap.delete(part);
}
add({name:'Bytes',type:true,module:'std.core',documentation:'Immutable bytes. A number outside 0 to 255 is an Error.',signature:'Bytes(values : List[Int]) : Bytes or Error'});
const output = { entries, modules: [...moduleMap].map(([path,names])=>({path,names:[...names].sort()})) };
const target = path.join(root, 'editors/vscode-kestrel/out/library_metadata.json');
const serialized = JSON.stringify(output,null,2)+'\n';
if(process.argv.includes('--check')) { if(fs.readFileSync(target,'utf8') !== serialized) { console.error('Standard-library metadata is stale. Run node tools/generate_editor_metadata.js'); process.exitCode=1; } }
else fs.writeFileSync(target,serialized);
