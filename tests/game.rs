//! Checks submissions against a game folder on disk.
use kestrel::game::{check_submission, load_game};
use std::{fs, path::PathBuf};

fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("kestrel-game-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

const MANIFEST: &str = r#"{"id": "g", "title": "G", "worlds": [{"id": "w", "title": "W", "levels": [
    {"id": "one", "title": "One", "statement": "", "file": "One/L01-first.kes"}]}]}"#;
const LEVEL: &str = "theorem level(a : Int) : twice(a) = a + a by {
// [[proof]]
  exact twiceIs(a)
// [[/proof]]
}
";

#[test]
fn a_game_with_a_project_file_imports_its_own_modules_and_packages() {
    let facts = "import sums\npublic function twice(a : Int) : Int = sums.double(a)\npublic theorem twiceIs(a : Int) : twice(a) = a + a by { exact sums.doubleIs(a) }\n";
    let root = folder(
        "imports",
        &[
            ("play/game.json", MANIFEST),
            ("play/kestrel.project", "package play\ndepends sums\n"),
            ("play/theory.kes", "import facts.{twice, twiceIs}\n"),
            (
                "play/facts.kes",
                &facts
                    .replace("import sums\n", "import sums.basic\n")
                    .replace("sums.d", "basic.d"),
            ),
            ("play/One/L01-first.kes", LEVEL),
            ("sums/kestrel.project", "package sums\n"),
            (
                "sums/basic.kes",
                "public function double(a : Int) : Int = a + a\npublic theorem doubleIs(a : Int) : double(a) = a + a by { rfl }\n",
            ),
        ],
    );
    let game = load_game(&root.join("play")).unwrap();
    let level = &game.worlds[0].levels[0];
    let report = check_submission(level, &level.solution);
    assert!(report.ok && !report.admitted, "{report:#?}");
    let report = check_submission(level, "  sorry\n");
    assert!(!report.ok && report.sorry, "{report:#?}");
    let report = check_submission(level, "  exact twiceIs(a + 1)\n");
    assert!(!report.ok && !report.errors.is_empty(), "{report:#?}");

    // A wrong proof in an imported file fails the level.
    let wrong = "public function twice(a : Int) : Int = a + a\npublic theorem twiceIs(a : Int) : twice(a) = a + a by { exact twiceIs(a + 1) }\n";
    fs::write(root.join("play/facts.kes"), wrong).unwrap();
    let report = check_submission(level, &level.solution);
    assert!(!report.ok, "{report:#?}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_game_without_a_project_file_keeps_its_theory_in_one_file() {
    let root = folder(
        "plain",
        &[
            ("game.json", MANIFEST),
            (
                "theory.kes",
                "opaque function twice(a : Int) : Int\naxiom twiceIs(a : Int) : twice(a) = a + a\n",
            ),
            ("One/L01-first.kes", LEVEL),
        ],
    );
    let game = load_game(&root).unwrap();
    let level = &game.worlds[0].levels[0];
    let report = check_submission(level, &level.solution);
    assert!(report.ok && report.admitted, "{report:#?}");
    fs::remove_dir_all(root).unwrap();
}
