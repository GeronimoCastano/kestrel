//! What a program with a large state asks of the language: a call may change what it borrows
//! from between its reads, names may be mutable one by one, and modules may import each other.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn start(files: &[(&str, &str)]) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, source) in files {
        std::fs::write(directory.path().join(name), source).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", files[0].0])
        .current_dir(directory.path())
        .output()
        .unwrap()
}
fn prints(files: &[(&str, &str)], expected: &str) {
    let output = start(files);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.replace("\r\n", "\n"), expected, "{errors}");
}

/// A place is read when the call starts, so an argument may change the owner before that.
#[test]
fn arguments_may_change_what_another_argument_names() {
    prints(
        &[(
            "main.kes",
            r####"class Item { public var n : Int = 0
 public new(n : Int) { this.n = n }
 public mut function set(n : Int) : void { this.n = n } }
class Tab { public var a : Int = 0
 public new(a : Int) { this.a = a } }
class T { public var ns : Array[Int] = Array.empty()
    public var its : Array[Item] = Array.empty()
    public var other : Array[Item] = Array.empty()
    public var map : MutMap[Int, Int] = MutMap()
    public var one : Item = Item(5)
    public mut function next() : Int { for (i in 0..40) { this.ns.append(i); this.its.append(Item(i)); this.map.put(i, i) }
      this.one = Item(77)
      this.ns.length() }
    public mut function go() : void with Effects {
      this.ns.append(this.next())
      this.map.put(this.next(), this.next())
      this.one.set(this.next())
      print(count(this.ns, this.next()), size(this.its, this.next()), read(this.one, this.next()))
      let peek := () => this.ns.length() + this.its[0].n
      this.next()
      print(peek())
      this.next()
      print(peek())
    }
}
function count(xs : Array[Int], n : Int) : Int = xs[xs.length() - 1] + n
function size(xs : Array[Item], n : Int) : Int = xs[xs.length() - 1].n + n
function read(x : Item, n : Int) : Int = x.n + n
function put(mut t : T, k : Int, tab : Tab) : Int { t.ns.append(k); t.ns.length() + tab.a }
function deep(mut t : T, d : Int) : Int = if d == 0 then 0 else put(t, deep(t, d - 1), Tab(t.next()))
function pair(mut a : Item, b : Item) : void { a.n += b.n }
function both(mut t : T) : void { pair(t.its[1], t.other[0]); pair(t.one, t.other[0]); t.its[1].set(t.other[0].n) }
function local() : void with Effects {
  let mut xs : Array[Int] = Array.empty()
  let mut m : MutMap[Int, Int] = MutMap()
  let mut o := T()
  let len := () => xs.length() + m.length() + o.ns.length()
  for (i in 0..100) { xs.append(i); m.put(i, i); o.next() }
  print(len())
  o.next()
  xs.append(3)
  print(len())
}
let mut t := T()
t.other.append(Item(100))
t.go()
print(put(t, 3, Tab(t.next())), deep(t, 5))
both(t)
print(t.its[1].n, t.one.n)
local()
let mut g : Array[Int] = Array.empty()
let last := () => g[g.length() - 1]
for (i in 0..100) { g.append(i) }
print(last())
"####,
        )],
        r####"240 280 358
321
361
803 1213
100 177
4200
4241
99
"####,
    );
}

/// These would read an item after its Array moved, or a value while something changes it.
#[test]
fn a_borrow_that_a_change_would_break_is_refused() {
    let head = r####"class Item { public var n : Int = 0
 public new(n : Int) { this.n = n }
 public mut function set(n : Int) : void { this.n = n } }
class T { public var its : Array[Item] = Array.empty()
    public var one : Item = Item(5)
    public mut function next() : Int { this.its.append(Item(1)); this.one = Item(2); this.its.length() }
    public mut function each(act : (Int) -> void) : void { for (i in 0..this.its.length()) { act(i) } } }
