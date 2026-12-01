//! Elementwise tensor methods through the real native backend: unary maps,
//! clamp, the flat arg reductions, concatenation, the conversions out of a
//! tensor, and the bounded display that print uses.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

/// Runs a program with `kestrel run`, which loads the prelude and standard modules.
fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap()
}
fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
/// Checks a program without running it and returns the rendered diagnostics.
fn diagnostics(source: &str) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("check")
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(!output.status.success(), "{source}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn every_elementwise_method_keeps_the_shape_and_the_values() {
    let output = stdout(
        r#"
let a := Tensor([1.0, 4.0, 9.0], shape = (3,))
print(a.square())
print(a.sqrt())
let x := Tensor([0.25, 0.5, 0.75], shape = (3,))
print((x.exp().log() - x).abs().max() < 1e-12)
print((x.sigmoid() - ((x / 2.0).tanh() + 1.0) / 2.0).abs().max() < 1e-12)
let zero := Tensor([0.0, 0.0, 0.0], shape = (3,))
print(zero.exp())
print(zero.tanh())
print(zero.sigmoid())
let b := Tensor([-2.0, 3.0, -4.5], shape = (3,))
print(b.abs())
print(b.clamp(-3.0, 2.5))
print(a.argmax())
print(a.argmin())
let ties := Tensor([3.0, 1.0, 3.0, 1.0], shape = (4,))
print(ties.argmax())
print(ties.argmin())
print(b.toArray())
print(b.toList())
"#,
    );
    assert_eq!(
        output,
        "[1.0, 16.0, 81.0]\n\
         [1.0, 2.0, 3.0]\n\
         true\n\
         true\n\
         [1.0, 1.0, 1.0]\n\
         [0.0, 0.0, 0.0]\n\
         [0.5, 0.5, 0.5]\n\
         [2.0, 3.0, 4.5]\n\
         [-2.0, 2.5, -3.0]\n\
         2\n\
         0\n\
         0\n\
         1\n\
         [-2.0, 3.0, -4.5]\n\
         [-2.0, 3.0, -4.5]\n"
    );
}

#[test]
fn slice_views_and_transposes_flow_through_the_new_methods() {
    let output = stdout(
        r#"
let m := Tensor([1.0, 2.0, 3.0, 4.0, 5.0, 6.0], shape = (2, 3))
let s : Tensor[double, (2, 2)] = m[:, 1:3]
print(s.square())
print(s.toArray())
print(s.toList())
print(s.argmax())
let t := m.T
print(t.square())
print(t.concat(t, axis = 1))
"#,
    );
    assert_eq!(
        output,
        "[[4.0, 9.0],\n [25.0, 36.0]]\n\
         [2.0, 3.0, 5.0, 6.0]\n\
         [2.0, 3.0, 5.0, 6.0]\n\
         3\n\
         [[1.0, 16.0],\n [4.0, 25.0],\n [9.0, 36.0]]\n\
         [[1.0, 4.0, 1.0, 4.0],\n [2.0, 5.0, 2.0, 5.0],\n [3.0, 6.0, 3.0, 6.0]]\n"
    );
}

#[test]
fn concat_joins_both_axes_and_copies_leave_the_source_alone() {
    let output = stdout(
        r#"
let a := Tensor([1.0, 2.0, 3.0, 4.0], shape = (2, 2))
print(a.concat(a))
print(a.concat(a, axis = 1))
let top := Tensor([1.0, 2.0], shape = (2, 1))
let bottom := Tensor([3.0, 4.0, 5.0, 6.0], shape = (2, 2))
print(top.concat(bottom, axis = 1))
let copied := a.toArray()
copied[0] = 9.0
print(a)
print(copied)
let empty := Tensor.zeros((0, 2))
print(empty.toArray().length())
print(empty.toList().length())
print(empty.concat(empty, axis = 1))
print(empty.square())
"#,
    );
    assert_eq!(
        output,
        "[[1.0, 2.0],\n [3.0, 4.0],\n [1.0, 2.0],\n [3.0, 4.0]]\n\
         [[1.0, 2.0, 1.0, 2.0],\n [3.0, 4.0, 3.0, 4.0]]\n\
         [[1.0, 3.0, 4.0],\n [2.0, 5.0, 6.0]]\n\
         [[1.0, 2.0],\n [3.0, 4.0]]\n\
         [9.0, 2.0, 3.0, 4.0]\n\
         0\n\
         0\n\
         []\n\
         []\n"
    );
}

