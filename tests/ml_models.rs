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
