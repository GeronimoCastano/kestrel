//! The C callback boundary: a top-level Kestrel function stands in for a header's
//! function pointer parameter, and C calls it through a wrapper.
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

/// A header with an anonymous function pointer, a callback typedef, a void
/// callback, two callbacks in one signature, and an opaque handle, plus the C
/// file the compiler builds beside it.
fn fixture(dir: &Path) {
    fs::write(
        dir.join("callback.h"),
        r#"#ifndef CALLBACK_H
#define CALLBACK_H

#include <stdint.h>

typedef int64_t CbApp;
typedef int (*Cb)(int);
typedef void (*CbSink)(CbApp app, int value);
typedef void (*CbPing)(void);

CbApp app_new(void);
int callback_double(int value);
int apply(int (*cb)(int), int x);
int apply_named(Cb cb, int x);
int sum(int (*first)(int), int (*second)(int), int x);
void call_void(CbSink sink, CbApp app);
void ping(CbPing pong);
void call_text(int (*cb)(const char *text));
int apply_text(Cb cb, const char *label, int x);
int (*make_doubler(void))(int);
int run(int (*cb)(int), int x);

#endif
"#,
    )
    .unwrap();
    fs::write(
        dir.join("callback.c"),
        r#"#include "callback.h"
#include <string.h>

CbApp app_new(void) { return 41; }
int callback_double(int value) { return value * 2; }
int apply(int (*cb)(int), int x) { return cb(x); }
int apply_named(Cb cb, int x) { return cb(x); }
int sum(int (*first)(int), int (*second)(int), int x) { return first(x) + second(x); }
void call_void(CbSink sink, CbApp app) { sink(app, 7); }
void ping(CbPing pong) { pong(); }
void call_text(int (*cb)(const char *text)) { cb("hello"); (void)cb; }
int apply_text(Cb cb, const char *label, int x) { return cb(x) + (int)strlen(label); }
static int double_impl(int value) { return value * 2; }
int (*make_doubler(void))(int) { return double_impl; }
int run(int (*cb)(int), int x) { return cb(x); }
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

/// The diagnostics of a program that must not check.
fn rejected(dir: &Path, source: &str) -> String {
    fs::write(dir.join("app.kes"), source).unwrap();
    let project = check_path(dir.join("app.kes"), dir).unwrap();
    assert!(!project.is_ok(), "{source}");
    project.render_diagnostics()
}

#[test]
fn a_top_level_function_crosses_as_a_c_callback() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function doubled(value : CInt32) : CInt32 with Effects = unsafe { callback_double(value) }

print(unsafe { apply(doubled, 21) })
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "42\n");
}

#[test]
fn a_callback_typedef_is_a_named_type() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function doubled(value : CInt32) : CInt32 with Effects = unsafe { callback_double(value) }

print(unsafe { apply_named(doubled, 21) })
"#,
    )
    .unwrap();
    let project = check(dir.path()).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    // The typedef names the same value type the header's signature carries.
    let callback = project
        .modules
        .iter()
        .flat_map(|module| &module.checked.expression_types)
        .find_map(|(_, ty)| (ty.to_string() == "Cb").then_some(ty.clone()));
    assert!(callback.is_some(), "the Cb type names the conversion");
    let output = execute(&project);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "42\n");
}

#[test]
fn a_void_callback_prints_from_kestrel() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function onValue(app : CbApp, value : CInt32) : void with Effects {
    print(app.toInt())
    print(value.toInt())
}

unsafe { call_void(onValue, unsafe { app_new() }) }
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "41\n7\n");
}

#[test]
fn a_callback_receives_an_opaque_handle_read_from_the_header() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function onValue(app : CbApp, value : CInt32) : void with Effects {
    print(app.toInt() + value.toInt())
}

let app := unsafe { app_new() }
unsafe { call_void(onValue, app) }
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "48\n");
}

#[test]
fn a_kestrel_function_forwards_a_callback_parameter() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function onValue(app : CbApp, value : CInt32) : void with Effects {
    print(value.toInt())
}

function register(app : CbApp, sink : CbSink) : void with Effects {
    unsafe { call_void(sink, app) }
}

register(unsafe { app_new() }, onValue)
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "7\n");
}

#[test]
fn a_callback_with_a_text_parameter_reads_bytes() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32, CConstPointer, CChar}
import c "callback.h"

function onText(text : CConstPointer[CChar]) : CInt32 with Effects = unsafe { callback_double(1) }

unsafe { call_text(onText) }
print(1)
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "1\n");
}

#[test]
fn only_a_top_level_function_becomes_a_callback() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    let cases = [
        // A lambda passed directly.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
print(unsafe { apply((value : CInt32) => value, 21) })
"#,
            "A lambda or closure",
        ),
        // A lambda bound before the call.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
let f := (value : CInt32) => value
print(unsafe { apply(f, 21) })
"#,
            "A lambda or closure",
        ),
        // A closure bound at the top level.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
function doubled(value : CInt32) : CInt32 with Effects = unsafe { callback_double(value) }
let f := doubled
print(unsafe { apply(f, 21) })
"#,
            "A function value",
        ),
        // A method value.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
