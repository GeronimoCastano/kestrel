//! std.ml end-to-end tests: trees, ensembles, calibration, conformal prediction
//! and Bayesian inference. Programs are compiled through the real native
//! backend, exactly as a user would run them.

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

#[test]
fn trees_and_forests_learn_repeat_and_rank_their_features() {
    let output = run_program(
        r#"
import std.ml.{DecisionTreeClassifier, RandomForestClassifier, RandomForestRegressor, accuracy}
import std.random.{Rng}

// Two blobs, 60 rows each, separated by three units in both features.
let mut values : Array[double] = Array([])
let mut labels : Array[double] = Array([])
let data := Rng.seeded(11)
for (let index = 0; index < 60; index++) {
    values.append(data.uniform(-0.4, 0.4))
    values.append(data.uniform(-0.4, 0.4))
    labels.append(0.0)
}
for (let index = 0; index < 60; index++) {
    values.append(3.0 + data.uniform(-0.4, 0.4))
    values.append(3.0 + data.uniform(-0.4, 0.4))
    labels.append(1.0)
}
let X := Tensor.fromArray(values).reshape((120, 2))
let y := Tensor.fromArray(labels)

let treeRng := Rng.seeded(3)
let tree := DecisionTreeClassifier.fit(X, y, 6, 2, treeRng)
print("tree accuracy: " + (accuracy(y, tree.predict(X)) > 0.95).text())

let forestRng := Rng.seeded(42)
let forest := RandomForestClassifier.fit(X, y, 40, 8, 2, 0, forestRng)
print("forest accuracy: " + (forest.accuracy(X, y) > 0.95).text())
print("forest probability: " + forest.predictProba(X).max(axis = 0).sum().text())

let repeatRng := Rng.seeded(42)
let repeat := RandomForestClassifier.fit(X, y, 40, 8, 2, 0, repeatRng)
print("repeat importances: " + (forest.importance()[0] == repeat.importance()[0]).text())
print("repeat probabilities: " + (forest.predictProba(X).sum() == repeat.predictProba(X).sum()).text())

// One informative feature and one pure noise feature.
let mut mixedValues : Array[double] = Array([])
let mut mixedLabels : Array[double] = Array([])
let noise := Rng.seeded(7)
for (let index = 0; index < 200; index++) {
    let x := index.toDouble() / 20.0
    mixedValues.append(x)
    mixedValues.append(noise.uniform(0.0, 1.0))
    mixedLabels.append(if x > 5.0 then 1.0 else 0.0)
}
let mixed := Tensor.fromArray(mixedValues).reshape((200, 2))
let mixedTargets := Tensor.fromArray(mixedLabels)
let rankingRng := Rng.seeded(13)
let ranking := RandomForestClassifier.fit(mixed, mixedTargets, 40, 8, 2, 0, rankingRng)
print("informative first: " + (ranking.importance()[0] > ranking.importance()[1]).text())
print("ranking accuracy: " + (ranking.accuracy(mixed, mixedTargets) > 0.95).text())

// y = 3x + 1 with an uninformative second feature.
let mut regressionValues : Array[double] = Array([])
let mut targets : Array[double] = Array([])
for (let index = 0; index < 200; index++) {
    let x := index.toDouble() / 20.0
    regressionValues.append(x)
    regressionValues.append(noise.uniform(0.0, 1.0))
    targets.append(3.0 * x + 1.0)
}
let features := Tensor.fromArray(regressionValues).reshape((200, 2))
let target := Tensor.fromArray(targets)
let regressorRng := Rng.seeded(5)
let regressor := RandomForestRegressor.fit(features, target, 40, 8, 2, 0, regressorRng)
print("regressor r2: " + (regressor.r2Score(features, target) > 0.95).text())
print("regressor informative first: " + (regressor.importance()[0] > regressor.importance()[1]).text())
"#,
    );
    assert_eq!(
        output,
        "tree accuracy: true\nforest accuracy: true\nforest probability: 1.0\n\
         repeat importances: true\nrepeat probabilities: true\ninformative first: true\n\
         ranking accuracy: true\nregressor r2: true\nregressor informative first: true\n"
    );
}

