'use strict';

const assert = require('assert');
const kestrel = require('../out/kestrel');
const infer = require('../out/infer');

const text = `class Point { new(label : String) {} }
let list := [1, 2, 3]
let name := "Kestrel"
let number := 1.5
let point := Point("p")
print(list)
`;
const model = kestrel.parseDocument(text);
const bindings = infer.inferredBindings(text, model);
const types = Object.fromEntries(bindings.map(binding => [binding.name, binding.type]));
assert.strictEqual(types.list, 'List[Int]');
assert.strictEqual(types.name, 'String');
assert.strictEqual(types.number, 'double');
assert.strictEqual(types.point, 'Point');

const locals = infer.localTypes(text, text.indexOf('print'), model);
assert.strictEqual(locals.get('list').type, 'List[Int]');
assert.strictEqual(locals.get('list').kind, 'binding');

const annotated = infer.inferredBindings('let list : List[Int] = [1]\n', kestrel.parseDocument('let list : List[Int] = [1]\n'));
assert.strictEqual(annotated[0].annotation, 'List[Int]');
assert.strictEqual(annotated[0].type, 'List[Int]');

const made = `let a := [1, 2].toSet()
let b := (0..3).toSet()
let c := ["x"].zip([1]).toMap()
let words := ["a", "b"]
let d := words.map(w => (w, w.length())).toMap()
let e := [1, 2].toMap()
`;
assert.deepStrictEqual(infer.inferredBindings(made, kestrel.parseDocument(made)).map(binding => binding.type || ''),
  ['Set[Int]', 'Set[Int]', 'Map[String, Int]', 'List[String]', 'Map[String, Int]', '']);

const map = infer.inferredBindings('let table := Map(1 => "a", 2 => "b")\n', kestrel.parseDocument('let table := Map(1 => "a", 2 => "b")\n'));
assert.strictEqual(map[0].type, 'Map[Int, String]');

const generated = infer.inferredBindings('let array := Array.generate(3, n => n + 1)\n', kestrel.parseDocument('let array := Array.generate(3, n => n + 1)\n'));
assert.strictEqual(generated[0].type, 'Array[Int]');

const ranged = infer.inferredBindings('let values := range(10)\n', kestrel.parseDocument('let values := range(10)\n'));
assert.strictEqual(ranged[0].type, 'Lazy[Int]');

// The factory's lambda may annotate its Int index, and arithmetic keeps the operand type.
const typedGenerate = 'let array := Array.generate(10, x : Int => x*2)\n';
assert.strictEqual(infer.inferredBindings(typedGenerate, kestrel.parseDocument(typedGenerate))[0].type, 'Array[Int]');
const untypedGenerate = 'let array := Array.generate(10, x => x * 2)\n';
assert.strictEqual(infer.inferredBindings(untypedGenerate, kestrel.parseDocument(untypedGenerate))[0].type, 'Array[Int]');

// The type hint goes after the name, not inside the keyword: `let e` must not place the hint after `le`.
const hinted = 'let e := Val(3)\n';
const [hintedBinding] = infer.inferredBindings(hinted, kestrel.parseDocument(hinted));
assert.strictEqual(hinted.slice(hintedBinding.nameStart, hintedBinding.nameEnd), 'e');
const loop = 'for (f in xs) {}\n';
const [loopBinding] = infer.inferredBindings(loop, kestrel.parseDocument(loop));
assert.strictEqual(loop.slice(loopBinding.nameStart, loopBinding.nameEnd), 'f');

// Tensor types: literal dimensions give a static shape, and run-time dimensions give DynTensor.
const tensors = [
  ['let a := Tensor.generate((5, 6), (i, j) => (i * 6 + j).toDouble())\n', 'Tensor[double, (5, 6)]'],
  ['let z : Tensor[double, (2, 3)] = Tensor.zeros((2, 3))\nlet o := Tensor.onesLike(z)\n', 'Tensor[double, (2, 3)]'],
  ['let o := Tensor.ones((3,))\n', 'Tensor[double, (3,)]'],
  ['let m := Tensor.zeros((5, 6))\nlet c := m.copy()\n', 'Tensor[double, (5, 6)]'],
  ['let m := Tensor.zeros((5, 6))\nlet b := m.broadcastTo((4, 2, 3))\n', ''],
  ['let m := Tensor.zeros((5, 6))\nlet b := m.broadcastTo(t)\n', 'DynTensor[double]'],
  ['let n := 3\nlet d := Tensor.zeros((n, 2))\n', 'DynTensor[double]'],
  ['let xs := Array.generate(3, i => i + 1)\nlet f := Tensor.fromArray(xs)\n', 'DynTensor[double]'],
  ['let a := Tensor.zeros((2, 3))\nlet b := Tensor.zeros((3, 4))\nlet c := a @ b\n', 'Tensor[double, (2, 4)]'],
  ['let a := Tensor.zeros((2, 3))\nlet c := a * a\nlet d := 2.0 * a\n', 'Tensor[double, (2, 3)]'],
  ['let a := Tensor.zeros((2, 3))\nlet b := Tensor.zeros((2, 3))\nlet c := a @ b\n', '']
];
for (const [source, expected] of tensors) {
  const last = infer.inferredBindings(source, kestrel.parseDocument(source)).at(-1);
  assert.strictEqual(last.type, expected, `${JSON.stringify(source)} should infer ${expected}`);
}

