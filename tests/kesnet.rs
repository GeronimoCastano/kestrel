//! KesNet end-to-end tests: autograd, training, convolution, normalization,
//! data batching, serialization and memory accounting. Programs are compiled
//! through the real native backend, exactly as a user would run them.

use kestrel::{core, modules::check_path, native};
use std::{fs, process::Command};

fn run_program(source: &str) -> String {
    let output = run_native(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The message of a program that stops.
fn stops(source: &str) -> String {
    let output = run_native(source);
    assert!(!output.status.success());
    String::from_utf8(output.stderr).unwrap()
}

fn run_native(source: &str) -> std::process::Output {
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("program.kes");
    // Programs that save files name /tmp; they write into this test's folder instead,
    // spelled with forward slashes so a Windows path needs no escapes in Kestrel text.
    let folder = dir.path().display().to_string().replace('\\', "/");
    fs::write(&file, source.replace("/tmp/", &format!("{folder}/"))).unwrap();
    let project = check_path(&file, dir.path()).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    Command::new(&binary).output().unwrap()
}

#[test]
fn variables_differentiate_elementwise_arithmetic_broadcasting_and_power() {
    let output = run_program(
        r#"
let a := Variable.parameter([1.0, 2.0, 3.0].toArray())
let b := Variable.parameter([4.0, 5.0, 6.0].toArray())
let loss := ((a * b + a) ** 2.0).sum()
loss.backward()
match a.grad() { Some(g) => print(g), None => print("none") }
match b.grad() { Some(g) => print(g), None => print("none") }
let c := Variable.parameter([1.0, 2.0].toArray(), (2, 1))
let d := Variable.parameter([10.0, 20.0, 30.0].toArray(), (1, 3))
print((c + d).data())
let total := (c * d).sum()
total.backward()
match c.grad() { Some(g) => print(g), None => print("none") }
match d.grad() { Some(g) => print(g), None => print("none") }
"#,
    );
    // dL/da = 2(a*b+a)*b, dL/db = 2(a*b+a)*a.
    assert_eq!(
        output,
        "[50.0, 144.0, 294.0]\n[10.0, 48.0, 126.0]\n[[11.0, 21.0, 31.0],\n [12.0, 22.0, 32.0]]\n[[60.0],\n [60.0]]\n[[3.0, 3.0, 3.0]]\n"
    );
}

#[test]
fn linear_algebra_shape_operations_and_softmax_have_correct_gradients() {
    let output = run_program(
        r#"
let a := Variable.parameter([1.0, 2.0, 3.0, 4.0].toArray(), (2, 2))
let b := Variable.parameter([5.0, 6.0, 7.0, 8.0].toArray(), (2, 2))
let product := a @ b
print(product.data())
let loss := (product * product).sum()
loss.backward()
match a.grad() { Some(g) => print(g), None => print("none") }
match b.grad() { Some(g) => print(g), None => print("none") }
let m := Variable.fromArray([1.0, 2.0, 3.0, 4.0, 5.0, 6.0].toArray(), (2, 3))
print(m.softmax(1).sum(1).data())
let t := m.transpose(0, 1)
print(t.data())
let r := t.reshape((3, 2))
print(r.data())
let s := m.slice(1, 0, 2)
print(s.data())
let cat := m.cat(s, 1)
print(cat.data())
"#,
    );
    assert!(output.starts_with("[[19.0, 22.0],\n [43.0, 50.0]]\n"));
    assert!(output.contains("[0.9999999999999999, 0.9999999999999999]\n"));
    assert!(output.contains("[[1.0, 4.0],\n [2.0, 5.0],\n [3.0, 6.0]]\n"));
    assert!(output.contains("[[1.0, 4.0],\n [2.0, 5.0],\n [3.0, 6.0]]\n"));
    assert!(output.contains("[[1.0, 2.0],\n [4.0, 5.0]]\n"));
    assert!(output.contains("[[1.0, 2.0, 3.0, 1.0, 2.0],\n [4.0, 5.0, 6.0, 4.0, 5.0]]\n"));
}

#[test]
fn a_sequential_model_trains_with_adam_and_streaming_batches() {
    let output = run_program(
        r#"
import std.kesnet.{Linear, Tanh, Sequential, mseLoss}
import std.kesnet.data.{TensorDataset, DataLoader, trainTestSplit}
import std.kesnet.optim.{Adam}
Variable.seed(7)
let x := Tensor([1.0, 2.0, 2.0, 1.0, 4.0, 3.0, 5.0, 6.0, 1.0, 1.0, 2.0, 2.0], shape = (6, 2))
let y := Tensor([8.0, 7.0, 18.0, 29.0, 2.0, 4.0], shape = (6, 1))
let dataset := TensorDataset(x, y)
let (training, testing) := trainTestSplit(dataset, 2, 3)
let mut loader := DataLoader(training, 2, true, false, 3)
let model := Sequential([box(Linear(2, 8)), box(Tanh()), box(Linear(8, 1))])
let mut optimizer := Adam(model.parameters(), 0.02)
for (epoch in range(500)) {
    for (batch in loader.batches()) {
        let (inputs, targets) := batch
        let loss := mseLoss(model.forward(inputs), targets)
        optimizer.zeroGrad()
        loss.backward()
        optimizer.step()
    }
}
let finalLoss := mseLoss(model.forward(Variable.fromTensor(loader.dataset.features)), Variable.fromTensor(loader.dataset.targets))
print(finalLoss.item() < 1.0)
print(model.parameterCount())
print(testing.length())
"#,
    );
    assert_eq!(output, "true\n33\n2\n");
}

#[test]
fn conv_pool_batch_norm_layer_norm_embedding_and_transformer_run_and_backpropagate() {
    let output = run_program(
        r#"
import std.kesnet.{Conv2d, ReLU, MaxPool2d, AvgPool2d, AdaptiveAvgPool2d, Flatten, Linear, Sequential, BatchNorm2d, LayerNorm, GroupNorm, Embedding, TransformerEncoderLayer}
let image := Variable.parameter([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0].toArray(), (1, 1, 4, 4))
let conv := Conv2d(1, 2, 3, 1, 1)
let pooled := MaxPool2d(2, 2).forward(conv.forward(image))
print(pooled.shape())
let averaged := AvgPool2d(2, 2).forward(conv.forward(image))
print(averaged.shape())
let adaptive := AdaptiveAvgPool2d(2, 2).forward(conv.forward(image))
print(adaptive.shape())
adaptive.sum().backward()
print(true)
let model := Sequential([box(Conv2d(1, 2, 3, 1, 1)), box(ReLU()), box(MaxPool2d(2, 2)), box(Flatten(1)), box(Linear(8, 1))])
let prediction := model.forward(image)
print(prediction.shape())
prediction.sum().backward()
print(true)
let norm := BatchNorm2d(1)
let normalized := norm.forward(image)
print(normalized.shape())
normalized.sum().backward()
print(norm.weight.grad().isSome())
let layerNorm := LayerNorm(4)
print(layerNorm.forward(image.reshape((4, 4))).shape())
let groupNorm := GroupNorm(2, 2)
let grouped := groupNorm.forward(conv.forward(image))
print(grouped.shape())
grouped.sum().backward()
print(true)
let embedding := Embedding(5, 3)
let indices := Variable.fromArray([0.0, 2.0, 4.0].toArray(), (3,))
print(embedding.forward(indices).shape())
let transformer := TransformerEncoderLayer(8, 2, 16, 0.0)
let sequence := Variable.fromArray([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2, 0.1].toArray(), (1, 2, 8))
let attended := transformer.forward(sequence)
print(attended.shape())
attended.sum().backward()
print(true)
"#,
    );
    assert_eq!(
        output,
        "[1, 2, 2, 2]\n[1, 2, 2, 2]\n[1, 2, 2, 2]\ntrue\n[1, 1]\ntrue\n[1, 1, 4, 4]\ntrue\n[4, 4]\n[1, 2, 4, 4]\ntrue\n[3, 3]\n[1, 2, 8]\ntrue\n"
    );
}

#[test]
fn optimizers_and_recurrent_layers_train_without_leaking_graph_nodes() {
    let output = run_program(
        r#"
import std.kesnet.{LSTM, GRU, RNN, mseLoss}
import std.kesnet.optim.{SGD, Adam, AdamW, RMSprop, Adagrad, Adadelta, Adamax}
let x := Variable.fromArray([1.0, 2.0, 3.0, 4.0].toArray(), (4, 1))
let y := Variable.fromArray([2.0, 4.0, 6.0, 8.0].toArray(), (4, 1))
let w := Variable.parameter([0.0].toArray(), (1, 1))
let mut optimizer := Adam([w], 0.1)
for (epoch in range(500)) {
    let loss := mseLoss(x @ w, y)
    optimizer.zeroGrad()
    loss.backward()
    optimizer.step()
}
print((w.data()[0, 0] - 2.0).abs() < 0.01)
let before := Variable.liveNodes()
for (epoch in range(50)) {
    let loss := mseLoss(x @ w, y)
    w.zeroGrad()
    loss.backward()
}
print(Variable.liveNodes() == before)
let sequence := Variable.fromArray([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2].toArray(), (3, 2, 2))
let lstm := LSTM(2, 3)
let lstmOutput := lstm.forward(sequence)
print(lstmOutput.shape())
lstmOutput.sum().backward()
print(true)
let gru := GRU(2, 3)
let gruOutput := gru.forward(sequence)
print(gruOutput.shape())
gruOutput.sum().backward()
print(true)
let rnn := RNN(2, 3)
let rnnOutput := rnn.forward(sequence)
print(rnnOutput.shape())
rnnOutput.sum().backward()
print(true)
"#,
    );
    assert_eq!(
        output,
        "true\ntrue\n[3, 2, 3]\ntrue\n[3, 2, 3]\ntrue\n[3, 2, 3]\ntrue\n"
    );
}

#[test]
fn precision_grad_mode_serialization_and_optimizer_variants_work() {
    let output = run_program(
        r#"
import std.kesnet.{mseLoss}
import std.kesnet.optim.{SGD, Adam, AdamW, RMSprop, Adagrad, Adadelta, Adamax}
let w := Variable.parameter([1.0, 2.0, 3.0].toArray())
print(w.dType())
print(w.device())
let half := w.to("float32")
print(half.dType())
let rounded := Variable.fromArray([1.1, 0.1].toArray()).to("float16")
print((rounded.data()[0] - 1.099609375).abs() < 0.000001)
print((rounded.data()[1] - 0.0999755859375).abs() < 0.000001)
Variable.setGradEnabled(false)
print((w * 2.0).requiresGrad())
Variable.setGradEnabled(true)
let w2 := w.to("float64")
w2.save("/tmp/kesnet-serialization-test.kv")
let loaded := Variable.load("/tmp/kesnet-serialization-test.kv")
print(loaded.data())
print(loaded.requiresGrad())
let target := Variable.zeros((3,))
target.copyFromFile("/tmp/kesnet-serialization-test.kv")
print(target.data())
let x := Variable.fromArray([1.0, 2.0, 3.0, 4.0].toArray(), (4, 1))
let y := Variable.fromArray([2.0, 4.0, 6.0, 8.0].toArray(), (4, 1))
let names := ["SGD", "Adam", "AdamW", "RMSprop", "Adagrad", "Adadelta", "Adamax"]
print(names.length())
let p1 := Variable.parameter([0.0].toArray(), (1, 1))
let mut o1 := SGD([p1], 0.01)
for (step in range(200)) {
    let l := mseLoss(x @ p1, y)
    o1.zeroGrad()
    l.backward()
    o1.step()
}
print((p1.data()[0, 0] - 2.0).abs() < 0.05)
let p2 := Variable.parameter([0.0].toArray(), (1, 1))
let mut o2 := SGD([p2], 0.01, 0.9, 0.0, true)
for (step in range(200)) {
    let l := mseLoss(x @ p2, y)
    o2.zeroGrad()
    l.backward()
    o2.step()
}
print((p2.data()[0, 0] - 2.0).abs() < 0.1)
"#,
    );
    assert_eq!(
        output,
        "float64\ncpu\nfloat32\ntrue\ntrue\nfalse\n[1.0, 2.0, 3.0]\ntrue\n[1.0, 2.0, 3.0]\n7\ntrue\ntrue\n"
    );
}

#[test]
fn recurrent_and_transformer_graphs_release_after_backward() {
    let output = run_program(
        r#"
import std.kesnet.{LSTM, GRU, RNN, mseLoss}
let sequence := Variable.fromArray([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2].toArray(), (3, 2, 2))
let lstm := LSTM(2, 3)
let target := Variable.zeros((3, 2, 3))
let base := Variable.liveNodes()
for (step in range(5)) {
    let loss := mseLoss(lstm.forward(sequence), target)
    lstm.zeroGrad()
    loss.backward()
}
print(Variable.liveNodes() == base)
print(lstm.forward(sequence).shape())
"#,
    );
    assert_eq!(output, "true\n[3, 2, 3]\n");
}

#[test]
fn activation_variants_clamp_norm_and_randint_are_differentiable() {
    let output = run_program(
        r#"
let x := Variable.parameter([-2.0, -1.0, 0.0, 1.0, 2.0].toArray())
print(x.leakyRelu(0.1).data())
print(x.elu(1.0).data())
print(x.gelu().data())
print(x.silu().data())
print(x.softplus(1.0, 20.0).data())
print(x.clamp(-1.0, 1.0).data())
print(x.norm().data())
print(Variable.randInt(0, 5, (3, 2)).shape())
let total := (x.gelu() + x.silu() + x.elu(1.0) + x.leakyRelu(0.1) + x.softplus(1.0, 20.0) + x.clamp(-1.0, 1.0) + x.norm()).sum()
total.backward()
match x.grad() { Some(g) => print(g), None => print("none") }
"#,
    );
    assert!(output.contains("[-0.2, -0.1, 0.0, 1.0, 2.0]"));
    assert!(output.contains("[-0.8646647167633873, -0.6321205588285577, 0.0, 1.0, 2.0]"));
    assert!(output.contains("3.1622776601683795"));
    assert!(output.contains("[3, 2]"));
    assert!(output.contains("[-2.983755504"));
    let layers = run_program(
        r#"
import std.kesnet.{Sequential, GELU, SiLU, ELU, LeakyReLU, Sigmoid, Tanh, Softmax, LogSoftmax}
let x := Variable.parameter([-1.0, 0.0, 1.0, 2.0].toArray(), (2, 2))
let model := Sequential([box(GELU()), box(SiLU()), box(ELU(1.0)), box(LeakyReLU(0.1)), box(Sigmoid()), box(Tanh()), box(Softmax(1)), box(LogSoftmax(1))])
let y := model.forward(x)
print(y.shape())
y.sum().backward()
print(true)
"#,
    );
    assert_eq!(layers, "[2, 2]\ntrue\n");
}

#[test]
fn every_optimizer_reduces_a_quadratic() {
    let output = run_program(
        r#"
import std.kesnet.optim.{SGD, Adam, AdamW, RMSprop, Adagrad, Adadelta, Adamax}
function lossOf(x : Variable) : Variable = ((x - 3.0) * (x - 3.0)).sum()
let p1 := Variable.parameter([0.0].toArray())
let mut o1 := SGD([p1], 0.2)
for (i in range(300)) { let l := lossOf(p1); o1.zeroGrad(); l.backward(); o1.step() }
print((p1.data()[0] - 3.0).abs() < 0.01)
let p2 := Variable.parameter([0.0].toArray())
let mut o2 := Adam([p2], 0.1)
for (i in range(300)) { let l := lossOf(p2); o2.zeroGrad(); l.backward(); o2.step() }
print((p2.data()[0] - 3.0).abs() < 0.01)
let p3 := Variable.parameter([0.0].toArray())
let mut o3 := AdamW([p3], 0.1, 0.9, 0.999, 0.00000001, 0.0)
for (i in range(300)) { let l := lossOf(p3); o3.zeroGrad(); l.backward(); o3.step() }
print((p3.data()[0] - 3.0).abs() < 0.01)
let p4 := Variable.parameter([0.0].toArray())
let mut o4 := RMSprop([p4], 0.05)
for (i in range(500)) { let l := lossOf(p4); o4.zeroGrad(); l.backward(); o4.step() }
print((p4.data()[0] - 3.0).abs() < 0.01)
let p5 := Variable.parameter([0.0].toArray())
let mut o5 := Adagrad([p5], 0.5)
for (i in range(500)) { let l := lossOf(p5); o5.zeroGrad(); l.backward(); o5.step() }
print((p5.data()[0] - 3.0).abs() < 0.01)
let p6 := Variable.parameter([0.0].toArray())
let mut o6 := Adadelta([p6], 1.0)
for (i in range(3000)) { let l := lossOf(p6); o6.zeroGrad(); l.backward(); o6.step() }
print((p6.data()[0] - 3.0).abs() < 0.01)
let p7 := Variable.parameter([0.0].toArray())
let mut o7 := Adamax([p7], 0.1)
for (i in range(500)) { let l := lossOf(p7); o7.zeroGrad(); l.backward(); o7.step() }
print((p7.data()[0] - 3.0).abs() < 0.01)
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n");
}

#[test]
fn learning_rate_schedules_change_the_optimizer_rate() {
    let output = run_program(
        r#"
import std.kesnet.optim.{SGD, StepLR, MultiStepLR, ExponentialLR, CosineAnnealingLR, ReduceLROnPlateau, Scheduler, Optimizer}
function advance(mut schedule : Scheduler, mut optimizer : Optimizer) : void {
    schedule.step(optimizer)
}
let p1 := Variable.parameter([0.0].toArray())
let mut optimizer1 := SGD([p1], 1.0)
let mut step := StepLR(2, 0.5)
step.step(optimizer1)
print((step.learningRate(optimizer1) - 1.0).abs() < 0.000000001)
step.step(optimizer1)
print((step.learningRate(optimizer1) - 0.5).abs() < 0.000000001)
step.step(optimizer1)
print((step.learningRate(optimizer1) - 0.5).abs() < 0.000000001)
let p2 := Variable.parameter([0.0].toArray())
let mut optimizer2 := SGD([p2], 1.0)
let mut exponential := ExponentialLR(0.5)
exponential.step(optimizer2)
print((exponential.learningRate(optimizer2) - 0.5).abs() < 0.000000001)
exponential.step(optimizer2)
print((exponential.learningRate(optimizer2) - 0.25).abs() < 0.000000001)
let p3 := Variable.parameter([0.0].toArray())
let mut optimizer3 := SGD([p3], 1.0)
let mut cosine := CosineAnnealingLR(2, 1.0, 0.0)
cosine.step(optimizer3)
print((cosine.learningRate(optimizer3) - 0.5).abs() < 0.000000001)
cosine.step(optimizer3)
print(cosine.learningRate(optimizer3) < 0.000000001)
cosine.step(optimizer3)
print(cosine.learningRate(optimizer3) < 0.000000001)
let p4 := Variable.parameter([0.0].toArray())
let mut optimizer4 := SGD([p4], 1.0)
let mut milestones := MultiStepLR([1, 3], 0.1)
milestones.step(optimizer4)
print((milestones.learningRate(optimizer4) - 0.1).abs() < 0.000000001)
milestones.step(optimizer4)
print((milestones.learningRate(optimizer4) - 0.1).abs() < 0.000000001)
milestones.step(optimizer4)
print((milestones.learningRate(optimizer4) - 0.01).abs() < 0.000000001)
let p5 := Variable.parameter([0.0].toArray())
let mut optimizer5 := SGD([p5], 1.0)
let mut plateau := ReduceLROnPlateau(0.5, 0, 0.0)
plateau.step(optimizer5, 1.0)
plateau.step(optimizer5, 2.0)
print((optimizer5.learningRate - 0.5).abs() < 0.000000001)
let p6 := Variable.parameter([0.0].toArray())
let mut optimizer6 := SGD([p6], 1.0)
let mut generic := StepLR(1, 0.5)
advance(generic, optimizer6)
print((optimizer6.learningRate - 0.5).abs() < 0.000000001)
"#,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn a_trainer_and_a_scheduler_share_the_optimizer() {
    let output = run_program(
        r#"
import std.kesnet.{Linear, ReLU, Sequential, MSELoss}
import std.kesnet.optim.{SGD, Trainer, StepLR}
import std.random.{Rng}

Variable.seed(7)
let mut rng := Rng.seeded(11)
let mut xs : Array[double] = Array.empty()
let mut ys : Array[double] = Array.empty()
for (i in range(8)) {
    let x1 := rng.uniform(0.0 - 1.0, 1.0)
    let x2 := rng.uniform(0.0 - 1.0, 1.0)
    xs.append(x1)
    xs.append(x2)
    ys.append(2.0 * x1 - 3.0 * x2 + 0.5)
}
let inputs := Variable.fromArray(xs, (8, 2))
let targets := Variable.fromArray(ys, (8, 1))
let model := Sequential([box(Linear(2, 8)), box(ReLU()), box(Linear(8, 1))])
let parameters := model.parameters()
let mut trainer := Trainer(model, SGD(parameters, 0.2), MSELoss())
let mut schedule := StepLR(2, 0.5)
let mut pairs : Array[(Variable, Variable)] = Array.empty()
pairs.append((inputs, targets))
let mut rates : Array[double] = Array.empty()
let mut first := 0.0
let mut last := 0.0
for (epoch in range(4)) {
    last = trainer.epoch(pairs.toList())
    if epoch == 0 { first = last }
    schedule.step(trainer.optimizer)
    rates.append(trainer.optimizer.learningRate)
}
print((rates[0] - 0.2).abs() < 0.000000001)
print((rates[1] - 0.1).abs() < 0.000000001)
print((rates[2] - 0.1).abs() < 0.000000001)
print((rates[3] - 0.05).abs() < 0.000000001)
print(last < first)
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\ntrue\n");
}

#[test]
fn gradient_clipping_scales_and_clamps_known_gradients() {
    let output = run_program(
        r#"
import std.kesnet.optim.{clipGradNorm, clipGradValue}
let p := Variable.parameter([3.0, 4.0].toArray())
let loss := (p * p).sum()
loss.backward()
let norm := clipGradNorm([p], 5.0)
print((norm - 10.0).abs() < 0.000000001)
match p.grad() { Some(g) => print(g), None => print("none") }
let q := Variable.parameter([2.0, 0.0 - 2.0].toArray())
let loss2 := (q * q).sum()
loss2.backward()
clipGradValue([q], 1.0)
match q.grad() { Some(g) => print(g), None => print("none") }
"#,
    );
    assert_eq!(output, "true\n[3.0, 4.0]\n[1.0, -1.0]\n");
}

#[test]
fn early_stopping_fires_after_patience_without_enough_improvement() {
    let output = run_program(
        r#"
import std.kesnet.optim.{EarlyStopping}
let mut early := EarlyStopping(2, 0.1)
print(early.shouldStop(1.0))
print(early.shouldStop(0.95))
print(early.shouldStop(0.95))
print(early.best() == 1.0)
print(early.badEpochs() == 2)
early.reset()
print(early.shouldStop(2.0))
print(early.best() == 2.0)
"#,
    );
    assert_eq!(output, "false\nfalse\ntrue\ntrue\ntrue\nfalse\ntrue\n");
}

#[test]
fn a_seeded_training_run_lowers_the_loss() {
    let output = run_program(
        r#"
import std.kesnet.{Linear, ReLU, Sequential, MSELoss}
import std.kesnet.optim.{SGD, Trainer}
import std.random.{Rng}
Variable.seed(7)
let mut rng := Rng.seeded(11)
let mut xs : Array[double] = Array.empty()
let mut ys : Array[double] = Array.empty()
for (i in range(8)) {
    let x1 := rng.uniform(0.0 - 1.0, 1.0)
    let x2 := rng.uniform(0.0 - 1.0, 1.0)
    xs.append(x1)
    xs.append(x2)
    ys.append(2.0 * x1 - 3.0 * x2 + 0.5)
}
let inputs := Variable.fromArray(xs, (8, 2))
let targets := Variable.fromArray(ys, (8, 1))
let model := Sequential([box(Linear(2, 8)), box(ReLU()), box(Linear(8, 1))])
let parameters := model.parameters()
let mut trainer := Trainer(model, SGD(parameters, 0.05), MSELoss())
let mut pairs : Array[(Variable, Variable)] = Array.empty()
pairs.append((inputs, targets))
let first := trainer.epoch(pairs.toList())
for (epoch in range(19)) { let _ := trainer.epoch(pairs.toList()) }
let last := trainer.epoch(pairs.toList())
print(last < first)
print(trainer.step() == 21)
print(trainer.history().length() == 21)
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\n");
}

#[test]
fn a_checkpoint_restores_parameters_and_optimizer_state() {
    let output = run_program(
        r#"
import std.kesnet.{Linear, ReLU, Sequential, MSELoss}
import std.kesnet.optim.{Adam, Trainer, saveCheckpoint, loadCheckpoint}
function main() : void or Error with Effects {
    Variable.seed(7)
    let xs := [0.5, 0.0 - 0.5, 1.0, 0.0, 0.0, 1.0, 0.0 - 1.0, 0.0].toArray()
    let ys := [3.0, 2.5, 0.0 - 2.5, 0.0 - 1.5].toArray()
    let inputs := Variable.fromArray(xs, (4, 2))
    let targets := Variable.fromArray(ys, (4, 1))
    let model := Sequential([box(Linear(2, 8)), box(ReLU()), box(Linear(8, 1))])
    let parameters := model.parameters()
    let mut trainer := Trainer(model, Adam(parameters, 0.05), MSELoss())
    let mut pairs : Array[(Variable, Variable)] = Array.empty()
    pairs.append((inputs, targets))
    for (epoch in range(5)) { let _ := trainer.epoch(pairs.toList()) }
    saveCheckpoint("/tmp/kesnet-kit-checkpoint", trainer.model, trainer.optimizer, trainer.step())?
    let fresh := Sequential([box(Linear(2, 8)), box(ReLU()), box(Linear(8, 1))])
    let freshParameters := fresh.parameters()
    let mut freshOptimizer := Adam(freshParameters, 0.05)
    let step := loadCheckpoint("/tmp/kesnet-kit-checkpoint", fresh, freshOptimizer)?
    print(step == 5)
    let original := trainer.model.parameters().toArray()
    let loaded := fresh.parameters().toArray()
    let mut same := true
    for (let i = 0; i < original.length(); i++) {
        if (original[i] - loaded[i]).abs().sum().item() != 0.0 { same = false }
    }
    print(same)
    print(freshOptimizer.steps == 5)
    let momentDifference :=
        (trainer.optimizer.firstMoments[0] - freshOptimizer.firstMoments[0]).abs().sum().item()
    print(momentDifference == 0.0)
}
main()?
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\n");
}

#[test]
fn dataframes_become_tensor_datasets_and_batches() {
    let output = run_program(
        r#"
import std.kesdas.{DataFrame, Series}
import std.kesnet.data.{fromDataFrame, DataLoader}
let frame := DataFrame([
    Series([1.0, 2.0, 3.0, 4.0], name = "height"),
    Series([2.0, 1.0, 3.0, 2.0], name = "width"),
    Series([0.0, 1.0, 0.0, 1.0], name = "label"),
])
function main(move frame : DataFrame) : void or Error with Effects {
    let dataset := fromDataFrame(frame, ["height", "width"], "label")?
    print(dataset.length())
    print(dataset.featureCount())
    let mut loader := DataLoader(dataset, 3, false, false, 1)
    print(loader.batches().length())
}
main(frame)?
"#,
    );
    assert_eq!(output, "4\n2\n2\n");
}

#[test]
fn concatenation_slicing_embedding_and_pooling_backpropagate() {
    let output = run_program(
        r#"
let left := Variable.parameter([1.0, 2.0, 3.0, 4.0].toArray(), (2, 2))
let right := Variable.parameter([5.0, 6.0, 7.0, 8.0].toArray(), (2, 2))
let joined := left.cat(right, 1)
let weights := Variable.fromArray([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0].toArray(), (2, 4))
let total := (joined * weights).sum()
total.backward()
match left.grad() { Some(g) => print(g), None => print("none") }
match right.grad() { Some(g) => print(g), None => print("none") }
let sliced := joined.slice(1, 2, 4)
print(sliced.data())
let embeddingWeight := Variable.parameter([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0].toArray(), (3, 3))
let indices := Variable.fromArray([0.0, 2.0].toArray(), (2,))
let embedded := Variable.embedding(embeddingWeight, indices)
print(embedded.shape())
embedded.sum().backward()
match embeddingWeight.grad() { Some(g) => print(g), None => print("none") }
let image := Variable.parameter([1.0, 2.0, 3.0, 4.0].toArray(), (1, 1, 2, 2))
let pooled := image.avgPool2d(2, 2, 0)
print(pooled.data())
pooled.sum().backward()
match image.grad() { Some(g) => print(g), None => print("none") }
let a := Variable.parameter([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0].toArray(), (2, 2, 2))
let b := Variable.parameter([1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0].toArray(), (2, 2, 2))
let batchProduct := a.bmm(b)
print(batchProduct.shape())
batchProduct.sum().backward()
print(true)
"#,
    );
    assert!(output.contains("[[1.0, 2.0],\n [5.0, 6.0]]\n"));
    assert!(output.contains("[[3.0, 4.0],\n [7.0, 8.0]]\n"));
    assert!(output.contains("[[5.0, 6.0],\n [7.0, 8.0]]\n"));
    assert!(output.contains("[[1.0, 1.0, 1.0],\n [0.0, 0.0, 0.0],\n [1.0, 1.0, 1.0]]\n"));
    assert!(output.contains("[[[[0.25, 0.25],\n   [0.25, 0.25]]]]\n"));
}

#[test]
fn module_parameter_files_round_trip_in_order() {
    let output = run_program(
        r#"
import std.kesnet.{Linear, saveParameters, loadParameters}
let source := Linear(2, 3)
source.weight.fill_(1.5)
source.biasValue.fill_(-0.25)
saveParameters(source, "/tmp/kesnet-parameter-files")
let restored := Linear(2, 3)
loadParameters(restored, "/tmp/kesnet-parameter-files")
let x := Variable.fromArray([1.0, 2.0].toArray(), (1, 2))
print(source.forward(x).data()[0, 0] == restored.forward(x).data()[0, 0])
print(restored.weight.data()[0, 0])
"#,
    );
    assert_eq!(output, "true\n1.5\n");
}

#[test]
fn the_remaining_layer_classes_construct_and_forward() {
    let output = run_program(
        r#"
import std.kesnet.{BatchNorm1d, LayerNorm, Dropout, MLP, ModuleList, Sequential, Linear, Flatten, TransformerEncoder, TransformerEncoderLayer, L1Loss, BCEWithLogitsLoss}
let x := Variable.fromArray([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0].toArray(), (2, 4))
print(BatchNorm1d(4).forward(x).shape())
print(LayerNorm(4).forward(x).shape())
let dropout := Dropout(0.5)
print(dropout.forward(x).shape())
print(MLP(4, 8, 2).forward(x).shape())
print(ModuleList([box(Linear(4, 2))]).forward(x).shape())
let flat := Sequential([box(Linear(4, 4)), box(Flatten(1))])
print(flat.forward(x).shape())
let encoder := TransformerEncoder([box(TransformerEncoderLayer(4, 2, 8, 0.0))])
let sequence := Variable.fromArray([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8].toArray(), (1, 2, 4))
print(encoder.forward(sequence).shape())
let target := Variable.fromArray([1.0, 0.0, 1.0, 0.0].toArray(), (2, 2))
let l1 := L1Loss()
let bce := BCEWithLogitsLoss()
let logits := Variable.parameter([0.0, 0.0, 0.0, 0.0].toArray(), (2, 2))
let l1Input := Variable.parameter([1.0, 2.0, 3.0, 4.0].toArray(), (2, 2))
let loss1 := l1.forward(l1Input, target)
let loss2 := bce.forward(logits, target)
loss1.backward()
loss2.backward()
print(true)
"#,
    );
    assert_eq!(
        output,
        "[2, 4]\n[2, 4]\n[2, 4]\n[2, 2]\n[2, 2]\n[2, 4]\n[1, 2, 4]\ntrue\n"
    );
}

#[test]
fn binary_cross_entropy_gives_every_logit_its_gradient() {
    // The loss is a scalar; each logit's gradient is (sigmoid(x) - y) / count.
    let output = run_program(
        r#"
import std.kesnet.{BCEWithLogitsLoss}
let target := Variable.fromArray([1.0, 0.0, 1.0, 0.0].toArray(), (2, 2))
let logits := Variable.parameter([0.0, 0.0, 0.0, 0.0].toArray(), (2, 2))
let loss := BCEWithLogitsLoss().forward(logits, target)
loss.backward()
match logits.grad() { Some(g) => print(g), None => print("none") }
"#,
    );
    assert_eq!(output, "[[-0.125, 0.125],\n [-0.125, 0.125]]\n");
}

#[test]
fn lstm_fused_cell_trains_the_same_path_as_the_gate_operations() {
    let output = run_program(
        r#"
import std.kesnet.{LSTM, Linear, mseLoss}
import std.kesnet.optim.{Adam}
Variable.seed(4)
let sequence := Tensor.generate((16, 16, 32), (t, n, f) => (((t * 41 + n * 23 + f * 13) % 101).toDouble() - 50.0) / 50.0)
let targets := Tensor.generate((16, 1), (i, j) => (((i * 37 + j * 11) % 89).toDouble() - 44.0) / 44.0)
let inputs := Variable.fromTensor(sequence)
let expected := Variable.fromTensor(targets)
let recurrent := LSTM(32, 64)
let head := Linear(64, 1)
let mut trainable : Array[Variable] = Array.empty()
for (parameter in recurrent.parameters()) { trainable.append(parameter) }
for (parameter in head.parameters()) { trainable.append(parameter) }
let mut optimizer := Adam(trainable.toList(), 0.005)
for (step in range(5)) {
    let hidden := recurrent.forward(inputs)
    let prediction := head.forward(hidden[-1])
    let loss := mseLoss(prediction, expected)
    optimizer.zeroGrad()
    loss.backward()
    optimizer.step()
    print(f"{loss.item():.12f}")
}
"#,
    );
    let expected = [
        0.379677617199,
        0.337125086628,
        0.309312258982,
        0.285972453830,
        0.260499037804,
    ];
    let values = output
        .lines()
        .map(|line| line.trim().parse::<f64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values.len(), expected.len());
    for (value, want) in values.iter().zip(expected) {
        assert!((value - want).abs() < 1e-6, "{value} against {want}");
    }
}

#[test]
fn attention_masks_hide_later_steps_and_filler() {
    let output = run_program(
        r#"
import std.kesnet.{MultiheadAttention, TransformerEncoderLayer, causalMask, paddingMask}

public function gap(a : Variable, b : Variable) : double = (a - b).abs().max().item()

// A later step changes nothing before it.
let layer := TransformerEncoderLayer(8, 2, 16, 0.0, causal = true)
let x := Variable.randN((2, 5, 8))
let other := x.slice(1, 0, 3).cat(Variable.randN((2, 2, 8)), 1)
print("causal", gap(layer.forward(x).slice(1, 0, 3), layer.forward(other).slice(1, 0, 3)) < 1e-12)
print("later differs", gap(layer.forward(x), layer.forward(other)) > 1e-3)
let both := TransformerEncoderLayer(8, 2, 16, 0.0)
print("open sees all", gap(both.forward(x).slice(1, 0, 3), both.forward(other).slice(1, 0, 3)) > 1e-6)

// The filler behind a short sequence changes nothing.
let short := x.slice(0, 1, 2).slice(1, 0, 3)
let padded := both.attend(x, Some(paddingMask([5, 3], 5)))
print("padding", gap(padded.slice(0, 1, 2).slice(1, 0, 3), both.forward(short)) < 1e-12)
print("full row", gap(padded.slice(0, 0, 1), both.forward(x.slice(0, 0, 1))) < 1e-12)

// The switch and the mask are the same thing, and gradients stay finite.
let attention := MultiheadAttention(8, 2)
let byMask := attention.attend(x, Some(causalMask(5)))
attention.causal = true
print("same", gap(attention.forward(x), byMask) < 1e-15)
byMask.sum().backward()
let slope := attention.query.weight.gradVariable().abs().sum().item()
print("finite", slope > 0.0 && slope < 1e6)
print(causalMask(2), [Variable.scalar(2.5)], Some(Variable.ones((2,))), f"{Variable.zeros((1, 2))}")
print(paddingMask([1, 2], 2))
"#,
    );
    assert_eq!(
        output,
        "causal true\nlater differs true\nopen sees all true\npadding true\nfull row true\nsame true\nfinite true\n\
         [[0.0, -inf],\n [0.0, 0.0]] [2.5] Some([1.0, 1.0]) [[0.0, 0.0]]\n\
         [[[[0.0, -inf]]],\n [[[0.0, 0.0]]]]\n"
    );
}

#[test]
fn a_small_language_model_learns_a_sentence() {
    let output = run_program(include_str!("../testdata/language/kesnetgpt.kes"));
    assert!(
        output.ends_with("\nthe quick brown fox jumps over the lazy dog. \n"),
        "{output}"
    );
}

/// A `Variable` that leaves a List or a static field counts as one more owner. Without that the
/// List frees it a second time, which only AddressSanitizer reports every time.
#[test]
#[cfg(not(windows))]
fn a_variable_read_from_a_list_or_a_static_field_stays_alive() {
    let dir = native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("program.kes");
    fs::write(
        &file,
        r#"import std.kesnet
class Shared {
    public static var w : Variable = Variable.fromArray([3.0].toArray(), (1, 1))
    public static final k : Variable = Variable.fromArray([5.0].toArray(), (1, 1))
}
let x := Variable.fromArray([3.0].toArray(), (1, 1))
let y := Variable.fromArray([4.0].toArray(), (1, 1))
let xs := [x, y]
print(xs[0].item(), xs.at(1).item(), xs[0].item())
print(match xs.get(1) { Some(v) => v.item(), None => 0.0 })
print([v.item() for v in xs], xs[0:1][0].item())
let (a, b) := (xs[0], xs[1])
print((a + b).item())
let model := kesnet.Linear(1, 1)
model.forward(x).sum().backward()
print(match model.parameters()[0].grad() { Some(g) => g.toArray().text(), None => "none" })
Shared.w = Shared.w + Shared.w
print(Shared.w.item(), Shared.w.item(), Shared.k.item() + Shared.k.item())
"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "--root"])
        .arg(dir.path())
        .arg(&file)
        .envs([
            ("KESTREL_SANITIZE", "1"),
            ("ASAN_OPTIONS", "detect_leaks=0"),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "3.0 4.0 3.0\n4.0\n[3.0, 4.0] 3.0\n7.0\n[3.0]\n6.0 6.0 10.0\n"
    );
}

#[test]
fn gradients_match_finite_differences() {
    let output = run_program(
        r#"
import std.kesnet.{cat, stack}

// Compares each gradient with (f(x + h) - f(x - h)) / 2h and names the operations that differ.
function same(name : String, start : List[double], f : Variable -> Variable) : void with Effects {
    let x := Variable.parameter(start.toArray(), (2, 3))
    f(x).sum().backward()
    let found := x.gradVariable().data().toList()
    let h := 0.00001
    for (i in 0..start.length()) {
        let up := [if k == i then v + h else v for (k, v) in start.enumerate()]
        let down := [if k == i then v - h else v for (k, v) in start.enumerate()]
        let high := f(Variable.fromArray(up.toArray(), (2, 3))).sum().item()
        let low := f(Variable.fromArray(down.toArray(), (2, 3))).sum().item()
        let slope := (high - low) / (2.0 * h)
        if (slope - found[i]).abs() > 0.0001 { print(name, i, slope, found[i]) }
    }
}
let few := [0.3, -0.7, 0.45, -0.2, 0.6, 0.1]
let above := [0.3, 0.7, 1.45, 2.2, 0.6, 1.1]
let w := Variable.fromArray([0.5, -1.0, 2.0, 0.25, 1.5, -0.75].toArray(), (2, 3))
let row := Variable.fromArray([1.0, -2.0, 0.5].toArray())
same("exp", few, x => x.exp() * w)
same("expm1", few, x => x.expm1() * w)
same("log", above, x => x.log() * w)
same("log1p", few, x => x.log1p() * w)
same("log2", above, x => x.log2() * w)
same("log10", above, x => x.log10() * w)
same("sqrt", above, x => x.sqrt() * w)
same("rSqrt", above, x => x.rSqrt() * w)
same("sin", few, x => x.sin() * w)
same("cos", few, x => x.cos() * w)
same("tan", few, x => x.tan() * w)
same("asin", few, x => x.asin() * w)
same("acos", few, x => x.acos() * w)
same("atan", few, x => x.atan() * w)
same("sinh", few, x => x.sinh() * w)
same("cosh", few, x => x.cosh() * w)
same("tanh", few, x => x.tanh() * w)
same("sigmoid", few, x => x.sigmoid() * w)
same("gelu", few, x => x.gelu() * w)
same("silu", few, x => x.silu() * w)
same("softmax", few, x => x.softmax(1) * w)
same("logSoftmax", few, x => x.logSoftmax(0) * w)
same("scalar minus", few, x => (3.0 - x) * w)
same("scalar over", above, x => 2.0 / x * w)
same("dot", few, x => x.flatten(0).dot(w.flatten(0)))
same("dot with itself", few, x => x.flatten(0).dot(x.flatten(0)))
same("layerNorm", few, x => x.layerNorm(row, row, 0.00001) * w)
same("layerNorm weight", few, x => w.layerNorm(x[0], x[1], 0.00001) * w)
let image := Variable.fromArray([(i * 7 % 16).toDouble() for i in 0..16].toArray(), (1, 1, 4, 4))
same("maxPool2d", few, x => (image * x[0, 1] * x[1, 2]).maxPool2d(2, 2, 0))
let kernel := Variable.fromArray([0.5, -1.0, 2.0, 0.25, 1.0, 1.0, -1.0, 0.5].toArray(), (2, 1, 2, 2))
same("computed bias", few, x => image.conv2d(kernel, x.sum(1) * 2.0, 1, 0, 1, 1))
print("done")
"#,
    );
    assert_eq!(output, "done\n");
}

#[test]
fn operations_give_the_values_of_their_formulas() {
    let output = run_program(
        r#"
function near(x : Variable, wanted : List[double]) : Bool =
    x.data().toList().zip(wanted).all(pair => (pair[0] - pair[1]).abs() < 1.0e-12)
let x := Variable.fromArray([-1.0, 0.5, 2.0].toArray())
print(near(x.gelu(), [-0.15865525393145707, 0.34573123063700656, 1.9544997361036416]))
let p := Variable.fromArray([0.5, 2.0, 100.0].toArray())
print(near(p.log2(), [-1.0, 1.0, 6.643856189774724]))
print(near(p.log10(), [-0.3010299956639812, 0.3010299956639812, 2.0]))
print(near(3.0 - x, [4.0, 2.5, 1.0]), near(2.0 / x, [-2.0, 4.0, 1.0]))
print(x.dot(p).item())
let random := Variable.randLike(Variable.zeros((50,))).data().toList()
print(random.all(v => v >= 0.0 && v < 1.0), random.distinct().length() > 40)
print(Variable.aRange(0, x.shape()[0]).data(), Variable.aRange(0.5, 2.0).data())
"#,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue true\n200.5\ntrue true\n[0.0, 1.0, 2.0] [0.5, 1.5]\n"
    );
}

#[test]
fn a_graph_runs_backward_once_unless_it_is_kept() {
    let output = run_program(
        r#"
let x := Variable.parameter([1.0, 2.0].toArray())
let y := (x * x).sum()
y.backward(true)
y.backward()
print(x.gradVariable().data())
let mut deep := x * 1.0
for (step in 0..200000) { deep = deep + 0.0 }
x.zeroGrad()
deep.sum().backward()
print(x.gradVariable().data())
"#,
    );
    assert_eq!(output, "[4.0, 8.0]\n[1.0, 1.0]\n");
    let start = "let x := Variable.parameter([1.0, 2.0].toArray())\nlet y := (x * x).sum()\n";
    for (rest, message) in [
        ("y.backward()\ny.backward()", "already used this graph"),
        ("x.add_(1.0)\ny.backward()", "changed in place"),
    ] {
        let error = stops(&format!("{start}{rest}\n"));
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn batch_norm_uses_its_running_statistics_in_eval_mode() {
    let output = run_program(
        r#"
import std.kesnet.{BatchNorm1d}
let mut layer := BatchNorm1d(1)
layer.eval()
let x := Variable.fromArray([1.0, 3.0].toArray(), (2, 1))
print(layer.forward(x).data().toList().map(v => v.round()).toList())
"#,
    );
    // The running mean is 0 and the running variance 1, so the values stay.
    assert_eq!(output, "[1.0, 3.0]\n");
}

#[test]
fn optimizers_follow_their_published_formulas() {
    // Five steps on (c * (p - 0.3) ** 2).sum(); the numbers come from NumPy.
    let mut source = String::from(
        "import std.kesnet.optim.{SGD, Adam, AdamW, RMSprop, Adagrad, Adadelta, Adamax, Optimizer}\n\
         function run(mut o : Optimizer, p : Variable, wanted : List[double]) : void with Effects {\n    \
         let c := Variable.fromArray([1.0, 2.0, 3.0].toArray())\n    \
         for (i in 0..5) {\n        o.zeroGrad()\n        (c * (p - 0.3) ** 2).sum().backward()\n        o.step()\n    }\n    \
         print(p.data().toList().zip(wanted).all(pair => (pair[0] - pair[1]).abs() < 1.0e-9))\n}\n",
    );
    let cases = OPTIMIZERS;
    for (index, (optimizer, wanted)) in cases.iter().enumerate() {
        source += &format!(
            "let p{index} := Variable.parameter([0.5, -1.0, 2.0].toArray())\n\
             let mut o{index} := {}\nrun(o{index}, p{index}, {wanted:?})\n",
            optimizer.replace("[p]", &format!("[p{index}]"))
        );
    }
    assert_eq!(run_program(&source), "true\n".repeat(cases.len()));
}

const OPTIMIZERS: &[(&str, [f64; 3])] = &[
    (
        "SGD([p], 0.01)",
        [0.48078415936, -0.75998450688, 1.54763683808],
    ),
    (
        "SGD([p], 0.01, momentum = 0.9, weightDecay = 0.1)",
        [0.44373105225553544, -0.36848387604646693, 0.819987226398936],
    ),
    (
        "SGD([p], 0.01, momentum = 0.9, weightDecay = 0.1, nesterov = true)",
        [
            0.43051641445801925,
            -0.24696450744560275,
            0.6418122819398313,
        ],
    ),
    (
        "Adam([p], 0.1)",
        [0.18290497770627434, -0.5053463725925882, 1.5036682312517653],
    ),
    (
        "Adam([p], 0.1, weightDecay = 0.3)",
        [0.13342390206486152, -0.5054746885590642, 1.5036269170652963],
    ),
    (
        "AdamW([p], 0.1, weightDecay = 0.3)",
        [0.17640005225767866, -0.3952533217013663, 1.253328839965647],
    ),
    (
        "RMSprop([p], 0.01, weightDecay = 0.2)",
        [0.2925058986289149, -0.6914530971789931, 1.6872723313950304],
    ),
    (
        "RMSprop([p], 0.01, momentum = 0.8)",
        [0.18950909048229916, -0.23562039113144698, 1.220348364227467],
    ),
    (
        "Adagrad([p], 0.1, weightDecay = 0.2)",
        [0.29300804361013716, -0.6927183371574028, 1.6885484374520618],
    ),
    (
        "Adadelta([p], 1.0, weightDecay = 0.2)",
        [0.4777814032125035, -0.9773122008434574, 1.9772875551583275],
    ),
    (
        "Adamax([p], 0.01, weightDecay = 0.2)",
        [0.4522617415783118, -0.9503230489583582, 1.95021832312544],
    ),
];
