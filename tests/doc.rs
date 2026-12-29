use kestrel::{doc, native::TemporaryDirectory};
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

fn kestrel(arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(arguments)
        .output()
        .unwrap()
}

const PROJECT: &str = "package shop\n";

const PRICES: &str = r#"import std.fs

/// The price of one item.
///
/// The price is rounded down to whole units.
public function priceOf(item : String, quantity : Int) : Int = quantity * 3

/// A shelf of items.
public class Shelf {
    /// The number of items on the shelf, from one end.
    public function count(start : Int) : Int = start
}

/// A discount, written with its own table.
///
/// | Parameter | Meaning |
/// | --- | --- |
/// | `price` | What it costs before the discount. |
public function discount(price : Int, rate : Int) : Int = price / rate

private function hiddenHelper() : Int = 1

package function packageHelper() : Int = 2
"#;

fn package() -> TemporaryDirectory {
    workspace(&[("kestrel.project", PROJECT), ("shop/prices.kes", PRICES)])
}

/// The text of every file in `folder`, keyed by file name, so a comparison sees
/// exactly what a run wrote.
fn contents(folder: &Path) -> Vec<(String, String)> {
    let mut files = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read_to_string(&path).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    files.sort();
    files
}

#[test]
fn a_page_holds_the_signature_the_prose_and_the_parameter_table() {
    let dir = package();
    let pages = doc::render(dir.path(), dir.path()).unwrap();
    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    assert_eq!(page.module, "shop.prices");
    assert_eq!(page.file, "shop-prices.md");
    assert!(page.text.starts_with("# shop.prices\n"), "{}", page.text);
    assert!(
        page.text.contains(
            "```kestrel\npublic function priceOf(item : String, quantity : Int) : Int\n```"
        ),
        "{}",
        page.text
    );
    assert!(
        page.text
            .contains("The price of one item.\n\nThe price is rounded down to whole units."),
        "{}",
        page.text
    );
    assert!(
        page.text
            .contains("| `item` | `String` |\n| `quantity` | `Int` |"),
        "{}",
        page.text
    );
    // A class carries its public method, and the method keeps its own block.
    assert!(page.text.contains("public class Shelf {"), "{}", page.text);
    assert!(
        page.text
            .contains("    public function count(start : Int) : Int\n"),
        "{}",
        page.text
    );
    assert!(page.text.contains("### `count`"), "{}", page.text);
    assert!(page.text.contains("| `start` | `Int` |"), "{}", page.text);
    // A doc comment that writes a table keeps it, and gets no second table.
    assert!(
        page.text
            .contains("| `price` | What it costs before the discount. |"),
        "{}",
        page.text
    );
    assert_eq!(page.text.matches("| Parameter | Type |").count(), 2);
}

#[test]
fn a_page_holds_public_opaque_declarations() {
    let dir = package();
    let source = "/// A place.\npublic opaque type Point\n\n/// The middle.\npublic opaque function mid(a b : Point) : Point\n\nopaque function secret(a : Point) : Prop\n";
    fs::write(dir.path().join("shop/plane.kes"), source).unwrap();
    let pages = doc::render(dir.path(), dir.path()).unwrap();
    let page = pages.iter().find(|p| p.module == "shop.plane").unwrap();
    for part in [
        "public opaque type Point\n",
        "public opaque function mid(a b : Point) : Point\n",
        "The middle.",
    ] {
        assert!(page.text.contains(part), "{}", page.text);
    }
    assert!(!page.text.contains("secret"), "{}", page.text);
}

#[test]
fn private_package_and_imports_stay_out_of_the_page() {
    let dir = package();
    let pages = doc::render(dir.path(), dir.path()).unwrap();
    let page = &pages[0].text;
    for absent in ["hiddenHelper", "packageHelper", "std.fs", "import"] {
        assert!(
            !page.contains(absent),
            "the page mentions {absent}:\n{page}"
        );
    }
}

#[test]
fn two_runs_produce_the_same_bytes() {
    let dir = package();
    let out = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    assert!(doc::run(dir.path(), dir.path(), &out.path().join("a"), false).unwrap());
    assert!(doc::run(dir.path(), dir.path(), &out.path().join("b"), false).unwrap());
    let first = contents(&out.path().join("a"));
    let second = contents(&out.path().join("b"));
    assert_eq!(first, second);
    assert_eq!(first.len(), 1);
    assert!(first[0].1.ends_with('\n'));
}

#[test]
fn check_passes_against_fresh_output_and_writes_nothing() {
    let dir = package();
    let out = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let reference = out.path().join("reference");
    let result = kestrel(&[
        "doc",
        dir.path().to_str().unwrap(),
        "--root",
        dir.path().to_str().unwrap(),
        "--out",
        reference.to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let before = contents(&reference);

    // The same sources again, now compared instead of written.
    let result = kestrel(&[
        "doc",
        dir.path().to_str().unwrap(),
        "--root",
        dir.path().to_str().unwrap(),
        "--out",
        reference.to_str().unwrap(),
        "--check",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert_eq!(contents(&reference), before);

    // A run into a folder that does not exist still writes nothing.
    let missing = out.path().join("missing");
    let result = kestrel(&[
        "doc",
        dir.path().to_str().unwrap(),
        "--root",
        dir.path().to_str().unwrap(),
        "--out",
        missing.to_str().unwrap(),
        "--check",
    ]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stdout).contains("shop-prices.md"));
    assert!(!missing.exists());
}

#[test]
fn check_fails_after_the_source_changes_and_writes_nothing() {
    let dir = package();
    let out = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let reference = out.path().join("reference");
    let folder = dir.path().to_str().unwrap();
    let run = |extra: &[&str]| {
        let mut arguments = vec![
            "doc",
            folder,
            "--root",
            folder,
            "--out",
            reference.to_str().unwrap(),
        ];
        arguments.extend(extra);
        kestrel(&arguments)
    };
    assert!(run(&[]).status.success());
    let before = contents(&reference);

    let source = dir.path().join("shop/prices.kes");
    let changed = fs::read_to_string(&source)
        .unwrap()
        .replace("The price is rounded down", "The price is rounded up");
    fs::write(&source, changed).unwrap();

    let result = run(&["--check"]);
    assert_eq!(result.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("shop-prices.md"), "{stdout}");
    assert!(stdout.contains("differs"), "{stdout}");
    assert_eq!(contents(&reference), before);
}

#[test]
fn a_file_whose_path_is_not_a_module_gets_no_page() {
    let dir = workspace(&[
        ("kestrel.project", PROJECT),
        (
            "shop/prices.kes",
            "public function priceOf(item : String) : Int = 0\n",
        ),
        // A fixture is not a module, so the run never parses it.
        ("shop/not-a-module.kes", "this is not Kestrel at all\n"),
    ]);
    let pages = doc::render(dir.path(), dir.path()).unwrap();
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].file, "shop-prices.md");
}

#[test]
fn a_package_without_modules_is_an_error() {
    let dir = workspace(&[("kestrel.project", PROJECT)]);
    let error = doc::render(dir.path(), dir.path()).unwrap_err();
    assert!(error.contains("no .kes modules"), "{error}");
}
