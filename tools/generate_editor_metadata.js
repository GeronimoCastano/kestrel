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
    entry.documentation = (f.documentation || '').replace(/\s+/g, ' ').trim();
    add(entry);
  }
  // An import can name a theorem, which no program calls.
  for (const m of clean.matchAll(/^public\s+theorem\s+([A-Za-z]\w*)/gm)) {
    const names = moduleMap.get(module) || new Set(); names.add(m[1]); moduleMap.set(module, names);
  }
  for (const m of clean.matchAll(/\bpublic\s+(class|enum|record|trait)\s+([A-Z]\w*)(\[[^\n{]*?\])?/g)) {
    const entry = { name: m[2], type: true, module, gated: module !== 'std.core', signature: `${m[1]} ${m[2]}${m[3] || ''}` };
    const open = m.index + m[0].length;
    if (m[1] === 'record' && clean[open] === '(') {
      const declared = reader.parseParameters(text.slice(open + 1, closing(clean, open)).replace(/^\s*\/\/.*$/gm, ''));
      entry.fields = declared.map(field => ({ name: field.name, type: field.type }));
    }
    add(entry);
  }
}
function native(module, name, parameters, result, effects = false) {
  add({ module, name, gated: true, parameters, signature: `${module}.${name}(${parameters.join(', ')}) : ${result}${effects ? ' with Effects' : ''}` });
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
function method(receiver,name,parameters,result) { add({receiver,name,parameters,signature:`${receiver}.${name}(${parameters.join(', ')}) : ${result}`,module:'std.core'}); }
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
add({name:'Bytes',type:true,module:'std.core',signature:'Bytes(values : List[Int]) : Bytes or Error'});
const output = { entries, modules: [...moduleMap].map(([path,names])=>({path,names:[...names].sort()})) };
const target = path.join(root, 'editors/vscode-kestrel/out/library_metadata.json');
const serialized = JSON.stringify(output,null,2)+'\n';
if(process.argv.includes('--check')) { if(fs.readFileSync(target,'utf8') !== serialized) { console.error('Standard-library metadata is stale. Run node tools/generate_editor_metadata.js'); process.exitCode=1; } }
else fs.writeFileSync(target,serialized);
