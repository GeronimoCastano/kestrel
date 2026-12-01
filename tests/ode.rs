//! The ordinary differential equation solvers in `std.numeric.ode`: the fixed
//! step and adaptive scalar solvers, the system solver, interpolation, the event
//! stop, and the errors each one reports.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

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

#[test]
fn runge_kutta_matches_the_decay_and_the_growth() {
    let output = stdout(
        r#"import numeric.ode
import std.math

let decay : Solution = ode.solve((t, y) => -y, 1.0, 0.0, 2.0, step = 0.01)?
print(decay.steps())
print(decay.times().length())
print(decay.values().length())
print((decay.finalValue() - math.exp(-2.0)).abs() < 1.0e-9)
print((decay.at(1.0)? - math.exp(-1.0)).abs() < 1.0e-9)
let growth := ode.solve((t, y) => y, 1.0, 0.0, 2.0, step = 0.01)?
print((growth.finalValue() - math.exp(2.0)).abs() < 1.0e-8)
"#,
    );
    assert_eq!(output, "200\n201\n201\ntrue\ntrue\ntrue\n");
}

#[test]
fn halving_the_step_divides_the_error_by_about_sixteen() {
    let output = stdout(
        r#"import numeric.ode
import std.math

function errorAt(step : double) : double or Error {
    let solved := ode.solve((t, y) => -y, 1.0, 0.0, 2.0, step = step)?
    return (solved.finalValue() - math.exp(-2.0)).abs()
}

let ratios := [errorAt(half)? / errorAt(half / 2.0)? for half in [0.2, 0.1, 0.05]]
print(ratios.all(ratio => ratio > 14.0 && ratio < 20.0))
print(ratios.length())
print(errorAt(0.1)? > errorAt(0.05)?)
print(errorAt(0.05)? > errorAt(0.025)?)
"#,
    );
    assert_eq!(output, "true\n3\ntrue\ntrue\n");
}