function read(x : Item, n : Int) : Int = x.n + n
function pair(mut a : Item, b : Item) : void { a.n += b.n }
function take(move t : T) : void { }
function both(mut t : T, act : () -> Int) : Int = t.next() + act()
"####;
    for (name, code) in [
        (
            "alias",
            r####"function go(mut t : T) : Int { let it := t.one
 read(it, t.next()) + it.n }"####,
        ),
        (
            "callarg",
            r####"function go(mut t : T) : Int = both(t, () => t.its[0].n)"####,
        ),
        (
            "capview",
            r####"function go(mut t : T) : Int { let a := t.its
 let f := () => a[0].n
 t.next()
 f() }"####,
        ),
        (
            "item",
            r####"function go(mut t : T) : Int = read(t.its[0], t.next())"####,
        ),
        (
            "itemclosure",
            r####"function go(mut t : T) : Int { let f := (x : Item) => x
 let y := f(t.its[0])
 t.next()
 y.n }"####,
        ),
        (
            "lent",
            r####"function go(mut t : T) : Int { let f := () => t.its[0]
 let x := f()
 t.next()
 x.n }"####,
        ),
        (
            "lentlist",
            r####"function go(t : T) : List[Item] { let f := (i : Int) => t.its[i]
 [f(0)] }"####,
        ),
        (
            "loop",
            r####"function go(mut t : T) : Int { let mut s := 0
 for (it in t.its) { s += read(it, t.next()) }
 s }"####,
        ),
        (
            "member",
            r####"function go(mut t : T) : void { t.one.set(t.its[0].n); pair(t.one, t.one) }"####,
        ),
        (
            "moved",
            r####"function go() : Int { let mut t := T()
 let f := () => t.its.length()
 take(t)
 f() }"####,
        ),
        (
            "reassign",
            r####"function go() : Int { let mut t := T()
 let f := () => t.its.length()
 t = T()
 f() }"####,
        ),
        (
            "recv",
            r####"function go(mut t : T) : void { t.its[0].set(t.next()) }"####,
        ),
        (
            "view",
            r####"function go(mut t : T) : Int { let it := t.its[0]
 let f := () => it.n
 t.next()
 f() }"####,
        ),
        (
            "callback",
            r####"function go(mut t : T) : void { t.each(i => { let _ := t.next() }) }"####,
        ),
    ] {
        let source = format!("{head}{code}\n");
        let checked = kestrel::checker::check(&kestrel::parse_file("main.kes", source));
        assert!(!checked.is_ok(), "{name} is accepted:\n{code}");
    }
}

#[test]
fn one_import_names_several_standard_modules_and_a_pattern_changes_some_names() {
    let source = r####"import std.{json, fs as files,
    time}
let pair := (1, "b")
let (mut a, b) := pair
a += 1
print(a, b, json.stringify(json.Json.JNull), files.exists("/nope"))
let ((mut x, y), z) := ((1, 2), 3)
x = 9
print(x, y, z)
const E1 : List[Int] = [5, 6]
print(E1[b.length()], E1[E1[0] - 4])
"####;
    prints(
        &[("main.kes", source)],
        r####"2 b null false
9 2 3
6 6
"####,
    );
    let output = start(&[("main.kes", "let (mut a, b) := (1, 2)\nb = 3\na = b\n")]);
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        !output.status.success() && errors.contains("`b`"),
        "{errors}"
    );
}

/// `NAMES[b]` reads an item whichever file declares the constant, while `SQL[Int]` names a type.
#[test]
fn a_constant_of_another_file_takes_an_index() {
    prints(
        &[
            (
                "main.kes",
                r####"import m.{ASCII}
import m
let b := 1
print(ASCII[b], ASCII[b - 1], m.ASCII[b - 1], m.ASCII[b])
class SQL[T] { public var v : T
 public new(move v : T) { this.v = v } }
let s := SQL[Int](3)
print(s.v, f"{ASCII[b - 1]}")
"####,
            ),
            (
                "m.kes",
                "public const ASCII : List[String] = [\"a\", \"b\", \"c\"]\n",
            ),
        ],
        r####"b a a b
3 a
"####,
    );
}

