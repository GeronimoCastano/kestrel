//! std.math.dual: dual numbers, forward-mode derivatives, gradients and
//! Jacobians.
use kestrel::{core, modules::check_path, native};
use std::{fs, process::Command};

fn run_program(source: &str) -> String {
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("program.kes");
    fs::write(&file, source).unwrap();
    let project = check_path(&file, dir.path()).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    let output = Command::new(&binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn values(output: &str) -> Vec<f64> {
    output
        .lines()
        .map(|line| {
            line.parse::<f64>()
                .unwrap_or_else(|_| panic!("not a number: {line}"))
        })
        .collect()
}

fn close(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1.0e-9 * want.abs().max(1.0)
}

#[test]
fn grad_matches_hand_computed_derivatives() {
    let output = run_program(
        r#"
import math.dual

print(dual.grad(t => t * t + 2.0 * t, 3.0))
print(dual.grad(t => t.sin(), 0.3))
print(dual.grad(t => t.cos(), 0.3))
print(dual.grad(t => t.tan(), 0.3))
print(dual.grad(t => t.exp(), 0.3))
print(dual.grad(t => t.log(), 2.0))
print(dual.grad(t => t.sqrt(), 4.0))
print(dual.grad(t => t.tanh(), 0.3))
print(dual.grad(t => t.sigmoid(), 0.3))
print(dual.grad(t => t.pow(3.0), 2.0))
print(dual.grad(t => t.pow(2), 2.0))
print(dual.grad(t => t * t.sin(), 0.3))
print(dual.grad(t => t / (t + 1.0), 3.0))
print(dual.grad(t => 2.0 * t + 1.0, 5.0))
print(dual.grad(t => -t, 2.0))
"#,
    );
    let got = values(&output);
    let x = 0.3;
    let sigmoid = 1.0 / (1.0 + f64::exp(-x));
    let want = [
        8.0,
        f64::cos(x),
        -f64::sin(x),
        1.0 + f64::tan(x) * f64::tan(x),
        f64::exp(x),
        0.5,
        0.25,
        1.0 - f64::tanh(x) * f64::tanh(x),
        sigmoid * (1.0 - sigmoid),
        12.0,
        4.0,
        f64::sin(x) + x * f64::cos(x),
        1.0 / 16.0,
        2.0,
        -1.0,
    ];
    assert_eq!(got.len(), want.len());
    for (index, (got, want)) in got.iter().zip(want).enumerate() {
        assert!(close(*got, want), "case {index}: {got} != {want}");
    }
}

#[test]
fn gradient_and_jacobian_match_known_results() {
    let output = run_program(
        r#"
import math.dual

let sum := dual.gradient(vs => vs.toArray()[0] * vs.toArray()[1] + vs.toArray()[0], [2.0, 3.0])
print(sum.at(0))
print(sum.at(1))
let square := dual.gradient(vs => vs.toArray()[0] * vs.toArray()[0] + vs.toArray()[1] * vs.toArray()[1], [1.0, 2.0])
print(square.at(0))
print(square.at(1))
let trig := dual.gradient(vs => (vs.toArray()[0] * vs.toArray()[1]).sin(), [0.5, 0.25])
print(trig.at(0))
print(trig.at(1))
let jacobian := dual.jacobian(
    vs => [vs.toArray()[0] * vs.toArray()[1], vs.toArray()[0] + vs.toArray()[1]],
    [2.0, 3.0],
)
let rows := jacobian.toArray()
print(rows[0].at(0))
print(rows[0].at(1))
print(rows[1].at(0))
print(rows[1].at(1))
let polar := dual.jacobian(
    vs => [
        vs.toArray()[0] * vs.toArray()[0] + vs.toArray()[1] * vs.toArray()[1],
        (vs.toArray()[0] * vs.toArray()[0] - vs.toArray()[1] * vs.toArray()[1]).sin(),
    ],
    [1.0, 2.0],
)
let polarRows := polar.toArray()
print(polarRows[0].at(0))
print(polarRows[0].at(1))
print(polarRows[1].at(0))
print(polarRows[1].at(1))
"#,
    );
    let got = values(&output);
    let want = [
        4.0,
        2.0,
        2.0,
        4.0,
        0.25 * f64::cos(0.125),
        0.5 * f64::cos(0.125),
        3.0,
        2.0,
        1.0,
        1.0,
        2.0,
        4.0,
        2.0 * f64::cos(-3.0),
        -4.0 * f64::cos(-3.0),
    ];
    assert_eq!(got.len(), want.len());
    for (index, (got, want)) in got.iter().zip(want).enumerate() {
        assert!(close(*got, want), "case {index}: {got} != {want}");
    }
}

#[test]
fn dual_values_print_and_compare_by_their_fields() {
    let output = run_program(
        r#"
import math.dual

print(Dual(2.0, 1.0))
print(Dual(2.0, 1.0) == Dual(2.0, 1.0))
print(Dual(2.0, 1.0) == Dual(2.0, 0.0))
let scaled := Dual(2.0, 3.0)
print(scaled)
print((scaled + 1.0).text())
print((scaled * 2.0).text())
print((2.0 * scaled).text())
"#,
    );
    assert_eq!(
        output,
        "Dual(value = 2.0, derivative = 1.0)\n\
         true\n\
         false\n\
         Dual(value = 2.0, derivative = 3.0)\n\
         Dual(value = 3.0, derivative = 3.0)\n\
         Dual(value = 4.0, derivative = 6.0)\n\
         Dual(value = 4.0, derivative = 6.0)\n"
    );
}
