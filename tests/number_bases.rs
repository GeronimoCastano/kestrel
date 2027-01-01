//! Binary literals, `Int.toBin()` and `Int.toHex()`, and `parseInt(text, radix)`.
use kestrel::{
    formatter::format_text,
    lexer::{TokenKind, lex},
    modules::check_source,
    native::TemporaryDirectory,
    parse_file,
    syntax::SyntaxKind as K,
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

fn refuses(source: &str, code: &str) {
    let checked = check_source("number_bases.kes", source);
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

/// `show` prints an Int-or-Error result as its number, or `err`. `text` prints the Error's message.
const HELPERS: &str = r#"function show(r : Int or Error) : String = match r { Error(_) => "err", n => f"{n}" }
function text(r : Int or Error) : String = match r { Error(e) => f"{e}", n => f"{n}" }
"#;

#[test]
fn binary_literals_take_the_underscore_rules_of_hex_literals() {
    let source = "0b1010 0b1111_0000 0B101 0b0";
    let lexed = lex(source);
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    let tokens = lexed
        .tokens
        .iter()
        .filter(|t| !t.is_trivia() && t.kind != TokenKind::Eof)
        .map(|t| (t.kind, &source[t.span.range()]))
        .collect::<Vec<_>>();
    assert_eq!(
        tokens,
        vec![
            (TokenKind::Integer, "0b1010"),
            (TokenKind::Integer, "0b1111_0000"),
            (TokenKind::Integer, "0B101"),
            (TokenKind::Integer, "0b0"),
        ]
    );
}

#[test]
fn malformed_binary_literals_report_named_number_errors() {
    for (literal, message) in [
        ("0b", "Expected binary digits after 0b."),
        ("0B", "Expected binary digits after 0b."),
        ("0b_", "Expected binary digits after 0b."),
        ("0b2", "`2` is not a binary digit."),
        ("0b12", "`2` is not a binary digit."),
        ("0b1_", "Put a single underscore between binary digits."),
        ("0b1__0", "Put a single underscore between binary digits."),
        ("0b_1", "Put a single underscore between binary digits."),
    ] {
        let source = format!("let x := {literal}\nlet after := 7");
        let parsed = parse_file("bad.kes", &source);
        let found = parsed
            .diagnostics
            .iter()
            .find(|d| d.code == "E_NUMBER")
            .unwrap_or_else(|| panic!("{source}: {:?}", parsed.diagnostics));
        assert_eq!(found.message, message, "{source}");
        assert!(found.hint.is_some(), "{source}");
        assert!(
            parsed
                .root
                .descendants()
                .any(|n| n.kind == K::Name && parsed.source.slice(n.span) == "after"),
            "the line after {literal} still parses"
        );
    }
}

#[test]
fn binary_literals_run_with_their_values() {
    assert_eq!(
        stdout(
            "print(0b1010)\nprint(0b1111_0000)\nprint(0B101)\nprint(0xFF + 0b1)\nlet flags : Int = 0b1_0000\nprint(flags)\n"
        ),
        "10\n240\n5\n256\n16\n"
    );
    let least = format!("-0b1{}", "0".repeat(63));
    assert_eq!(
        stdout(&format!("print({least})\nprint(0b111)\n")),
        "-9223372036854775808\n7\n"
    );
    assert_eq!(stdout("let d : double = 0b101\nprint(d)\n"), "5.0\n");
    let sixty_seven_ones = "1".repeat(67);
    assert_eq!(
        stdout(&format!(
            "let big : BigInt = 0b{sixty_seven_ones}\nprint(big)\n"
        )),
        "147573952589676412927\n"
    );
    assert_eq!(
        stdout(
            "let small : Int = 0b1010\nprint(match small { 0b1010 => \"ten\", _ => \"other\" })\nprint(match small { 0b1000..=0b1111 => \"range\", _ => \"other\" })\n"
        ),
        "ten\nrange\n"
    );
}

#[test]
fn a_binary_literal_too_wide_for_its_type_is_refused_by_the_range_rule() {
    let sixty_three_zeros = "0".repeat(63);
    let sixty_four_zeros = "0".repeat(64);
    refuses(
        &format!("let x : Int = 0b1{sixty_four_zeros}"),
        "E_INTEGER_LITERAL_RANGE",
    );
    // All 64 bits of an Int may be written, and the first is then its sign.
    assert_eq!(
        stdout(&format!("print(0b1{sixty_three_zeros})\n")),
        "-9223372036854775808\n"
    );
    refuses(
        &format!("let x : Nat = 0b1{sixty_four_zeros}"),
        "E_INTEGER_LITERAL_RANGE",
    );
    assert_eq!(
        stdout(&format!(
            "let big : BigInt = 0b1{sixty_four_zeros}\nprint(big)\n"
        )),
        "18446744073709551616\n"
    );
}

#[test]
fn to_hex_and_to_bin_have_no_prefix_or_padding() {
    let least_bin = format!("-1{}", "0".repeat(63));
    assert_eq!(
        stdout(
            "print((255).toHex())\nprint((-255).toHex())\nprint((0).toHex())\nprint((0).toBin())\nprint((5).toBin())\nprint((-5).toBin())\nprint((-9223372036854775808).toHex())\nprint((-9223372036854775808).toBin())\nprint((9223372036854775807).toHex())\n"
        ),
        format!("ff\n-ff\n0\n0\n101\n-101\n-8000000000000000\n{least_bin}\n7fffffffffffffff\n")
    );
}

#[test]
fn to_hex_and_to_bin_agree_with_the_format_specs() {
    let program = "let samples : List[Int] = [0, 1, -1, 5, -5, 255, -255, 4096, 9223372036854775807, -9223372036854775807, -9223372036854775808]\nfor (n in samples) {\n  print(n.toHex() == f\"{n:x}\" && n.toBin() == f\"{n:b}\")\n}\n";
    assert_eq!(stdout(program), "true\n".repeat(11));
}

#[test]
fn parse_int_reads_each_radix_in_either_case_with_an_optional_sign() {
    let mut program = String::from(HELPERS);
    for call in [
        r#"parseInt("ff", 16)"#,
        r#"parseInt("FF", 16)"#,
        r#"parseInt("-ff", 16)"#,
        r#"parseInt("+1010", 2)"#,
        r#"parseInt("z", 36)"#,
        r#"parseInt("Z", 36)"#,
        r#"parseInt("7fffffffffffffff", 16)"#,
        r#"parseInt("-8000000000000000", 16)"#,
        r#"parseInt("8000000000000000", 16)"#,
        r#"parseInt("2", 2)"#,
        r#"parseInt("", 16)"#,
        r#"parseInt("-", 16)"#,
        r#"parseInt("ff", 1)"#,
        r#"parseInt("ff", 37)"#,
        r#"parseInt("12")"#,
        r#"parseInt("0xff")"#,
        r#"parseInt(" 12")"#,
        r#"parseInt("12", 10)"#,
    ] {
        program.push_str(&format!("print(show({call}))\n"));
    }
    assert_eq!(
        stdout(&program),
        "255\n255\n-255\n10\n35\n35\n9223372036854775807\n-9223372036854775808\nerr\nerr\nerr\nerr\nerr\nerr\n12\nerr\nerr\n12\n"
    );
}

#[test]
fn parse_int_failures_carry_the_same_parse_error_as_before() {
    let mut program = String::from(HELPERS);
    program.push_str(
        r#"print(text(parseInt("zz", 16)))
print(text(parseInt("", 2)))
print(text(parseInt("1", 1)))
print(text(parseInt("1", 99)))
print(text(parseInt("8000000000000000", 16)))
print(text(parseInt("zz")))
"#,
    );
    assert_eq!(
        stdout(&program),
        "RuntimeError.Parse(\"Cannot parse Int: zz\")\nRuntimeError.Parse(\"Cannot parse Int: \")\nRuntimeError.Parse(\"Cannot parse Int: radix 1 is outside 2 to 36.\")\nRuntimeError.Parse(\"Cannot parse Int: radix 99 is outside 2 to 36.\")\nRuntimeError.Parse(\"Cannot parse Int: 8000000000000000\")\nRuntimeError.Parse(\"Cannot parse Int: zz\")\n"
    );
}

#[test]
fn parse_int_keeps_its_one_argument_form_as_a_function_value() {
    let mut program = String::from(HELPERS);
    program.push_str(
        r#"function apply(f : String -> Int or Error, s : String) : Int or Error = f(s)
let g : String -> Int or Error := parseInt
print(show(apply(parseInt, "34")))
print(show(g("9")))
print(show(parseInt("41")))
"#,
    );
    assert_eq!(stdout(&program), "34\n9\n41\n");
}

#[test]
fn a_radix_outside_two_to_thirty_six_is_an_error_not_a_wrong_value() {
    let mut program = String::from(HELPERS);
    program.push_str("print(show(parseInt(\"10\", 0)))\nprint(show(parseInt(\"10\", -2)))\n");
    assert_eq!(stdout(&program), "err\nerr\n");
}

#[test]
fn the_number_bases_example_runs_verbatim() {
    assert_eq!(
        stdout(include_str!("../testdata/language/08-number-bases.kes")),
        "10\n240\nff\n-101\n255\n1295\n"
    );
}

#[test]
fn formatting_keeps_binary_literals_and_is_idempotent() {
    let source = "let  flags:Int=0b1111_0000\nlet   big = 0B1010\nprint(  parseInt( \"ff\" ,16 )  )\nprint((255).toHex())\n";
    let once = format_text(source).unwrap();
    assert_eq!(
        once,
        "let flags : Int = 0b1111_0000\nlet big = 0B1010\nprint(parseInt(\"ff\", 16))\nprint((255).toHex())\n"
    );
    assert_eq!(format_text(&once).unwrap(), once);
}
