//! An import takes the proofs of a library module as they are, because this test
//! has checked them. A theorem of the library that no longer checks fails here.

use std::process::Command;

#[test]
fn the_kernel_checks_every_proof_of_the_library() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = vec![];
    for entry in std::fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|end| end != "kes")
            || !std::fs::read_to_string(&path).unwrap().contains("theorem ")
        {
            continue;
        }
        let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .args(["check", "--trusted"])
            .arg(&path)
            .output()
            .unwrap();
        let shown = [output.stdout, output.stderr].concat();
        let shown = String::from_utf8_lossy(&shown);
        assert!(output.status.success(), "{shown}");
        assert!(!shown.contains(": trusted "), "{shown}");
        checked.push(path.file_name().unwrap().to_owned());
    }
    for module in ["algebra.kes", "lists.kes", "nat.kes", "real.kes"] {
        assert!(checked.iter().any(|name| name == module), "{checked:?}");
    }
}
