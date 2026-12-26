//! An imported file whose proofs checked is not proved again until something it
//! depends on changes. A stale or false proof must never pass because of it.

use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

/// The compiler, by a link that only these tests have. A mark names the time its file was
/// written, and another Cargo that starts meanwhile puts a new file in its place.
fn compiler() -> &'static Path {
    static LINK: OnceLock<PathBuf> = OnceLock::new();
    LINK.get_or_init(|| {
        let name = format!("proof-cache-kestrel{}", std::env::consts::EXE_SUFFIX);
        let link = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_file(&link);
        fs::hard_link(env!("CARGO_BIN_EXE_kestrel"), &link).unwrap();
        link
    })
}

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("kestrel-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("cache")).unwrap();
        let project = Self(root);
        project.write("base.kes", "public function twice(n : Int) : Int = n + n\n");
        project.write(
            "facts.kes",
            "import base.{twice}\npublic theorem doubled(n : Int) : twice(n) = 2 * n by { rw [twice]; arith }\n",
        );
        project.write(
            "main.kes",
            "import base.{twice}\nimport facts.{doubled}\ntheorem four() : twice(2) = 2 * 2 by { exact doubled(2) }\n",
        );
        project
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }

    fn check(&self, options: &[&str]) -> (bool, String) {
        self.kestrel(&[&["check"], options].concat())
    }

    fn kestrel(&self, words: &[&str]) -> (bool, String) {
        let cache = self.0.join("cache");
        let output = Command::new(compiler())
            .args(words)
            .arg("main.kes")
            .current_dir(&self.0)
            .env("XDG_CACHE_HOME", &cache)
            .env("HOME", &cache)
            .env("LOCALAPPDATA", &cache)
            .output()
            .unwrap();
        let text = [output.stdout, output.stderr].concat();
        (
            output.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    }

    fn marks(&self) -> usize {
        fn files(folder: &Path) -> usize {
            let entries = fs::read_dir(folder).unwrap().flatten();
            entries
                .map(|entry| match entry.path() {
                    path if path.is_dir() => files(&path),
                    _ => 1,
                })
                .sum()
        }
        files(&self.0.join("cache"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_checked_import_leaves_a_mark_and_checks_again_after_an_edit() {
    let project = Project::new("proof-cache");
    let first = project.check(&[]);
    assert!(first.0, "{}", first.1);
    let marks = project.marks();
    assert!(marks > 0, "no file was remembered");
    assert_eq!(project.check(&[]), first);
    assert_eq!(project.marks(), marks);

    // The proof of `doubled` rests on a file that says something else now.
    project.write(
        "base.kes",
        "public function twice(n : Int) : Int = n + n + 1\n",
    );
    let (passed, text) = project.check(&[]);
    assert!(!passed && text.contains("facts.kes"), "{text}");
    // A failure is not remembered.
    let (passed, text) = project.check(&[]);
    assert!(!passed && text.contains("facts.kes"), "{text}");
}

/// The editor's server, which keeps what it checked between requests.
struct Server {
    child: std::process::Child,
    answers: std::io::Lines<std::io::BufReader<std::process::ChildStdout>>,
    file: PathBuf,
}

impl Server {
    fn start(project: &Project) -> Self {
        let cache = project.0.join("cache");
        let mut child = Command::new(compiler())
            .args(["serve", "--root", "."])
            .current_dir(&project.0)
            .env("XDG_CACHE_HOME", &cache)
            .env("HOME", &cache)
            .env("LOCALAPPDATA", &cache)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let answers = BufReader::new(child.stdout.take().unwrap()).lines();
        let file = project.0.join("main.kes");
        Self {
            child,
            answers,
            file,
        }
    }

    fn ask(&mut self, op: &str) -> Value {
        let text = fs::read_to_string(&self.file).unwrap();
        let offset = text.find("exact").unwrap_or_default();
        let request = json!({"id": 1, "op": op, "path": self.file, "text": text, "offset": offset});
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        serde_json::from_str(&self.answers.next().unwrap().unwrap()).unwrap()
    }

    /// The goals once the proofs of the imports checked.
    fn settled_goals(&mut self) -> Value {
        for _ in 0..600 {
            let goals = self.ask("goals");
            if goals["unproved"] == false {
                return goals;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the proofs of the imports were never checked");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn an_editor_checks_an_import_again_when_what_it_rests_on_changes() {
    let project = Project::new("proof-cache-editor");
    assert!(project.check(&[]).0);
    let mut server = Server::start(&project);
    assert_eq!(server.ask("check")["diagnostics"], json!([]));
    // `doubled` had a mark for the old text of this file.
    project.write(
        "base.kes",
        "public function twice(n : Int) : Int = n + n + 1 // changed\n",
    );
    let found = server.ask("check")["diagnostics"].to_string();
    assert!(found.contains("E_PROOF_UNCHECKED"), "{found}");
}

#[test]
fn an_editor_answers_before_the_proofs_of_the_imports_are_checked() {
    let project = Project::new("proof-cache-draft");
    let mut server = Server::start(&project);
    let first = server.ask("goals");
    assert_eq!(first["unproved"], true, "{first}");
    assert_eq!(first["goals"][0]["target"], "twice(2) = 2 * 2", "{first}");
    let settled = server.settled_goals();
    assert_eq!(settled["complete"], first["complete"], "{settled}");
    assert!(project.marks() > 0, "the thread remembers what it checked");
}

#[test]
fn a_false_theorem_in_an_import_does_not_stay_in_the_editor() {
    let project = Project::new("proof-cache-draft-false");
    project.write(
        "facts.kes",
        "import base.{twice}\npublic theorem doubled(n : Int) : twice(n) = 2 * n by { rfl }\n",
    );
    let mut server = Server::start(&project);
    assert_eq!(server.ask("goals")["unproved"], true);
    // A whole check never builds on what the first answer took as it was.
    let found = server.ask("check")["diagnostics"].to_string();
    assert!(found.contains("E_PROOF_UNCHECKED"), "{found}");
    let settled = server.settled_goals();
    assert!(
        settled["error"].to_string().contains("E_PROOF_UNCHECKED"),
        "{settled}"
    );
    assert_eq!(project.marks(), 0, "a false proof leaves no mark");
}

#[test]
fn a_false_theorem_in_an_import_fails_each_time() {
    let project = Project::new("proof-cache-false");
    assert!(project.check(&[]).0);
    project.write(
        "facts.kes",
        "import base.{twice}\npublic theorem doubled(n : Int) : twice(n) = 3 * n by { rw [twice]; arith }\n",
    );
    for _ in 0..2 {
        let (passed, text) = project.check(&[]);
        assert!(!passed && text.contains("facts.kes"), "{text}");
    }
}

#[test]
fn an_admitted_proof_in_an_import_is_reported_each_time() {
    let project = Project::new("proof-cache-sorry");
    project.write(
        "facts.kes",
        "import base.{twice}\npublic theorem doubled(n : Int) : twice(n) = 2 * n by { sorry }\n",
    );
    let first = project.check(&[]);
    assert_eq!(project.check(&[]), first);
    let (_, text) = project.check(&["--trusted"]);
    assert!(text.contains("doubled") && text.contains("four"), "{text}");
}

#[test]
fn a_kept_promise_stays_proved_and_an_open_one_stays_checked() {
    let project = Project::new("proof-cache-promises");
    project.write(
        "facts.kes",
        "public function up(n : Int) : Int ensures result > n { n + 1 }
public function same(n : Int) : Int ensures result > 0 { n }
",
    );
    project.write(
        "main.kes",
        "import facts.{up, same}\nprint(up(1) + same(2))\n",
    );
    let mut programs = vec![];
    for _ in 0..2 {
        project.kestrel(&["build", "--emit-c", "main.c"]);
        programs.push(fs::read_to_string(project.0.join("main.c")).unwrap());
    }
    assert_eq!(programs[0], programs[1]);
    assert_eq!(programs[0].matches("Postcondition failed").count(), 1);
}

#[test]
fn a_trusted_check_reads_no_mark() {
    let project = Project::new("proof-cache-trusted");
    let (passed, text) = project.check(&["--trusted"]);
    assert!(passed, "{text}");
    assert_eq!(project.marks(), 0);
}

#[test]
fn a_theorem_that_shows_a_call_stops_works_from_the_cache() {
    let project = Project::new("cache-descent");
    project.write(
        "base.kes",
        "\
public function size[V](xs : List[V]) : Nat = match xs { [] => 0, [_, ..rest] => 1 + size(rest) }
public function dropped(xs : List[Nat]) : List[Nat] = match xs { [] => [], [_, ..rest] => rest }
public theorem droppedLess(x : Nat, xs : List[Nat]) : size(dropped([x, ..xs])) < size([x, ..xs]) by { rw [dropped]; rw [size]; arith }
",
    );
    project.write(
        "facts.kes",
        "\
import base.{size, dropped, droppedLess}
public theorem shorter(x : Nat, xs : List[Nat]) : size(dropped([x, ..xs])) < size([x, ..xs]) by { exact droppedLess(x, xs) }
public function count(xs : List[Nat]) : Nat decreases size(xs) = match xs { [] => 0, [x, ..rest] => 1 + count(dropped([x, ..rest])) }
public theorem none() : count([]) = 0 by { rw [count]; rfl }
",
    );
    project.write(
        "main.kes",
        "import facts.{count, none}\ntheorem again() : count([]) = 0 by { exact none() }\n",
    );
    // The first check proves everything, and the others read the marks.
    for _ in 0..3 {
        let (passed, text) = project.check(&[]);
        assert!(passed, "{text}");
    }
    project.write(
        "facts.kes",
        "\
import base.{size, dropped, droppedLess}
public function count(xs : List[Nat]) : Nat decreases size(xs) = match xs { [] => 0, [x, ..rest] => 1 + count([x, ..rest]) }
",
    );
    project.write("main.kes", "import facts.{count}\nprint(1)\n");
    for _ in 0..2 {
        let (passed, text) = project.check(&[]);
        assert!(!passed && text.contains("E_DECREASES"), "{text}");
    }
}

/// An assumption such as `n - 1 < 5` also says that `n - 1` exists, and no
/// function may take that for granted. A mark remembers which theorems do so.
#[test]
fn a_mark_remembers_what_an_assumption_presupposes() {
    let project = Project::new("cache-presupposes");
    project.write(
        "facts.kes",
        "\
public theorem plain(n : Nat) : n < 6 requires h : n < 5 { by { arith } }
public theorem hidden(n : Nat) : 0 <= n requires h : n - 1 < 5 { by { arith } }
public theorem larger(n : Int) : n < n + 2 requires h : n + 1 > n { by { arith } }
",
    );
    let requires = |theorem: &str, of: &str| {
        project.write(
            "main.kes",
            &format!("import facts.{{{theorem}}}\nfunction keep(n : {of}) : {of} requires {theorem}(n) {{ n }}\n"),
        );
        let first = project.check(&[]);
        let marks = project.marks();
        assert!(marks > 0, "{}", first.1);
        // This run and the next read the mark, and say the same.
        assert_eq!(project.check(&[]), first);
        assert_eq!(project.check(&[]), first);
        assert_eq!(project.marks(), marks);
        first
    };
    let (passed, text) = requires("plain", "Nat");
    assert!(passed, "{text}");
    for (theorem, of) in [("hidden", "Nat"), ("larger", "Int")] {
        let (passed, text) = requires(theorem, of);
        assert!(!passed && text.contains("E_PROOF_UNDEFINED"), "{text}");
    }
}
