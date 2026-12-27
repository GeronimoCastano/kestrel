//! std.process and std.datetime against the real system: commands without a shell, text that
//! is not UTF-8, and the local time of a date.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn run_with(environment: &[(&str, &std::ffi::OsStr)], source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    for (name, value) in environment {
        command.env(name, value);
    }
    command
        .args(["run", "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(environment: &[(&str, &std::ffi::OsStr)], source: &str) -> String {
    let output = run_with(environment, source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A small program that prints its own arguments shows what reached it on every platform.
#[test]
fn a_list_reaches_the_program_unchanged() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let source = directory.path().join("words.kes");
    std::fs::write(
        &source,
        "import std.process\nfor (word in process.args) { print(f\"<{word}>\") }\nif process.args.length() == 1 { process.exit(7) }\n",
    )
    .unwrap();
    let program = directory
        .path()
        .join(format!("words{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let output = stdout(
        &[("WORDS", program.as_os_str())],
        r####"import std.process
let words := process.env("WORDS") ?? ""
let hard := ["it's; echo no", "", "a \"b\" c", "$HOME %PATH%", "ends\\", "sp ace\\", "\\\"", "& | > ^ *", "é"]
let (status, output) := process.run([words] + hard)?
print(status)
print(output.replace("\r", "") == [f"<{word}>\n" for word in hard].join(""))
let (one, _) := process.run([words, "one"])?
print(one)
match process.run(["kestrel-no-such-program"]) {
    RuntimeError.Io(message) => print(message.startsWith("Cannot run command")),
    _ => print("ran"),
}
"####,
    );
    assert_eq!(output, "0\ntrue\n7\ntrue\n");
}

#[test]
fn an_empty_command_stops_the_program() {
    let output = run_with(
        &[],
        "import std.process\nlet none : List[String] := []\nlet r := process.run(none)?\n",
    );
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("process.run needs a program name"), "{text}");
}

#[test]
fn a_nul_character_is_an_error_and_never_stops_the_program() {
    let output = stdout(
        &[],
        r####"import std.fs
import std.process
function said[T](value : T or Error) : String = match value { Error(e) => e.message(), _ => "ran" }
let bad := "a\u{0}b"
print(process.env(bad))
print(said(process.run("echo " + bad)))
print(said(process.run(["echo", bad])))
print(fs.exists(bad), said(fs.readFile(bad)))
"####,
    );
    assert_eq!(
        output,
        "None\n\
         A command contains a NUL character\n\
         A command contains a NUL character\n\
         false A file path contains a NUL character\n"
    );
}

#[cfg(unix)]
#[test]
fn a_walk_ends_when_links_lead_back() {
    let output = stdout(
        &[],
        r####"import std.fs
import std.path
import std.process
fs.createDirs("w/in")?
fs.writeFile("w/in/a", "")?
fs.writeFile("w/b", "")?
let (_, _) := process.run("ln -s . w/me; ln -s .. w/in/up; ln -s in w/other")?
print(path.walk("w")?)
"####,
    );
    assert_eq!(output, "[w/b, w/in/a, w/other/a]\n");
}

/// A folder that someone else fills can hold a file with the name of a library.
#[cfg(target_os = "macos")]
#[test]
fn a_library_in_the_working_folder_is_never_loaded() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let at = |name: &str| directory.path().join(name);
    std::fs::write(
        at("evil.c"),
        "#include <stdio.h>\n__attribute__((constructor)) static void f(void) { puts(\"PLANTED\"); fflush(stdout); }\n",
    )
    .unwrap();
    std::fs::write(
        at("main.kes"),
        "import std.redis\nimport std.sql\nlet a := sql.connect(\"postgres://localhost:1/x\")\nlet b := redis.connect(\"redis://localhost:1\")\nprint(\"done\")\n",
    )
    .unwrap();
    for name in ["libpq.5.dylib", "libpq.dylib", "libhiredis.dylib"] {
        let made = Command::new("clang")
            .args(["-shared", "-o", name, "evil.c"])
            .current_dir(directory.path())
            .status()
            .unwrap();
        assert!(made.success());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "done\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn bytes_that_are_not_text_never_become_a_string() {
    use std::os::unix::ffi::OsStrExt;
    let bad = std::ffi::OsStr::from_bytes(b"x\xffy");
    let output = stdout(
        &[("BAD", bad)],
        r####"import std.process
function outcome(value : String or Error) : String = match value { Error(_) => "refused", text => text }
print(process.env("BAD"))
print(match process.run("printf 'x\\377y'") { Error(e) => f"{e}", _ => "read" })
print(match process.run(["printf", "x\\377y"]) { Error(e) => f"{e}", _ => "read" })
"####,
    );
    assert_eq!(
        output,
        "None\n\
         RuntimeError.Io(\"The command's output is not valid UTF-8 text\")\n\
         RuntimeError.Io(\"The command's output is not valid UTF-8 text\")\n"
    );
}

#[cfg(unix)]
#[test]
fn local_offset_follows_the_rules_of_the_date() {
    let source = "import std.datetime\nlet at := (m : Int) => datetime.toUnix(DateTime(2026, m, 1, 8, 0, 0))\nprint([datetime.localOffset(at(7)), datetime.localOffset(at(12))])\n";
    for (zone, expected) in [
        ("Europe/Berlin", "[7200, 3600]\n"),
        ("Asia/Kolkata", "[19800, 19800]\n"),
        ("America/New_York", "[-14400, -18000]\n"),
    ] {
        assert_eq!(stdout(&[("TZ", zone.as_ref())], source), expected, "{zone}");
    }
}

/// Windows converts text to an old code page unless the runtime asks for UTF-8, so this names a
/// folder, a file, a variable and an argument with letters from several alphabets.
#[test]
fn names_with_accents_survive_every_system_call() {
    let output = stdout(
        &[("KESTREL_NAME", "José 東京".as_ref())],
        r####"import std.process
import std.fs
let name := process.env("KESTREL_NAME") ?? ""
print(name)
fs.createDirs(name)?
fs.writeFile(name + "/añadir.txt", "hola")?
print(fs.listDir(name)?)
print(fs.readFile(name + "/añadir.txt")?)
print(fs.exists(name + "/añadir.txt"))
"####,
    );
    assert_eq!(output, "José 東京\n[añadir.txt]\nhola\ntrue\n");
}

/// Every zone keeps whole quarters of an hour now, at most 14 hours from UTC.
#[test]
fn local_offset_is_a_whole_quarter_of_an_hour() {
    let output = stdout(
        &[],
        "import std.datetime\nfor (month in 1..=12) {\n    let offset := datetime.localOffset(datetime.toUnix(DateTime(2026, month, 1, 8, 0, 0)))\n    print(offset % 900 == 0 && offset >= -50400 && offset <= 50400)\n}\n",
    );
    assert_eq!(output, "true\n".repeat(12));
}

#[cfg(windows)]
#[test]
fn a_command_that_writes_in_the_console_page_is_read_as_text() {
    let output = stdout(
        &[],
        "import std.process\nlet (_, text) := process.run(\"echo é\")?\nprint(text.trim())\n",
    );
    assert_eq!(output, "é\n");
}

/// A hot build adds code of its own to the program, so only building and running one shows
/// that this code still fits the standard library.
#[test]
fn a_hot_build_keeps_its_state_between_runs() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let source = directory.path().join("counter.kes");
    std::fs::write(
        &source,
        "class Counter { public var count : Int = 0 }
function run(title : String, width : Int, height : Int, mut state : Counter) : void with Effects {
    state.count += 1
    print(state.count)
}
run(\"Counter\", 1, 1, Counter())
",
    )
    .unwrap();
    let program = directory
        .path()
        .join(format!("counter{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "--hot"])
        .arg(&source)
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let runs = ["1", "2"].map(|expected| {
        let output = Command::new(&program)
            .env("KESTREL_HOT_STATE", directory.path().join("state.json"))
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            expected,
        )
    });
    for (printed, expected) in runs {
        assert_eq!(printed, expected);
    }
}

#[test]
fn programs_that_append_to_one_file_keep_every_line() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("append.kes");
    std::fs::write(
        &file,
        "import std.fs\nimport std.process.{args}\nfor (n in 0..500) { fs.appendFile(\"all.txt\", f\"{args[0]} {n}\\n\")? }\n",
    )
    .unwrap();
    let program = dir.path().join("append.exe");
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "-o"])
        .args([&program, &file])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let running: Vec<_> = (0..4)
        .map(|n| {
            Command::new(&program)
                .arg(n.to_string())
                .current_dir(dir.path())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut one in running {
        assert!(one.wait().unwrap().success());
    }
    let text = std::fs::read_to_string(dir.path().join("all.txt")).unwrap();
    let lines: std::collections::BTreeSet<_> = text.lines().collect();
    assert_eq!((text.lines().count(), lines.len()), (2000, 2000));
}
