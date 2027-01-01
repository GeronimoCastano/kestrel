//! What three iPhone apps asked of the language and its library, and what must stay refused.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn kestrel(folder: &std::path::Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap()
}

fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    kestrel(directory.path(), &["run", "main.kes"])
}

fn shows(source: &str, expected: &str) {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

fn refuses(source: &str, code: &str) {
    let output = run(source);
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        !output.status.success() && said.contains(&format!("error[{code}]")),
        "{said}"
    );
}

#[test]
fn numbers_bytes_and_files() {
    shows(
        r###"import std.math
import std.fs
import std.binary
import std.http.{Response}
import std.encoding
print(0x9E3779B97F4A7C15, 0xFFFFFFFFFFFFFFFF)
print(0x9E3779B97F4A7C15.wrappingAdd(0x9E3779B97F4A7C15), (-3).wrappingMultiply(7), (-1).shiftRightUnsigned(60), 9223372036854775807.wrappingAdd(1))
print(1.0.exp(), Some(3).any(x => x > 2), Response(200, "{}").text())
let b := "abc".bytes()
for (x in b) { print(x) }
print(b[1], [x * 2 for x in b if x != 98], (b + "d".bytes()).decodeUtf8()?)
let mut c := b
c += "!".bytes()
print(c.decodeUtf8()?, c.map(x => x + 1).toList(), c.contains(33), c.filter(x => x > 97).map(x => x + 1).toList())
print([1]
    + [2]
    + [3], (5
    - 2
    * 2))
class Pad {
    var n : Int
    new() { this.n = 0 }
    public mut function move(x : Int) : void { this.n += x }
    public function then(x : Int) : Int = this.n + x
    public function has(x : Int) : Bool = this.n == x
}
extend Int { function then(a : Int, b : Int) : Int = a + b }
let mut p := Pad()
p.move(3)
print(p.then(4), p.has(3), 3.then(4))
fs.createDirs("t/a/b")?
fs.writeFile("t/a/f.txt", "x")?
fs.removeAll("t")?
fs.removeAll("t")?
print(fs.exists("t"))
let z := encoding.hexDecodeBytes("789ccb48cdc9c95728cf2fca49010" + "01a0b045d")?
print(binary.decompressUpTo(z, "zlib")?.decodeUtf8()?, binary.decompress(z, "zlib", 11)?.length())
print(match binary.decompressUpTo(z, "zlib", 10) { Error(e) => e.message(), _ => "read" })
"###,
        r###"-7046029254386353131 -1
4354685564936845354 -21 15 -9223372036854775808
2.718281828459045 true {}
97
98
99
98 [194, 198] abcd
abc! [98, 99, 100, 34] true [99, 100]
[1, 2, 3] 1
7 true 7
false
hello world 11
The compressed data is damaged
"###,
    );
}

#[test]
fn json_paths_and_sorting_of_names() {
    shows(
        r###"import std.json
import std.str.text
let j := json.parse("{\"data\": {\"token\": \"x\", \"list\": [1, 2.5]}}")?
print(j.at("data").at("token").asString(), j.at("data").at("list").at(0).asInt(), j.at("a").at(3), j.at("data").at("list").items().length())
print("Español Ёлка Ťž é".withoutAccents(), ["Lesson 10", "lesson 2", "Élan", "Lesson 002", "Zoo"].sorted(key = x => x.naturalKey()))
"###,
        r###"Some(x) Some(1) JNull 2
Espanol Елка Tz e [Élan, lesson 2, Lesson 002, Lesson 10, Zoo]
"###,
    );
}

#[test]
fn otherwise_and_locales() {
    shows(
        r###"import std.locale.{locale}
for (t in ["es-DE", "en-DE", "en-PH", "es-PE", "de-LU", "en-US", "ar-EG", "en-SE"]) { let l := locale(t)?
 print(t, l.tag, l.firstWeekday()) }
function get(fail : Bool) : Int or Error = if fail then Error("no") else 7
function f(fail : Bool) : Int { let n := get(fail) otherwise { return 0 }
 n + 1 }
print(f(false), f(true))
function g(x : Int?) : Int { let n := x otherwise { return 0 }
 n }
print(g(Some(4)), g(None))
"###,
        r###"es-DE es 0
en-DE en-GB 0
en-PH en 6
es-PE es-419 6
de-LU de 0
en-US en 6
ar-EG ar-EG 5
en-SE en-GB 0
8 0
4 0
"###,
    );
}

