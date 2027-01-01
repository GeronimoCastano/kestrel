//! Standard modules import by short name, while `std.` stays explicit.
use kestrel::modules::check_source;

fn checked(source: &str) -> kestrel::modules::ModuleCheck {
    check_source("imports.kes", source)
}

#[test]
fn short_import_example_checks() {
    let result = checked(include_str!("../testdata/language/shortimports.kes"));
    assert!(result.checked.is_ok(), "{:#?}", result.checked.diagnostics);
}

#[test]
fn math_imports_without_the_std_prefix() {
    let result = checked("import math.{max}\nfunction f() : Int = max(2, 3)\n");
    assert!(result.checked.is_ok(), "{:#?}", result.checked.diagnostics);
}

#[test]
fn dataframe_and_optimizer_modules_use_short_paths() {
    let result = checked(
        "import kesdas.{Series, DataFrame}\n\
         import kesnet.optim.{Adam}\n\
         function f() : Int = 1\n",
    );
    assert!(result.checked.is_ok(), "{:#?}", result.checked.diagnostics);
}

#[test]
fn explicit_std_still_works() {
    let result = checked("import std.math.{max}\nfunction f() : Int = max(2, 3)\n");
    assert!(result.checked.is_ok(), "{:#?}", result.checked.diagnostics);
}

#[test]
fn a_missing_short_module_is_reported() {
    let result = checked("import definitelyMissing\n");
    assert!(
        result.checked.diagnostics.iter().any(|d| {
            matches!(
                d.code,
                "E_MODULE_NOT_FOUND" | "E_IMPORT_NO_PATH" | "E_IMPORT_ROOT_REQUIRED"
            )
        }),
        "{:#?}",
        result.checked.diagnostics
    );
}

#[test]
fn a_library_path_resolves_a_module_outside_the_project() {
    use kestrel::native::TemporaryDirectory;
    use std::{fs, process::Command};

    let library = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::create_dir_all(library.path().join("framework")).unwrap();
    fs::write(
        library.path().join("framework/app.kes"),
        "public function greeting() : String = \"hello\"\n",
    )
    .unwrap();
    let project = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = project.path().join("main.kes");
    fs::write(
        &file,
        "import framework.app.{greeting}\nfunction main() : String = greeting()\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["check", "--root"])
        .arg(project.path())
        .arg(&file)
        .env("KESTREL_LIBRARY_PATH", library.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_name_missing_from_a_library_names_the_copy_that_was_read() {
    use kestrel::native::TemporaryDirectory;
    use std::{fs, process::Command};

    let library = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::create_dir_all(library.path().join("framework")).unwrap();
    fs::write(
        library.path().join("framework/app.kes"),
        "public function greeting() : String = \"hello\"\n",
    )
    .unwrap();
    let project = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = project.path().join("main.kes");
    fs::write(
        &file,
        "import framework.app.{farewell}\nfunction main() : String = farewell()\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["check", "--root"])
        .arg(project.path())
        .arg(&file)
        .env("KESTREL_LIBRARY_PATH", library.path())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // Windows writes a canonical path as `\\?\C:\...`, and messages leave that prefix out.
    let copy = library.path().canonicalize().unwrap().display().to_string();
    let copy = copy.strip_prefix(r"\\?\").unwrap_or(&copy);
    let wanted = format!("`framework.app` was read from {copy}.");
    assert!(said.contains(&wanted), "{said}");
}

#[test]
fn a_bare_case_of_an_imported_enum_is_not_a_new_name() {
    use kestrel::{modules::check_text, native::TemporaryDirectory};

    let folder = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(
        folder.path().join("colors.kes"),
        "public enum Color { Red, Green }\n",
    )
    .unwrap();
    let codes = |pattern: &str| {
        let text = format!(
            "import colors.{{Color}}\nlet c : Color? := Some(Color.Green)\nprint(match c {{ {pattern}, _ => 0 }})\n"
        );
        check_text(folder.path().join("main.kes"), folder.path(), text)
            .unwrap()
            .modules
            .iter()
            .flat_map(|module| &module.checked.diagnostics)
            .map(|diagnostic| diagnostic.code)
            .collect::<Vec<_>>()
    };
    // `Red` would otherwise match every color.
    assert_eq!(codes("Some(Red) => 1"), ["E_PATTERN_CASE"]);
    assert_eq!(codes("Some(Color.Red) => 1"), [""; 0]);
    assert_eq!(codes("Some(Color.Red) => 1, Some(X) => 2"), [""; 0]);
}
