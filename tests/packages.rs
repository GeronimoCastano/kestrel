use kestrel::{
    modules::{check_path, load_packages},
    native::TemporaryDirectory,
    testing::{self, Options},
};
use std::{fs, path::Path, process::Command};

/// Writes `files` under a fresh folder; each entry is a relative path and its text.
fn workspace(files: &[(&str, &str)]) -> TemporaryDirectory {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

fn report(package: &Path, filter: Option<&str>) -> (bool, String) {
    let mut out = vec![];
    let passed = testing::run(
        package,
        &Options {
            timeout: None,
            filter: filter.map(str::to_owned),
            jobs: 4,
            libraries: vec![],
            trace: false,
        },
        &mut out,
    )
    .unwrap();
    (passed, String::from_utf8(out).unwrap())
}

const MATRIX: (&str, &str) = (
    "matrix/ops.kes",
    "public function scale(x : Int, by : Int) : Int = x * by\n",
);

#[test]
fn failed_postconditions_fail_only_the_current_test() {
    let dir = workspace(&[
        ("kestrel.project", "package promises\n"),
        (
            "tests/promises.kes",
            "@test\nfunction broken() : void ensures false {}\n@test\nfunction fine() : void ensures true {}\n",
        ),
    ]);
    let (passed, text) = report(dir.path(), None);
    assert!(!passed, "{text}");
    assert!(text.contains("FAIL  tests/promises.kes  broken"), "{text}");
    assert!(text.contains("ok    tests/promises.kes  fine"), "{text}");
    assert!(text.contains("Postcondition failed: false"), "{text}");
    assert!(text.contains("1 passed, 1 failed"), "{text}");
}
const SHAPES: &str = r#"import matrix.ops.{scale}
public class Square { has Equals, Text
    public final side : Int
    public new(side : Int) { this.side = side }
    public function equals(other : Square) : Bool = this.side == other.side
    public function text() : String = "Square(" + this.side.text() + ")"
}
public function area(s : Square) : Int = scale(s.side, s.side)
package function corners() : Int = 4
private function hidden() : Int = 1
"#;

fn geometry(tests: &str) -> TemporaryDirectory {
    workspace(&[
        ("matrix/kestrel.project", "package matrix\n"),
        MATRIX,
        (
            "geometry/kestrel.project",
            "package geometry\ndepends matrix\n",
        ),
        ("geometry/shapes.kes", SHAPES),
        ("geometry/tests/shapes.kes", tests),
    ])
}

#[test]
fn tests_run_in_their_own_processes_and_report_every_failure() {
    let dir = geometry(
        r#"import shapes.{Square, area, corners}
import std.test.{assertEq}
@test
function areaOfTwo() : void { assertEq(area(Square(2)), 4) }
@test
function fourCorners() : void { assertEq(corners(), 4) }
@test
function squaresDiffer() : void { assertEq(Square(2), Square(3)) }
@test
function parses() : void or Error {
    let n := parseInt("nope")?
    assertEq(n, 1)
}
@test
function overflows() : void {
    let big := 9223372036854775807
    assertEq(big + 1, 0)
}
@test
function listsCompare() : void { assertEq([1, 2], [1, 2]) }
"#,
    );
    let (passed, text) = report(&dir.path().join("geometry"), None);
    assert!(!passed);
    for line in [
        "running 6 tests from 1 file",
        "ok    tests/shapes.kes  areaOfTwo",
        "ok    tests/shapes.kes  fourCorners",
        "FAIL  tests/shapes.kes  squaresDiffer",
        "FAIL  tests/shapes.kes  parses",
        "FAIL  tests/shapes.kes  overflows",
        "ok    tests/shapes.kes  listsCompare",
        "  left: Square(2)\n  right: Square(3)",
        "test returned an Error: RuntimeError.Parse(\"Cannot parse Int: nope\")",
        "runtime error: Int addition overflow",
        "3 passed, 3 failed",
    ] {
        assert!(text.contains(line), "missing {line:?} in\n{text}");
    }
    let (passed, text) = report(&dir.path().join("geometry"), Some("Corners"));
    assert!(passed, "{text}");
    assert!(text.contains("1 passed, 0 failed"), "{text}");
}

#[test]
fn the_cli_exits_with_one_when_a_test_fails() {
    let dir = geometry(
        "import std.test.{assertEq}\n@test\nfunction good() : void { assertEq(1, 1) }\n@test\nfunction bad() : void { assertEq(1, 2) }\n",
    );
    let run = |filter: &str| {
        Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .args(["test", "--filter", filter, "--jobs", "2"])
            .current_dir(dir.path().join("geometry"))
            .output()
            .unwrap()
    };
    assert_eq!(run("good").status.code(), Some(0));
    let failed = run("bad");
    assert_eq!(failed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&failed.stdout).contains("FAIL  tests/shapes.kes  bad"));
}