// transpose() reverses the axes and transpose((1, 0, 2)) permutes them; dynamic shapes give DynTensor.
const transposed = [
  ['let c := Tensor.zeros((2, 3, 4))\nlet t := c.transpose()\n', 'Tensor[double, (4, 3, 2)]'],
  ['let c := Tensor.zeros((2, 3, 4))\nlet t := c.transpose((1, 0, 2))\n', 'Tensor[double, (3, 2, 4)]'],
  ['let c := Tensor.zeros((2, 3))\nlet t := c.transpose((0, 0))\n', ''],
  ['let n := 2\nlet d := Tensor.zeros((n, 3))\nlet t := d.transpose()\n', 'DynTensor[double]']
];
for (const [source, expected] of transposed) {
  const last = infer.inferredBindings(source, kestrel.parseDocument(source)).at(-1);
  assert.strictEqual(last.type, expected, `${JSON.stringify(source)} should infer ${expected}`);
}

// The forms of 0.10: ranges, slices, list items, strings, number bases and library records.
const forms = `import std.http
class Card {
    public var height : double
    new() { this.height = 2.0 }
    public function area() : double = this.height * 2.0
}
let shown := true
let rows := [1, 2]
let open := 0..5
let closed := 1..=rows.length()
let doubled := (0..5).map(x => x * 2).toList()
let tail := rows[1:]
let word := "hello"[1:3]
let data := "hello".bytes()[1:3]
let items := [0, if shown { 10 }, ..rows]
let chain := [if shown { "a" } else if shown { "b" } else { "c" }, ..["d"]]
let maybe : Option[Int] := Some(3)
let bound := [if let Some(v) := maybe { v }, 4]
let mixed := [if shown { "a" }, 4]
let note := """
    Dear "reader",
      { [ (
    """
let path := r"C:\\temp\\"
let nested := f"{rows.map(x => "}").length()=}"
let bits := 0b1010_0001
let cards : List[Card] := [Card()]
let height := cards[0].height
let area := cards[0].area()
let status := http.get("https://example.org")?.status
let kind := http.header(http.get("https://example.org")?, "content-type") ?? "none"
let squares := [x * x for x in rows if x > 1]
let words := [
    f"{x}"
    for x in rows
    if x > 1
]
let branch := if shown { 1 } else { 2 }
let half := if shown { 1 }
let last := rows[0] + 1
let names := [("a", 2.5)]
    // the second part
    .map(((name, size)) => size)
    .toList()
let ones := rows.map(_ => "x").toList()
let sure := maybe ?? return
let near := 2.5.round().toInt()
`;
const formTypes = Object.fromEntries(infer.inferredBindings(forms, kestrel.parseDocument(forms)).map(b => [b.name, b.type]));
assert.deepStrictEqual(formTypes, {
  shown: 'Bool', rows: 'List[Int]', open: 'Lazy[Int]', closed: 'Lazy[Int]', doubled: 'List[Int]', tail: 'List[Int]',
  word: 'String', data: 'Bytes', items: 'List[Int]', chain: 'List[String]', maybe: 'Option[Int]', bound: 'List[Int]', words: 'List[String]',
  mixed: '', note: 'String', path: 'String', nested: 'String', bits: 'Int', cards: 'List[Card]', height: 'double',
  area: 'double', status: 'Int', kind: 'String', squares: 'List[Int]', branch: 'Int', half: '', last: 'Int',
  names: 'List[double]', ones: 'List[String]', sure: 'Int', near: 'Int'
});
// A database's rows keep their types through the calls and the loop.
const database = `import std.sql
let db := sql.connect("sqlite:shop.db")?
let changed := db.execute("DELETE FROM orders")?
let rows := db.query("SELECT name, cents FROM orders")?
let first := rows[0]
let name := first.text("name")?
let cents := db.query("SELECT cents FROM orders")?[0].int("cents")?
let note := first.get("note")?
`;
assert.deepStrictEqual(Object.fromEntries(infer.inferredBindings(database, kestrel.parseDocument(database)).map(b => [b.name, b.type])), {
  db: 'Database', changed: 'Int', rows: 'List[Row]', first: 'Row', name: 'String', cents: 'Int', note: 'Option[String]'
});
// Redis's replies and messages too.
const store = `import std.redis
let cache := redis.connect("redis://127.0.0.1:6379")?
let known := cache.get("prices")?
let reply := cache.command(["LRANGE", "jobs", "0", "9"])?
let jobs := reply.list()?
let visits := cache.command(["INCR", "visits"])?.int()?
let news := cache.subscribe(["chat"])?
let message := news.receive()?
let words := message.text
`;
assert.deepStrictEqual(Object.fromEntries(infer.inferredBindings(store, kestrel.parseDocument(store)).map(b => [b.name, b.type])), {
  cache: 'Redis', known: 'Option[String]', reply: 'Reply', jobs: 'List[Reply]', visits: 'Int', news: 'Subscription', message: 'Message', words: 'String'
});
// Passwords, keys and tokens.
const secrets = `import std.crypto
let stored := crypto.hashPassword("x")?
let same := crypto.checkPassword("x", stored)?
let key := crypto.newKey()
let hidden := crypto.encrypt("x", key)?
let shown := crypto.decrypt(hidden, key)?
let keys := crypto.keySet("{}")?
let mine := crypto.signingKey("")?
`;
assert.deepStrictEqual(Object.fromEntries(infer.inferredBindings(secrets, kestrel.parseDocument(secrets)).map(b => [b.name, b.type])), {
  stored: 'String', same: 'Bool', key: 'String', hidden: 'String', shown: 'String', keys: 'KeySet', mine: 'SigningKey'
});
// A zone's clock.
const clocks = `import std.datetime
let berlin := datetime.zone("Europe/Berlin")?
let mine := datetime.localZone()?
let moment := berlin.toUnix(DateTime(2026, 7, 1, 10, 0, 0))
let shown := berlin.at(moment)
let text := mine.format(moment)
`;
assert.deepStrictEqual(Object.fromEntries(infer.inferredBindings(clocks, kestrel.parseDocument(clocks)).map(b => [b.name, b.type])), {
  berlin: 'Zone', mine: 'Zone', moment: 'Int', shown: 'DateTime', text: 'String'
});
// A handler's request keeps its types.
const handler = `import std.http
function answer(q : Request) : Response or Error with Effects {
    let page := q.param("page")
    let text := q.text()?
    let path := q.path
    let reply := Response(200, text)
    let marked := reply.withHeader("X-A", "1")?
    return marked
}
`;
assert.deepStrictEqual(Object.fromEntries(infer.inferredBindings(handler, kestrel.parseDocument(handler)).map(b => [b.name, b.type])), {
  page: 'Option[String]', text: 'String', path: 'String', reply: 'Response', marked: 'Response'
});
// A live connection is a loop over its messages.
const room = `import std.http
function room(live : Live) : void or Error with Effects {
    for (message in live) {
        let size := message.length()
        let part := live.receiveBytes()
    }
    let who := live.request.cookie("s")
    let why := live.problem() ?? ""
}
let line := http.connect("wss://example.org/a")?
let reply := line.receive()
`;
assert.deepStrictEqual(Object.fromEntries(infer.inferredBindings(room, kestrel.parseDocument(room)).map(b => [b.name, b.type])), {
  message: 'String', size: 'Int', part: 'Option[Bytes]', who: 'Option[String]', why: 'String', line: 'Live', reply: 'Option[String]'
});
const typeOfEach = source => infer.inferredBindings(source, kestrel.parseDocument(source)).find(b => b.name === 'each').type;
assert.strictEqual(typeOfEach('class Down { has Iterator\n    public mut function next() : Option[double] with Effects = None\n}\nclass Range { has Iterable\n    public function items() : Down = Down()\n}\nlet all := Range()\nfor (each in all) { }\n'), 'double');
assert.strictEqual(typeOfEach('class Plain {\n    public function items() : Int = 1\n}\nlet all := Plain()\nfor (each in all) { }\n'), '');
// The formatter breaks a long result after its `or`.
assert.strictEqual(kestrel.parseDocument('function load(a : Int) : List[Int] or\n    Error with Effects {\n    return [a]\n}\n').functions[0].result, 'List[Int] or Error with Effects');
// Text inside a block or raw string never reads as code, and an unclosed quote ends with its line.
assert.strictEqual(kestrel.sanitize('a """x "y" {\n z""" b').trim().replace(/ +/g, ' '), 'a b');
assert.strictEqual(kestrel.sanitize('r"\\" + b').trim().replace(/ +/g, ' '), 'r + b');
assert.strictEqual(kestrel.sanitize('let a := "x\nlet b := 1').split('\n')[1], 'let b := 1');

