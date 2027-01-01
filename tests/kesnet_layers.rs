//! KesNet models from other tools: names, safetensors, 32-bit numbers, the layers against PyTorch,
//! and the GPU of a Mac.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

const FILES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/python");

/// Runs a program in a folder of its own. `FOLDER` in the source is that folder.
fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::copy(
        format!("{FILES}/layers.safetensors"),
        directory.path().join("layers.safetensors"),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("main.kes"),
        source.replace("FOLDER", "."),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn stops(source: &str) -> String {
    let output = run(source);
    assert!(!output.status.success());
    String::from_utf8(output.stderr).unwrap()
}

/// The outputs, the gradients of the input and the weights, and the statistics of 28 layers.
#[test]
fn every_layer_gives_the_numbers_of_pytorch() {
    let output = stdout(include_str!("../testdata/kesnet/layers.kes"));
    assert_eq!(output, "done\n");
}

#[test]
fn a_model_keeps_32_bit_numbers_in_four_bytes() {
    let output = stdout(
        r#"import std.kesnet.{Linear}
let before := Variable.liveBytes()
let wide := Variable.zeros((1000, 1000))
let middle := Variable.liveBytes()
let narrow := Variable.zeros((1000, 1000)).to("float32")
print((middle - before) / 1000000, (Variable.liveBytes() - middle) / 1000000)
print(Variable.defaultDType(), Linear(2, 2).weight.dType())
Variable.setDefaultDType("float32")
print(Variable.defaultDType(), Linear(2, 2).weight.dType(), (narrow + 1.0).dType(), (narrow + wide).dType())
"#,
    );
    assert_eq!(
        output,
        "8 4\nfloat64 float64\nfloat32 float32 float32 float64\n"
    );
}

const NET: &str = r#"import std.kesnet.{BatchNorm1d, Linear, Module, loadSafetensors, readSafetensors, saveSafetensors, writeSafetensors}

class Net extends Module {
    public var first : Linear
    public var norm : BatchNorm1d
    public var others : List[Linear]

    new() {
        super()
        this.first = Linear(2, 3)
        this.norm = BatchNorm1d(3)
        this.others = [Linear(3, 3), Linear(3, 1)]
        this.state.add("first", this.first)
        this.state.add("norm", this.norm)
        this.state.add("others", this.others)
    }

    @override
    public function forward(x : Variable) : Variable =
        this.others[1].forward(this.others[0].forward(this.norm.forward(this.first.forward(x))))
}
"#;

#[test]
fn the_names_of_the_weights_follow_the_model() {
    let output = stdout(&format!(
        r#"{NET}
let net := Net()
print([entry.name for entry in net.namedState()].join(" "))
print(net.parameters().length(), [entry.name for entry in net.namedState() if !entry.trained])
"#
    ));
    assert_eq!(
        output,
        "first.weight first.bias norm.weight norm.bias norm.running_mean norm.running_var \
         others.0.weight others.0.bias others.1.weight others.1.bias\n\
         8 [norm.running_mean, norm.running_var]\n"
    );
}

#[test]
fn a_safetensors_file_restores_a_model() {
    let output = stdout(&format!(
        r#"{NET}
let mut net := Net()
net.to("float32")
saveSafetensors(net, "net.safetensors")?
let mut other := Net()
loadSafetensors(other, "net.safetensors")?
net.eval()
other.eval()
let x := Variable.randN((4, 2))
print((net.forward(x) - other.forward(x)).abs().max().item() < 0.000001)
print(readSafetensors("net.safetensors")?.get("first.weight")?.dType(), other.first.weight.dType())

// Another tool can use other names.
saveSafetensors(net, "renamed.safetensors", rename = name => "model." + name)?
print(match loadSafetensors(other, "renamed.safetensors") {{ Error(e) => e.message().slice(0, 44), _ => "read" }})
loadSafetensors(other, "renamed.safetensors", rename = name => "model." + name)?

writeSafetensors("one.safetensors", Map("first.weight" => Variable.zeros((3, 2))))?
print(match loadSafetensors(other, "one.safetensors") {{ Error(e) => e.message().slice(0, 40), _ => "read" }})
loadSafetensors(other, "one.safetensors", strict = false)?
print(other.first.weight.abs().max().item())
writeSafetensors("wrong.safetensors", Map("first.weight" => Variable.zeros((2, 2))))?
print(match loadSafetensors(other, "wrong.safetensors", strict = false) {{ Error(e) => e.message(), _ => "read" }})
print(match readSafetensors("main.kes") {{ Error(e) => e.message(), _ => "read" }})
"#
    ));
    assert_eq!(
        output,
        "true
Some(float32) float64
renamed.safetensors has no first.weight, fir
one.safetensors has no first.bias, norm.
0.0
`first.weight` has the shape [2, 2] in wrong.safetensors, and [3, 2] in the model.
main.kes is not a safetensors file.
"
    );
}

#[test]
fn training_on_the_gpu_follows_the_processor() {
    let output = stdout(
        r#"import std.kesnet.{Linear, Module, ReLU, Sequential, mseLoss}
import std.kesnet.optim.{Adam}

function train(device : String) : List[double] {
    Variable.seed(3)
    Variable.setDefaultDType("float32")
    let model := Sequential([box(Linear(4, 16)), box(ReLU()), box(Linear(16, 1))])
    let x := Variable.randN((32, 4)).to(device)
    let y := (x.sum(1, true) * 2.0).detach()
    model.to(device)
    let mut optimizer := Adam(model.parameters(), 0.01)
    let losses : Array[double] = Array.empty()
    for (_ in 0..30) {
        let loss := mseLoss(model.forward(x), y)
        optimizer.zeroGrad()
        loss.backward()
        optimizer.step()
        losses.append(loss.item())
    }
    losses.toList()
}
let plain := train("cpu")
let other := if Variable.hasDevice("mps") then train("mps") else plain
print(plain[29] < plain[0], plain.zip(other).all(pair => (pair[0] - pair[1]).abs() < 0.001))
"#,
    );
    assert_eq!(output, "true true\n");
}

#[test]
fn a_device_that_is_not_there_is_a_clear_stop() {
    let message = stops("print(Variable.zeros((2,)).to(\"cuda\").device())\n");
    assert!(message.contains("cuda"), "{message}");
    assert_eq!(
        stdout("print(Variable.hasDevice(\"cpu\"), Variable.hasDevice(\"cuda\"))\n"),
        "true false\n"
    );
}

/// The examples load weights that a person downloads first, and say where from.
#[test]
fn the_examples_with_published_models_say_what_to_download() {
    for name in ["kesnetdiffusion", "kesnetresnet"] {
        let path = format!(
            "{}/testdata/language/{name}.kes",
            env!("CARGO_MANIFEST_DIR")
        );
        let output = stdout(&std::fs::read_to_string(path).unwrap());
        assert!(output.starts_with("Download "), "{output}");
    }
}

#[test]
fn a_part_of_a_file_reads_without_the_rest() {
    let output = stdout(
        r#"import std.fs
fs.writeFile("a.txt", "0123456789")?
print(fs.size("a.txt")?, fs.readBytes("a.txt", 3, 4)?.decodeUtf8()?, fs.readBytes("a.txt", 8, 9)?.length())
print(fs.readBytes("a.txt", 20, 1)?.length())
print(match fs.size("none.txt") { Error(e) => "missing", _ => "there" })
"#,
    );
    assert_eq!(output, "10 3456 2\n0\nmissing\n");
}