/// The files say through the types of their bodies what a result borrows, not only their headers.
#[test]
fn files_that_import_each_other_know_what_a_call_borrows() {
    let (a, b) = (
        r####"import b.{make, B, name}
public class A { public var text : String = "a"
 public var bs : Array[B] = Array.empty() }
public function all(app : A) : List[B] = [make(app, 1), make(app, 2)]
public function row(mut app : A) : Int { let n := make(app, 3)
 app.text = "z"
 n.n }
"####,
        r####"import a.{A}
public class B { public var n : Int = 0
 public new(n : Int) { this.n = n } }
public function make(app : A, n : Int) : B = B(n + app.text.length())
public function name(app : A) : String = app.text
"####,
    );
    prints(
        &[
            (
                "main.kes",
                r####"import a.{A, all, row}
let mut x := A()
print(all(x).length(), row(x))
"####,
            ),
            ("a.kes", a),
            ("b.kes", b),
        ],
        "2 4\n",
    );
    let lends = b.replace(
        "public function name",
        "public function first(app : A) : B = app.bs[0]\npublic function name",
    );
    let keeps = "import a.{A}\nimport b.{B, first}\nfunction go(mut x : A) : Int { let f := first(x)\n x.bs = Array.empty()\n f.n }\nprint(go(A()))\n";
    let output = start(&[("main.kes", keeps), ("a.kes", a), ("b.kes", &lends)]);
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        !output.status.success() && errors.contains("E_"),
        "{errors}"
    );
}

#[test]
fn two_places_exchange_their_values() {
    prints(
        &[(
            "main.kes",
            r####"import std.memory
class K { public var n : Int = 0
 public new(n : Int) { this.n = n } }
enum Wrap { One(K)
 Nothing }
class S { public var a : Array[K] = Array.empty()
    public var b : Array[K] = Array.empty()
    public var k : K = K(1)
    public var j : K = K(2)
    public var t : String = "left " * 3
    public var u : String = "right " * 3
    public var xs : List[Int] = [1, 2]
    public var ys : List[Int] = [3]
    public mut function flip() : void { memory.swap(this.a, this.b); memory.swap(this.k, this.j)
      memory.swap(this.t, this.u); memory.swap(this.xs, this.ys) }
    public mut function drain() : Array[K] = memory.replace(this.a, Array.empty())
}
function both(mut a : K, mut b : K) : void { memory.swap(a, b) }
let mut s := S()
for (i in 0..9) { s.a.append(K(i)) }
s.flip()
print(s.a.length(), s.b.length(), s.k.n, s.j.n, s.t, s.u, s.xs, s.ys)
memory.swap(s.b[0], s.b[8])
print(s.b[0].n, s.b[8].n, s.b[1].n)
both(s.k, s.b[3])
print(s.k.n, s.b[3].n)
memory.swap(s.a, s.b)
let old := s.drain()
print(old.length(), s.a.length(), old[8].n)
let mut n := 1
let mut m := 2
memory.swap(n, m)
print(n, m, memory.replace(n, 7), n)
let mut o : Option[Box[K]] = Some(box(K(5)))
let was := memory.replace(o, None)
print(was.isSome(), o.isSome())
let mut name := "ab" * 3
print(memory.replace(name, "z"), name)
s.b.truncate(3); s.b.truncate(9)
print(s.b.length())
let mut zs := [1, 2, 3, 4].toArray()
zs.truncate(2); print(zs.length()); zs.truncate(-1); print(zs.length())
"####,
        )],
        r####"0 9 2 1 right right right  left left left  [3] [1, 2]
8 0 1
3 2
9 0 0
2 1 2 7
true false
ababab z
0
2
0
"####,
    );
    // The place is a variable, a parameter or a field, and the value is fresh or has a name.
    prints(
        &[(
            "main.kes",
            r####"import std.memory
class C { public var a : Array[Int] = Array.empty()
  public new() { } }
function go(mut left : Array[Int]) : Array[Int] = memory.replace(left, [9].toArray())
let mut left := [2].toArray()
print(go(left), left)
let old := memory.replace(left, [8, 8].toArray())
print(old, left)
let c := C()
let more := memory.replace(c.a, [1, 2].toArray())
print(more, c.a)
let fresh := [7].toArray()
let last := memory.replace(c.a, fresh)
print(last, c.a)
"####,
        )],
        "[2] [9]\n[9] [8, 8]\n[] [1, 2]\n[1, 2] [7]\n",
    );
    let output = start(&[(
        "main.kes",
        "import std.memory\nlet mut x := [1].toArray()\nmemory.swap(x, x)\n",
    )]);
    assert!(!output.status.success());
}

