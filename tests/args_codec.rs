//! Command-line records: `args.read()` fills a record from the program's words,
//! `args.decode(words)` does the same for a given list, and `args.help(value)`
//! returns the help text for a record.
use kestrel::{modules::check_source, native::TemporaryDirectory};
use std::{
    path::Path,
    process::{Command, Output},
};

/// A record with each kind of field: a required word, options, a Bool, an enum,
/// a repeated option, and an Option that may be absent.
const TOOL: &str = r####"import std.args

enum Format { Text, Json }

record Options(
    /// The file to read.
    input : String,
    /// The port to listen on.
    port : Int = 8080,
    verbose : Bool = false,
    format : Format = Format.Text,
    tag : List[String] = [],
    outDir : String?
)

let options : Options or Error := args.read()
let failed := match options { value => false, _ => true }
if failed {
    print(f"ERR {match options { RuntimeError.Message(message) => message, _ => "other" }}")
} else {
    let o := options?
    print(f"OK {o.input} {o.port} {o.verbose} {o.format} {o.tag} {o.outDir}")
}
"####;

/// Required words, a negative-number-friendly Int and double, an enum option, and a
/// rest list that takes every remaining word.
const SHAPE: &str = r####"import std.args

enum Mode { Fast, Slow }

record Shape(
    width : Int,
    scale : double = 1.5,
    mode : Mode = Mode.Fast,
    files : List[String]
)

let parsed : Shape or Error := args.read()
let failed := match parsed { value => false, _ => true }
if failed {
    print(f"ERR {match parsed { RuntimeError.Message(message) => message, _ => "other" }}")
} else {
    let s := parsed?
    print(f"OK {s.width} {s.scale} {s.mode} {s.files}")
}
"####;

fn run_with(source: &str, words: &[&str]) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg("main.kes")
        .arg("--")
        .args(words)
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout_with(source: &str, words: &[&str]) -> String {
    let output = run_with(source, words);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Compiles `source` to an executable named `tool` and runs it with `words`.
fn built_tool(source: &str, words: &[&str]) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "main.kes", "-o", "tool"])
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    Command::new(directory.path().join("tool"))
        .args(words)
        .output()
        .unwrap()
}

fn refuses(source: &str, code: &str) -> String {
    let checked = check_source("args_codec.kes", source);
    let diagnostics = &checked.checked.diagnostics;
    let found = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == code);
    assert!(
        found.is_some(),
        "Expected {code} in:\n{source}\n{diagnostics:#?}"
    );
    found.unwrap().message.clone()
}

#[test]
fn the_brief_example_fills_the_record_from_the_words() {
    let output = stdout_with(
        TOOL,
        &[
            "notes.txt",
            "--port",
            "9000",
            "--verbose",
            "--out-dir=build",
        ],
    );
    assert_eq!(output, "OK notes.txt 9000 true Text [] Some(build)\n");
}

#[test]
fn an_option_takes_its_value_after_a_space_or_after_an_equals_sign() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--port=9000", "--out-dir", "build"]),
        "OK a.txt 9000 false Text [] Some(build)\n"
    );
}

#[test]
fn a_bool_is_set_by_its_name_and_cleared_by_no_or_equals_false() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--verbose=true"]),
        "OK a.txt 8080 true Text [] None\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--verbose", "--no-verbose"]),
        "ERR --verbose can be given only once\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--verbose=false"]),
        "OK a.txt 8080 false Text [] None\n"
    );
}

#[test]
fn an_enum_option_takes_the_kebab_case_of_a_choice() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--format", "json"]),
        "OK a.txt 8080 false Json [] None\n"
    );
}

#[test]
fn a_list_option_repeats_and_a_rest_list_takes_the_remaining_words() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--tag", "x", "--tag=y"]),
        "OK a.txt 8080 false Text [x, y] None\n"
    );
    assert_eq!(
        stdout_with(SHAPE, &["3", "x", "y", "z"]),
        "OK 3 1.5 Fast [x, y, z]\n"
    );
}

#[test]
fn negative_numbers_are_values_and_words_where_a_number_is_expected() {
    assert_eq!(
        stdout_with(SHAPE, &["-5", "a", "b"]),
        "OK -5 1.5 Fast [a, b]\n"
    );
    assert_eq!(
        stdout_with(SHAPE, &["3", "--scale", "-0.25", "x"]),
        "OK 3 -0.25 Fast [x]\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--port", "-5"]),
        "OK a.txt -5 false Text [] None\n"
    );
}

#[test]
fn dash_dash_ends_the_options_so_a_dashed_word_is_a_word() {
    assert_eq!(
        stdout_with(SHAPE, &["3", "--", "-x", "-y"]),
        "OK 3 1.5 Fast [-x, -y]\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--", "--port"]),
        "ERR Unexpected argument `--port`\n"
    );
}