console.log('kestrel inference tests pass');

const phaseTwoTensors = [
  ['let a := Tensor.ones((2, 3))\nlet b := a + 2.0\n', 'Tensor[double, (2, 3)]'],
  ['let a := Tensor.ones((2, 3))\nlet b := 2.0 - a\n', 'Tensor[double, (2, 3)]'],
  ['let n := 2\nlet a := Tensor.ones((n, 3))\nlet b := a + a\n', 'DynTensor[double]'],
  ['let n := 2\nlet a := Tensor.ones((n, 3))\nlet b := 2.0 * a\n', 'DynTensor[double]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a + Tensor.ones((3, 2))\n', ''],
  ['let a := Tensor.ones((2, 3))\nlet b := a - 1\n', 'Tensor[double, (2, 3)]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.rank()\n', 'Int'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.shape()\n', 'Array[Int]'],
  ['let n := 2\nlet a := Tensor.ones((n, 3))\nlet b := a.count()\n', 'Int'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.debug()\n', 'String'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.map(x => x * 0.5)\n', 'Tensor[double, (2, 3)]'],
  ['let n := 2\nlet a := Tensor.ones((n, 3))\nlet b := a.map(x => x + 1.0)\n', 'DynTensor[double]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.map(x => 1)\n', 'Tensor[double, (2, 3)]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.map(x => 1 + 1)\n', 'Tensor[double, (2, 3)]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.reshape((3, 2))\n', 'Tensor[double, (3, 2)]'],
  ['let a := Tensor.ones((2, 3))\nlet n := 3\nlet b := a.reshape((n, 2))\n', 'DynTensor[double]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.reshape((3, 3))\n', ''],
  ['let a := Tensor.ones((1,))\nlet b := a.reshape(())\n', 'Tensor[double, ()]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.sum()\n', 'double'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.mean(axis: 0)\n', 'Tensor[double, (3,)]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.min(axis = 1)\n', 'Tensor[double, (2,)]'],
  ['let a := Tensor.ones((2, 3))\nlet axis := 1\nlet b := a.max(axis: axis)\n', 'DynTensor[double]'],
  ['let a := Tensor.ones((3,))\nlet b := a.sum(axis: 0)\n', 'double'],
  ['let n := 3\nlet a := Tensor.ones((n,))\nlet b := a.sum(axis: 0)\n', 'DynTensor[double]'],
  ['let a := Tensor.ones((2, 3))\nlet b := a.sum(axis: 2)\n', ''],
  ['let a := Tensor.ones((2, 3))\nlet b := a.mean(axis: -1)\n', ''],
  ['let a := Tensor.ones((2, 3))\nlet b := a[1, 2]\n', 'double'],
  ['let a := Tensor.ones((2, 3))\nlet b := a[1, :]\n', 'Tensor[double, (3,)]'],
  ['let a := Tensor.ones((5, 6))\nlet b := a[1:3, 2:4]\n', 'Tensor[double, (2, 2)]'],
  ['let a := Tensor.ones((5, 6))\nlet i := 2\nlet b := a[i:, :]\n', 'DynTensor[double]'],
  ['let a := Tensor.ones((5, 6))\nlet b := a[:2, 3:]\n', 'Tensor[double, (2, 3)]'],
  ['let b := Tensor.filled(value = 0.5, shape = (2, 3))\n', 'Tensor[double, (2, 3)]'],
  ['function f(v : DynTensor[double]) : void {\nlet b := v.checkShape(3)?\n}\n', 'Tensor[double, (3,)]']
];
for (const [source, expected] of phaseTwoTensors) {
  const inferred = infer.inferredBindings(source, kestrel.parseDocument(source));
  assert.strictEqual(inferred[inferred.length - 1].type, expected, source);
}

// Conversion constructors and uppercase values retain their types through chains.
for (const [source, expected] of [
  ['let X := Tensor([0, 0])', 'Tensor[double, (2,)]'],
  ['let X := Tensor([0, 0], shape = (1, 2))', 'Tensor[double, (1, 2)]'],
  ['let X := Tensor([1 + 1, 2])', 'Tensor[double, (2,)]'],
  ['let X := Tensor([0x10, 0x20])', 'Tensor[double, (2,)]'],
  ['let X := Tensor([-1, 2])', 'Tensor[double, (2,)]'],
  ['let X := Tensor([1_000, 2_000])', 'Tensor[double, (2,)]'],
  ['let X := Tensor([9007199254740992, 0])', 'Tensor[double, (2,)]'],
  ['let X := Tensor([9007199254740993, 0])', ''],
  ['let n := 5\nlet X := Tensor([n, n])', ''],
  ['let X := Tensor(Array([0, 0]))', ''],
  ['let X := Tensor([0, 0])\nlet Y := X[0]', 'double'],
  ['let X := Tensor([0, 0])\nlet Y := X + 1', 'Tensor[double, (2,)]'],
  ['let X := Tensor([0, 0])\nlet Y := X.copy()', 'Tensor[double, (2,)]'],
  ['let X_c := Tensor([0, 0])', 'Tensor[double, (2,)]'],
  ['let X_c := Tensor([1.0, 2.0, 3.0, 4.0], shape = (2, 2))', 'Tensor[double, (2, 2)]'],
  ['let X := Tensor([1.0, 2.0])\nlet Row := X[0]', 'double'],
  ['let X := Tensor([1.0, 2.0])\nlet Copy := X.copy()', 'Tensor[double, (2,)]'],
  ['let X := Tensor([1.0, 2.0])\nlet Shape := X.shape()', 'Array[Int]'],
  ['let X := Tensor([1.0, 2.0])\nlet Y := X.broadcastTo(X.shape())', 'DynTensor[double]'],
  ['let Shape := Array([2, 1])\nlet X := Tensor([1.0, 2.0], shape = Shape)', 'DynTensor[double]'],
  ['let Shape := Array([2, 1])\nlet X := Tensor.ones(Shape)', 'DynTensor[double]'],
  ['let X := Tensor([1.0, 2.0])\nlet Y := X.reshape(Array([1, 2]))', 'DynTensor[double]'],
  ['let X := Tensor([1.0, 2.0])\nlet Y := X.transpose(Array([0]))', 'DynTensor[double]'],
  ['let X := Tensor([1.0, 2.0], shape = (3, 2))', ''],
  ['let X := Tensor([])', 'Tensor[double, (0,)]'],
  ['let X := Tensor([1.0, 2.0]).reshape((1, 2))', 'Tensor[double, (1, 2)]'],
  ['let A := Array([1, 2, 3])', 'Array[Int]'],
  ['let D := double(1 + 2)', 'double'],
  ['let S := String(3)', 'String'],
  ['let D := double("3")', '']
]) {
  assert.strictEqual(infer.inferredBindings(source, kestrel.parseDocument(source)).at(-1).type, expected, source);
}

for (const [expression, expected] of [
  ['X / 2.0', 'Tensor[double, (2, 3)]'],
  ['X.divide(2.0)', 'Tensor[double, (2, 3)]'],
  ['X / 2', 'Tensor[double, (2, 3)]'], ['2.0 / X', ''], ['X / X', '']
]) {
  const source = `let X := Tensor.ones((2, 3))\nlet result := ${expression}\n`;
  assert.strictEqual(infer.inferredBindings(source, kestrel.parseDocument(source)).at(-1).type, expected, source);
}
const dynamicDivision = 'let dims := Array([2, 3])\nlet X := Tensor.ones(dims)\nlet result := X / 2.0\n';
assert.strictEqual(infer.inferredBindings(dynamicDivision, kestrel.parseDocument(dynamicDivision)).at(-1).type, 'DynTensor[double]');

// std.kesdas: constructors, column lookups, chained methods and fields.
const kesdasSource = `import std.kesdas.{Series, DataFrame, readCsv}
let sales := DataFrame([
    Series(["north", "south"], name = "region"),
    Series([1, 2], name = "units"),
])
let units := sales.col("units")?
let total := units.sum()
let value := total.asDouble()
let groups := sales.groupBy("region")?
let grouped := groups.sum()
let ordered := sales.sortValues("units")?
let row := sales.row(0)
let shape := sales.shape()
let names := sales.names
let first := sales.get("units")?
let parsed := DataFrame.parseCsv("v\\n1\\n")
let loaded := readCsv("data.csv")?
let scaled := units * 2.0
let one := units.iloc(0)
let many := units.iloc([0, 1])
let rolled := units.rolling(2).mean()
let upper := units.str().upper()
let failed := sales.col("missing")
`;
const kesdasTypes = Object.fromEntries(
  infer.inferredBindings(kesdasSource, kestrel.parseDocument(kesdasSource)).map(binding => [binding.name, binding.type])
);
for (const [name, type] of Object.entries({
  sales: 'DataFrame',
  units: 'Series',
  total: 'Scalar',
  value: 'double',
  groups: 'GroupBy',
  grouped: 'DataFrame',
  ordered: 'DataFrame',
  row: 'Series',
  shape: '(Int, Int)',
  names: 'List[String]',
  first: 'Series',
  parsed: 'DataFrame',
  loaded: 'DataFrame',
  scaled: 'Series',
  one: 'Scalar',
  many: 'Series',
  rolled: 'Series',
  upper: 'Series',
  failed: 'Series or Error'
})) {
  assert.strictEqual(kesdasTypes[name], type, `kesdas ${name} should infer ${type}`);
}

// An overload is chosen by argument count, so a subset call keeps its `or Error` result.
const dropSource = 'import std.kesdas.{Series, DataFrame}\nlet df := DataFrame([Series([1], name = "v")])\nlet all := df.dropNa()\nlet some := df.dropNa(["v"])?\nlet unique := df.dropDuplicates(["v"])?\n';
const dropTypes = Object.fromEntries(
  infer.inferredBindings(dropSource, kestrel.parseDocument(dropSource)).map(binding => [binding.name, binding.type])
);
assert.strictEqual(dropTypes.all, 'DataFrame');
assert.strictEqual(dropTypes.some, 'DataFrame');
assert.strictEqual(dropTypes.unique, 'DataFrame');

// A `?` receiver keeps its success type through a member chain, as `df.col("x")?.mean()` does.
const kesdasChain = 'import std.kesdas.{DataFrame, Series}\nlet df := DataFrame([Series([1], name = "v")])\nlet mean := df.col("v")?.mean().asDouble()\n';
assert.strictEqual(infer.inferredBindings(kesdasChain, kestrel.parseDocument(kesdasChain)).at(-1).type, 'double');

// A namespace import keeps qualified constructors and functions typed.
const namespaceKesdas = `import std.kesdas as kd
let df := kd.DataFrame([kd.Series([1, 2], name = "v")])
let column := df.col("v")?
let loaded := kd.readCsv("data.csv")?
let empty := kd.DataFrame.empty()
`;
const namespaceTypes = Object.fromEntries(
  infer.inferredBindings(namespaceKesdas, kestrel.parseDocument(namespaceKesdas)).map(binding => [binding.name, binding.type])
);
assert.strictEqual(namespaceTypes.df, 'DataFrame');
assert.strictEqual(namespaceTypes.column, 'Series');
assert.strictEqual(namespaceTypes.loaded, 'DataFrame');
assert.strictEqual(namespaceTypes.empty, 'DataFrame');

// A member dot after `?` keeps the unwrapped call as the receiver expression.
const questionImport = 'import std.kesdas.{Series, DataFrame}\n';
const questionSource = `${questionImport}let df := DataFrame([Series([1], name = "v")])\ndf.col("v")?.`;
assert.strictEqual(infer.memberReceiverExpression(questionSource, questionSource.length), 'df.col("v")?');

// Without ?, a Series-or-Error offers no Series members and no inferred result.
const unionSource = 'import std.kesdas.{Series, DataFrame}\nlet df := DataFrame([Series([1], name = "v")])\nlet bad := df.col("v").sum()\n';
assert.strictEqual(infer.inferredBindings(unionSource, kestrel.parseDocument(unionSource)).at(-1).type, '');

// Tuple destructuring names each component of the right side's tuple type.
const tupleSource = `function pair() : (Int, double) = (1, 2.0)
let (whole, part) := pair()
let (ignored, second) := (1, 2.0)
let (_, wildcard) := (1, 2.0)
`;
const tupleTypes = Object.fromEntries(
  infer.inferredBindings(tupleSource, kestrel.parseDocument(tupleSource)).map(binding => [binding.name, binding.type])
);
assert.strictEqual(tupleTypes.whole, 'Int');
assert.strictEqual(tupleTypes.part, 'double');
assert.strictEqual(tupleTypes.second, 'double');
assert.strictEqual(tupleTypes.ignored, 'Int');
assert.strictEqual(tupleTypes.wildcard, 'double');

// The ML split helpers return tuples, so their components keep the tensor and index types.
const splitSource = `import std.ml.{trainTestSplit, foldIndices}
import std.random.{Rng}
let X := Tensor([0, 0, 1, 1], shape = (2, 2))
let y := Tensor([0, 0])
let rng := Rng.seeded(1)
let (trainingX, testingX, trainingY, testingY) := trainTestSplit(X, y, 1, rng)
let (foldTrain, foldTest) := foldIndices(4, 2, 0)
`;
const splitTypes = Object.fromEntries(
  infer.inferredBindings(splitSource, kestrel.parseDocument(splitSource)).map(binding => [binding.name, binding.type])
);
for (const name of ['trainingX', 'testingX', 'trainingY', 'testingY']) {
  assert.strictEqual(splitTypes[name], 'DynTensor[double]', `trainTestSplit gives ${name}`);
}
assert.strictEqual(splitTypes.foldTrain, 'Array[Int]');
assert.strictEqual(splitTypes.foldTest, 'Array[Int]');

// A call with an open slot is a function waiting for that slot, not the result.
const partialSource = `function add(a : double, b : double) : double = a + b
let second := add(1.0, _)
let first := add(_, 2.0)
let both := add(_, _)
class C {
    new() {}
    public function m(v : Int, w : double) : String = "x"
}
let c := C()
let method := c.m(1, _)
`;
const partialTypes = Object.fromEntries(
  infer.inferredBindings(partialSource, kestrel.parseDocument(partialSource)).map(binding => [binding.name, binding.type])
);
assert.strictEqual(partialTypes.second, '(b : double) -> double');
assert.strictEqual(partialTypes.first, '(a : double) -> double');
assert.strictEqual(partialTypes.both, '(a : double, b : double) -> double');
assert.strictEqual(partialTypes.method, '(w : double) -> String');

// Open slots are inferred only where the compiler accepts them. A conversion
// name and an overloaded intrinsic keep no partial type.
const refusedPartials = `let sqrtPartial := sqrt(_)
let absPartial := abs(_)
let doublePartial := double(_)
let tensorPartial := Tensor(_)
let tensorFactoryPartial := Tensor.zeros(_)
let tensorMethodPartial := Tensor.zeros((2, 2)).reshape(_)
let rangePartial := range(_)
`;
const refusedPartialTypes = Object.fromEntries(
  infer.inferredBindings(refusedPartials, kestrel.parseDocument(refusedPartials)).map(binding => [binding.name, binding.type])
);
assert.strictEqual(refusedPartialTypes.sqrtPartial, '');
assert.strictEqual(refusedPartialTypes.absPartial, '');
assert.strictEqual(refusedPartialTypes.doublePartial, '');
assert.strictEqual(refusedPartialTypes.tensorPartial, '');
assert.strictEqual(refusedPartialTypes.tensorFactoryPartial, '');
assert.strictEqual(refusedPartialTypes.tensorMethodPartial, '');
assert.strictEqual(refusedPartialTypes.rangePartial, '(stop : Int) -> Lazy[Int]');

// A lambda parameter's type may hold a tensor shape, whose parentheses must not
// hide the arrow. Hovering `f` and `fgrad` then shows the function type.
const gradient = `import linalg

let f := (x : Tensor[double, (2, )] => x[0]**2 - 3*x[0] + x[1]**2 - x[0]*x[1])
let fgrad := (x : Tensor[double, (2, )]) => Tensor([2*x[0] - x[1] - 3, 2*x[1] - x[0]])
let mut x := Tensor([1, 1])
let epsilon := 0.5
`;
const gradientTypes = Object.fromEntries(
  infer.inferredBindings(gradient, kestrel.parseDocument(gradient)).map(binding => [binding.name, binding.type])
);
assert.strictEqual(gradientTypes.f, '(Tensor[double, (2, )]) -> double');
assert.strictEqual(gradientTypes.fgrad, '(Tensor[double, (2, )]) -> Tensor[double, (2,)]');

// A function with no written result has one inferred from its body: a block
// body answers with its returns, an expression body is the result, and void
// when nothing is returned. Recursion, async bodies and returns of different
// types leave the result unknown.
function bindingTypes(source) {
  return Object.fromEntries(
    infer.inferredBindings(source, kestrel.parseDocument(source)).map(binding => [binding.name, binding.type])
  );
}
assert.strictEqual(bindingTypes('function xd(x : Int) { return x * x }\nlet squared := xd(2)\n').squared, 'Int');
assert.strictEqual(bindingTypes('function twice(n : Int) = n * 2\nlet doubled := twice(3)\n').doubled, 'Int');
assert.strictEqual(bindingTypes('function log() { print(1) }\nlet nothing := log()\n').nothing, 'void');
assert.strictEqual(bindingTypes('function loop() = loop()\nlet gone := loop()\n').gone, '');
assert.strictEqual(bindingTypes('async function square(n : Int) = n * n\nlet task := square(2)\n').task, '');
assert.strictEqual(
  bindingTypes('function mixed(b : Bool) {\n  if b { return 1 }\n  return 2.5\n}\nlet value := mixed(true)\n').value,
  ''
);
assert.strictEqual(
  bindingTypes('function pick(b : Bool) {\n  if b { return 1 }\n  return 0\n}\nlet choice := pick(true)\n').choice,
  'Int',
  'returns in different branches share one type'
);
assert.strictEqual(
  bindingTypes('let base := 10\nfunction addOne(n : Int) = n + base\nlet sum := addOne(1)\n').sum,
  'Int',
  'the body sees the declarations around the function'
);

// A declaration from another file keeps offsets in that file, so the editor
// cannot read its body from this document's text.
const local = kestrel.parseDocument('function local(x : Int) = x * 2\nlet a := local(1)\n');
const foreign = kestrel.parseDocument('function gone(x : Int) = x * 2\n');
const augmented = kestrel.withDeclarations(local, { functions: [foreign.functions[0]] });
assert.strictEqual(
  infer.inferredResult(augmented.functions.find(fn => fn.name === 'gone'), augmented, 0),
  '',
  'an imported body is not read from the wrong text'
);
assert.strictEqual(
  infer.inferredResult(local.functions[0], local, 0),
  'Int',
  'a local body still reads'
);

// `reshape` settles one -1 dimension from the element count, as the checker does.
assert.strictEqual(
  bindingTypes('let t : Tensor[double, (6,)] := Tensor.ones((6,))\nlet r := t.reshape((3, -1))\n').r,
  'Tensor[double, (3, 2)]'
);
assert.strictEqual(
  bindingTypes('let t : Tensor[double, (0,)] := Tensor.zeros((0,))\nlet r := t.reshape((3, -1))\n').r,
  'Tensor[double, (3, 0)]'
);
assert.strictEqual(
  bindingTypes('let t : Tensor[double, (7,)] := Tensor.ones((7,))\nlet r := t.reshape((3, -1))\n').r,
  '',
  'a count that does not divide leaves the result unknown'
);
assert.strictEqual(
  bindingTypes('let t : Tensor[double, (6,)] := Tensor.ones((6,))\nlet r := t.reshape((-1, -1))\n').r,
  '',
  'two -1 dimensions leave the result unknown'
);
assert.strictEqual(
  bindingTypes('let t : Tensor[double, (6,)] := Tensor.ones((6,))\nlet missing := -1\nlet r := t.reshape((3, missing))\n').r,
  'DynTensor[double]',
  'a shape built at run time settles there'
);

// A trait gives its classes and its type parameters operators and static methods.
const lawText = `trait Monoid {
    function multiply(other : Self) : Self
    function negate() : Self
    static function one() : Self
    theorem assoc(a b c : Self) : (a * b) * c = a * (b * c)
    theorem oneTimes(a : Self) : Self.one() * a = a
}
class Shift {
    has Monoid
    public final n : Int
    new(n : Int) { this.n = n }
    public function multiply(other : Shift) : Shift = Shift(this.n + other.n)
    public function negate() : Shift = Shift(-this.n)
    public static function one() : Shift = Shift(0)
    theorem assoc(a b c : Shift) : (a * b) * c = a * (b * c) { rfl }
}
function product[M : Monoid](items : List[M], start : M) : M {
    let mut result := M.one()
    let both := start * result
    let less := -both
    return result
}
let moved := Shift(1) * Shift(2) * Shift.one()
let back := -moved
let plain := 2 * 3
`;
const lawModel = kestrel.parseDocument(lawText);
const lawTypes = Object.fromEntries(infer.inferredBindings(lawText, lawModel).map(item => [item.name, item.type]));
assert.deepStrictEqual(lawTypes, { result: 'M', both: 'M', less: 'M', moved: 'Shift', back: 'Shift', plain: 'Int' });
const extended = `extend Int {
    static function one() : Int = 1
    function half(n : Int) : double = double(n) / 2.0
}
extend List {
    function second[T](xs : List[T]) : Option[T] = xs.get(1)
}
let unit := Int.one()
let part := 5.half()
let next := ["a", "b"].second()
`;
const extendedTypes = Object.fromEntries(infer.inferredBindings(extended, kestrel.parseDocument(extended)).map(item => [item.name, item.type]));
assert.deepStrictEqual(extendedTypes, { unit: 'Int', part: 'double', next: 'Option[String]' });
// `??` takes one layer off.
const layers = `function load(n : Int) : Option[String] or Error = None
let port := parseInt("1") ?? 8080
let maybe := load(1) ?? None
let text := (load(1) ?? None) ?? "guest"
`;
const layerTypes = Object.fromEntries(infer.inferredBindings(layers, kestrel.parseDocument(layers)).map(item => [item.name, item.type]));
assert.deepStrictEqual(layerTypes, { port: 'Int', maybe: 'Option[String]', text: 'String' });
// The same for types that the file or the library declares, and a view of a number is the number.
const declared = `import std.random.{Rng}
record Point(x : double, y : double)
class Shape {
    public var n : Int = 0
    new() {}
}
class Cube extends Shape { new() { super() } }
extend Point {
    function dot(p : Point, q : Point) : double = p.x * q.x + p.y * q.y
    static function origin() : Point = Point(0.0, 0.0)
}
extend Shape { function twice(s : Shape) : Int = s.n * 2 }
extend List { function second[T](xs : List[T]) : Option[&T] = xs.get(1) }
let made := Point.origin()
let size := Point(1.0, 2.0).dot(made)
let two := Cube().twice()
let word := ["a", "b"].second() ?? ""
let shape := [Shape()].second()
let mut rng := Rng.seeded(7)
let pick := rng.choice(["a"])
let mixed := rng.shuffled([1, 2])
`;
const declaredTypes = Object.fromEntries(infer.inferredBindings(declared, kestrel.parseDocument(declared)).map(item => [item.name, item.type]));
assert.deepStrictEqual(declaredTypes, {
  n: 'Int', made: 'Point', size: 'double', two: 'Int', word: 'String', shape: 'Option[&Shape]',
  rng: 'Rng', pick: 'Option[String]', mixed: 'List[Int]'
});
// A number times a vector is a vector. Two vectors have no product.
const vectorText = `import std.algebra.{Field, VectorSpace}
import std.rat.{Rat}
class Shift {
    has VectorSpace[Rat]
    public final x : Rat
    new(x : Rat) { this.x = x }
    public function scale(by : Rat) : Shift = Shift(by * this.x)
}
function twice[K : Field, V : VectorSpace[K]](x : K, v : V) : V {
    let once := x * v
    let more := 2 * once
    let none := v * x
    return more
}
let third : Rat = 1 / 3
let moved := third * Shift(third)
let doubled := 2 * moved
let plain := 2 * 3
`;
const vectorTypes = Object.fromEntries(infer.inferredBindings(vectorText, kestrel.parseDocument(vectorText)).map(item => [item.name, item.type]));
assert.deepStrictEqual(vectorTypes, { once: 'V', more: 'V', none: '', third: 'Rat', moved: 'Shift', doubled: 'Shift', plain: 'Int' });
// Brackets inside the type parameters do not hide a declaration.
const nested = kestrel.parseDocument('theorem same[K : Field, V : Inner[Pair[K, List[K]]]](v : V) : v = v by { rfl }\n');
assert.deepStrictEqual(nested.theorems.map(item => [item.name, item.parameters.map(parameter => parameter.type)]), [['same', ['V']]]);
// A law ends with its statement, and a proof inside a class is still a proof.
const law = lawModel.theorems.find(item => item.owner === 'Monoid' && item.name === 'assoc');
assert.strictEqual(law.result, '(a * b) * c = a * (b * c)');
assert.ok(law.end < lawText.indexOf('theorem oneTimes'));
assert.strictEqual(kestrel.proofScriptAt(lawText, lawText.indexOf('rfl')), true);
assert.strictEqual(kestrel.proofScriptAt(lawText, lawText.indexOf('this.n = n')), false);
assert.strictEqual(kestrel.proofScriptAt(lawText, lawText.indexOf('let both')), false);

// A quotient is a type with methods, and its laws are proofs.
const weekText = `quotient Week = Int by near {
    theorem symmetric(a b : Int, h : near(a, b)) : near(b, a) by { rfl }
    public function next() : Week = Week.of(Week.raw(this) + 1)
    public static function first() : Week = Week.of(0)
}
let monday := Week.first()
let tuesday := monday.next()
let quotient := 7
let less := quotient - 1
`;
const weekModel = kestrel.parseDocument(weekText);
const weekTypes = Object.fromEntries(infer.inferredBindings(weekText, weekModel).map(item => [item.name, item.type]));
assert.deepStrictEqual(weekTypes, { monday: 'Week', tuesday: 'Week', quotient: 'Int', less: 'Int' });
assert.strictEqual(kestrel.proofScriptAt(weekText, weekText.indexOf('rfl')), true);

// Shapes that real files use. The compiler's own hint for each one is the expected type.
{
  const source = `async function identity[T](x : T) : T { x }
function pairUp[A, B](move a : A, move b : B) : List[(A, B)] = [(a, b)]
scope {
    let later := identity("a")
    let settled := await later
    print(settled)
}
let paired := pairUp(1, "b")
let below :=
    paired.length() * 2
let wide := below > 1 ||
    below == 7
let picked := if wide then (if below > 3 then "a" else "b") else "c"
let empty := if wide then [] else [1]
let bits := (below >> 1) & 3 | below << 2
for ((number, text) in paired) { print(number) }
let unwrapped := match paired.first() { Some(pair) => pair, None => (0, "") }
let word := "plus"
let after := word.length()
`;
  const model = kestrel.parseDocument(source);
  const types = Object.fromEntries(infer.inferredBindings(source, model).map(binding => [binding.name, binding.type]));
  assert.deepStrictEqual(types, {
    later: 'Task[String]', settled: 'String', paired: 'List[(Int, String)]', below: 'Int', wide: 'Bool',
    picked: 'String', empty: 'List[Int]', bits: 'Int', number: 'Int', text: 'String',
    unwrapped: '(Int, String)', word: 'String', after: 'Int'
  });
}
