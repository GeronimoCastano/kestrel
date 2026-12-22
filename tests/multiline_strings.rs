//! Block strings `"""…"""`, raw strings `r"…"`, and the debug form `f"{x=}"`.
use kestrel::{
    diagnostic::Diagnostic, formatter::format_text, modules::check_source,
    native::TemporaryDirectory,
};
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

fn diagnostics(source: &str) -> Vec<Diagnostic> {
    check_source("strings.kes", source).checked.diagnostics
}

/// The diagnostic with `code`, which must start at the first place `needle` appears.
fn refused_at(source: &str, code: &str, needle: &str) -> Diagnostic {
    let found = diagnostics(source);
    let diagnostic = found
        .iter()
        .find(|diagnostic| diagnostic.code == code)
        .unwrap_or_else(|| panic!("Expected {code} in:\n{source}\n{found:#?}"));
    assert_eq!(
        diagnostic.span.start,
        source.find(needle).unwrap(),
        "{code} points at the wrong place: {:?}",
        diagnostic.span
    );
    diagnostic.clone()
}

#[test]
fn block_strings_drop_the_delimiter_lines_and_the_closing_indentation() {
    let source =
        "function plain() : String = \"\"\"\n    hello\n      world\n    \"\"\"\nprint(plain())\n";
    assert_eq!(stdout(source), "hello\n  world\n");
}

#[test]
fn a_closing_delimiter_at_the_start_of_its_line_removes_no_indentation() {
    let source = "print(\"\"\"\n  a\n  b\n\"\"\")\n";
    assert_eq!(stdout(source), "  a\n  b\n");
}

#[test]
fn quotes_and_escapes_inside_a_block_are_plain_or_decoded() {
    let source =
        "print(\"\"\"say \"hi\" and \"\"twice\"\"\")\nprint(\"\"\"one\\ntwo \\u03bb\"\"\")\n";
    assert_eq!(stdout(source), "say \"hi\" and \"\"twice\none\ntwo λ\n");
}

#[test]
fn text_on_the_opening_line_keeps_its_own_spaces() {
    let source = "let s := \"\"\"  keep   \n  line two\n  \"\"\"\nprint(s)\n";
    assert_eq!(stdout(source), "  keep   \nline two\n");
}

#[test]
fn blank_lines_inside_a_block_become_empty() {
    let source = "let s := \"\"\"\n    a\n\n    b\n    \"\"\"\nprint(s)\n";
    assert_eq!(stdout(source), "a\n\nb\n");
}

#[test]
fn an_empty_block_is_the_empty_string() {
    assert_eq!(
        stdout("print(\"\"\"\"\"\")\nprint(\"after\")\n"),
        "\nafter\n"
    );
}

#[test]
fn crlf_line_breaks_read_as_newlines() {
    let source = "let s := \"\"\"\r\n  one\r\n  two\r\n  \"\"\"\r\nprint(s)\r\n";
    assert_eq!(stdout(source), "one\ntwo\n");
}

#[test]
fn tab_indentation_is_removed_like_spaces() {
    let source = "let t := \"\"\"\n\tx\n\ty\n\t\"\"\"\nprint(t)\n";
    assert_eq!(stdout(source), "x\ny\n");
}

#[test]
fn block_strings_work_as_patterns_and_templates() {
    let source = "function label(s : String) : String = match s {\n  \"\"\"a\"\"\" => \"A\",\n  _ => \"other\"\n}\nprint(label(\"a\"))\nprint(label(\"\"\"b\"\"\"))\nprint(\"\"\"{} items\"\"\".format(3))\n";
    assert_eq!(stdout(source), "A\nother\n3 items\n");
}

#[test]
fn raw_strings_keep_their_backslashes() {
    assert_eq!(stdout("print(r\"C:\\temp\\new\")\n"), "C:\\temp\\new\n");
}

#[test]
fn a_raw_string_ends_at_the_next_quote() {
    assert_eq!(stdout("print(r\"a\\\")\n"), "a\\\n");
}