#[test]
fn unicode_words_pass_through_unchanged() {
    assert_eq!(
        stdout_with(TOOL, &["héllo", "--out-dir", "ümlaut"]),
        "OK héllo 8080 false Text [] Some(ümlaut)\n"
    );
}

#[test]
fn no_words_name_the_missing_required_word() {
    assert_eq!(stdout_with(TOOL, &[]), "ERR Missing <input>\n");
}

#[test]
fn a_word_after_every_slot_is_unexpected() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "extra"]),
        "ERR Unexpected argument `extra`\n"
    );
}

#[test]
fn a_bad_number_names_the_option_and_the_word() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--port", "abc"]),
        "ERR --port needs a whole number, not `abc`\n"
    );
    // One past the largest Int is not a whole number that fits.
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--port", "9223372036854775808"]),
        "ERR --port needs a whole number, not `9223372036854775808`\n"
    );
    assert_eq!(
        stdout_with(SHAPE, &["3", "--scale", "nan"]),
        "ERR --scale needs a number, not `nan`\n"
    );
}

#[test]
fn an_enum_word_outside_the_choices_lists_them() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--format", "xml"]),
        "ERR --format needs one of text, json, not `xml`\n"
    );
    assert_eq!(
        stdout_with(SHAPE, &["3", "--mode", "Slow"]),
        "ERR --mode needs one of fast, slow, not `Slow`\n"
    );
}

#[test]
fn a_bool_value_must_be_true_or_false() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--verbose=maybe"]),
        "ERR --verbose needs true or false, not `maybe`\n"
    );
}

#[test]
fn an_unknown_option_suggests_the_closest_name() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--prot", "1"]),
        "ERR Unknown option --prot. Did you mean --port?\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--outdir", "q"]),
        "ERR Unknown option --outdir. Did you mean --out-dir?\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--zebra"]),
        "ERR Unknown option --zebra\n"
    );
}

#[test]
fn a_repeated_single_option_is_an_error() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--port", "9", "--port", "10"]),
        "ERR --port can be given only once\n"
    );
}

#[test]
fn an_option_without_its_value_is_an_error() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--port"]),
        "ERR --port needs a value\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--tag", "--port", "9"]),
        "ERR --tag needs a value\n"
    );
}

#[test]
fn the_first_problem_in_word_order_is_reported_and_a_missing_word_comes_last() {
    assert_eq!(
        stdout_with(TOOL, &["--prot", "1", "--port", "abc"]),
        "ERR Unknown option --prot. Did you mean --port?\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["--verbose=x"]),
        "ERR --verbose needs true or false, not `x`\n"
    );
    assert_eq!(
        stdout_with(TOOL, &["--port", "abc"]),
        "ERR --port needs a whole number, not `abc`\n"
    );
}

#[test]
fn help_prints_the_usage_and_each_option_and_exits_zero() {
    let expected = concat!(
        "Usage: tool <input> [options]\n",
        "\n",
        "Arguments:\n",
        "  <input>  String    The file to read.\n",
        "\n",
        "Options:\n",
        "  --port      Int        default 8080   The port to listen on.\n",
        "  --verbose              default false\n",
        "  --format    text|json  default text\n",
        "  --tag       String...  default []\n",
        "  --out-dir   String?\n",
        "  -h, --help                            Show this help and exit.\n",
    );
    for words in [
        vec!["--help"],
        vec!["-h"],
        vec!["a.txt", "--help", "--port", "9"],
    ] {
        let output = built_tool(TOOL, &words);
        assert!(output.status.success(), "{words:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            expected,
            "{words:?}"
        );
    }
}

#[test]
fn help_after_dash_dash_is_a_word() {
    assert_eq!(
        stdout_with(TOOL, &["a.txt", "--", "--help"]),
        "ERR Unexpected argument `--help`\n"
    );
}

#[test]
fn args_help_takes_the_program_name_it_is_given() {
    let source = concat!(
        "import std.args\n",
        "\n",
        "enum Format { Text, Json }\n",
        "\n",
        "record Options(\n",
        "    /// The file to read.\n",
        "    input : String,\n",
        "    format : Format = Format.Text,\n",
        "    outDir : String?\n",
        ")\n",
        "\n",
        "let sample := Options(input = \"\", outDir = None)\n",
        "print(args.help(sample, \"notes\"))\n",
    );
    assert_eq!(
        stdout_with(source, &[]),
        concat!(
            "Usage: notes <input> [options]\n",
            "\n",
            "Arguments:\n",
            "  <input>  String    The file to read.\n",
            "\n",
            "Options:\n",
            "  --format    text|json  default text\n",
            "  --out-dir   String?\n",
            "  -h, --help                           Show this help and exit.\n",
        )
    );
}