#[test]
fn an_array_of_copies() {
    shows(
        r###"function reversed[T : Copy](xs : List[T]) : List[T] {
    let a := xs.toArray()
    a.reverse()
    a.toList()
}
print(reversed([1, 2, 3]))
"###,
        r###"[3, 2, 1]
"###,
    );
}

#[test]
fn a_mutex_is_shared_with_a_task() {
    shows(
        r###"function read(m : Mutex[Int]) : void or Error with Effects {
    using g := m.lock()? { print(g.value) }
}
function start() : void or Error with Effects {
    let m := Mutex(0)
    scope {
        spawn read(m)
        using g := m.lock()? { g.value = 1 }
    }?
}
start()?
"###,
        r###"1
"###,
    );
}

#[test]
fn an_item_with_a_function_moves_out_of_its_owner() {
    shows(
        r###"class Job { public final n : Int
 public final run : () -> void with Effects
 new(n : Int, move run : () -> void with Effects = () => {}) { this.n = n; this.run = run } }
class Shelf {
    public var jobs : Array[Job] = Array.empty()
    public mut function keep(move j : Job) : void { this.jobs.append(j) }
    public mut function last() : Option[Job] = this.jobs.pop()
    public function first() : Option[Job] = Some(Job(3))
    public function other(x : Int) : Option[Job] = Some(Job(x))
}
function make() : Option[Job] = Some(Job(1))
function use(move j : Job) : Int = j.n
let s := Shelf()
s.keep(Job(5))
if let Some(j) := s.last() { print(use(j)) }
function back(mut s : Shelf) : void { if let Some(j) := s.last() { s.keep(j) } }
s.keep(Job(6))
back(s)
if let Some(j) := s.jobs.remove(0) { print(use(j)) }
"###,
        r###"5
6
"###,
    );
}

#[test]
fn what_would_outlive_its_owner_stays_refused() {
    refuses(
        r###"class Job { public final run : () -> void with Effects
 new(run : () -> void with Effects) { this.run = run } }
class S { public var n : Int = 1
 public function job() : Job = Job(() => print(this.n)) }
let s := S()
let j := s.job()
j.run()
function take(move j : Job) : void with Effects { j.run() }
take(s.job())
"###,
        "E_MOVE_BORROWED",
    );
    refuses(
        r###"class Job { public var run : () -> void with Effects
 new(move run : () -> void with Effects) { this.run = run }
 public mut function set(f : () -> void with Effects) : void { this.run = f } }
"###,
        "E_MOVE_BORROWED",
    );
    refuses(
        r###"class Job { public var run : () -> void with Effects
 new(list : List[Int]) { this.run = () => print(list.length()) } }
function use(move j : Job) : void with Effects { j.run() }
class S { public var n : List[Int] = [1]
 public function job() : Job = Job(this.n) }
let s := S()
use(s.job())
"###,
        "E_MOVE_BORROWED",
    );
    refuses(
        r###"class Job { public final run : () -> void with Effects
 new(move run : () -> void with Effects) { this.run = run } }
class S { public var n : Int = 1
 public function job() : Job = Job(() => print(this.n)) }
print("x")
"###,
        "E_LAMBDA_ESCAPE",
    );
    refuses(
        r###"class Job { public var run : () -> void with Effects
 new(move run : () -> void with Effects) { this.run = run } }
function make(mut n : List[Int]) : Job { let j := Job(() => print(1)); j.run = () => print(n.length()); j }
make([1]).run()
"###,
        "E_LAMBDA_ESCAPE",
    );
    refuses(
        r###"function get() : Int or Error = 1
function f() : Int { let n := get() otherwise { 3 }
 n }
print(f())
"###,
        "E_OTHERWISE_EXIT",
    );
    refuses(
        r###"function f() : Int { let n := 5 otherwise { return 3 }
 n }
print(f())
"###,
        "E_OTHERWISE_IRREFUTABLE",
    );
    refuses(
        r###"let f := (x : Int, y : Int = 2) => x + y
"###,
        "E_LAMBDA_DEFAULT",
    );
}