#[test]
fn each_test_has_an_empty_folder_of_its_own() {
    let test = |name: &str| {
        format!(
            "@test\nfunction {name}() : void or Error with Effects {{\n    let file := (process.env(\"KESTREL_TEST_FOLDER\") ?? \"\") + \"/kept.txt\"\n    assertFalse(fs.exists(file))\n    fs.writeFile(file, \"{name}\")?\n    assertEq(fs.readFile(file)?, \"{name}\")\n    fs.appendFile(\"SEEN\", file + \"\\n\")?\n}}\n"
        )
    };
    let dir = workspace(&[
        ("app/kestrel.project", "package app\n"),
        ("app/tests/files.kes", ""),
    ]);
    let seen = dir.path().join("seen.txt");
    let source = format!(
        "import std.fs\nimport std.process\nimport std.test.{{assertEq, assertFalse}}\n{}{}",
        test("one"),
        test("two")
    )
    .replace("SEEN", &seen.display().to_string().replace('\\', "/"));
    fs::write(dir.path().join("app/tests/files.kes"), source).unwrap();
    let (passed, text) = report(&dir.path().join("app"), None);
    assert!(passed, "{text}");
    let seen = fs::read_to_string(seen).unwrap();
    let folders: Vec<_> = seen.lines().collect();
    assert_eq!(folders.len(), 2, "{seen}");
    assert_ne!(folders[0], folders[1]);
    assert!(
        folders
            .iter()
            .all(|file| !std::path::Path::new(file).exists())
    );
}

#[test]
fn a_test_reads_the_files_that_its_package_names() {
    let package = workspace(&[
        ("kestrel.project", "package notes\n"),
        ("words.txt", "hello"),
        (
            "tests/words.kes",
            "import std.fs\nimport std.test.{assertEq}\n@test\nfunction readsAFile() : void or Error with Effects {\n    assertEq(fs.readFile(fs.resource(\"words.txt\").resolve()?)?, \"hello\")\n}\n",
        ),
    ]);
    let (passed, text) = report(package.path(), None);
    assert!(passed, "{text}");
}

#[test]
fn a_file_whose_checks_stand_outside_a_test_is_named() {
    let dir = workspace(&[
        ("app/kestrel.project", "package app\n"),
        (
            "app/tests/loose.kes",
            "import std.test.{assertEq}\nassertEq(1 + 1, 3)\n",
        ),
        (
            "app/tests/shared.kes",
            "import std.test.{assertEq}\nconst LIMIT : Int = 3\npublic function small(n : Int) : void { assertEq(n < LIMIT, true) }\n",
        ),
        (
            "app/tests/good.kes",
            "import std.test.{assertEq}\nlet two := 2\nassertEq(two, 2)\n@test\nfunction one() : void { assertEq(two, 2) }\n",
        ),
    ]);
    let (passed, text) = report(&dir.path().join("app"), None);
    assert!(passed, "{text}");
    assert!(
        text.contains("\ntests/loose.kes checks something outside a test, and that did not run."),
        "{text}"
    );
}