#[test]
fn calibration_and_conformal_rules_hold_on_synthetic_data() {
    let output = run_program(
        r#"
import std.ml.{LinearRegression, calibrationCurve, conformalCoverage, conformalInterval, conformalQuantile, conformalRegressor, conformalScore, conformalSet, conformalThreshold}
import std.random.{Rng}

// Perfectly calibrated: each predicted probability matches the observed rate.
let mut calibratedProbabilities : Array[double] = Array([])
let mut calibratedLabels : Array[double] = Array([])
for (let step = 1; step < 10; step++) {
    let probability := step.toDouble() / 10.0
    for (let index = 0; index < 100; index++) {
        calibratedProbabilities.append(probability)
        calibratedLabels.append(if index < step * 10 then 1.0 else 0.0)
    }
}
let calibrated := calibrationCurve(
    Tensor.fromArray(calibratedProbabilities),
    Tensor.fromArray(calibratedLabels),
    10,
)
print("calibrated small: " + (calibrated.expectedCalibrationError() < 0.01).text())

// Overconfident: probabilities say 0.9, labels are half positive.
let mut overProbabilities : Array[double] = Array([])
let mut overLabels : Array[double] = Array([])
for (let index = 0; index < 200; index++) {
    overProbabilities.append(0.9)
    overLabels.append(if index % 2 == 0 then 1.0 else 0.0)
}
let overconfident := calibrationCurve(Tensor.fromArray(overProbabilities), Tensor.fromArray(overLabels), 10)
print("overconfident large: " + (overconfident.expectedCalibrationError() > 0.1).text())

// A noisy line y = 2x + 1, split into train, calibration and test rows.
let rng := Rng.seeded(19)
let mut values : Array[double] = Array([])
let mut targets : Array[double] = Array([])
for (let index = 0; index < 3000; index++) {
    let x := rng.uniform(-5.0, 5.0)
    values.append(x)
    targets.append(2.0 * x + 1.0 + rng.uniform(-0.5, 0.5))
}
let X := Tensor.fromArray(values).reshape((3000, 1))
let y := Tensor.fromArray(targets)
let model := LinearRegression.fit(X[0:1500, :], y[0:1500])
let calibrationX := X[1500:2300, :]
let calibrationY := y[1500:2300]
let testX := X[2300:3000, :]
let testY := y[2300:3000]
let residuals := (calibrationY - model.predict(calibrationX)).map(value => value.abs())
let halfWidth := conformalQuantile(residuals, 0.1)
print("half width sane: " + (halfWidth > 0.4 && halfWidth < 0.5).text())
let predictions := model.predict(testX)
let coverage := conformalCoverage(predictions - halfWidth, predictions + halfWidth, testY)
print("coverage close: " + ((coverage - 0.9).abs() < 0.05).text())

let wrapped := conformalRegressor(move (T : DynTensor[double]) => model.predict(T), calibrationX, calibrationY, 0.1)
print("wrapped width: " + (wrapped.halfWidth() == halfWidth).text())
let (lower, upper) := wrapped.interval(testX)
let wrappedCoverage := conformalCoverage(lower, upper, testY)
print("wrapped close: " + ((wrappedCoverage - 0.9).abs() < 0.05).text())

// Classification conformal set.
let scores := [0.1, 0.8, 0.4]
let threshold := conformalThreshold(scores, 0.5)
print("threshold exact: " + ((threshold - 0.4).abs() < 1.0e-12).text())
let members := conformalSet([0.9, 0.2, 0.6], threshold)
print("members: " + members.length().text())
print("first: " + members.at(0).text())
print("second: " + members.at(1).text())
print("score exact: " + ((conformalScore(0.9) - 0.1).abs() < 1.0e-12).text())
let (low, high) := conformalInterval(1.0, 0.5)
print("interval: " + low.text() + " " + high.text())
"#,
    );
    assert_eq!(
        output,
        "calibrated small: true\noverconfident large: true\nhalf width sane: true\ncoverage close: true\nwrapped width: true\nwrapped close: true\nthreshold exact: true\nmembers: 2\nfirst: 0\nsecond: 2\nscore exact: true\ninterval: 0.5 1.5\n"
    );
}

#[test]
fn metropolis_chains_recover_a_standard_normal_and_repeat() {
    let output = run_program(
        r#"
import std.ml.{Chains, metropolis}
import std.math
import std.random.{Rng}

// Standard normal target, written as an unnormalised log density.
function logNormal(theta : List[double]) : double {
    let value := theta.at(0)
    return -0.5 * value * value
}

let first := Rng.seeded(31)
let chain := metropolis(logNormal, [0.0], 6000, 1000, 1.0, first)
print("length: " + chain.length().text())
print("dimension: " + chain.dimension().text())
print("mean close: " + (chain.mean().at(0).abs() < 0.1).text())
print("sd close: " + ((chain.sd().at(0) - 1.0).abs() < 0.1).text())
print("acceptance sane: " + (chain.acceptance() > 0.2 && chain.acceptance() < 0.8).text())
print("quantiles: " + ((chain.quantile(0, 0.025) < -1.5) && (chain.quantile(0, 0.975) > 1.5)).text())
print("trace length: " + (chain.trace(0).length() == chain.length()).text())
print("summary lines: " + (chain.summary().length() == 2).text())

// The same seed gives the same chain.
let second := Rng.seeded(31)
let repeat := metropolis(logNormal, [0.0], 6000, 1000, 1.0, second)
print("repeat mean: " + (repeat.mean().at(0) == chain.mean().at(0)).text())
print("repeat acceptance: " + (repeat.acceptance() == chain.acceptance()).text())

// Two parameters, a correlated target.
function logBivariate(theta : List[double]) : double {
    let first := theta.at(0)
    let second := theta.at(1)
    return -0.5 * (first * first + second * second)
}
let third := Rng.seeded(8)
let bivariate := metropolis(logBivariate, [0.0, 0.0], 4000, 500, 1.0, third)
print("dimension two: " + (bivariate.dimension() == 2).text())
print("two means: " + ((bivariate.mean().at(0).abs() < 0.15 && bivariate.mean().at(1).abs() < 0.15)).text())

// A target that is not finite outside the unit interval keeps the chain there.
function square(theta : List[double]) : double {
    let value := theta.at(0)
    if value.abs() > 1.0 {
        return -1.0 / 0.0
    }
    return 0.0
}
let fourth := Rng.seeded(4)
let bounded := metropolis(square, [0.0], 2000, 200, 1.0, fourth)
print("bounded: " + (bounded.quantile(0, 0.0) >= -1.0 && bounded.quantile(0, 1.0) <= 1.0).text())
"#,
    );
    assert_eq!(
        output,
        "length: 5000\ndimension: 1\nmean close: true\nsd close: true\nacceptance sane: true\nquantiles: true\ntrace length: true\nsummary lines: true\nrepeat mean: true\nrepeat acceptance: true\ndimension two: true\ntwo means: true\nbounded: true\n"
    );
}