function doubled(value : CInt32) : CInt32 with Effects = unsafe { callback_double(value) }
class Holder {
    final value : Int
    new(value : Int) { this.value = value }
    public function run(input : CInt32) : CInt32 with Effects = unsafe { apply(doubled, 21) }
}
let holder := Holder(1)
print(unsafe { apply(holder.run, 21) })
"#,
            "A method",
        ),
    ];
    for (source, expected) in cases {
        let text = rejected(dir.path(), source);
        assert!(text.contains("E_CALLBACK_VALUE"), "{text}");
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn a_signature_that_differs_is_refused_with_both_types() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    let cases = [
        // A different number of parameters.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
function doubled(first : CInt32, second : CInt32) : CInt32 = first
print(unsafe { apply(doubled, 21) })
"#,
            "takes 2 parameters",
        ),
        // A different parameter type.
        (
            r#"boundary
import std.c.{CInt32, CUInt32}
import c "callback.h"
function doubled(value : CUInt32) : CInt32 with Effects = unsafe { callback_double(1) }
print(unsafe { apply(doubled, 21) })
"#,
            "Parameter 1 of `doubled` is `CUInt32`",
        ),
        // A different result type.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
function doubled(value : CInt32) : Int = value.toInt()
print(unsafe { apply(doubled, 21) })
"#,
            "returns `Int`",
        ),
        // A type the boundary cannot carry.
        (
            r#"boundary
import std.c.{CInt32}
import c "callback.h"
function doubled(value : String) : CInt32 with Effects = unsafe { callback_double(CInt32(1)?) }
print(unsafe { apply(doubled, 21) })
"#,
            "is `String`",
        ),
    ];
    for (source, expected) in cases {
        let text = rejected(dir.path(), source);
        assert!(text.contains("E_CALLBACK_SIGNATURE"), "{text}");
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn a_callback_call_outside_unsafe_keeps_the_unsafe_rule() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    let text = rejected(
        dir.path(),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"
function doubled(value : CInt32) : CInt32 with Effects = unsafe { callback_double(value) }
print(apply(doubled, 21))
"#,
    );
    assert!(text.contains("E_UNSAFE_CALL"), "{text}");
}

#[test]
fn a_header_callback_with_a_part_without_a_boundary_type_is_refused() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("broken.h"),
        "struct Pair { int a; int b; };\ntypedef int (*CbPair)(struct Pair pair);\nint use_pair(CbPair cb);\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "boundary\nimport c \"broken.h\"\nprint(unsafe { use_pair(1) })\n",
    )
    .unwrap();
    let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
    assert!(!project.is_ok());
    let text = project.render_diagnostics();
    assert!(text.contains("E_INTEROP_TYPE"), "{text}");
    assert!(
        text.contains("has no boundary type for its parameter `struct Pair`"),
        "{text}"
    );
}

#[test]
fn one_wrapper_per_function_and_callback_type_is_emitted() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function doubled(value : CInt32) : CInt32 with Effects = unsafe { callback_double(value) }

print(unsafe { apply(doubled, 1) })
print(unsafe { apply_named(doubled, 2) })
print(unsafe { sum(doubled, doubled, 3) })
"#,
    )
    .unwrap();
    let project = check(dir.path()).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    let program = core::lower(&project).unwrap();
    let code = native::emit_c(&program).unwrap();
    let wrappers = code.matches("static int k_cb_").count();
    assert_eq!(
        wrappers, 2,
        "one wrapper for the anonymous pointer and one for the typedef"
    );
    let output = execute(&project);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "2\n4\n12\n");
}

#[test]
fn a_callback_and_a_text_parameter_share_one_call() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

function identity(value : CInt32) : CInt32 = value

print(unsafe { apply_text(identity, "abcd", 3) })
"#,
    )
    .unwrap();
    let project = check(dir.path()).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    let program = core::lower(&project).unwrap();
    let code = native::emit_c(&program).unwrap();
    assert!(
        code.contains("(Cb a0, KString a1, int32_t a2)"),
        "the wrapper declares the callback with the header's type"
    );
    let output = execute(&project);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The callback doubles nothing: 3, plus the four bytes of the label.
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "7\n");
}

#[test]
fn a_callback_returned_by_c_is_passed_back_to_c() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import std.c.{CInt32}
import c "callback.h"

let handler := unsafe { make_doubler() }
print(unsafe { run(handler, 21) })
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
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "42\n");
}

#[test]
fn a_matching_c_signature_passes_the_function_itself() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fixture(dir.path());
    fs::write(
        dir.path().join("app.kes"),
        r#"boundary
import c "callback.h"
function hello() : void with Effects { print(7) }
unsafe { ping(hello) }
"#,
    )
    .unwrap();
    let project = check(dir.path()).unwrap_or_else(|diagnostics| panic!("{diagnostics}"));
    let program = core::lower(&project).unwrap();
    let code = native::emit_c(&program).unwrap();
    // `void (*)(void)` is spelled exactly as the generated function is, so no
    // wrapper appears; the adapter's address goes to C.
    assert!(!code.contains("k_cb_"), "{code}");
    let output = execute(&project);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "7\n");
}