/// The files are checked at the same time. Each result still belongs to its own test, and the report
/// lists the files by name, whichever is ready first.
#[test]
fn files_checked_together_are_reported_in_order() {
    let mut files = vec![
        ("kestrel.project".to_owned(), "package many\n".to_owned()),
        (
            "double.kes".to_owned(),
            "/// ```kestrel\n/// double(4)\n/// // => 8\n/// ```\npublic function double(n : Int) : Int = 2 * n\n"
                .to_owned(),
        ),
    ];
    let mut expected = vec![];
    for n in 10..24 {
        let file = format!("tests/file{n}.kes");
        let (text, lines) = match n % 4 {
            0 => (
                format!("@test\nfunction good{n}() : void {{ assertTrue(true) }}\n"),
                vec![format!("ok    {file}  good{n}")],
            ),
            1 => (
                format!(
                    "@test\nfunction good{n}() : void {{ assertTrue(true) }}\n@test\nfunction bad{n}() : void {{ assertEq({n}, 0) }}\n"
                ),
                vec![
                    format!("ok    {file}  good{n}"),
                    format!("FAIL  {file}  bad{n}"),
                ],
            ),
            2 => (
                format!("@test\nfunction wrong{n}() : void {{ assertTrue({n}) }}\n"),
                vec![format!("FAIL  {file}  (does not compile)")],
            ),
            _ => (
                format!("@property\nfunction same{n}(x : Int) : Bool = x == x\n"),
                vec![format!("ok    {file}  same{n}")],
            ),
        };
        files.push((
            file,
            format!("import std.test.{{assertEq, assertTrue}}\n{text}"),
        ));
        expected.extend(lines);
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (&**a, &**b)).collect();
    let dir = workspace(&files);
    let (passed, text) = report(dir.path(), None);
    assert!(!passed, "{text}");
    let found: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("ok  ") || line.starts_with("FAIL  "))
        .collect();
    assert_eq!(found.len(), expected.len() + 1, "{text}");
    assert_eq!(found[..expected.len()], expected, "{text}");
    assert!(found.last().unwrap().contains("double (doctest)"), "{text}");
    for n in [13, 17, 21] {
        assert_eq!(text.contains(&format!("bad{n} ----")), n % 4 == 1, "{text}");
    }
    let left = fs::read_dir(dir.path().join("tests")).unwrap().count();
    assert_eq!(left, 14, "the generated files are removed");
}

#[test]
fn one_file_of_a_package_can_be_tested() {
    let dir = workspace(&[
        ("app/kestrel.project", "package app\n"),
        (
            "app/tests/good.kes",
            "import std.test.{assertEq}\n@test\nfunction one() : void { assertEq(1, 1) }\n",
        ),
        (
            "app/tests/bad.kes",
            "import std.test.{assertEq}\n@test\nfunction two() : void { assertEq(1, oops) }\n",
        ),
        ("alone.kes", "print(1)\n"),
    ]);
    // Another file of the package may be broken.
    let (passed, text) = report(&dir.path().join("app/tests/good.kes"), None);
    assert!(passed, "{text}");
    assert!(text.contains("running 1 test from 1 file"), "{text}");
    assert!(!report(&dir.path().join("app"), None).0);
    let alone = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("test")
        .arg(dir.path().join("alone.kes"))
        .output()
        .unwrap();
    assert_eq!(alone.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&alone.stderr).contains("is in no package"));
}

#[test]
fn tests_reach_package_members_of_the_folder_they_mirror_but_not_private_ones() {
    let dir = geometry("import shapes.{hidden}\n");
    let project = check_path(
        dir.path().join("geometry/tests/shapes.kes"),
        dir.path().join("geometry"),
    )
    .unwrap();
    assert!(project.render_diagnostics().contains("E_PRIVATE_IMPORT"));
    // A file outside the mirrored folder gets no package access.
    let dir = workspace(&[
        ("app/kestrel.project", "package app\n"),
        (
            "app/geometry/shapes.kes",
            "package function corners() : Int = 4\n",
        ),
        ("app/other/use.kes", "import geometry.shapes.{corners}\n"),
        (
            "app/tests/geometry/shapes.kes",
            "import geometry.shapes.{corners}\n",
        ),
    ]);
    let root = dir.path().join("app");
    let outside = check_path(root.join("other/use.kes"), &root).unwrap();
    assert!(outside.render_diagnostics().contains("E_PRIVATE_IMPORT"));
    let mirrored = check_path(root.join("tests/geometry/shapes.kes"), &root).unwrap();
    assert!(mirrored.is_ok(), "{}", mirrored.render_diagnostics());
}

