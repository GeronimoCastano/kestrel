//! The byte-pair tokenizer in `std.tokenizer`: training, the round trip, the
//! vocabulary size, and saving and loading a trained model.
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
fn round_trip_covers_ascii_accents_emoji_and_empty_text() {
    let output = stdout(
        r####"import std.tokenizer

let text := ("the quick brown fox jumps over the lazy dog. " + "Café déjà vu, naïve résumé. " + "😀👩🏽‍🚀 emoji text. ") * 4
let model := Tokenizer.train(text, 320)
for (sample in ["", "hello", "Café déjà vu", "😀", "👩🏽‍🚀", "a\nb\tc", "naïve résumé", "😀👩🏽‍🚀 emoji"]) {
    print(f"{model.decode(model.encode(sample)) == sample}")
}
print(model.vocabularySize() >= 257)
"####,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn vocabulary_size_and_minimum_frequency_are_respected() {
    let output = stdout(
        r####"import std.tokenizer

let parts : Array[String] = Array.empty()
for (round in range(10)) {
    for (i in range(300)) {
        parts.append("k" + i.text() + "t" + (i * 7 % 300).text() + "s" + (i * 13 % 300).text() + " ")
    }
}
let grown := Tokenizer.train(parts.join(""), 400)
print(grown.vocabularySize())
print(grown.vocabularySize() <= 400)

let sentence := Tokenizer.train("the cat sat on the mat", 300)
print(sentence.vocabularySize())

let merged := Tokenizer.train("ab ab ab xy", 258)
print(merged.vocabularySize())
print(merged.encode("ab").length())
print(merged.encode("xy").length())

let below := Tokenizer.train("xy xy", 300)
print(below.vocabularySize())
print(below.encode("xy").length())

let tie := Tokenizer.train("ab ab cd cd", 258, minimumFrequency = 1)
print(tie.vocabularySize())
print(tie.encode("ab").length())
print(tie.encode("cd").length())
"####,
    );
    assert_eq!(output, "400\ntrue\n258\n258\n1\n2\n257\n2\n258\n1\n2\n");
}

#[test]
fn save_and_load_round_trip_the_vocabulary_and_encoding() {
    let output = stdout(
        r####"import std.tokenizer

let text := ("Sphinx of black quartz, judge my vow. " + "Pack my box with five dozen liquor jugs. ") * 8
let original := Tokenizer.train(text, 320)
original.save("model.json")?
let loaded := Tokenizer.load("model.json")?
print(loaded.vocabularySize() == original.vocabularySize())
print(loaded.encode("Sphinx of black quartz") == original.encode("Sphinx of black quartz"))
print(loaded.decode(original.encode("café 😀 déjà vu")) == "café 😀 déjà vu")
let mut same := true
for (id in range(original.vocabularySize())) {
    if original.tokenText(id) != loaded.tokenText(id) {
        same = false
    }
}
print(same)
"####,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\n");
}

#[test]
fn two_trainings_agree() {
    let output = stdout(
        r####"import std.tokenizer

let text := ("the quick brown fox jumps over the lazy dog. " + "Pack my box with five dozen liquor jugs. ") * 6
let first := Tokenizer.train(text, 320)
let second := Tokenizer.train(text, 320)
print(first.vocabularySize() == second.vocabularySize())
let mut same := true
for (id in range(first.vocabularySize())) {
    if first.tokenText(id) != second.tokenText(id) {
        same = false
    }
}
print(same)
print(first.encode("the quick brown fox") == second.encode("the quick brown fox"))
"####,
    );
    assert_eq!(output, "true\ntrue\ntrue\n");
}
