//! Operator aliases and portable spellings for mathematical symbols.
use kestrel::checker::check;
use kestrel::parse_file;

fn checked(source: &str) -> kestrel::checker::Checked {
    let parsed = parse_file("operators.kes", source);
    assert!(parsed.is_ok(), "{source}\n{:#?}", parsed.diagnostics);
    check(&parsed)
}

fn good(source: &str) {
    let result = checked(source);
    assert!(result.is_ok(), "{source}\n{:#?}", result.diagnostics);
}

#[test]
fn operator_example_checks() {
    good(include_str!("../testdata/language/operators.kes"));
}

#[test]
fn a_custom_operator_is_an_unproved_alias_for_a_function() {
    good(
        "function add(a : Nat, b : Nat) : Nat = a + b\n\
         infixl 10 \"⊕\" as \\oplus = add\n\
         theorem t() : 2 ⊕ 3 = 2 \\oplus 3 by { rfl }\n",
    );
}

#[test]
fn right_associative_operators_group_to_the_right() {
    good(
        "function cat(a : Nat, b : Nat) : Nat = a + 1\n\
         infixr 10 \"⊕\" = cat\n\
         theorem t() : 1 ⊕ 2 ⊕ 3 = 2 by { rfl }\n",
    );
}

#[test]
fn word_spellings_of_set_symbols_are_rejected() {
    for source in [
        "theorem a[U](x : U, A : Set[U], h : x in A) : x in A by { exact h }\n",
        "theorem b[U](A : Set[U]) : A subset A by { intro x; intro h; exact h }\n",
    ] {
        let parsed = parse_file("operators.kes", source);
        assert!(!parsed.is_ok(), "{source}");
    }
}

#[test]
fn backslash_spellings_parse_without_unicode_keystrokes() {
    good(
        "theorem a[U](x : U, A : Set[U], h : x \\in A) : x \\in A by { exact h }\n\
         theorem b[U](A : Set[U]) : A \\subseteq A by { intro x; intro h; exact h }\n\
         theorem c(n : Nat) : n = n \\to n = n by { intro h; exact h }\n",
    );
}

#[test]
fn comparison_aliases_mean_the_same_operator() {
    good(
        "theorem a(n : Nat) : n >= 1 -> n \\ge 1 by { intro h; exact h }\n\
         theorem b(n : Nat) : n <= 1 -> n \\le 1 by { intro h; exact h }\n\
         theorem c(n : Nat) : n != 0 -> n \\ne 0 by { intro h; exact h }\n",
    );
}

#[test]
fn quantifier_and_connective_aliases_parse() {
    good(
        "theorem a(n : Nat) : (n = n) \\land (n = n) by { exact (rfl, rfl) }\n\
         theorem b(n : Nat) : (n = n) \\lor (n = n) by { left; rfl }\n\
         theorem c(n : Nat) : \\exists k : Nat, k = n by { exists n; rfl }\n",
    );
}

#[test]
fn unicode_connectives_parse() {
    good(
        "theorem a[U](x : U, A : Set[U], h : x ∈ A) : x ∈ A by { exact h }\n\
         theorem b[U](A : Set[U]) : ∀ x : U, x ∈ A → x ∈ A by { intro x; intro h; exact h }\n",
    );
}

#[test]
fn an_operator_must_name_a_two_parameter_function() {
    let parsed = parse_file("operators.kes", "infixl 10 \"⊕\" = missing\n");
    let result = check(&parsed);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "E_OPERATOR_FUNCTION"),
        "{:#?}",
        result.diagnostics
    );
}

#[test]
fn a_builtin_operator_cannot_be_redeclared() {
    let parsed = parse_file(
        "operators.kes",
        "function f(a : Nat, b : Nat) : Nat = a + b\ninfixl 10 \"+\" = f\n",
    );
    let result = check(&parsed);
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == "E_OPERATOR_SYMBOL"),
        "{:#?}",
        result.diagnostics
    );
}

/// What a program prints.
fn printed(source: &str) -> String {
    let project = kestrel::modules::check_text("operators.kes", ".", source.to_owned()).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = kestrel::core::lower(&project).unwrap();
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let built = folder.path().join("program");
    kestrel::native::build(&program, &built).unwrap();
    let output = std::process::Command::new(built).output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().replace('\r', "")
}

const LOGGED: &str = "record Logged[T](value : T, log : List[String]) {
    public function flatMap[U : Copy](next : (T) -> Logged[U]) : Logged[U] {
        let after := next(this.value)
        Logged(after.value, this.log + after.log)
    }
}
function half(n : Int) : Logged[Int] = Logged(n / 2, [f\"halved {n}\"])
function add(m : Int) : (Int) -> Logged[Int] = move n => Logged(n + m, [f\"added {m}\"])
";

#[test]
fn bind_chains_steps_of_any_type_with_flat_map() {
    let source = format!(
        "{LOGGED}
let r := half(20) ≫ add(3)
    ≫ half
print(r.value, r.log)
let sum := half(20) ≫ a => half(a) \\bind b => add(a)(b)
print(sum.value, sum.log)
print(Some(12) ≫ n => if n > 20 then Some(n) else None)
print([1, 2] ≫ n => [n, n * 10])
print([1, 2] ≫ (n => Some(n.min(1))))
print([1, 2, 3].map(n => n + 1) ≫ n => if n > 2 then Some(n) else None)
"
    );
    assert_eq!(
        printed(&source),
        "6 [halved 20, added 3, halved 13]\n15 [halved 20, halved 10, added 10]\nNone\n\
         [1, 10, 2, 20]\n[1, 1]\n[3, 4]\n"
    );
}

#[test]
fn a_file_keeps_its_own_bind() {
    assert_eq!(
        printed(
            "infixl 1 \"≫\" = join\nfunction join(a : Int, b : Int) : Int = a * 10 + b\nprint(1 ≫ 2 ≫ 3)\n"
        ),
        "123\n"
    );
}

#[test]
fn bind_names_the_method_that_a_type_lacks() {
    let project =
        kestrel::modules::check_text("operators.kes", ".", "print(5 ≫ n => [n])\n".to_owned())
            .unwrap();
    let shown = project.render_diagnostics();
    assert!(shown.contains("`≫` calls the method `flatMap`"), "{shown}");
}

#[test]
fn a_type_of_the_program_wins_over_the_number_e() {
    assert_eq!(
        printed("record E(a : Int)\nlet x : E := E(4)\nprint(x.a, PI > 3.0)"),
        "4 true\n"
    );
    assert_eq!(
        printed(
            "enum Key { E, Q(Int) }\nfunction code(k : Key) : Int = match k { E => 1, Q(n) => n }\nprint(code(E), code(Q(2)))"
        ),
        "1 2\n"
    );
    assert_eq!(printed("print(E > 2.7)"), "true\n");
}