#[test]
fn dependencies_are_sibling_folders_named_in_the_project_file() {
    let shapes = |project: &str| {
        let dir = workspace(&[
            ("matrix/kestrel.project", "package matrix\n"),
            MATRIX,
            ("geometry/kestrel.project", project),
            ("geometry/shapes.kes", SHAPES),
        ]);
        let result = check_path(
            dir.path().join("geometry/shapes.kes"),
            dir.path().join("geometry"),
        );
        (dir, result)
    };
    let (_dir, declared) = shapes("package geometry\ndepends matrix\n");
    assert!(declared.unwrap().is_ok());
    let (_dir, undeclared) = shapes("package geometry\n");
    assert!(
        undeclared
            .unwrap()
            .render_diagnostics()
            .contains("E_UNDECLARED_DEPENDENCY")
    );
    let (_dir, missing) = shapes("package geometry\ndepends matrix\ndepends linear\n");
    assert!(
        missing
            .unwrap_err()
            .to_string()
            .contains("has no kestrel.project")
    );

    let renamed = workspace(&[
        ("matrix/kestrel.project", "package grid\n"),
        (
            "geometry/kestrel.project",
            "package geometry\ndepends matrix\n",
        ),
    ]);
    let error = load_packages(&renamed.path().join("geometry")).unwrap_err();
    assert!(error.contains("must match"), "{error}");
    let cycle = workspace(&[
        (
            "matrix/kestrel.project",
            "package matrix\ndepends geometry\n",
        ),
        (
            "geometry/kestrel.project",
            "package geometry\ndepends matrix\n",
        ),
    ]);
    let error = load_packages(&cycle.path().join("geometry")).unwrap_err();
    assert!(error.contains("geometry -> matrix -> geometry"), "{error}");
    let shadow = workspace(&[
        ("matrix/kestrel.project", "package matrix\n"),
        MATRIX,
        (
            "geometry/kestrel.project",
            "package geometry\ndepends matrix\n",
        ),
        (
            "geometry/matrix/ops.kes",
            "public function scale(x : Int, by : Int) : Int = x\n",
        ),
        ("geometry/shapes.kes", SHAPES),
    ]);
    let project = check_path(
        shadow.path().join("geometry/shapes.kes"),
        shadow.path().join("geometry"),
    )
    .unwrap();
    assert!(project.render_diagnostics().contains("E_DEPENDENCY_SHADOW"));
}

#[test]
fn a_package_leaves_its_own_name_out_of_its_imports() {
    let dir = workspace(&[
        ("kestrel.project", "package basket\n"),
        ("shared.kes", "public record Item(name : String)\n"),
        (
            "wrong.kes",
            "import basket.shared.{Item}\nprint(Item(\"Milk\").name)\n",
        ),
        (
            "right.kes",
            "import shared.{Item}\nprint(Item(\"Milk\").name)\n",
        ),
        ("missing.kes", "import basket.nothing\nprint(1)\n"),
    ]);
    let check = |file: &str| {
        check_path(dir.path().join(file), dir.path())
            .unwrap()
            .render_diagnostics()
    };
    let wrong = check("wrong.kes");
    assert_eq!(wrong.matches("error[").count(), 1, "{wrong}");
    assert!(wrong.contains("`basket` is this package"), "{wrong}");
    assert!(wrong.contains("Write `import shared"), "{wrong}");
    assert_eq!(check("right.kes").matches("error[").count(), 0);
    let missing = check("missing.kes");
    assert!(missing.contains("E_MODULE_NOT_FOUND"), "{missing}");
    assert!(!missing.contains("Write `import nothing"), "{missing}");
}

