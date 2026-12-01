//! Bracket indexing on std.kesdas: `frame["name"]` reads a column and `series[0]`
//! reads a row by position, the way iloc does. A missing column or a position
//! outside the series stops the program, while col() still returns the Error.
use kestrel::{core, modules::check_path, native};
use std::{
    fs,
    process::{Command, Output},
};

fn run(source: &str) -> Output {
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("program.kes");
    fs::write(&file, source).unwrap();
    let project = check_path(&file, dir.path()).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    Command::new(&binary).output().unwrap()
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

fn stopped(source: &str) -> String {
    let output = run(source);
    assert!(!output.status.success(), "the program kept running");
    assert!(output.stdout.is_empty(), "printed before stopping");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_bracket_reads_a_column_and_a_position() {
    let got = stdout(
        r#"
import std.kesdas.{Series, DataFrame}
let frame := DataFrame([
    Series(["north", "south", "north"], name = "region"),
    Series([120, 80, 95], name = "units"),
])
print(frame["units"].sum())
let series := Series([10, 20, 30], name = "v").withIndex([5, 6, 7])
print(series[0])
print(series.iloc(0))
print(series[-1])
print(series.at(1))
print(series.loc(6))
print(series.slice(1, 3))
print(series.iloc([0, 2]))
"#,
    );
    assert_eq!(
        got,
        "295\n10\n10\n30\n20\n20\n6    20\n7    30\nName: v, dtype: int64\n5    10\n7    30\nName: v, dtype: int64\n"
    );
}

#[test]
fn a_bracket_lookup_prints_the_column() {
    let got = stdout(
        r#"
import std.kesdas.{Series, DataFrame}
let frame := DataFrame([Series([1, 2], name = "v"), Series(["a", "b"], name = "s")])
print(frame["s"])
"#,
    );
    assert_eq!(got, "0    a\n1    b\nName: s, dtype: str\n");
}

#[test]
fn a_missing_column_stops_the_program() {
    let stderr = stopped(
        r#"
import std.kesdas.{Series, DataFrame}
let frame := DataFrame([Series([1, 2], name = "v")])
print(frame["nope"])
"#,
    );
    assert!(stderr.contains("runtime error"), "{stderr}");
    assert!(stderr.contains("hasColumn"), "{stderr}");
}

#[test]
fn an_out_of_range_position_stops_the_program() {
    for position in ["3", "-4"] {
        let stderr = stopped(&format!(
            r#"
import std.kesdas.{{Series}}
let series := Series([10, 20, 30], name = "v")
print(series[{position}])
"#
        ));
        assert!(stderr.contains("runtime error"), "{stderr}");
        assert!(stderr.contains("position"), "{stderr}");
    }
}

#[test]
fn col_stays_the_recoverable_form() {
    let got = stdout(
        r#"
import std.kesdas.{Series, DataFrame, DataError}
function lookup() : void or Error with Effects {
    let frame := DataFrame([Series([1, 2], name = "v")])
    print(frame.col("v")?.sum())
    print(frame.col("nope")?.sum())
}
print(match lookup() { DataError.MissingColumn(name) => "no column " + name, _ => "ok" })
"#,
    );
    assert_eq!(got, "3\nno column nope\n");
}