#[test]
fn adaptive_meets_its_tolerance_on_a_smooth_problem() {
    let output = stdout(
        r#"import numeric.ode
import std.math

let loose := ode.solveAdaptive((t, y) => y, 1.0, 0.0, 2.0, tolerance = 1.0e-4)?
let tight := ode.solveAdaptive((t, y) => y, 1.0, 0.0, 2.0, tolerance = 1.0e-10)?
let looseError := (loose.finalValue() - math.exp(2.0)).abs()
let tightError := (tight.finalValue() - math.exp(2.0)).abs()
print(looseError < 10.0 * 1.0e-4)
print(tightError < 10.0 * 1.0e-10)
print(tightError < looseError)
print(tight.steps() > loose.steps())
print(loose.values().length() == loose.steps() + 1)
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\ntrue\n");
}

#[test]
fn adaptive_keeps_a_fast_decay_inside_its_tolerance() {
    let output = stdout(
        r#"import numeric.ode
import std.math

let decay := ode.solveAdaptive((t, y) => -50.0 * y, 1.0, 0.0, 1.0, tolerance = 1.0e-6)?
print(decay.finalValue() >= 0.0)
print(decay.finalValue() < 1.0e-6)
print(decay.steps() > 10)
let times := decay.times()
let values := decay.values()
let mut worst := 0.0
for (i in range(times.length())) {
    let error := (values.at(i) - math.exp(-50.0 * times.at(i))).abs()
    if error > worst {
        worst = error
    }
}
print(worst < 2.0 * 1.0e-6)
print(values.at(0) == 1.0)
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\ntrue\n");
}

#[test]
fn a_system_matches_the_harmonic_oscillator() {
    let output = stdout(
        r#"import numeric.ode
import std.math

let oscillator := ode.system((t, y) => [y.at(1), -y.at(0)], [1.0, 0.0], 0.0, 10.0, step = 0.01)?
print(oscillator.steps())
print(oscillator.values().length())
print(oscillator.finalValue().length())
let start := oscillator.at(0.0)?
print(start.at(0) == 1.0 && start.at(1) == 0.0)
for (time in [0.5, 1.0, 2.0, 5.0, 10.0]) {
    let state := oscillator.at(time)?
    print((state.at(0) - math.cos(time)).abs() < 1.0e-6)
    print((state.at(1) + math.sin(time)).abs() < 1.0e-6)
}
print((oscillator.finalValue().at(0) - math.cos(10.0)).abs() < 1.0e-6)
print((oscillator.at(3.14159)?.at(0) - math.cos(3.14159)).abs() < 2.0e-5)
"#,
    );
    assert_eq!(
        output,
        "1000\n1001\n2\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn at_interpolates_between_steps_and_refuses_outside_times() {
    let output = stdout(
        r#"import numeric.ode
import std.math

let solved := ode.solve((t, y) => -y, 1.0, 0.0, 1.0, step = 0.01)?
print(solved.times().at(0) == 0.0)
print(solved.times().at(solved.times().length() - 1) == 1.0)
print(solved.values().at(0) == 1.0)
print(solved.at(0.0)? == 1.0)
print((solved.at(0.5)? - math.exp(-0.5)).abs() < 1.0e-9)
print((solved.at(0.2537)? - math.exp(-0.2537)).abs() < 2.0e-5)
print(match solved.at(1.5) { Outside(_) => true, _ => false })
print(match solved.at(-0.1) { Outside(_) => true, _ => false })
print(match solved.at(0.0 / 0.0) { Outside(_) => true, _ => false })
print(match solved.at(0.2537) { value => value > 0.0, _ => false })
let above := solved.at(1.5)
print(match above { Outside(msg) => msg.contains("outside the solved range"), _ => false })
"#,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn until_stops_at_the_first_step_past_the_event() {
    let output = stdout(
        r#"import numeric.ode

let stopped := ode.until((t, y) => -y, 1.0, 0.0, 1.0, 0.05, (t, y) => y <= 0.5)?
print(stopped.steps())
print((stopped.times().at(stopped.steps()) - 0.7).abs() < 1.0e-12)
print(stopped.finalValue() <= 0.5)
print(stopped.values().at(stopped.steps() - 1) > 0.5)
let whole := ode.until((t, y) => -y, 1.0, 0.0, 1.0, 0.05, (t, y) => y < -1.0)?
print(whole.steps())
print(whole.times().at(whole.steps()) == 1.0)
let coarse := ode.until((t, y) => -y, 1.0, 0.0, 1.0, 0.2, (t, y) => y <= 0.5)?
print(coarse.steps())
print(coarse.finalValue() <= 0.5)
"#,
    );
    assert_eq!(output, "14\ntrue\ntrue\ntrue\n20\ntrue\n4\ntrue\n");
}

#[test]
fn bad_arguments_and_non_finite_values_are_named() {
    let output = stdout(
        r#"import numeric.ode

print(match ode.solve((t, y) => y, 1.0, 1.0, 0.0) { BadRange(_) => true, _ => false })
print(match ode.solve((t, y) => y, 1.0, 0.0, 1.0, step = 0.0) { BadRange(_) => true, _ => false })
print(match ode.solve((t, y) => y, 1.0, 0.0, 1.0, step = -0.5) { BadRange(_) => true, _ => false })
print(match ode.solve((t, y) => y, 0.0 / 0.0, 0.0, 1.0) { NotFinite(_) => true, _ => false })
let slow := ode.solve((t, y) => y, 1.0, 0.0, 1.0, step = 1.0e-12)
print(match slow { TooManySteps(budget) => budget == 1000000, _ => false })
let exploded := ode.solve((t, y) => y * y, 1.0, 0.0, 2.0)
print(match exploded { NotFinite(msg) => msg.contains("not finite at t = "), _ => false })
print(match ode.solveAdaptive((t, y) => y, 1.0, 0.0, 1.0, tolerance = 0.0) { BadRange(_) => true, _ => false })
print(match ode.solveAdaptive((t, y) => y, 1.0, 0.0, 1.0, maxSteps = 0) { BadRange(_) => true, _ => false })
print(match ode.solveAdaptive((t, y) => y, 1.0, 0.0, 2.0, maxSteps = 3) { TooManySteps(n) => n == 3, _ => false })
print(match ode.system((t, y) => [y.at(0)], [1.0, 2.0], 0.0, 1.0) { BadRange(_) => true, _ => false })
print(match ode.system((t, y) => y, [], 0.0, 1.0) { BadRange(_) => true, _ => false })
print(match ode.system((t, y) => y, [1.0, 0.0 / 0.0], 0.0, 1.0) { NotFinite(_) => true, _ => false })
print(match ode.system((t, y) => [0.0 / 0.0, y.at(1)], [1.0, 0.0], 0.0, 1.0) { NotFinite(_) => true, _ => false })
print(match ode.until((t, y) => y, 1.0, 1.0, 0.0, 0.1, (t, y) => y > 0.0) { BadRange(_) => true, _ => false })
"#,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}
