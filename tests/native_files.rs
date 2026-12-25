//! `import c "lib/power.h"` builds the files beside the header: C on every platform, and
//! Objective-C and Swift on a Mac. A manifest names all of them for a packager.

use kestrel::native::TemporaryDirectory;
use std::{fs, path::Path, process::Command};

fn kestrel(folder: &Path, arguments: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(arguments)
        .current_dir(folder)
        .output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    (
        output.status.success(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

/// A package whose boundary file calls one function from each language.
fn package(folder: &Path) {
    let write = |name: &str, text: &str| {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("kestrel.project", "package fixture\n");
    write("lib/plain.h", "int plain_twice(int value);\n");
    write(
        "lib/plain.c",
        "#include \"plain.h\"\nint plain_twice(int value) { return value * 2; }\n",
    );
    write("lib/apple.h", "int apple_words(const char *text);\n");
    write(
        "lib/apple.m",
        "@import Foundation;\n#include \"apple.h\"\nint apple_words(const char *text) {\n    NSString *words = @(text);\n    return (int)[words componentsSeparatedByString:@\" \"].count;\n}\n",
    );
    write(
        "lib/bird.h",
        "typedef struct { int wings; } Bird;\nint bird_length(const char *text);\n",
    );
    write(
        "lib/bird.swift",
        "import Foundation\n\n@_cdecl(\"bird_length\")\npublic func birdLength(_ text: UnsafePointer<CChar>) -> CInt {\n    let bird = Bird(wings: 2)\n    return CInt(String(cString: text).count) * bird.wings\n}\n",
    );
    write("lib/bird.java", "class Bird {}\n");
}

const PLAIN: &str = "boundary\nimport c \"lib/plain.h\"\nimport std.c.{CInt32}\nprint(unsafe { plain_twice(CInt32(21)?) }.toInt())\n";

#[test]
fn a_c_file_beside_a_header_is_built_everywhere() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    package(dir.path());
    fs::write(dir.path().join("main.kes"), PLAIN).unwrap();
    let (ok, out, err) = kestrel(dir.path(), &["run", "main.kes"]);
    assert!(ok, "{err}");
    assert_eq!(out, "42\n");
}

#[test]
fn the_manifest_names_the_files_of_every_platform() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    package(dir.path());
    fs::write(
        dir.path().join("main.kes"),
        "boundary\nimport c \"lib/plain.h\"\nimport c \"lib/bird.h\"\nprint(1)\n",
    )
    .unwrap();
    let (ok, _, err) = kestrel(
        dir.path(),
        &[
            "build",
            "--emit-c",
            "out.c",
            "--manifest",
            "out.json",
            "main.kes",
        ],
    );
    assert!(ok, "{err}");
    let text = fs::read_to_string(dir.path().join("out.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    let names = manifest["native"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| {
            let path = Path::new(path.as_str().unwrap());
            assert!(path.is_absolute() && path.is_file(), "{}", path.display());
            path.file_name().unwrap().to_str().unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["plain.c", "bird.swift", "bird.java"]);
}

#[test]
fn an_output_never_replaces_a_native_file() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    package(dir.path());
    fs::write(dir.path().join("main.kes"), PLAIN).unwrap();
    let (ok, _, err) = kestrel(
        dir.path(),
        &["build", "--emit-c", "lib/plain.c", "main.kes"],
    );
    assert!(!ok);
    assert!(err.contains("overwrite an input source file"), "{err}");
}

#[cfg(target_os = "macos")]
mod apple {
    use super::*;

    const BOTH: &str = "boundary\nimport c \"lib/apple.h\"\nimport c \"lib/bird.h\"\nprint(unsafe { apple_words(\"one two three\") }.toInt())\nprint(unsafe { bird_length(\"kestrel\") }.toInt())\n";

    #[test]
    fn objective_c_and_swift_are_built_on_a_mac() {
        let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        package(dir.path());
        fs::write(dir.path().join("main.kes"), BOTH).unwrap();
        let (ok, out, err) = kestrel(dir.path(), &["run", "main.kes"]);
        assert!(ok, "{err}");
        assert_eq!(out, "3\n14\n");
    }

    #[test]
    fn a_session_calls_them_too() {
        use std::io::Write as _;
        let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        package(dir.path());
        fs::write(
            dir.path().join("bridge.kes"),
            "boundary\nimport c \"lib/apple.h\"\nimport c \"lib/bird.h\"\npublic function words(text : String) : Int with Effects = unsafe { apple_words(text) }.toInt()\npublic function wings(text : String) : Int with Effects = unsafe { bird_length(text) }.toInt()\n",
        )
        .unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .arg("session")
            .current_dir(dir.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let entries =
            "import bridge.{words, wings}\nprint(words(\"a b\"))\nprint(wings(\"abc\"))\n:quit\n";
        child
            .stdin
            .take()
            .unwrap()
            .write_all(entries.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(
            out.contains("2\n") && out.contains("6\n"),
            "{out}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_mistake_in_a_native_file_names_the_file() {
        let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        package(dir.path());
        fs::write(dir.path().join("lib/bird.swift"), "let x: Int = \"\"\n").unwrap();
        fs::write(dir.path().join("main.kes"), BOTH).unwrap();
        let (ok, _, err) = kestrel(dir.path(), &["run", "main.kes"]);
        assert!(!ok);
        assert!(
            err.contains("Compiling") && err.contains("bird.swift"),
            "{err}"
        );
    }
}