#[test]
fn bytes_numbers_and_constants_cross_to_c_and_back() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let at = |name: &str| directory.path().join(name);
    std::fs::write(
        at("b.h"),
        r#"#include <stdint.h>
#include <stddef.h>
static inline int total(const uint8_t *data, size_t count) { int n = 0; for (size_t i = 0; i < count; i++) n += data[i]; return n; }
static inline int named(const char *name, const unsigned char *data, int count) { return name[0] + (count ? data[count - 1] : 0); }
static inline const unsigned char *some(void) { return (const unsigned char *)"a\xff\0c"; }
static inline float half(void) { return 0.5f; }
static inline uint64_t most(void) { return UINT64_MAX; }
enum Mode { MODE_OFF, MODE_ON = 4 };
"#,
    )
    .unwrap();
    std::fs::write(
        at("main.kes"),
        r#"boundary
import c "b.h"
print(unsafe { total("abc".bytes()) }, unsafe { total("".bytes()) }, unsafe { total("xabcx".bytes()[1:4]) })
print(unsafe { named("a", "bc".bytes()) }, unsafe { half() }, unsafe { most() })
print(unsafe { some().readBytes(4) }.toHex())
for (mode in [0, 4, 7]) { print(match mode { MODE_ON => "on", MODE_OFF => "off", _ => "other" }) }
let perhaps : Option[Int] := Some(4)
print(match perhaps { Some(MODE_ON) => "on", _ => "other" })
"#,
    )
    .unwrap();
    let output = kestrel(directory.path(), &["run", "main.kes"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "294 0 294\n196 0.5 18446744073709551615\n61ff0063\noff\non\nother\non\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn patterns_ignore_case_in_every_alphabet() {
    shows(
        r###"import std.regex
import std.regex.backtrack
for (pattern in ["(?i)^урок", "(?i)[а-я]+ 1", "(?i)σ", "(?i)é", "(?i)k", "(?i)[^é]"]) {
    let plain := regex.compile(pattern)?
    let back := backtrack.compile(pattern)?
    print([(plain.find(text).isSome(), back.find(text).isSome()) for text in ["Урок 1", "ς", "Σ", "É", "K"]])
}
print(backtrack.compile("\\bé\\w+\\b")?.find("un été").map(m => m.text) ?? "")
"###,
        "[(true, true), (false, false), (false, false), (false, false), (false, false)]
[(true, true), (false, false), (false, false), (false, false), (false, false)]
[(false, false), (true, true), (true, true), (false, false), (false, false)]
[(false, false), (false, false), (false, false), (true, true), (false, false)]
[(false, false), (false, false), (false, false), (false, false), (true, true)]
[(true, true), (true, true), (true, true), (false, false), (true, true)]
été
",
    );
}

#[test]
fn a_file_with_a_mistake_reports_it_once() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let write = |name: &str, text: &str| std::fs::write(directory.path().join(name), text).unwrap();
    write(
        "state.kes",
        "public class App { public var count : Int = 0\n new() {} }\npublic function for(x : Int) : Int = x\n",
    );
    write(
        "main.kes",
        "import state.{App}\nfunction later(move run : (mut s : App) -> void) : void { run(App()) }\nlater(t => { t.count = 1 })\nlet f := move t => { App().run(t); t.count = 1 }\n",
    );
    let output = kestrel(directory.path(), &["check", "main.kes"]);
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        said.contains("state.kes") && said.contains("error[E_NAME]"),
        "{said}"
    );
    assert!(!said.contains("E_MUT"), "{said}");
}

#[test]
fn tests_run_in_one_folder() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let write = |name: &str, text: &str| {
        let path = directory.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("kestrel.project", "package app\n");
    for name in ["one", "two"] {
        write(
            &format!("tests/{name}/a.kes"),
            &format!(
                "import std.test.{{assertEq}}\n@test\nfunction {name}() : void {{ assertEq(1, 1) }}\n"
            ),
        );
    }
    for (path, count) in [
        ("tests/one", "1 passed"),
        ("tests", "2 passed"),
        (".", "2 passed"),
    ] {
        let output = kestrel(directory.path(), &["test", path]);
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success() && said.contains(count),
            "{path}: {said}"
        );
    }
}
