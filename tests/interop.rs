//! The C boundary: header constants become Int values, and header typedefs that
//! name an opaque handle become nominal types that only `.toInt()` opens.
use kestrel::{
    core,
    modules::{ProjectCheck, check_path},
    native::{self, TemporaryDirectory},
};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

/// A header with an enum, whole-number macros, one int64 handle and one struct
/// pointer, plus the C file the compiler builds beside it.
fn fixture(dir: &Path) {
    fs::write(
        dir.join("kui.h"),
        r#"#ifndef KUI_KUI_H
#define KUI_KUI_H

#include <stdint.h>

typedef int64_t KuiApp;
typedef struct KuiNode *KuiNode;
typedef uint32_t Flags;

enum KuiKind { KIND_COLUMN = 1, KIND_ROW, KIND_BOX = 7 };

#define KUI_MASK 0x2A
#define KUI_STEP 3UL
#define KUI_NEGATIVE -4
#define KUI_VERSION "0.1.0"
#define KUI_ADD(a, b) ((a) + (b))
#define KUI_TOO_BIG 0xFFFFFFFFFFFFFFFFULL

KuiApp kui_app_create(const char *title);
int64_t kui_app_id(KuiApp app);
uint32_t kui_flags(Flags flags);
int kui_app_same(KuiApp left, KuiApp right);
KuiNode kui_node_new(int64_t tag);
struct KuiNode *kui_node_spawn(int64_t tag);
int64_t kui_node_tag(struct KuiNode *node);
void kui_node_free(KuiNode node);

#endif
"#,
    )
    .unwrap();
    fs::write(
        dir.join("kui.c"),
        r#"#include "kui.h"
#include <stdlib.h>

struct KuiNode { int64_t tag; };

KuiApp kui_app_create(const char *title) { (void)title; return 41; }
int64_t kui_app_id(KuiApp app) { return app; }
uint32_t kui_flags(Flags flags) { return flags; }
int kui_app_same(KuiApp left, KuiApp right) { return left == right; }
KuiNode kui_node_new(int64_t tag) { KuiNode node = malloc(sizeof *node); node->tag = tag; return node; }
struct KuiNode *kui_node_spawn(int64_t tag) { return kui_node_new(tag); }
int64_t kui_node_tag(struct KuiNode *node) { return node->tag; }
void kui_node_free(KuiNode node) { free(node); }
"#,
    )
    .unwrap();
}

fn check(dir: &Path) -> Result<ProjectCheck, String> {
    let project = check_path(dir.join("app.kes"), dir).expect("the source reads");
    if project.is_ok() {
        Ok(project)
    } else {
        Err(project.render_diagnostics())
    }
}

fn execute(project: &ProjectCheck) -> Output {
    let program = core::lower(project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    Command::new(&binary).output().unwrap()
}

#[test]
fn header_constants_and_handles_cross_the_boundary() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt64, CUInt32}
import c "kui.h"

function tagOf(node : KuiNode) : Int with Effects = unsafe { kui_node_tag(node).toInt() }

function makeNode(tag : Int) : KuiNode or Error with Effects {
    let value := CInt64(tag)?
    unsafe { kui_node_new(value) }
}

function makeApp(title : String) : KuiApp or Error with Effects = unsafe { kui_app_create(title) }

print(KIND_COLUMN)
print(KIND_ROW)
print(KIND_BOX)
print(KUI_MASK)
print(KUI_STEP)
print(KUI_NEGATIVE)
print(unsafe { kui_flags(CUInt32(3)?) }.toInt())
let app := makeApp("demo")?
print(app.toInt())
print(unsafe { kui_app_id(app) })
let same := app
print(same == app)
print(same != app)
let node := makeNode(9)?
print(tagOf(node))
let other := makeNode(9)?
print(node == other)
print(node != other)
print(unsafe { kui_app_same(app, same) })
let spawned := unsafe { kui_node_spawn(CInt64(12)?) }
print(tagOf(spawned))
unsafe { kui_node_free(spawned) }
unsafe { kui_node_free(node) }
unsafe { kui_node_free(other) }
"#,
    )
    .unwrap();
    let project = check(dir.path()).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    let output = execute(&project);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1\n2\n7\n42\n3\n-4\n3\n41\n41\ntrue\nfalse\n9\nfalse\ntrue\n1\n12\n"
    );
}

