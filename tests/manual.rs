//! The examples of the manuals are programs. Many leave out what the text around
//! them defines, so there a missing name is fine and any other error is not. The first
//! example of a guide under `docs` is a whole program when it starts with an import.

use kestrel::modules::check_text;
use std::path::{Path, PathBuf};

/// What a part of a larger program reports.
const PART: &[&str] = &[
    "E_UNKNOWN_NAME",
    "E_UNKNOWN_TYPE",
    "E_UNKNOWN_TRAIT",
    "E_MODULE_NOT_FOUND",
    "E_PROOF_OPAQUE",
    "E_C_HEADER",
    "E_RESOURCE_PATH",
    // A script shows a value on a line of its own.
    "E_UNUSED_RESULT",
];

/// The files that a reader has and this test does not.
const OUTSIDE: &[&str] = &["E_MODULE_NOT_FOUND", "E_C_HEADER", "E_RESOURCE_PATH"];

/// Each example of a page that is no project file and shows no mistake, with its line.
fn examples(text: &str) -> Vec<(usize, String)> {
    let text = text.replace("\r\n", "\n");
    let mut line = 1;
    let mut found = vec![];
    for (index, part) in text.split("```").enumerate() {
        if let Some(code) = part.strip_prefix("kestrel\n")
            && index % 2 == 1
            && !code.starts_with("package ")
            && !code.contains("// error")
        {
            found.push((line, code.to_owned()));
        }
        line += part.matches('\n').count();
    }
    found
}

/// The first error of `code`, as a program in an empty folder.
fn first_error(root: &Path, code: &str) -> Option<(&'static str, String)> {
    let project = check_text(root.join("main.kes"), root, code.to_owned()).unwrap();
    let module = project.modules.last().unwrap();
    let mut all = module
        .parsed
        .diagnostics
        .iter()
        .chain(&module.checked.diagnostics);
    let error = all.find(|d| d.code.starts_with("E_"))?;
    Some((error.code, error.message.clone()))
}

fn pages(folder: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(pages(&path));
        } else if path.extension().is_some_and(|end| end == "md") {
            found.push(path);
        }
    }
    found
}

#[test]
fn the_examples_of_the_manuals_are_programs() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = std::env::temp_dir().join(format!("kestrel-manual-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("main.kes"), "").unwrap();
    let manuals = ["README.md", "SYNTAX.md", "MATH.md", "KESNET.md"].map(|name| source.join(name));
    let guides = pages(&source.join("docs"));
    let mut checked = 0;
    let mut wrong = vec![];
    for (page, guide) in manuals
        .iter()
        .map(|page| (page, false))
        .chain(guides.iter().map(|page| (page, true)))
    {
        let examples = examples(&std::fs::read_to_string(page).unwrap());
        for (index, (line, code)) in examples.iter().enumerate() {
            // A guide also lists signatures, which are no programs.
            if guide && !code.starts_with("import ") {
                continue;
            }
            checked += 1;
            let allowed = if guide && index == 0 { OUTSIDE } else { PART };
            if let Some((name, message)) = first_error(&root, code)
                && !allowed.contains(&name)
            {
                wrong.push(format!("{}:{line}: {name}: {message}", page.display()));
            }
        }
    }
    std::fs::remove_dir_all(&root).ok();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(checked > 200, "{checked}");
}