#[test]
fn tests_have_a_fixed_shape_and_a_fixed_place() {
    let dir =
        geometry("@test\nfunction takes(x : Int) : void {}\n@test\nfunction gives() : Int = 1\n");
    let project = check_path(
        dir.path().join("geometry/tests/shapes.kes"),
        dir.path().join("geometry"),
    )
    .unwrap();
    assert_eq!(
        project
            .render_diagnostics()
            .matches("E_TEST_SIGNATURE")
            .count(),
        2
    );
    let dir = workspace(&[
        ("app/kestrel.project", "package app\n"),
        ("app/code.kes", "@test\nfunction misplaced() : void {}\n"),
        ("app/tests/code.kes", "@test\nfunction fine() : void {}\n"),
        ("app/vendor/kestrel.project", "package vendor\n"),
        (
            "app/vendor/own.kes",
            "@test\nfunction separate() : void {}\n",
        ),
    ]);
    let (passed, text) = report(&dir.path().join("app"), None);
    assert!(!passed);
    assert!(text.contains("FAIL  code.kes  (misplaced @test)"), "{text}");
    assert!(text.contains("E_TEST_LOCATION"), "{text}");
    assert!(text.contains("ok    tests/code.kes  fine"), "{text}");
    assert!(!text.contains("vendor"), "{text}");
}

#[test]
fn the_repository_runs_its_own_example_test() {
    let (passed, text) = report(Path::new(env!("CARGO_MANIFEST_DIR")), None);
    assert!(passed, "{text}");
    assert!(
        text.contains("ok    tests/examples/rules.kes  biggestIsSymmetric"),
        "{text}"
    );
}

/// With KESTREL_SANITIZE set, a test program is rebuilt with AddressSanitizer and
/// UndefinedBehaviorSanitizer, and each of its tests must fail or pass cleanly.
#[test]
fn test_programs_are_clean_under_the_sanitizers() {
    if std::env::var_os("KESTREL_SANITIZE").is_none() {
        return;
    }
    let dir = geometry(
        r#"import shapes.{Square, area}
import std.test.{assertEq}
@test
function passes() : void { assertEq([Square(1)], [Square(1)]) }
@test
function differs() : void { assertEq(Map("a" => Square(1)), Map("a" => Square(2))) }
@test
function fails() : void or Error {
    let n := parseInt("x")?
    assertEq(n, area(Square(n)))
}
"#,
    );
    let root = dir.path().join("geometry");
    let project = check_path(root.join("tests/shapes.kes"), &root).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let module = project.modules.last().unwrap();
    let spans = module
        .parsed
        .root
        .children
        .iter()
        .filter(|node| kestrel::modules::is_test(node, &module.parsed))
        .map(|node| node.span)
        .collect::<Vec<_>>();
    let program = kestrel::core::lower_tests(&project, &spans).unwrap();
    let source = dir.path().join("tests.c");
    let binary = kestrel::native::executable_path(&dir.path().join("tests"));
    fs::write(&source, kestrel::native::emit_c(&program).unwrap()).unwrap();
    let built = Command::new("clang")
        .args(["-std=c11", "-O1", "-g", "-fsanitize=address,undefined"])
        .args(kestrel::native::thread_flags())
        .args(["-fno-sanitize-recover=undefined", "-Wno-unused-function"])
        .arg(&source)
        .args(kestrel::native::system_libraries())
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    for (index, expected) in [(0, true), (1, false), (2, false)] {
        let run = Command::new(&binary)
            .arg(index.to_string())
            .env("ASAN_OPTIONS", "detect_leaks=0")
            .envs(kestrel::native::sanitizer_runtime_path().map(|path| ("PATH", path)))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.success(), expected, "test {index}: {stderr}");
        assert!(!stderr.contains("Sanitizer"), "test {index}: {stderr}");
        assert!(
            !stderr.contains("runtime error: load"),
            "test {index}: {stderr}"
        );
    }
}