#[test]
fn concat_refuses_a_shape_mismatch_before_it_runs() {
    let mismatch = diagnostics(
        r#"
let a := Tensor.zeros((2, 3))
let b := Tensor.zeros((2, 4))
let c := a.concat(b, axis = 0)
"#,
    );
    assert!(mismatch.contains("E_TENSOR_SHAPE"), "{mismatch}");
    let rank = diagnostics(
        r#"
let a := Tensor.zeros((2, 3))
let b := Tensor.zeros((3,))
let c := a.concat(b)
"#,
    );
    assert!(rank.contains("E_TENSOR_SHAPE"), "{rank}");
    let axis = diagnostics(
        r#"
let a := Tensor.zeros((2, 3))
let b := Tensor.zeros((2, 3))
let c := a.concat(b, axis = 2)
"#,
    );
    assert!(axis.contains("E_TENSOR_AXES"), "{axis}");
}

#[test]
fn arg_reductions_refuse_an_empty_tensor_at_check_time() {
    for method in ["argmax", "argmin"] {
        let text = diagnostics(&format!(
            "let a := Tensor.zeros((0,))\nlet n := a.{method}()\n"
        ));
        assert!(text.contains("E_TENSOR_EMPTY"), "{method}: {text}");
    }
    // A dynamic empty tensor can only be refused when it runs.
    let output = run(r#"
let a : DynTensor[double] = Tensor.fromArray(Array(0, 0.0))
let n := a.argmax()
"#);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Tensor is empty"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn clamp_refuses_an_inverted_range_the_way_the_double_clamp_does() {
    let output = run(r#"
let a := Tensor([1.0, 2.0, 3.0], shape = (3,))
print(a.clamp(5.0, 2.0))
"#);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("clamp() needs low <= high"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn print_bounds_a_large_tensor_while_text_stays_exact() {
    let output = stdout(
        r#"
let t := Tensor.generate((12, 12), (i, j) => (i * 12 + j).toDouble())
print(t)
print(t.text().length())
print(t.text().contains("143.0"))
print(t.text().contains("..."))
let small := Tensor([1.0, 2.0, 3.0], shape = (3,))
print(small)
print(small.text())
"#,
    );
    assert_eq!(
        output,
        "Tensor[double, (12, 12)]\n\
         [[0.0, 1.0, 2.0, ..., 9.0, 10.0, 11.0],\n\
         \x20[12.0, 13.0, 14.0, ..., 21.0, 22.0, 23.0],\n\
         \x20[24.0, 25.0, 26.0, ..., 33.0, 34.0, 35.0],\n\
         \x20...,\n\
         \x20[108.0, 109.0, 110.0, ..., 117.0, 118.0, 119.0],\n\
         \x20[120.0, 121.0, 122.0, ..., 129.0, 130.0, 131.0],\n\
         \x20[132.0, 133.0, 134.0, ..., 141.0, 142.0, 143.0]]\n\
         933\n\
         true\n\
         false\n\
         [1.0, 2.0, 3.0]\n\
         [1.0, 2.0, 3.0]\n"
    );
}

#[test]
fn variable_square_differentiates_like_the_scalar_power() {
    let output = stdout(
        r#"
let v := Variable.parameter([2.0, 3.0].toArray())
let squared := v.square()
print(squared.data())
squared.backward()
match v.grad() { Some(g) => print(g), None => print("none") }
"#,
    );
    assert_eq!(output, "[4.0, 9.0]\n[4.0, 6.0]\n");
}