#[test]
fn an_empty_list_an_error_and_a_chosen_range() {
    prints(
        &[(
            "main.kes",
            r####"class K { public var n : Int = 0 }
class Bag { public var ks : List[K] = [] }
let xs : List[K] = []
let ys := [K()]
print(xs == [], ys == [], [] == ys, xs != [], ys != [])
let b := Bag()
if b.ks == [] { print("none") }
print(parseInt("12a").isError(), parseInt("12").isError())
let x := parseInt("q")
if x.isError() { print("bad") }
function pick(up : Bool, n : Int) : List[Int] {
  let r := if up then 0..n else n..=n + 2
  let q := if up { if n > 3 { 1..2 } else { 5..3 } } else { n..n }
  [i for i in r] + [i for i in q]
}
print(pick(true, 4), pick(false, 4), pick(true, 0))
let a := 3
for (i in if a > 2 then 0..a else 0..1) { print(i) }
let z := if a > 5 then 1..=9223372036854775807 else -9223372036854775807 - 1..-9223372036854775807 - 1
print(z.length())
"####,
        )],
        r####"true false false false true
none
true false
bad
[0, 1, 2, 3, 1] [4, 5, 6] []
0
1
2
0
"####,
    );
}

#[test]
fn an_extension_of_a_module_that_is_not_imported_is_named() {
    let output = start(&[
        (
            "main.kes",
            r####"import m.{f}
print(f().twice())
"####,
        ),
        (
            "m.kes",
            r####"public record P(x : Int = 0)
extend P { public function twice(p : P) : Int = p.x * 2 }
public function f() : P = P(2)
"####,
        ),
    ]);
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        errors.contains("The module `m` adds `twice` to P"),
        "{errors}"
    );
}

#[test]
fn bytes_of_a_text_have_their_own_names() {
    prints(
        &[(
            "main.kes",
            r####"let t := "aéñb→b"
print(t.byteFind("b"), t.byteFind("b", 6), t.byteFind("z"), t.byteFind("", 20), t.byteFind("", 2), t.byteFind("b", -4))
print([t.byteOffset(i) for i in 0..=6], [t.charOffset(i) for i in 0..=11], [t.byteFloor(i) for i in -1..12])
print(t.checkedByteSlice(0, 3), t.checkedByteSlice(0, 2), t.checkedByteSlice(3, 1), t.checkedByteSlice(0, 99))
print((2.5).roundToInt(), (3.5).roundToInt(), (-1.5).floorToInt(), (1.2).ceilToInt(), "".byteFloor(3), "".byteFind(""))
"####,
        )],
        r####"Some(5) Some(9) None None Some(2) Some(5)
[0, 1, 3, 5, 6, 9, 10] [0, 1, 2, 2, 3, 3, 4, 5, 5, 5, 6, 6] [0, 0, 1, 1, 3, 3, 5, 6, 6, 6, 9, 10, 10]
Some(aé) None None None
3 4 -2 2 0 Some(0)
"####,
    );
}