#[cfg(unix)]
#[test]
fn timeouts_stop_a_case_and_its_group_without_blocking_verbose_or_later_tests() {
    use std::time::Duration;
    let dir = workspace(&[
        ("kestrel.project", "package timeout\n"),
        ("writer.h", "void writer_child(const char *path);\n"),
        (
            "writer.c",
            r#"
#define _POSIX_C_SOURCE 200809L
#include <unistd.h>
#include <fcntl.h>
#include <time.h>
void writer_child(const char *path) {
    int ready[2];
    if (pipe(ready) != 0) return;
    if (fork() == 0) {
        close(ready[0]);
        int fd = open(path,O_CREAT|O_WRONLY|O_APPEND,0600);
        if (fd>=0) write(fd,"x",1);
        write(ready[1],"x",1); close(ready[1]);
        struct timespec pause = {0,10000000};
        for (int i=0;i<200;++i) { if (fd>=0) write(fd,"x",1); nanosleep(&pause,0); }
        if (fd>=0) close(fd);
        _exit(0);
    }
    close(ready[1]); char byte; read(ready[0],&byte,1); close(ready[0]);
}
"#,
        ),
    ]);
    let log = dir.path().join("child.log");
    let early_log = dir.path().join("early-child.log");
    let source = format!(
        "boundary\nimport c \"writer.h\"\nimport std.test.{{assertEq}}\n@test function hangs() : void with Effects {{unsafe {{writer_child({:?})}}\nwhile true {{}}}}\n@test function verbose() : void with Effects {{for (let i : Int = 0; i < 1000; i = i + 1) {{print(\"{}\")}}}}\n@test function stillRuns() : void {{assertEq(1,1)}}\n@test function returnsBeforeChild() : void with Effects {{unsafe {{writer_child({:?})}}}}\n",
        log.to_str().unwrap(),
        "x".repeat(2000),
        early_log.to_str().unwrap()
    );
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(dir.path().join("tests/timeouts.kes"), source).unwrap();
    let mut output = vec![];
    let passed = testing::run(
        dir.path(),
        &Options {
            filter: None,
            jobs: 2,
            libraries: vec![],
            timeout: Some(Duration::from_millis(500)),
            trace: false,
        },
        &mut output,
    )
    .unwrap();
    let report = String::from_utf8(output).unwrap();
    assert!(!passed, "{report}");
    assert!(report.contains("0.5 second timeout"), "{report}");
    assert!(report.contains("3 passed, 1 failed"), "{report}");
    assert!(
        report.contains("ok    tests/timeouts.kes  verbose"),
        "{report}"
    );
    assert!(
        report.contains("ok    tests/timeouts.kes  stillRuns"),
        "{report}"
    );
    std::thread::sleep(Duration::from_millis(50));
    let before = fs::metadata(&log).unwrap().len();
    let early_before = fs::metadata(&early_log).unwrap().len();
    assert!(before > 0);
    assert!(early_before > 0);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        fs::metadata(log).unwrap().len(),
        before,
        "A timed-out test left its writer child running."
    );
    assert_eq!(
        fs::metadata(&early_log).unwrap().len(),
        early_before,
        "A completed test left its writer child running."
    );
    let cli = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["test", "--filter", "stillRuns", "--timeout", "0.5"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(cli.status.success(), "{cli:?}");
    assert!(String::from_utf8_lossy(&cli.stdout).contains("1 passed, 0 failed"));
    // Without a deadline the runner still ends the case when the test returns. Left
    // alone, the writer would add 201 bytes over two seconds.
    let (passed, untimed) = crate::report(dir.path(), Some("returnsBeforeChild"));
    assert!(passed, "{untimed}");
    std::thread::sleep(Duration::from_millis(50));
    let grown = fs::metadata(&early_log).unwrap().len() - early_before;
    assert!(grown > 0 && grown < 201, "The writer added {grown} bytes.");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        fs::metadata(&early_log).unwrap().len() - early_before,
        grown,
        "An untimed test left its writer child running."
    );
}

#[test]
fn returned_error_reports_include_bigint_payloads() {
    let dir = workspace(&[
        ("kestrel.project", "package numbers\n"),
        (
            "tests/numbers.kes",
            "enum NumberError extends Error {Large(BigInt)}\n@test\nfunction broken() : void or Error=NumberError.Large(1000000000000000000000)\n",
        ),
    ]);
    let (passed, text) = report(dir.path(), None);
    assert!(!passed, "{text}");
    assert!(
        text.contains("NumberError.Large(1000000000000000000000)"),
        "{text}"
    );
    assert!(text.contains("0 passed, 1 failed"), "{text}");
}
