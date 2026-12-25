//! `extend` blocks on types that Kestrel code declares, the random picks written with one, and
//! what a borrowed item is worth when it can be copied.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

const SHAPES: &str = r####"public record Point(x : double, y : double)
public class Shape {
    public var n : Int = 0
    private var secret : Int = 7
    new() {}
    public mut function up() : void { this.n += 1 }
}
public class Cube extends Shape { new() { super() } }
extend Point { public function flipped(p : Point) : Point = Point(p.y, p.x) }
"####;

const MORE: &str = r####"import shapes.{Shape}
extend Shape { public function twice(s : Shape) : Int = s.n * 2 }
extend Shape { function hidden(s : Shape) : Int = s.n }
"####;

fn run(source: &str, command: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, text) in [
        ("main.kes", source),
        ("shapes.kes", SHAPES),
        ("more.kes", MORE),
    ] {
        std::fs::write(directory.path().join(name), text).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args([command, "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source, "run");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn refused(source: &str, code: &str) {
    let output = run(source, "check");
    let text = String::from_utf8_lossy(&output.stdout).to_string()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(text.contains(code), "expected {code}:\n{source}\n{text}");
}

#[test]
fn extend_adds_methods_to_declared_types() {
    let output = stdout(
        r####"import std.random.{Rng}
import shapes.{Point, Shape, Cube}
import more

record Pair[T](a : T, b : T)
enum Light { Red, Green }

extend Point {
    function dot(p : Point, q : Point) : double = p.x * q.x + p.y * q.y
    function scaled(p : Point, by : double = 2.0) : Point = Point(p.x * by, p.y * by)
    static function origin() : Point = Point(0.0, 0.0)
}
extend Pair { function swapped[T : Copy](p : Pair[T]) : Pair[T] = Pair(p.b, p.a) }
extend Light { function next(l : Light) : Light = match l { Red => Green, Green => Red } }
extend Shape { function raise(mut s : Shape, by : Int) : void { for (_ in range(by)) { s.up() } } }
extend Rng { function coin(mut rng : Rng) : Bool = rng.integers(0, 2) == 1 }

print(Point(1.0, 2.0).dot(Point(3.0, 4.0)))
print(Point(1.0, 2.0).scaled(by = 3.0).flipped())
print(Point.origin())
print(Pair("a", "b").swapped())
print(Light.Red.next())
let mut rng := Rng.seeded(7)
let mut heads := 0
for (_ in range(100)) { if rng.coin() { heads += 1 } }
print(heads > 20 && heads < 80)
let mut cube := Cube()
cube.raise(3)
print(cube.twice())
"####,
    );
    assert_eq!(
        output,
        "11.0\nPoint(x = 6.0, y = 3.0)\nPoint(x = 0.0, y = 0.0)\nPair(a = b, b = a)\nGreen\ntrue\n6\n"
    );
}

#[test]
fn a_type_of_the_same_name_keeps_its_own_methods() {
    // `shapes` adds `flipped` to its Point, and this Point is another type.
    let own = "import more\nrecord Point(x : Int)\nextend Point { function size(p : Point) : Int = p.x }\n";
    assert_eq!(stdout(&format!("{own}print(Point(4).size())\n")), "4\n");
    refused(
        &format!("{own}print(Point(4).flipped())\n"),
        "E_UNKNOWN_MEMBER",
    );
}

#[test]
fn a_method_that_nobody_could_call_is_refused() {
    let types = "import shapes.{Point, Shape, Cube}\nimport more\n";
    let refused = |source: &str, code: &str| refused(&format!("{types}{source}"), code);
    refused(
        "extend Point { function x(p : Point) : double = 1.0 }\n",
        "`Point` has its own `x`",
    );
    refused(
        "extend Cube { function up(c : Cube) : void {} }\n",
        "`Shape` has its own `up`",
    );
    refused(
        "extend Point { function bad(n : Int) : Int = n }\n",
        "E_EXTEND_RECEIVER",
    );
    refused(
        "trait Named { function name() : String }\nextend Named { function loud(n : Named) : String = n.name() }\n",
        "`Named` is a trait",
    );
    // An extension sees what every other user of the type sees.
    refused(
        "extend Shape { function peek(s : Shape) : Int = s.secret }\n",
        "E_MEMBER_PRIVATE",
    );
    refused("print(Shape().hidden())\n", "E_UNKNOWN_MEMBER");
}

#[test]
fn rng_picks_and_shuffles_fairly() {
    let output = stdout(
        r####"import std.random.{Rng}
class Card { public final name : String
 new(name : String) { this.name = name } }
let mut rng := Rng.seeded(3)
let mut same := Rng.seeded(3)
let xs := [0, 1, 2]
print(rng.shuffled((0..50).toList()) == same.shuffled((0..50).toList()))
print(rng.shuffled((0..50).toList()).sorted() == (0..50).toList())
let none : List[Int] := []
print((rng.choice(none), rng.shuffled(none), rng.shuffled([4])))
let cards := [Card("ace"), Card("king"), Card("ten")]
if let Some(card) := rng.choice(cards) { print(cards.any(c => c.name == card.name)) }
print(rng.shuffled(cards).map(c => c.name).sorted())
let picks := Array(3, 0)
let places := Array(9, 0)
for (_ in range(30000)) {
    let pick := rng.choice(xs) ?? 0
    picks[pick] += 1
    for ((at, x) in rng.shuffled(xs).enumerate()) { places[at * 3 + x] += 1 }
}
print(picks.all(n => (n - 10000).abs() < 400))
print(places.all(n => (n - 10000).abs() < 400))
"####,
    );
    assert_eq!(
        output,
        "true\ntrue\n(None, [], [4])\ntrue\n[ace, king, ten]\ntrue\ntrue\n"
    );
}

#[test]
fn a_view_of_a_number_is_the_number() {
    let output = stdout(
        r####"class Card { public final name : String
 new(name : String) { this.name = name } }
function item[T](xs : List[T], n : Int) : Option[&T] = xs.get(n)
let xs := [1, 2, 3]
let second : Option[Int] := item(xs, 1)
print((second, xs.find(x => x > 1) ?? 0, item(xs, 9) ?? 7))
let mut stack : Stack[Int] := Stack()
stack.push(8)
print(stack.peek() ?? 0)
let cards := [Card("ace"), Card("king")]
if let Some(card) := item(cards, 1) { print(card.name) }
"####,
    );
    assert_eq!(output, "(Some(2), 2, 7)\n8\nking\n");
    // An object is still only lent.
    refused(
        "class Card { new() {} }\nfunction item[T](xs : List[T], n : Int) : Option[&T] = xs.get(n)\nlet cards := [Card()]\nlet card := item(cards, 0) ?? Card()\n",
        "E_MOVE_BORROWED",
    );
}
