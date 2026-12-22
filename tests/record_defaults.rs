//! Record fields with defaults: an omitted argument takes the field's default in
//! construction, as a parameter or primary-constructor field does.
use kestrel::{modules::check_source, native::TemporaryDirectory};
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn refuses(source: &str, code: &str) {
    let checked = check_source("record_defaults.kes", source);
    assert!(
        checked
            .checked
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == code),
        "Expected {code} in:\n{source}\n{:#?}",
        checked.checked.diagnostics
    );
}

const POST: &str = "record Post(id : String, liked : Bool = false, tags : List[String] = [], title : String = \"untitled\")\n";

#[test]
fn omitted_fields_take_their_defaults() {
    let source = format!(
        "{POST}let a := Post(\"a\")\nprint(a.id)\nprint(a.liked)\nprint(a.tags.length())\nprint(a.title)\n"
    );
    assert_eq!(stdout(&source), "a\nfalse\n0\nuntitled\n");
}

#[test]
fn supplied_arguments_win_by_position_and_by_name() {
    let source = format!(
        "{POST}let b := Post(\"b\", true, [\"x\"], \"hi\")\nprint(b.liked)\nprint(b.tags.length())\nprint(b.title)\nlet c := Post(\"c\", title = \"named\")\nprint(c.title)\nprint(c.liked)\n"
    );
    assert_eq!(stdout(&source), "true\n1\nhi\nnamed\nfalse\n");
}

#[test]
fn a_defaulted_record_updates_compares_and_prints_like_any_other() {
    let source = format!(
        "{POST}let a := Post(\"a\")\nlet d := a.update(liked = true)\nprint(d.liked)\nprint(d.title)\nprint(a == Post(\"a\"))\nprint(a == d)\nprint(a)\n"
    );
    assert_eq!(
        stdout(&source),
        "true\nuntitled\ntrue\nfalse\nPost(id = a, liked = false, tags = [], title = untitled)\n"
    );
}

#[test]
fn a_generic_record_takes_a_default_for_a_field_of_a_fixed_type() {
    let source = "record Labeled[T](value : T, label : String = \"box\")\nlet l := Labeled(3)\nprint(l.value)\nprint(l.label)\nprint(Labeled(\"s\", \"tag\").label)\n";
    assert_eq!(stdout(source), "3\nbox\ntag\n");
}

#[test]
fn a_default_can_call_a_function_of_the_declaring_module() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(
        directory.path().join("settings.kes"),
        "public function tag() : String = \"made\"\npublic record Settings(name : String, retries : Int = 3, label : String = tag(), size : Int = 7)\n",
    )
    .unwrap();
    std::fs::write(
        directory.path().join("main.kes"),
        "import settings.{Settings}\nlet s := Settings(\"x\")\nprint(s.retries)\nprint(s.label)\nprint(s.size)\nprint(Settings(\"y\", size = 9).size)\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "3\nmade\n7\n9\n");
}

#[test]
fn a_mistyped_record_default_is_refused() {
    refuses("record Bad(a : Int = \"x\")\n", "E_TYPE");
}

#[test]
fn a_default_that_builds_its_own_record_is_refused() {
    // Lowering finds the cycle, so the checker alone accepts this program.
    let output = run("record Chain(next : Chain = Chain())\nlet c := Chain()\nprint(1)\n");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("E_DEFAULT_RECURSION"), "{text}");
}

#[test]
fn a_record_still_needs_its_fields_without_defaults() {
    refuses(
        "record Two(a : Int, b : Int = 2)\nlet u := Two()\n",
        "E_CALL_ARGUMENTS",
    );
}

#[test]
fn the_record_defaults_example_runs_verbatim() {
    assert_eq!(
        stdout(include_str!("../testdata/language/10-record-defaults.kes")),
        "false\nHello\n"
    );
}

#[test]
fn a_generic_records_default_uses_its_type_arguments() {
    assert_eq!(
        stdout(
            r#"import std.json as json
record G[T](v : T, l : List[T] = [], n : Option[T] = None)
record H[A, B](a : A, g : G[B], bs : List[B] = [])
print(G(3))
print(G("a", ["b"]))
let d : H[Int, String] or Error := json.decode("{\"a\":1,\"g\":{\"v\":\"s\"}}")
print(d?)
"#
        ),
        "G(v = 3, l = [], n = None)\nG(v = a, l = [b], n = None)\nH(a = 1, g = G(v = s, l = [], n = None), bs = [])\n"
    );
}
