//! std.str.text: grapheme edit distance, string similarity, normalised words,
//! character and word n-grams, and the tf.idf document model.
use kestrel::modules::check_source;
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let directory = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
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

fn good(source: &str) {
    let checked = check_source("str_text.kes", source);
    assert!(
        checked.checked.is_ok(),
        "{source}\n{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn the_module_exposes_the_documented_surface() {
    good(
        r####"import str.text

let model : TfIdf = text.tfidf(["a b", "b c"])
let vocabulary : List[String] = model.vocabulary()
let frequency : double = model.idf("a")
let weights : Map[String, double] = model.vector("a b")
let closeness : double = model.similarity("a", "a b")
let hits : List[(Int, double)] = model.search("a", 1)
let distance : Int = "a".editDistance("b")
let score : double = "a".similarity("b")
let folded : List[String] = "A b!".normalizedWords()
let grams : List[String] = "ab".charNgrams(1)?
let words : List[String] = text.words("A b")
let phrases : List[String] = text.wordNgrams(words, 2)
"####,
    );
    good(
        r####"import std.str.text

let model : TfIdf = text.tfidf(["a"])
let grams : List[String] = "abc".charNgrams(2)?
"####,
    );
}

#[test]
fn edit_distance_counts_graphemes() {
    let output = stdout(
        r####"import str.text

print("kitten".editDistance("sitting"))
print("sitting".editDistance("kitten"))
print("same".editDistance("same"))
print("".editDistance(""))
print("".editDistance("abcde"))
print("abcde".editDistance(""))
print("a😀b".editDistance("a😀c"))
print("😀😀".editDistance("😀😀😀"))
print("👩🏽‍🚀".editDistance("😀"))
print("🇨🇴".editDistance("🇩🇪"))
"####,
    );
    assert_eq!(output, "3\n3\n0\n0\n5\n5\n1\n1\n1\n1\n");
}

#[test]
fn similarity_is_distance_over_the_longer_length() {
    let output = stdout(
        r####"import str.text

function close(left : double, right : double) : Bool = (left - right).abs() < 1e-12

print(close("kitten".similarity("sitting"), 1.0 - 3.0 / 7.0))
print("".similarity("") == 1.0)
print("abcde".similarity("") == 0.0)
print(close("😀😀".similarity("😀"), 0.5))
print("😀".similarity("😀") == 1.0)
print(close("a😀b".similarity("a😀c"), 2.0 / 3.0))
"####,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\ntrue\ntrue\n");
}

#[test]
fn normalized_words_fold_case_and_split_on_every_separator() {
    let output = stdout(
        r####"import str.text

print("  Hello, WORLD!  ".normalizedWords())
print("state-of-the-art".normalizedWords())
print("don't stop".normalizedWords())
print("Café déjà vu".normalizedWords())
print("a_b/c".normalizedWords())
print("".normalizedWords())
print("   ".normalizedWords())
"####,
    );
    assert_eq!(
        output,
        "[hello, world]\n[state, of, the, art]\n[don, t, stop]\n[café, déjà, vu]\n[a, b, c]\n[]\n[]\n"
    );
}

#[test]
fn char_ngrams_walk_graphemes_and_refuse_sizes_outside_the_text() {
    let output = stdout(
        r####"import str.text

print("abc".charNgrams(1)?)
print("abc".charNgrams(2)?)
print("abc".charNgrams(3)?)
print("a😀b".charNgrams(2)?)
print(match "abc".charNgrams(0) { Error(e) => true, parts => false })
print(match "abc".charNgrams(4) { Error(e) => true, parts => false })
print(match "😀".charNgrams(2) { Error(e) => true, parts => false })
print(match "".charNgrams(1) { Error(e) => true, parts => false })
print(match "abc".charNgrams(4) { RuntimeError.Message(message) => message.startsWith("E_TEXT_NGRAM_RANGE"), _ => false })
"####,
    );
    assert_eq!(
        output,
        "[a, b, c]\n[ab, bc]\n[abc]\n[a😀, 😀b]\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn word_ngrams_build_windows_of_words() {
    let output = stdout(
        r####"import str.text

print(text.wordNgrams(["the", "quick", "brown", "fox"], 1))
print(text.wordNgrams(["the", "quick", "brown", "fox"], 2))
print(text.wordNgrams(["the", "quick", "brown", "fox"], 4))
print(text.wordNgrams(["the", "quick"], 3))
print(text.wordNgrams(["the"], 0))
print(text.wordNgrams(text.words("One two, three!"), 2))
"####,
    );
    assert_eq!(
        output,
        "[the, quick, brown, fox]\n[the quick, quick brown, brown fox]\n[the quick brown fox]\n[]\n[]\n[one two, two three]\n"
    );
}

#[test]
fn tfidf_uses_the_smoothed_idf_formula() {
    let output = stdout(
        r####"import str.text
import std.math

function close(left : double, right : double) : Bool = (left - right).abs() < 1e-12

let model := text.tfidf(["the cat sat", "the dog sat", "a cat"])
print(model.vocabulary())
print(close(model.idf("the"), math.log(4.0 / 3.0) + 1.0))
print(close(model.idf("cat"), math.log(4.0 / 3.0) + 1.0))
print(close(model.idf("sat"), math.log(4.0 / 3.0) + 1.0))
print(close(model.idf("dog"), math.log(2.0) + 1.0))
print(close(model.idf("a"), math.log(2.0) + 1.0))
print(model.idf("missing") == 0.0)
"####,
    );
    assert_eq!(
        output,
        "[a, cat, dog, sat, the]\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn tfidf_vectors_are_l2_normalised() {
    let output = stdout(
        r####"import str.text

function close(left : double, right : double) : Bool = (left - right).abs() < 1e-12

let model := text.tfidf(["the cat sat", "the dog sat", "a cat"])
let vector := model.vector("the cat sat")
print(close(vector.get("the").unwrapOr(0.0), 1.0 / 3.0.sqrt()))
print(close(vector.get("cat").unwrapOr(0.0), 1.0 / 3.0.sqrt()))
print(close(vector.get("sat").unwrapOr(0.0), 1.0 / 3.0.sqrt()))
let mut squared := 0.0
for ((term, weight) in vector) {
    squared += weight * weight
}
print(close(squared, 1.0))
let shorter := model.vector("the cat")
print(close(shorter.get("the").unwrapOr(0.0), 1.0 / 2.0.sqrt()))
print(model.vector("").keys().length() == 0)
print(model.vector("unknown").keys().length() == 0)
"####,
    );
    assert_eq!(output, "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\n");
}

#[test]
fn tfidf_similarity_is_cosine_and_search_ranks_with_index_ties() {
    let output = stdout(
        r####"import str.text

function close(left : double, right : double) : Bool = (left - right).abs() < 1e-12

let model := text.tfidf(["the cat sat", "the dog sat", "a cat"])
print(model.similarity("the cat sat", "the cat sat") == 1.0)
print(close(model.similarity("the cat", "the cat sat"), 2.0 / 6.0.sqrt()))
print(model.similarity("missing", "the cat") == 0.0)
print(model.similarity("", "") == 0.0)
let hits := model.search("cat", 2)
print(hits.map(pair => pair[0]).toList())
let scores := hits.map(pair => pair[1]).toList()
print(close(scores.at(0), 0.6053485081062916))
print(close(scores.at(1), 1.0 / 3.0.sqrt()))
print(model.search("cat", 0).length())
print(model.search("cat", -1).length())
print(model.search("missing", 3).length())

let tied := text.tfidf(["a b", "a c", "a b"])
let ranked := tied.search("a b", 10)
print(ranked.map(pair => pair[0]).toList())
let rankedScores := ranked.map(pair => pair[1]).toList()
print(rankedScores.at(0) == rankedScores.at(1))
print(rankedScores.at(1) > rankedScores.at(2))
print(tied.search("a b", 1).map(pair => pair[0]).toList())
"####,
    );
    assert_eq!(
        output,
        "true\ntrue\ntrue\ntrue\n[2, 0]\ntrue\ntrue\n0\n0\n0\n[0, 2, 1]\ntrue\ntrue\n[0]\n"
    );
}

#[test]
fn empty_corpora_have_defined_answers() {
    let output = stdout(
        r####"import str.text

let noDocuments : List[String] = []
let empty := text.tfidf(noDocuments)
print(empty.vocabulary())
print(empty.idf("anything") == 0.0)
print(empty.vector("anything").keys().length() == 0)
print(empty.similarity("a", "b") == 0.0)
print(empty.search("a", 3).length())

let blank := text.tfidf(["   ", ""])
print(blank.vocabulary())
print(blank.search("", 2).length())
print(blank.similarity("", "") == 0.0)
"####,
    );
    assert_eq!(output, "[]\ntrue\ntrue\ntrue\n0\n[]\n0\ntrue\n");
}
