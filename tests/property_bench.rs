use kestrel::{
    modules::check_path,
    native::TemporaryDirectory,
    testing::{self, PropertyOptions, bench},
};
use std::{fs, path::Path, process::Command, time::Duration};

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

fn report(package: &Path, filter: Option<&str>, cases: usize, seed: u64) -> (bool, String) {
    let mut out = vec![];
    let passed = testing::run_with(
        package,
        &testing::Options {
            timeout: None,
            filter: filter.map(str::to_owned),
            jobs: 4,
            libraries: vec![],
            trace: false,
        },
        &PropertyOptions { cases, seed },
        &mut out,
    )
    .unwrap();
    (passed, String::from_utf8(out).unwrap())
}

fn benchmark(package: &Path, options: &bench::Options) -> (bool, String) {
    let mut out = vec![];
    let passed = bench::run(package, options, &mut out).unwrap();
    (passed, String::from_utf8(out).unwrap())
}

fn bench_options() -> bench::Options {
    bench::Options {
        filter: None,
        iterations: 20,
        warmup: 2,
        baseline: None,
        max_regression: 5.0,
        format: bench::Format::Plain,
        libraries: vec![],
    }
}

const PROJECT: &str = "package sample\n";

const PROPERTIES: &str = r#"import std.test.{assertEq}

@test
function plainTest() : void {
    assertEq(1 + 1, 2)
}

@property
function additionIdentity(x : Int) : Bool = x + 0 == x

@property
function listReflexive(xs : Option[List[Int]]) : Bool = xs == xs
"#;

const FAILING: &str = r#"@property
function alwaysFails(x : Int, s : String, xs : List[Nat]) : Bool = false
"#;

const BENCH: &str = r#"import std.process.{cwd}

// Reading the working directory allocates and calls the OS on every run, so the
// optimizer cannot fold or hoist the work out of the measured loop.
@bench
function workingDirectory() : Int with Effects = cwd().length()

@bench
function pathLength() : Int with Effects = cwd().length() + cwd().length()
"#;

fn properties_package() -> TemporaryDirectory {
    workspace(&[
        ("kestrel.project", PROJECT),
        ("tests/properties.kes", PROPERTIES),
    ])
}

#[test]
fn properties_and_tests_run_side_by_side() {
    let dir = properties_package();
    let (passed, text) = report(dir.path(), Some("properties.kes"), 5, 11);
    assert!(passed, "{text}");
    assert!(
        text.contains("ok    tests/properties.kes  plainTest"),
        "{text}"
    );
    assert!(
        text.contains("ok    tests/properties.kes  additionIdentity"),
        "{text}"
    );
    assert!(
        text.contains("ok    tests/properties.kes  listReflexive"),
        "{text}"
    );
    assert!(text.contains("3 passed, 0 failed"), "{text}");
}

#[test]
fn a_failing_property_prints_the_case_seed_and_values() {
    let dir = workspace(&[("kestrel.project", PROJECT), ("tests/failing.kes", FAILING)]);
    let (passed, text) = report(dir.path(), Some("alwaysFails"), 10, 7);
    assert!(!passed, "{text}");
    assert!(
        text.contains("FAIL  tests/failing.kes  alwaysFails"),
        "{text}"
    );
    assert!(
        text.contains("property `alwaysFails` failed on case 0 of 10"),
        "{text}"
    );
    assert!(text.contains("seed: 7"), "{text}");
    // The fixed algorithm turns seed 7's first case into these values.
    assert!(
        text.contains("  x = 2\n  s =  9_0Y1\n  xs = []\n"),
        "{text}"
    );
}

#[test]
fn the_same_seed_gives_the_same_cases() {
    let dir = workspace(&[("kestrel.project", PROJECT), ("tests/failing.kes", FAILING)]);
    let (_, first) = report(dir.path(), Some("alwaysFails"), 10, 7);
    let (_, second) = report(dir.path(), Some("alwaysFails"), 10, 7);
    let details = |text: &str| {
        let start = text.find("property `alwaysFails`").unwrap();
        let end = text[start..]
            .find("test returned an Error")
            .map(|offset| start + offset)
            .unwrap();
        text[start..end].to_owned()
    };
    assert_eq!(details(&first), details(&second));
    assert!(details(&first).contains("seed: 7"));
}

