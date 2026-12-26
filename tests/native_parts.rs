//! `run` and `test` compile a large program in parts. Together they have to be the program: a
//! variable of the runtime that two parts own would be two variables, and nothing else would notice.
use std::{fmt::Write as _, fs, path::Path, process::Command};

const KESTREL: &str = env!("CARGO_BIN_EXE_kestrel");

fn kestrel(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new(KESTREL)
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Brings in every part of the runtime that remembers something between two calls.
const EVERYTHING: &str = r#"
import std.crypto
import std.datetime
import std.http
import std.kesnet
import std.random
import std.redis
import std.regex
import std.sql

function all(s : String) : void or Error with Effects {
    let database := sql.connect("sqlite::memory:")?
    let cache := redis.connect(s)?
    let token := random.secureBytes(16)
    http.serve(8080, request => http.Response(200, "ok"))?
}
"#;

#[test]
fn each_variable_of_the_runtime_has_one_owner() {
    let temp = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let folder = temp.path();
    fs::write(folder.join("all.kes"), EVERYTHING).unwrap();
    kestrel(folder, &["build", "all.kes", "--emit-c", "all.c"]);
    let source = fs::read_to_string(folder.join("all.c")).unwrap();
    for name in [
        "k_sql_run(",
        "k_redis_unsubscribe(",
        "k_http_supervise(",
        "k_http_read_line(",
        "k_live_connect(",
        "k_rx_valid(",
        "k_crypto_sign(",
        "k_zone_local(",
        "k_prob_sample_tensor(",
    ] {
        assert!(source.contains(name), "the program lacks {name}");
    }
    let parts = kestrel::native::parts::split_into(&source, 2).unwrap();
    let mut variables = vec![];
    for (index, part) in parts.iter().enumerate() {
        let file = format!("part{index}.c");
        fs::write(folder.join(&file), part).unwrap();
        // The whole runtime, also what this program does not call.
        let output = kestrel::native::clang_command()
            .args(["-std=c11", "-w", "-S", "-emit-llvm", "-femit-all-decls"])
            .args([&file, "-o", "part.ll"])
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let code = fs::read_to_string(folder.join("part.ll")).unwrap();
        // The headers of Windows define functions with variables of their own, such as the text that
        // `gai_strerrorA` returns. Every C file there has them, so only names of the program count.
        let own = |line: &&str| {
            let name = line.trim_start_matches('@').split(['.', ' ']).next();
            line.starts_with('@')
                && [" global ", " thread_local global "]
                    .iter()
                    .any(|kind| line.contains(kind))
                && !line.contains(" external ")
                && name.is_some_and(|name| source.contains(name))
        };
        variables.push(
            code.lines()
                .filter(own)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
    }
    assert!(variables[0].len() > 40, "{:#?}", variables[0]);
    assert!(variables[1].is_empty(), "{:#?}", variables[1]);
}

/// More than 20,000 lines of C in long functions.
fn large() -> String {
    let mut source = String::new();
    for i in 0..500 {
        let next = if i % 10 == 0 {
            "n".to_owned()
        } else {
            format!("step{}(n + 1, names)", i - 1)
        };
        write!(
            source,
            "function step{i}(n : Int, names : List[String]) : Int {{
    let mut total := n % 7
    let mut words : List[String] = []
    for (name in names) {{
        if name.length() % 3 == {} {{ words = words + [f\"{{name}}-{{total}}\"] }} else {{ total += name.length() }}
        for (word in words) {{ total += word.length() * {i} }}
    }}
    let found := words.filter(word => word.startsWith(\"a\")).map(word => word.upper()).toList()
    total = (total + found.length()) % 1000003
    total + {next}
}}

",
            i % 3,
        )
        .unwrap();
    }
    source += "let names := [\"ab\", \"abcd\", \"xyz\", \"a\"]\n";
    for i in (9..500).step_by(10) {
        writeln!(source, "print(step{i}({i}, names))").unwrap();
    }
    source
}

/// The link of the parts fails as the link of the whole program would, so it is not done twice.
#[test]
fn a_missing_library_is_reported_from_the_parts() {
    let temp = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let folder = temp.path();
    fs::write(folder.join("gone.h"), "int gone_function(int n);\n").unwrap();
    let source = format!(
        "boundary\nimport c \"gone.h\"\n{}print(unsafe {{ gone_function(1) }})\n",
        large()
    );
    fs::write(folder.join("large.kes"), source).unwrap();
    let output = Command::new(KESTREL)
        .args(["run", "large.kes"])
        .current_dir(folder)
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(message.contains("gone_function"), "{message}");
    assert!(message.contains("name it with --link"), "{message}");
}

#[test]
fn a_large_program_runs_the_same_in_parts_and_whole() {
    let temp = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let folder = temp.path();
    fs::write(folder.join("large.kes"), large()).unwrap();
    kestrel(folder, &["build", "large.kes", "--emit-c", "large.c"]);
    let source = fs::read_to_string(folder.join("large.c")).unwrap();
    assert!(
        kestrel::native::parts::split(&source, 4).is_some_and(|parts| parts.len() > 1),
        "the program is too small for parts: {} bytes",
        source.len()
    );
    kestrel(folder, &["build", "large.kes", "-o", "large"]);
    let whole = Command::new(kestrel::native::executable_path(&folder.join("large")))
        .output()
        .unwrap();
    assert!(whole.status.success());
    let parts = kestrel(folder, &["run", "large.kes"]);
    assert_eq!(parts.lines().count(), 50);
    assert_eq!(parts, String::from_utf8(whole.stdout).unwrap());
}