#[test]
fn decode_reads_a_list_of_words_without_the_process_arguments() {
    let source = concat!(
        "import std.args\n",
        "\n",
        "record Options(input : String, port : Int = 8080, verbose : Bool = false)\n",
        "\n",
        "let good : Options or Error := args.decode([\"a.txt\", \"--port\", \"9\"])\n",
        "let bad : Options or Error := args.decode([\"--port\", \"x\"])\n",
        "let failed := match bad { value => false, _ => true }\n",
        "let o := good?\n",
        "print(f\"{o.input} {o.port} {o.verbose} {failed}\")\n",
    );
    assert_eq!(stdout_with(source, &[]), "a.txt 9 false true\n");
}

#[test]
fn decode_treats_help_as_an_unknown_option_unless_a_field_is_named_help() {
    let source = concat!(
        "import std.args\n",
        "\n",
        "record Options(input : String, port : Int = 8080)\n",
        "record WithHelp(help : Bool = false, input : String)\n",
        "\n",
        "let plain : Options or Error := args.decode([\"--help\"])\n",
        "let named : WithHelp or Error := args.decode([\"--help\", \"x\"])\n",
        "print(match plain { RuntimeError.Message(message) => message, _ => \"no error\" })\n",
        "let w := named?\n",
        "print(f\"{w.help} {w.input}\")\n",
    );
    assert_eq!(stdout_with(source, &[]), "Unknown option --help\ntrue x\n");
}

#[test]
fn the_manual_example_runs_as_written() {
    let manual =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("SYNTAX.md")).unwrap();
    let section = manual
        .split("## Command-line records")
        .nth(1)
        .expect("SYNTAX.md has a command-line records section");
    let example = section
        .split("```kestrel\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("the section has a kestrel example");
    assert_eq!(
        stdout_with(
            example,
            &[
                "notes.txt",
                "--port",
                "9000",
                "--verbose",
                "--out-dir=build"
            ]
        ),
        "notes.txt port=9000 verbose=true format=Text tags=[] out=build\n"
    );
}

#[test]
fn a_refused_field_names_the_field_and_its_type() {
    let message = refuses(
        "import std.args\nrecord Bad(input : String, extra : Map[String, Int])\nlet r : Bad or Error := args.read()\n",
        "E_ARGS_TYPE",
    );
    assert!(message.contains("`extra : Map[String, Int]`"), "{message}");
}

#[test]
fn a_record_is_required_and_each_enum_case_must_be_plain() {
    refuses(
        "import std.args\nlet r : Int or Error := args.read()\n",
        "E_ARGS_TYPE",
    );
    refuses(
        "import std.args\nenum Shape { Circle(Int), Dot }\nrecord Options(input : Shape)\nlet r : Options or Error := args.read()\n",
        "E_ARGS_TYPE",
    );
}

#[test]
fn a_rest_list_must_be_the_last_required_field() {
    let message = refuses(
        "import std.args\nrecord Bad(files : List[String], input : String)\nlet r : Bad or Error := args.read()\n",
        "E_ARGS_LAYOUT",
    );
    assert!(
        message.contains("`input` cannot follow `files`"),
        "{message}"
    );
}

#[test]
fn two_fields_with_one_option_name_are_refused() {
    refuses(
        "import std.args\nrecord Bad(aBc : Int = 0, aBC : Int = 0)\nlet r : Bad or Error := args.read()\n",
        "E_ARGS_NAME",
    );
}

#[test]
fn read_refuses_a_field_named_help_and_decode_accepts_it() {
    refuses(
        "import std.args\nrecord Bad(help : Bool = false, input : String)\nlet r : Bad or Error := args.read()\n",
        "E_ARGS_HELP",
    );
    let checked = check_source(
        "args_codec.kes",
        "import std.args\nrecord Ok(help : Bool = false, input : String)\nlet r : Ok or Error := args.decode([\"x\"])\n",
    );
    assert!(
        checked.checked.diagnostics.is_empty(),
        "{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn an_unannotated_result_has_no_record_type_to_read() {
    refuses(
        "import std.args\nrecord Options(input : String)\nlet r := args.read()\n",
        "E_ARGS_TARGET",
    );
}

#[test]
fn the_builtins_must_be_called_directly() {
    refuses(
        "import std.args\nrecord Options(input : String)\nlet f := args.read\n",
        "E_ARGS_CALL",
    );
}

#[test]
fn a_record_from_an_imported_module_keeps_its_defaults_and_descriptions() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(
        directory.path().join("options.kes"),
        "public record Options(\n    /// The port to listen on.\n    port : Int = 8080 + 1,\n    verbose : Bool = false\n)\n",
    )
    .unwrap();
    std::fs::write(
        directory.path().join("main.kes"),
        "import std.args\nimport options\n\nlet parsed : Options or Error := args.read()\nlet o := parsed?\nprint(f\"{o.port} {o.verbose}\")\n",
    )
    .unwrap();
    let run = |words: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .args(["run", "main.kes", "--"])
            .args(words)
            .current_dir(directory.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(run(&["--port", "5"]), "5 false\n");
    let help = run(&["--help"]);
    assert!(help.contains("default 8080 + 1"), "{help}");
    assert!(help.contains("The port to listen on."), "{help}");
}