#[test]
fn a_raw_block_keeps_backslashes_and_drops_its_delimiter_lines() {
    let source = "print(r\"\"\"\n  a\\n\n  \"\"\")\n";
    assert_eq!(stdout(source), "a\\n\n");
}

#[test]
fn r_is_still_an_ordinary_name() {
    assert_eq!(stdout("let r := 5\nprint(r + 1)\n"), "6\n");
}

#[test]
fn debug_interpolation_shows_source_text_then_the_debug_form() {
    let source = "let x := 3\nprint(f\"{x=}\")\nprint(f\"{x = }\")\nprint(f\"{x=:.2f}\")\nlet s := \"hi\"\nprint(f\"{s=}\")\n";
    assert_eq!(stdout(source), "x=3\nx = 3\nx=3.00\ns=\"hi\"\n");
}

#[test]
fn comparisons_and_named_arguments_are_not_debug_markers() {
    let source = "function area(width : Int, height : Int) : Int = width * height\nlet x := 3\nprint(f\"{x == 3} {x <= 3} {area(width = 2, height = 3)}\")\n";
    assert_eq!(stdout(source), "true true 6\n");
}

#[test]
fn a_debug_marker_takes_nothing_after_it_but_a_format_spec() {
    let source = "let x := 3\nprint(f\"{x = 1}\")\n";
    assert!(
        diagnostics(source)
            .iter()
            .any(|diagnostic| diagnostic.code == "E_FORMAT_EXPRESSION"),
        "{:#?}",
        diagnostics(source)
    );
}

#[test]
fn f_block_strings_interpolate_across_lines() {
    let source = "let x := 3\nprint(f\"\"\"\n  first {x}\n    second {x=:>4}\n  \"\"\")\n";
    assert_eq!(stdout(source), "first 3\n  second x=   3\n");
}

#[test]
fn a_line_indented_less_than_the_closing_delimiter_is_refused() {
    let source = "function f() : String = \"\"\"\n    a\n  b\n    \"\"\"\nprint(f())\n";
    let diagnostic = refused_at(source, "E_STRING_INDENT", "  b");
    assert!(
        diagnostic
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("closing")),
        "{diagnostic:?}"
    );
}

#[test]
fn an_unclosed_block_is_refused_at_its_opening_delimiter() {
    refused_at("let s := \"\"\"\nabc\n", "E_UNCLOSED_STRING", "\"\"\"");
}

#[test]
fn a_bad_escape_in_a_block_is_refused_where_it_is() {
    refused_at(
        "let s := \"\"\" \\q \"\"\"\nprint(s)\n",
        "E_STRING_ESCAPE",
        "\\q",
    );
}

#[test]
fn an_error_after_a_block_string_points_at_its_own_line() {
    let source = "let s := \"\"\"\n  one\n  two\n  \"\"\"\nlet n : Int = \"x\"\n";
    refused_at(source, "E_TYPE", "\"x\"");
}

#[test]
fn a_raw_string_left_open_at_the_line_end_is_refused() {
    refused_at("print(r\"abc)\nprint(\"ok\")\n", "E_UNCLOSED_STRING", "r\"");
}

#[test]
fn formatting_keeps_block_text_and_is_idempotent() {
    let source = "function plain() : String = \"\"\"\n    keep   \n      this\n    \"\"\"\nlet raw := r\"\"\"\n  a\\n\n  \"\"\"\nlet t := f\"\"\"\n  {1} \"\"\"\n";
    let once = format_text(source).unwrap();
    assert_eq!(once, source);
    assert_eq!(format_text(&once).unwrap(), once);
}

#[test]
fn the_formatter_refuses_its_own_line_break_mark() {
    let source = "let s := \"a\u{e000}b\"\n";
    assert!(format_text(source).is_err());
}

#[test]
fn the_multiline_strings_example_runs_verbatim() {
    assert_eq!(
        stdout(include_str!(
            "../testdata/language/09-multiline-strings.kes"
        )),
        "total=3.5\nDear reader,\n  the indent comes from the closing quotes.\nC:\\temp\\new\n"
    );
}