#[test]
fn a_property_outside_tests_is_reported() {
    let dir = workspace(&[
        ("kestrel.project", PROJECT),
        (
            "code.kes",
            "@property\nfunction stray(x : Int) : Bool = true\n",
        ),
    ]);
    let (passed, text) = report(dir.path(), Some("code"), 5, 1);
    assert!(!passed, "{text}");
    assert!(
        text.contains("FAIL  code.kes  (misplaced @property)"),
        "{text}"
    );
    assert!(text.contains("E_PROPERTY_LOCATION"), "{text}");
}

#[test]
fn an_unsupported_property_type_names_the_supported_set() {
    let dir = workspace(&[
        ("kestrel.project", PROJECT),
        (
            "tests/types.kes",
            "@property\nfunction mapped(x : Map[Int, Int]) : Bool = true\n",
        ),
    ]);
    let project = check_path(dir.path().join("tests/types.kes"), dir.path()).unwrap();
    assert!(!project.is_ok());
    let text = project.render_diagnostics();
    assert!(text.contains("E_PROPERTY_TYPE"), "{text}");
    assert!(
        text.contains("Int, Nat, Bool, double, String, List[T], or Option[T]"),
        "{text}"
    );
}

#[test]
fn a_property_that_never_ends_hits_the_timeout() {
    let dir = workspace(&[
        ("kestrel.project", PROJECT),
        (
            "tests/spin.kes",
            "@property\nfunction spins(x : Int) : Bool {\n    while true {}\n    true\n}\n",
        ),
    ]);
    let mut out = vec![];
    let passed = testing::run_with(
        dir.path(),
        &testing::Options {
            timeout: Some(Duration::from_millis(400)),
            filter: Some("spins".into()),
            jobs: 2,
            libraries: vec![],
            trace: false,
        },
        &PropertyOptions { cases: 3, seed: 1 },
        &mut out,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(!passed, "{text}");
    assert!(text.contains("FAIL  tests/spin.kes  spins"), "{text}");
    assert!(text.contains("0.4 second timeout"), "{text}");
}

#[test]
fn bench_reports_the_statistics() {
    let dir = workspace(&[("kestrel.project", PROJECT), ("tests/bench.kes", BENCH)]);
    let (passed, text) = benchmark(dir.path(), &bench_options());
    assert!(passed, "{text}");
    assert!(
        text.contains("bench  tests/bench.kes  workingDirectory"),
        "{text}"
    );
    assert!(text.contains("median"), "{text}");
    assert!(text.contains("mean"), "{text}");
    assert!(text.contains("p90"), "{text}");
    assert!(text.contains("MAD"), "{text}");
    assert!(text.contains("iterations/s"), "{text}");
}

#[test]
fn bench_json_reports_the_raw_nanoseconds() {
    let dir = workspace(&[("kestrel.project", PROJECT), ("tests/bench.kes", BENCH)]);
    let mut options = bench_options();
    options.filter = Some("workingDirectory".into());
    options.format = bench::Format::Json;
    let (passed, text) = benchmark(dir.path(), &options);
    assert!(passed, "{text}");
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let entries = value["benchmarks"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "workingDirectory");
    assert!(entries[0]["median_ns"].as_f64().unwrap() >= 0.0);
    assert!(entries[0]["iterations_per_second"].as_f64().unwrap() >= 0.0);
}

#[test]
fn bench_writes_a_baseline_and_compares_against_it() {
    let dir = workspace(&[("kestrel.project", PROJECT), ("tests/bench.kes", BENCH)]);
    let baseline = dir.path().join("baseline.json");
    let mut options = bench_options();
    options.filter = Some("workingDirectory".into());
    options.baseline = Some(baseline.clone());
    let (passed, text) = benchmark(dir.path(), &options);
    assert!(passed, "{text}");
    assert!(text.contains("baseline written"), "{text}");
    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&baseline).unwrap()).unwrap();
    assert_eq!(value["benchmarks"][0]["name"], "workingDirectory");
    // A stored median far below the measured one is a regression.
    let slow = serde_json::json!({
        "version": 1,
        "benchmarks": [{"file": "tests/bench.kes", "name": "workingDirectory", "median_ns": 1.0}],
    });
    fs::write(&baseline, slow.to_string()).unwrap();
    let (passed, text) = benchmark(dir.path(), &options);
    assert!(!passed, "{text}");
    assert!(text.contains("regression"), "{text}");
}