#[test]
fn an_int_and_a_handle_do_not_convert_either_way() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    let cases = [
        // An integer literal where a handle is declared.
        "boundary\nimport c \"kui.h\"\nunsafe { kui_app_id(0) }",
        // An Int value where a handle is declared.
        "boundary\nimport c \"kui.h\"\nlet n := 5\nunsafe { kui_app_id(n) }",
        // A handle where an Int is declared.
        "boundary\nimport c \"kui.h\"\nlet app := unsafe { kui_app_create(\"x\") }\nlet n : Int = app\nprint(n)",
        // A written type with a number at the other side of the binding.
        "boundary\nimport c \"kui.h\"\nlet app : KuiApp = 0\nprint(app.toInt())",
        // A constructor spelling, as a class would have.
        "boundary\nimport c \"kui.h\"\nlet app : KuiApp = KuiApp(0)\nprint(app.toInt())",
        // The same rule inside a call that already has a handle argument.
        "boundary\nimport c \"kui.h\"\nfunction same(a : KuiApp, b : KuiApp) : Bool with Effects = unsafe { kui_app_same(a, b) == 1 }\nprint(same(1, 2))",
    ];
    for source in cases {
        fs::write(dir.path().join("app.kes"), source).unwrap();
        let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
        assert!(!project.is_ok(), "{source}");
        let text = project.render_diagnostics();
        assert!(text.contains("E_C_HANDLE"), "{text}");
        assert!(text.contains("KuiApp"), "{text}");
        assert!(text.contains("kui.h"), "{text}");
    }
}

#[test]
fn a_handle_of_one_type_is_not_a_handle_of_another() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt64}
import c "kui.h"
let node := unsafe { kui_node_new(CInt64(1)?) }
unsafe { kui_app_id(node) }
"#,
    )
    .unwrap();
    let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
    assert!(!project.is_ok());
    let text = project.render_diagnostics();
    assert!(text.contains("E_CALL_ARGUMENTS"), "{text}");
    assert!(
        text.contains("KuiNode") && text.contains("KuiApp"),
        "{text}"
    );
}

#[test]
fn only_whole_integer_names_enter_the_scope() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("plain.h"),
        "#define KUI_VERSION \"0.1.0\"\n#define KUI_ADD(a, b) ((a) + (b))\n#define KUI_TOO_BIG 0xFFFFFFFFFFFFFFFFULL\n#define KUI_BODY (1 + 2)\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "boundary\nimport c \"plain.h\"\nprint(KUI_VERSION)\n",
    )
    .unwrap();
    let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
    assert!(!project.is_ok());
    let text = project.render_diagnostics();
    // Importing the header is fine; using a name it does not define is not.
    assert!(!text.contains("E_C_HEADER"), "{text}");
    assert!(
        text.contains("E_UNKNOWN_NAME") && text.contains("KUI_VERSION"),
        "{text}"
    );
    for name in ["KUI_ADD", "KUI_TOO_BIG", "KUI_BODY"] {
        fs::write(
            dir.path().join("app.kes"),
            format!("boundary\nimport c \"plain.h\"\nprint({name})\n"),
        )
        .unwrap();
        let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
        assert!(!project.is_ok(), "{name} was imported");
        assert!(
            project.render_diagnostics().contains("E_UNKNOWN_NAME"),
            "{}",
            project.render_diagnostics()
        );
    }
}

#[test]
fn two_headers_share_a_constant_only_when_the_value_matches() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(dir.path().join("first.h"), "#define SHARED 1\n").unwrap();
    fs::write(dir.path().join("second.h"), "#define SHARED 1\n").unwrap();
    fs::write(dir.path().join("third.h"), "#define SHARED 2\n").unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "boundary\nimport c \"first.h\"\nimport c \"second.h\"\nprint(SHARED)\n",
    )
    .unwrap();
    let project = check(dir.path()).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    let output = execute(&project);
    assert!(output.status.success());
    assert_eq!(output.stdout, b"1\n");
    fs::write(
        dir.path().join("app.kes"),
        "boundary\nimport c \"first.h\"\nimport c \"third.h\"\nprint(SHARED)\n",
    )
    .unwrap();
    let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
    assert!(!project.is_ok());
    let text = project.render_diagnostics();
    assert!(
        text.contains("E_DUPLICATE_IMPORT") && text.contains("SHARED"),
        "{text}"
    );
}
