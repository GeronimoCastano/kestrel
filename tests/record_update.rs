//! Record update: `p.update(y = 9)` builds a new record of the same type, takes the fields it
//! names and carries every other field over from the receiver.
use kestrel::{
    checker::{Checked, check},
    native::TemporaryDirectory,
    parse_file,
};
use std::process::Command;

const POINT: &str = "record Point(x : Int, y : Int)\n";
const TAG: &str = "class Tag {\n    public final id : Int\n    new(id : Int) { this.id = id }\n}\nrecord Wrap(tag : Tag, label : String)\n";

fn checked(source: &str) -> Checked {
    check(&parse_file("record_update.kes", source))
}
fn good(source: &str) {
    let result = checked(source);
    assert!(result.is_ok(), "{source}\n{:#?}", result.diagnostics);
}
fn refuses(source: &str, code: &str) {
    let result = checked(source);
    assert!(
        result.diagnostics.iter().any(|d| d.code == code),
        "Expected {code}: {source}\n{:#?}",
        result.diagnostics
    );
}
/// Runs a program through `kestrel run`, which loads the prelude and standard modules.
fn stdout(source: &str) -> String {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn an_update_replaces_the_named_fields_and_copies_the_rest() {
    assert_eq!(
        stdout(&format!(
            "{POINT}let p := Point(1, 2)\nlet q := p.update(y = 9)\nprint(p)\nprint(q)\nprint(p.update())\n"
        )),
        "Point(x = 1, y = 2)\nPoint(x = 1, y = 9)\nPoint(x = 1, y = 2)\n"
    );
}

#[test]
fn a_string_field_copies_so_the_receiver_stays_usable() {
    assert_eq!(
        stdout(
            "record Person(name : String, age : Int)\nlet p := Person(\"Ana\", 30)\nlet q := p.update(age = 31)\nprint(p)\nprint(q)\n"
        ),
        "Person(name = Ana, age = 30)\nPerson(name = Ana, age = 31)\n"
    );
}

#[test]
fn a_generic_record_updates_through_its_type_arguments() {
    assert_eq!(
        stdout(
            "record Pair[A, B](first : A, second : B)\nlet p := Pair(1, \"x\")\nlet q := p.update(second = \"y\")\nprint(p)\nprint(q)\nlet r : Pair[String, double] = Pair(\"k\", 2.5)\nprint(r.update(first = \"j\"))\n"
        ),
        "Pair(first = 1, second = x)\nPair(first = 1, second = y)\nPair(first = j, second = 2.5)\n"
    );
}

#[test]
fn a_non_copyable_field_moves_the_receiver() {
    assert_eq!(
        stdout(&format!(
            "{TAG}let w := Wrap(Tag(1), \"a\")\nlet v := w.update(label = \"b\")\nprint(v.label)\nprint(v.tag.id)\n"
        )),
        "b\n1\n"
    );
    refuses(
        &format!(
            "{TAG}let w := Wrap(Tag(1), \"a\")\nlet v := w.update(label = \"b\")\nprint(v.label)\nprint(w.label)\n"
        ),
        "E_USE_AFTER_MOVE",
    );
}

#[test]
fn a_copyable_receiver_survives_an_update_and_a_copyable_one_is_a_plain_copy() {
    good(&format!(
        "{POINT}let p := Point(1, 2)\nlet q := p.update(y = 9)\nprint(p)\nprint(q)\nlet r := p.update()\nprint(r)\n"
    ));
}

#[test]
fn an_unknown_field_is_refused() {
    refuses(
        &format!("{POINT}let p := Point(1, 2)\nlet q := p.update(z = 1)"),
        "E_RECORD_UPDATE_FIELD",
    );
}

#[test]
fn a_repeated_field_is_refused() {
    refuses(
        &format!("{POINT}let p := Point(1, 2)\nlet q := p.update(y = 1, y = 2)"),
        "E_RECORD_UPDATE_FIELD",
    );
}

#[test]
fn a_positional_argument_is_refused() {
    refuses(
        &format!("{POINT}let p := Point(1, 2)\nlet q := p.update(9)"),
        "E_RECORD_UPDATE_FIELD",
    );
}

#[test]
fn a_value_that_does_not_fit_the_field_is_refused() {
    refuses(
        &format!("{POINT}let p := Point(1, 2)\nlet q := p.update(y = \"nine\")"),
        "E_RECORD_UPDATE_TYPE",
    );
}

#[test]
fn a_class_refuses_update() {
    refuses(
        "class Counter {\n    public var n : Int\n    new(n : Int) { this.n = n }\n}\nlet c := Counter(1)\nlet d := c.update(n = 2)",
        "E_CLASS_UPDATE",
    );
}
