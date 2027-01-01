//! Every public name of the standard library is written in camelCase, as `isBoundary` is. A test cannot tell one word
//! from two that run together, so a name without a capital has to stand in `fixtures/single_words.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

fn add(names: &mut BTreeMap<String, String>, name: &str, place: &str) {
    names.entry(name.into()).or_insert_with(|| place.into());
}

/// The names before a ` : ` in a signature, which are its parameters.
fn parameters(signature: &str) -> impl Iterator<Item = &str> {
    signature.match_indices(" : ").filter_map(|(at, _)| {
        let name = signature[..at]
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
            .next()?;
        (!name.is_empty()).then_some(name)
    })
}

fn public_names() -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    let members: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("src/builtin_members.json").unwrap()).unwrap();
    for (owner, list) in members.as_object().unwrap() {
        for member in list.as_array().unwrap() {
            let (name, signature) = (member[0].as_str().unwrap(), member[1].as_str().unwrap());
            add(&mut names, name, owner);
            for parameter in parameters(signature) {
                add(&mut names, parameter, &format!("{owner}.{name}"));
            }
        }
    }
    for entry in fs::read_dir("src").unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|end| end != "kes") {
            continue;
        }
        let place = path.display().to_string();
        for line in fs::read_to_string(&path).unwrap().lines() {
            let mut words = line.trim_start().split(' ');
            if words.next() != Some("public") {
                continue;
            }
            let name = words
                .find(|word| {
                    !matches!(
                        *word,
                        "pure" | "static" | "mut" | "var" | "let" | "function" | "async" | "const"
                    )
                })
                .unwrap_or("");
            let name = name
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap();
            if matches!(
                name,
                "" | "class"
                    | "record"
                    | "enum"
                    | "type"
                    | "interface"
                    | "extend"
                    | "theorem"
                    | "operator"
            ) {
                continue;
            }
            add(&mut names, name, &place);
            if line.contains('(') {
                for parameter in parameters(line) {
                    add(&mut names, parameter, &place);
                }
            }
        }
    }
    names
}

#[test]
fn public_names_are_camel_case() {
    let list = fs::read_to_string("tests/fixtures/single_words.txt").unwrap();
    let words: BTreeSet<&str> = list.lines().collect();
    let wrong: Vec<String> = public_names()
        .into_iter()
        .filter(|(name, _)| {
            let inner = name.trim_matches('_');
            let constant = !inner.chars().any(char::is_lowercase);
            let lower = !inner.chars().any(char::is_uppercase);
            !constant && (inner.contains('_') || lower && inner.len() > 2 && !words.contains(inner))
        })
        .map(|(name, place)| format!("{name} in {place}"))
        .collect();
    assert!(
        wrong.is_empty(),
        "Write names of two words in camelCase, as `isAlpha` is. Add a name that is one word to \
         tests/fixtures/single_words.txt:\n{}",
        wrong.join("\n")
    );
}
