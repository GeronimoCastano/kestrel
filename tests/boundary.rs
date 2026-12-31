//! The boundary: only a file that starts with `boundary` writes C. A `const T *` followed by
//! its count crosses as one Array, and a `handle` declared in a boundary file is made there
//! and only passed on by the files that import it.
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

/// A header whose `const T *` parameters are followed by counts, and the C file beside it.
fn arrays(dir: &Path) {
    fs::write(
        dir.join("arrays.h"),
        r#"#include <stdint.h>
#include <stddef.h>

double arr_sum(const double *values, int count);
int64_t arr_total(const int64_t *items, size_t count);
int arr_true(const _Bool *flags, int count);
double arr_named(const char *name, const double *values, int count, double scale);
"#,
    )
    .unwrap();
    fs::write(
        dir.join("arrays.c"),
        r#"#include "arrays.h"

double arr_sum(const double *values, int count) {
    double total = 0.0;
    for (int i = 0; i < count; i++) total += values[i];
    return total;
}
int64_t arr_total(const int64_t *items, size_t count) {
    int64_t total = 0;
    for (size_t i = 0; i < count; i++) total += items[i];
    return total;
}
double arr_named(const char *name, const double *values, int count, double scale) {
    return name[0] == 'a' ? arr_sum(values, count) * scale : -1.0;
}
int arr_true(const _Bool *flags, int count) {
    int n = 0;
    for (int i = 0; i < count; i++) n += flags[i] ? 1 : 0;
    return n;
}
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

/// The rendered diagnostics of a program that must not check.
fn refused(dir: &Path) -> String {
    match check(dir) {
        Ok(_) => panic!("the program should be refused"),
        Err(diagnostics) => diagnostics,
    }
}

fn execute(project: &ProjectCheck) -> Output {
    let program = core::lower(project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    Command::new(&binary).output().unwrap()
}

fn run_ok(dir: &Path) -> String {
    let project = check(dir).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    let output = execute(&project);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_file_that_does_not_start_with_boundary_writes_no_c() {
    for source in [
        "import c \"arrays.h\"\nlet n := 1",
        "import trusted \"arrays.h\"\nlet n := 1",
        "let n := unsafe { 1 }",
        "handle AppRef : double",
    ] {
        let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
        arrays(dir.path());
        fs::write(dir.path().join("app.kes"), source).unwrap();
        assert!(
            refused(dir.path()).contains("E_BOUNDARY_ONLY"),
            "`{source}` should need a boundary file"
        );
    }
}

#[test]
fn a_const_pointer_with_a_count_crosses_as_an_array() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    arrays(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import c "arrays.h"

function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values) }
function total(items : Array[Int]) : Int with Effects = unsafe { arr_total(items).toInt() }
function count(flags : Array[Bool]) : Int with Effects = unsafe { arr_true(flags).toInt() }

let values := [1.5, 2.5, 4.0].toArray()
print(sum(values))
print(total([10, 20, 30].toArray()))
print(count([true, false, true].toArray()))
"#,
    )
    .unwrap();
    assert_eq!(run_ok(dir.path()), "8.0\n60\n2\n");
}

#[test]
fn an_array_crosses_beside_text() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    arrays(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import c "arrays.h"

function named(name : String, values : Array[double]) : double with Effects = unsafe { arr_named(name, values, 2.0) }

print(named("a", [1.5, 2.5].toArray()))
print(named("b", [1.5].toArray()))
print(named("a", [].toArray()))
"#,
    )
    .unwrap();
    assert_eq!(run_ok(dir.path()), "8.0\n-1.0\n0.0\n");
}

#[test]
fn the_count_is_not_an_argument_and_the_element_type_must_match() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    arrays(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import c "arrays.h"
function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values, 3) }
print(sum([1.0].toArray()))
"#,
    )
    .unwrap();
    assert!(refused(dir.path()).contains("E_CALL_ARGUMENTS"));
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import c "arrays.h"
function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values) }
print(sum([1, 2].toArray()))
"#,
    )
    .unwrap();
    assert!(refused(dir.path()).contains("E_TYPE"));
}

#[test]
fn a_declared_handle_is_made_in_its_boundary_file_and_passed_on() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("kit.kes"),
        r#"boundary
public handle AppRef : double
public function make(x : double) : AppRef = AppRef(x)
public function value(app : AppRef) : double = app.toDouble()
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("app.kes"),
        r#"import kit.{AppRef, make, value}
let a := make(2.5)
print(value(a))
print(a == make(2.5))
print(a != make(1.0))
"#,
    )
    .unwrap();
    assert_eq!(run_ok(dir.path()), "2.5\ntrue\ntrue\n");
}

#[test]
fn an_importer_cannot_make_a_handle_or_read_it_as_an_int() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("kit.kes"),
        "boundary\npublic handle AppRef : double\npublic function make(x : double) : AppRef = AppRef(x)\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "import kit.{AppRef, make}\nlet b := AppRef(1.0)\nprint(make(1.0).toInt())\n",
    )
    .unwrap();
    let diagnostics = refused(dir.path());
    assert!(diagnostics.contains("E_BOUNDARY_ONLY"), "{diagnostics}");
    assert!(diagnostics.contains("E_UNKNOWN_MEMBER"), "{diagnostics}");
}

#[test]
fn a_handle_without_public_is_not_exported() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("kit.kes"),
        "boundary\nhandle Hidden : double\n",
    )
    .unwrap();
    fs::write(dir.path().join("app.kes"), "import kit.{Hidden}\n").unwrap();
    assert!(refused(dir.path()).contains("E_PRIVATE_IMPORT"));
}

#[test]
fn only_the_declaring_boundary_file_calls_its_c_functions() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    arrays(dir.path());
    fs::write(
        dir.path().join("kit.kes"),
        r#"boundary
import c "arrays.h"
public function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values) }
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "import kit.{sum}\nprint(sum([1.0].toArray()))\n",
    )
    .unwrap();
    assert_eq!(run_ok(dir.path()), "1.0\n");
    fs::write(
        dir.path().join("app.kes"),
        "import kit.{sum}\nprint(unsafe { arr_sum([1.0].toArray(), 1) })\n",
    )
    .unwrap();
    assert!(refused(dir.path()).contains("E_BOUNDARY_ONLY"));
}

#[test]
fn handle_stays_an_ordinary_name_outside_a_declaration() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "let handle := 3\nfunction bump(handle : Int) : Int = handle + 1\nprint(bump(handle))\n",
    )
    .unwrap();
    assert_eq!(run_ok(dir.path()), "4\n");
}