#[test]
fn a_benchmark_regression_exits_one() {
    let dir = workspace(&[("kestrel.project", PROJECT), ("tests/bench.kes", BENCH)]);
    let baseline = dir.path().join("baseline.json");
    let slow = serde_json::json!({
        "version": 1,
        "benchmarks": [{"file": "tests/bench.kes", "name": "workingDirectory", "median_ns": 1.0}],
    });
    fs::write(&baseline, slow.to_string()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .current_dir(dir.path())
        .args([
            "bench",
            "--iterations",
            "5",
            "--warmup",
            "0",
            "--filter",
            "workingDirectory",
            "--baseline",
            "baseline.json",
        ])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("regression"), "{stdout}");
}

#[test]
fn a_failed_condition_shows_the_values_that_it_looked_at() {
    let dir = workspace(&[
        ("kestrel.project", PROJECT),
        (
            "tests/conditions.kes",
            r#"import std.test.{assertFalse, assertTrue}

class Shop(public var name : String) {}

// A function has no text, so a job has none either. Comparing two still compiles.
class Job(public var run : (x : Int) -> Int, public var id : Int) {
    has Equals
    public function equals(other : Job) : Bool = this.id == other.id
}

function open(s : Shop, day : String) : Bool = s.name == day

@test
function compared() : void {
    for (word in ["a", "cc"]) { assertTrue(word.length() <= 1) }
}

@test
function asked() : void {
    let words := ["ab", "cd"]
    let wanted := "x\ny"
    assertTrue(words.contains(wanted))
}

@test
function refused() : void {
    let days := ["Mo"]
    assertTrue(!days.contains("Mo"))
}

@test
function unwanted() : void { assertFalse((1, "a") == (1, "a")) }

// A class has no short text, so only the day shows.
@test
function ofClasses() : void {
    let day := "Su"
    assertTrue(open(Shop("Mo"), day))
}

@test
function ofFunctions() : void { assertTrue(Job(x => x, 1) == Job(x => x, 2)) }

@test
function long() : void {
    let many := ["é" * 100 for _i in 0..30]
    assertTrue(many.isEmpty())
}

@test
function plain() : void {
    let a := 3
    assertTrue(a > 1 && a > 5)
}

@test
function passing() : void {
    let xs := ["a", "bb"]
    for (i in 0..100) {
        assertTrue(xs.map(x => x + f"{i}").toList() != xs)
        assertTrue((xs + ["c"]).contains("c"))
        assertFalse(xs == [])
    }
}
"#,
        ),
    ]);
    let (passed, text) = report(dir.path(), None, 1, 1);
    assert!(!passed);
    assert!(text.contains("1 passed, 8 failed"), "{text}");
    for expected in [
        "  assertTrue(word.length() <= 1)\n  the condition was false\n  left: 2\n  right: 1\n",
        "  words: [\"ab\", \"cd\"]\n  wanted: \"x\\ny\"\n",
        "  assertTrue(!days.contains(\"Mo\"))\n  the condition was false\n  days: [\"Mo\"]\n",
        "  the condition was true\n  left: (1, \"a\")\n  right: (1, \"a\")\n",
        "  the condition was false\n  day: \"Su\"\n",
        "é...\n",
        "  assertTrue(Job(x => x, 1) == Job(x => x, 2))\n  the condition was false\n\n",
        "  assertTrue(a > 1 && a > 5)\n  the condition was false\n\n",
    ] {
        assert!(text.contains(expected), "{expected}\n---\n{text}");
    }
}
