//! Hints for a reader who knows another language.
//!
//! Most first mistakes in Kestrel are a word or a form from Python, JavaScript, Kotlin, Swift or
//! Rust, or a misspelled name. The parser and the checker ask here what the reader most likely
//! meant. A hint names the form that Kestrel has, so it must compile: `tests/familiar.rs` runs
//! what the hints suggest.

use crate::{Parsed, diagnostic::Diagnostic, source::Span, syntax::SyntaxKind as K};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// A warning for a program that declares `main` and never runs anything, as in C, Go, Rust or
/// Kotlin, where the system calls it.
pub fn uncalled_main(parsed: &Parsed) -> Option<Diagnostic> {
    let items = &parsed.root.children;
    if !items
        .iter()
        .all(|item| crate::checker::is_declaration(item.kind))
    {
        return None;
    }
    let main = items.iter().find(|item| {
        item.kind == K::Function && crate::describe::declared_name(parsed, item) == Some("main")
    })?;
    let name = main.child(K::Name)?.span;
    let end = main
        .child(K::Block)
        .map_or(main.span.end, |body| body.span.start);
    let fails = parsed
        .source
        .slice(Span::new(name.end, end))
        .contains("Error");
    let call = if fails { "main()?" } else { "main()" };
    Some(
        Diagnostic::warning(
            "W_MAIN",
            "Nothing calls `main`, so this program does nothing.",
            name,
        )
        .with_hint(format!(
            "Write `{call}` as the last line, or put the code at the top level without a function."
        )),
    )
}

/// Other languages write `p.copy(x = 3)`, `p with { x = 3 }` or `p.copyWith(x: 3)`.
pub(crate) const COPY_OF_A_RECORD: &str =
    "`p.update(x = 3)` gives a copy of a record with other values in some fields.";

const ARM: &str =
    "Write `match value { 1 => \"one\", _ => \"more\" }`, with `=>` after each pattern.";

/// What to write at a syntax error. `before` holds the words of the line up to the error, from the
/// last to the first, and `found` is followed by `after`.
pub(crate) fn syntax(before: &[&str], found: &str, after: &[&str]) -> Option<String> {
    let previous = before.first().copied().unwrap_or("");
    let earlier = before.get(1).copied().unwrap_or("");
    let next = after.first().copied().unwrap_or("");
    let inside = before
        .iter()
        .position(|word| *word == "{" || *word == ";")
        .unwrap_or(before.len());
    let first = before[..inside].last().copied().unwrap_or(found);
    let has = |word: &str| before.contains(&word);
    let is_name = |word: &str| word.starts_with(|c: char| c.is_alphabetic() || c == '_');
    let hint = match (previous, found) {
        (_, "and") => "Write `&&`.",
        (_, "=" | "+=" | "-=" | "*=" | "/=" | "%=")
            if before[..inside]
                .iter()
                .take_while(|word| **word != ",")
                .any(|word| *word == "=>") =>
        {
            return Some(format!(
                "A change stands in braces, as in `=> {{ {previous} {found} {next} }}`."
            ));
        }
        (_, "else") if first == "let" && has(":=") => {
            "Write `otherwise`, as in `let Some(x) := xs.first() otherwise { return 0 }`."
        }
        ("." | "?.", "with") => COPY_OF_A_RECORD,
        (_, "with") if !has("function") && !has("->") => COPY_OF_A_RECORD,
        (_, "has") if has("enum") => {
            "An enum has no traits. Give it functions, as in `extend Level { function name(level : Level) : String = ... }`."
        }
        ("." | "?.", _) if crate::parser::reserved(found) => {
            return Some(format!(
                "`{found}` is a word of the language, so no member has that name."
            ));
        }
        (_, "or") if has("new") && !has("=") => {
            "A constructor cannot fail. Write `static function open(path : String) : Store or Error`, and make the object there."
        }
        (_, "or") if !has("function") => "Write `||`.",
        (_, "for") if has("Map") && has("=>") => {
            "Make a map from pairs, as in `[(u.id, u.name) for u in users].toMap()`."
        }
        (_, "for") if has("(") && !has("{") => {
            "A comprehension stands in brackets, as in `[x * 2 for x in xs]`."
        }
        (_, "not") if next == "in" => "Write `!xs.contains(x)`.",
        (_, "not") => "Write `!`, as in `!done`.",
        ("==" | "!=", "=") => "Write `==` or `!=`. Kestrel has one kind of equality.",
        (_, "in") if first != "for" => "Write `xs.contains(x)`.",
        (_, "mod") => "Write `%`, as in `7 % 2`.",
        ("", "&&" | "||" | "??") => {
            return Some(format!(
                "End the line before with `{found}`, and go on here."
            ));
        }
        ("?", _) if !matches!(found, ")" | "]" | "}" | "," | ".") => {
            "Write `if test then a else b`."
        }
        ("fn" | "func" | "fun" | "def", _) if is_name(found) => {
            "Write `function`, as in `function twice(x : Int) : Int = x * 2`."
        }
        (")", "->") if first == "function" || has("function") => {
            "Write the type of the result after `:`, as in `function twice(x : Int) : Int = x * 2`."
        }
        (_, "->") if first != "let" && !has("(") || has("match") => ARM,
        (_, "->") => "Write a function value as `x => x + 1`.",
        (")", "{") if first == "let" && (has("fn") || has("func") || has("function")) => {
            "Write a function value as `x => x + 1`."
        }
        ("lambda", _) | (_, "|") => "Write a function value as `x => x + 1`.",
        (_, ":") if after.contains(&"->") => "Write a function value as `x => x + 1`.",
        ("struct", _) | ("data" | "case", "class") => {
            "Write `record Point(x : double, y : double)` for plain data, or a `class`."
        }
        ("case", _) if first == "case" || has("match") => ARM,
        (_, "case") if has("match") => ARM,
        ("interface" | "protocol", _) => "Write `trait`.",
        ("impl", _) => {
            "Write the methods inside the record or the class. `extend List { ... }` adds to a type from elsewhere."
        }
        ("throw" | "raise", _) => {
            "Give the error back with `return Error(\"...\")`. The function's result is then `Int or Error`."
        }
        ("catch" | "except" | "try", _) | (_, "catch" | "except") => {
            "A call that can fail gives `T or Error`. Pass the error on with `?`, or handle it with `match`."
        }
        (_, "elif" | "elsif" | "elseif") => "Write `else if`.",
        (_, "of") if first == "for" => "Write `for (x in xs) { ... }`.",
        ("for", _) => "Write `for (x in xs) { ... }`.",
        ("switch", _) | (")", "{") if has("switch") || has("when") => {
            "Write `match value { pattern => result }`, with a comma after each case."
        }
        ("..", ".") if matches!(earlier, "[" | "," | "(") => "Write two dots, as in `[..xs, 4]`.",
        ("..", ".") => "Write `0..3` for 0, 1, 2 and `0..=3` for 0, 1, 2, 3.",
        (_, "<") => "Types take brackets, as in `List[Int]`.",
        ("new", _) | (_, "new") if first != "class" => "Write `Account()` without `new`.",
        (_, ":") if matches!(first, "if" | "while" | "for" | "else") => {
            "A body stands in braces, as in `if test { print(1) }`."
        }
        _ if matches!(first, "if" | "while" | "for")
            && has(":")
            && !is_name(found)
            && next.is_empty() =>
        {
            "A body stands in braces, as in `if test { print(1) }`."
        }
        _ if first == "if" && has("then") && next.is_empty() => {
            "Write `if test { ... }`. The form with `then` gives a value and needs an `else`."
        }
        ("do" | "loop", "{") => "Write `while (true) { ... }` with `if done { break }` inside.",
        ("unless" | "until", _) => "Write `if !test { ... }` or `while (!test) { ... }`.",
        (_, "is") if matches!(next, "None" | "null" | "nil") => {
            "Write `x == None`, or handle both cases with `if let Some(value) := x { ... }`."
        }
        ("typeof" | "instanceof", _) | (_, "instanceof" | "is") => {
            "Ask with `match`, as in `match x { Error(_) => true, _ => false }`, or write `x.isError()`."
        }
        ("yield", _) => "Give back a List, or a lazy sequence such as `[x * 2 for x in xs]`.",
        ("assert", _) => "Write `assertTrue(test)` from `std.test`.",
        ("import", "{") | ("from" | "use", _) if first != "for" => {
            "Write `import std.math.{sqrt, PI}`."
        }
        ("public" | "private" | "package" | "static", _) if next == ":" => {
            return Some(format!(
                "A field needs `var` or `final`, as in `{previous} var {found}`."
            ));
        }
        (_, "var") => {
            "Write `let mut n := 3` for a name that changes, and `let n := 3` for others."
        }
        (_, "final") => "Write `let n := 3`.",
        (_, "!") => {
            "Give a value for None with `o ?? fallback`, or handle both cases with `match`."
        }
        (_, "as") => "Convert with a call, such as `n.toDouble()`, `x.toInt()` or `n.text()`.",
        (_, "&") if has("[") && !has("]") && has(":") => {
            "Join the traits of a type parameter with `+`, as in `[T : Equals + Copy]`."
        }
        (_, "&") => "Write the value alone. A call borrows what it only reads.",
        (_, "=") if matches!(first, "let" | "const") => {
            "Write `:=` to name a value, as in `let n := 3`. `=` changes a name that is there."
        }
        (_, ",") if first == "let" => "Write `let (a, b) := (1, 2)`.",
        (_, ",") if is_name(previous) && before.len() == 1 => "Write `(a, b) = (b, a)`.",
        (_, "=") if first == "enum" => "Write the cases in braces, each on its own line.",
        ("/", "*") | ("", "/") => "A comment starts with `//`.",
        ("<", ">") => "Write `!=`.",
        (":", "[") => "Write the type of a list as `List[Int]`.",
        (_, ":") if has("Map") && has("(") => "Write a map as `Map(\"a\" => 1, \"b\" => 2)`.",
        (_, ":")
            if matches!(earlier, "{" | "[" | ",")
                && (is_name(previous)
                    || previous.starts_with(|c: char| c == '"' || c.is_ascii_digit())) =>
        {
            "Write a map as `Map(\"a\" => 1, \"b\" => 2)`."
        }
        _ => return None,
    };
    Some(hint.into())
}

/// The Kestrel word for `word`, when it can take its place in a line that got this hint.
pub(crate) fn instead(word: &str, hint: &str) -> Option<&'static str> {
    let new = match word {
        "and" => "&&",
        "or" => "||",
        "not" if !hint.contains("contains") => "!",
        "mod" => "%",
        "elif" | "elsif" | "elseif" => "else if",
        "fn" | "func" | "fun" | "def" => "function",
        "interface" | "protocol" => "trait",
        "->" => ":",
        "=" => ":=",
        "var" => "let mut",
        "null" | "nil" | "undefined" | "none" | "nullptr" | "NULL" | "Nothing" => "None",
        "True" => "true",
        "False" => "false",
        "self" => "this",
        "println" => "print",
        _ => return None,
    };
    // The same word can be wrong for another reason, and the hint then names another remedy.
    hint.contains(&format!("`{new}")).then_some(new)
}

/// The Kestrel form for a name that another language has everywhere.
pub(crate) fn name(word: &str) -> Option<&'static str> {
    Some(match word {
        "null" | "nil" | "undefined" | "none" | "nullptr" | "NULL" | "Nothing" => {
            "Write `None`. A value that can be missing has the type `Option[Int]`, and `Some(3)` is there."
        }
        "True" => "Write `true`.",
        "False" => "Write `false`.",
        "println" | "printf" | "puts" | "echo" | "console" | "System" | "fmt" | "log" => {
            "Write `print(value)`."
        }
        "len" | "length" | "size" | "sizeof" => "Write `xs.length()`.",
        "str" | "String" | "toString" | "repr" => "Write `x.text()`, or `f\"{x}\"`.",
        "int" | "Int" => "Write `x.toInt()` for a double, or `parseInt(text)?` for a text.",
        "float" | "Float" => "Write `n.toDouble()` for an Int, or `parseDouble(text)?` for a text.",
        "self" => "Write `this`.",
        "this" => {
            "`this` is there in the methods of a class. A function in `extend` names its value first, as in `extend Int { function twice(n : Int) : Int = n * 2 }`."
        }
        "pass" => "Write nothing: `{}` is an empty body.",
        "Exception" | "RuntimeException" | "raise" | "panic" => {
            "Give the error back with `return Error(\"...\")`. The function's result is then `Int or Error`."
        }
        "assert" => "Write `assertTrue(test)` from `std.test`.",
        "decode" | "encode" => {
            "Write `import std.json`, and call `json.decode(text)` or `json.encode(value)`."
        }
        "enumerate" => "Write `xs.enumerate()`.",
        "zip" => "Write `xs.zip(ys)`.",
        "sorted" => "Write `xs.sorted()`.",
        "reversed" => "Write `xs.reversed()`.",
        "sum" | "any" | "all" | "map" | "filter" => {
            "Write it as a method of the list, as in `xs.sum()` or `xs.map(x => x * 2)`."
        }
        "dict" | "HashMap" | "Dictionary" => {
            "Write `Map(\"a\" => 1)`, or `MutMap()` for one that changes."
        }
        "list" | "Vec" | "ArrayList" | "vec" => {
            "Write `[1, 2]`, or `Array.empty()` for one that changes."
        }
        "HashSet" => "Write `Set(1, 2)`, `xs.toSet()`, or `MutSet()` for one that changes.",
        _ => return None,
    })
}

/// The Kestrel name of a type from another language.
pub(crate) fn type_name(word: &str) -> Option<&'static str> {
    Some(match word {
        "int" | "integer" | "Integer" | "long" | "Long" | "i32" | "i64" | "u32" | "u64"
        | "usize" | "isize" | "short" => "Write `Int`.",
        "float" | "Float" | "Double" | "f32" | "f64" | "number" | "Number" | "real" => {
            "Write `double`."
        }
        "str" | "string" | "text" | "char" | "Char" | "Character" => "Write `String`.",
        "bool" | "boolean" | "Boolean" => "Write `Bool`.",
        "byte" | "bytes" | "ByteArray" | "u8" => "Write `Bytes`.",
        "list" | "Vec" | "ArrayList" | "vector" | "Seq" | "Sequence" => {
            "Write `List[Int]`, or `Array[Int]` for one that changes."
        }
        "dict" | "Dict" | "HashMap" | "Dictionary" | "Record" => {
            "Write `Map[String, Int]`, or `MutMap[String, Int]` for one that changes."
        }
        "set" | "HashSet" => "Write `Set[Int]`, or `MutSet[Int]` for one that changes.",
        "Optional" | "Maybe" | "optional" => "Write `Option[Int]`.",
        "Result" | "Either" => "Write `Int or Error`.",
        "Unit" | "unit" | "Void" | "null" | "undefined" => "Write `void`.",
        "any" | "Any" | "object" | "Object" | "unknown" | "dynamic" => {
            "Name the type. A function for every type takes a parameter: `function first[T](xs : List[T])`."
        }
        "Promise" | "Future" => {
            "Write the type of the result. `async function` starts the work, and `await` waits for it."
        }
        _ => return None,
    })
}

/// The Kestrel word for a member name from another language, when the receiver has that word.
pub(crate) fn member(base: &str, name: &str, known: &[&str]) -> Option<String> {
    let walks = known.contains(&"enumerate");
    let written = match (base, name) {
        ("String", "repeat") => "Write `text * 3`.",
        ("String", "toInt" | "toInteger" | "parse") => "Write `parseInt(text)`.",
        ("String", "toDouble" | "toFloat") => "Write `parseDouble(text)`.",
        ("String", "concat" | "append" | "plus" | "push") => "Write `a + b`, or `f\"{a} {b}\"`.",
        ("String", "format" | "interpolate") => "Write `f\"{name}: {price:.2f}\"`.",
        ("String", "take" | "substring" | "substr" | "left") => {
            "Write `text.slice(start, end)` or `text[start:end]`, as in `text[:3]` for the first three."
        }
        ("String", "drop" | "right" | "takeLast") => {
            "Write `text[3:]`, or `text[-3:]` for the last three."
        }
        ("String", "equalsIgnoreCase" | "localeCompare") => "Write `a.caseFold() == b.caseFold()`.",
        ("String", "compareTo" | "equals") => "Write `a < b` or `a == b`.",
        ("String", "matches" | "match" | "test" | "search" | "matchAll") => {
            "Import `std.regex`, and write `regex.compile(\"[0-9]+\")?.isMatch(text)`."
        }
        ("double", "toNearestInt" | "toInteger" | "int") => "Write `x.roundToInt()`.",
        ("double", "roundTo" | "toFixed" | "format") => {
            "Write `f\"{x:.2f}\"` for a text with two digits."
        }
        ("double" | "Int", "sin" | "cos" | "tan" | "exp" | "log" | "log10" | "log2") => {
            return Some(format!("Import `std.math`, and write `math.{name}(x)`."));
        }
        ("double" | "Int", "ln") => "Import `std.math`, and write `math.log(x)`.",
        ("double", "isInfinite") => "Write `!x.isFinite()`.",
        ("Int", "pow") => "Write `n ** 2`.",
        ("Int", "toFloat" | "double" | "to_f64") => "Write `n.toDouble()`.",
        ("Int", "sqrt") => "Write `n.toDouble().sqrt()`, or `n.iSqrt()` for a whole number.",
        ("Int", "toFixed" | "format") => "Write `f\"{n:,d}\"` or `f\"{n:03d}\"`.",
        ("Int", "times" | "upTo" | "until" | "downTo" | "rangeTo") => {
            "Write `for (i in 0..n) { ... }`, or `0..=n` with n included."
        }
        ("Int", "rem" | "remainder") => "Write `a % b`.",
        ("Int", "div" | "floorDiv") => "Write `a / b`.",
        ("Option", "unwrap" | "expect" | "getOrThrow" | "get" | "value" | "getOrElse") => {
            "Give a value for None with `o ?? fallback`, or handle both cases with `match`."
        }
        ("Option", "isPresent" | "hasValue" | "isDefined") => "Did you mean `isSome`?",
        ("Option", "isEmpty") => "Did you mean `isNone`?",
        ("Option", "ifPresent" | "let" | "also" | "forEach") => {
            "Write `if let Some(x) := o { ... }`."
        }
        ("Option", "andThen" | "and_then" | "bind") => "Did you mean `flatMap`?",
        ("List" | "Array", "set") => "An Array changes with `xs[i] = value`. A List never changes.",
        ("List", "push" | "append" | "add" | "plus" | "push_back") => {
            "A List never changes. Write `xs = xs + [x]`, or use an `Array`."
        }
        ("List", "concat" | "extend" | "addAll") => "Write `xs + ys`, or `[..xs, ..ys]`.",
        ("List", "prepend") => "Write `[x, ..xs]`.",
        ("List", "insert" | "insertAt") => {
            "A List never changes. Write `xs = xs.inserted(i, x)`, or use an `Array`."
        }
        ("List", "pop" | "remove" | "removeAt" | "removeLast" | "clear") => {
            "A List never changes. Use an `Array`, or build a new List with `filter` or a slice."
        }
        ("List" | "Array", "transpose") => "Write `xs.zip(ys)` for two lists.",
        ("List" | "Array", "associate" | "associateWith" | "associateBy" | "toDict") => {
            "Write `xs.map(x => (x, x.length())).toMap()`."
        }
        ("List" | "Array", "union" | "intersect" | "subtract" | "diff" | "minus") => {
            "Write it with sets, as in `xs.toSet().intersection(ys.toSet())`."
        }
        ("Map", "add" | "set" | "insert") => {
            "Write `m = m.put(key, value)`. A Map never changes, and a `MutMap` does."
        }
        ("Map", "clear" | "pop") => "A Map never changes. Use a `MutMap`.",
        ("Map", "update") => "Write `m = m.put(key, change(m.get(key) ?? 0))`, or use a `MutMap`.",
        ("Map", "containsValue") => "Write `m.values().any(v => v == value)`.",
        ("Map" | "MutMap", "getOrDefault" | "getOrElse" | "getOrPut" | "setdefault") => {
            "Write `m.get(key) ?? fallback`."
        }
        ("Set", "symmetricDifference") => "Write `a.difference(b).union(b.difference(a))`.",
        ("Set", "isSuperset" | "isSupersetOf" | "issuperset") => "Write `b.isSubset(a)`.",
        _ if !walks => "",
        (_, "forEach" | "each") => "Write `for (x in xs) { ... }`.",
        (_, "forEachIndexed" | "eachWithIndex") => {
            "Write `for ((i, x) in xs.enumerate()) { ... }`."
        }
        (_, "mapIndexed") => "Write `xs.enumerate().map(((i, x)) => ...)`.",
        (_, "average" | "avg" | "mean" | "median") => {
            "Import `mean` or `median` from `std.numeric.stats`, or write `xs.sum() / n`."
        }
        (_, "sumBy" | "sumOf") => "Write `xs.map(x => x.price).sum()`.",
        (_, "countBy" | "counts" | "tally") => {
            "Write `xs.groupBy(x => x).mapValues(found => found.length())`."
        }
        (_, "none") => "Write `!xs.any(test)`.",
        (_, "filterNot" | "reject" | "without") => "Write `xs.filter(x => !test(x))`.",
        (_, "isNotEmpty" | "notEmpty" | "nonEmpty") => "Write `!xs.isEmpty()`.",
        (_, "filterMap" | "compactMap" | "mapNotNull" | "compact" | "filter_map") => {
            "Write `xs.flatMap(f)`: an item for which `f` returns None is left out."
        }
        (_, "zipWith") => "Write `xs.zip(ys).map(((x, y)) => x + y)`.",
        (_, "takeLast") => "Write `xs[-2:]` for the last two.",
        (_, "dropLast" | "removeLast" | "butlast") => "Write `xs[:-1]` for all but the last.",
        (_, "removeFirst") => "Write `xs[1:]` for all but the first.",
        (_, "sortedDescending" | "sortDescending" | "sortByDescending") => {
            "Write `xs.sorted().reversed()`, or `xs.sorted(key = x => -x)`."
        }
        (_, "lastIndexOf" | "findLast" | "indexOfLast") => "Write it on `xs.reversed()`.",
        (_, "containsAll" | "contains_all") => "Write `ys.all(y => xs.contains(y))`.",
        (_, "shuffle" | "shuffled" | "random" | "choice" | "sample") => {
            "Make a generator with `Rng.seeded(7)` from `std.random`, then write `rng.choice(xs)` or `rng.shuffled(xs)`."
        }
        _ => "",
    };
    if !written.is_empty() {
        return Some(written.into());
    }
    let words: &[&str] = match name {
        "len" | "size" | "count" | "length" => &["length", "size"],
        "chunked" | "chunk" | "inGroupsOf" => &["chunks"],
        "windowed" | "sliding" | "window" => &["windows"],
        "withIndex" | "enumerated" | "indexed" | "zipWithIndex" => &["enumerate"],
        "skip" => &["drop"],
        "limit" => &["take"],
        "skipWhile" => &["dropWhile"],
        "firstWhere" | "firstOrNull" | "first_or_none" | "single" => &["find", "first"],
        "findIndexOf" | "indexOfFirst" | "indexWhere" => &["findIndex"],
        "accumulate" => &["scan", "fold"],
        "where" | "select" | "keepIf" | "filterKeys" | "filterValues" => &["filter"],
        "collect" | "toMutableList" => &["toList"],
        "is_empty" | "empty" => &["isEmpty"],
        "orderBy" | "order" => &["sorted"],
        "push" | "add" | "push_back" | "pushBack" | "append" => &["append", "add", "push"],
        "indexOf" => &["index", "find"],
        "lastIndexOf" | "last_index_of" => &["rFind"],
        "hasPrefix" | "startswith" => &["startsWith"],
        "hasSuffix" | "endswith" => &["endsWith"],
        "removeprefix" | "trimPrefix" | "stripPrefix" | "strip_prefix" => &["removePrefix"],
        "removesuffix" | "trimSuffix" | "stripSuffix" | "strip_suffix" => &["removeSuffix"],
        "padLeft" => &["padStart"],
        "padRight" => &["padEnd"],
        "characters" | "toCharArray" => &["chars"],
        "encode" | "utf8" | "toByteArray" | "toBytes" => &["bytes"],
        "codePointAt" | "charCodeAt" | "codepoint" | "codePoint" => &["ord"],
        "replaceAll" | "replace_all" | "replaceFirst" => &["replace"],
        "split_whitespace" => &["words"],
        "toChar" => &["chr"],
        "hex" => &["toHex"],
        "bin" => &["toBin"],
        "bitCount" | "popcount" | "count_ones" => &["popCount"],
        "coerceIn" => &["clamp"],
        "union" | "plus" | "putAll" => &["union", "merge"],
        "intersect" => &["intersection"],
        "minus" | "subtract" | "except" => &["difference"],
        "subsetOf" | "issubset" | "is_subset" => &["isSubset"],
        "includes" | "has" | "containsKey" | "contains_key" | "hasKey" => &["contains"],
        "reduce" | "foldl" | "foldLeft" | "inject" => &["fold"],
        "some" | "exists" => &["any"],
        "every" => &["all"],
        "sort" | "sortBy" | "sortedBy" | "sortWith" => &["sorted", "sort"],
        "reverse" => &["reversed", "reverse"],
        "is_nan" | "isNan" => &["isNaN"],
        "toUpperCase" | "uppercase" | "to_uppercase" => &["toUpper"],
        "toLowerCase" | "lowercase" | "to_lowercase" => &["toLower"],
        "trimStart" | "trimLeft" => &["lStrip"],
        "trimEnd" | "trimRight" => &["rStrip"],
        "charAt" | "elementAt" | "nth" => &["get"],
        "isdigit" => &["isDigit"],
        "isalpha" | "isLetter" => &["isAlpha"],
        "isAlphanumeric" | "isalnum" => &["isAlnum"],
        "isWhitespace" | "isspace" | "isBlank" => &["isSpace"],
        "substr" | "substring" | "sublist" | "subList" => &["slice"],
        "toString" | "str" | "to_string" => &["text"],
        "delete" | "erase" | "discard" => &["remove"],
        "removeAt" => &["remove"],
        "set" | "insert" => &["put", "add"],
        "head" | "front" => &["first"],
        "back" => &["last"],
        "distinctBy" | "unique" | "uniq" => &["distinct"],
        "items" | "entrySet" => &["entries"],
        "keySet" => &["keys"],
        "joinToString" => &["join"],
        "map_values" => &["mapValues"],
        "getOrElse" | "getOrDefault" | "orElse" | "unwrap_or" | "getOr" => &["unwrapOr", "get"],
        "tryGet" => &["get"],
        "ceiling" => &["ceil"],
        "truncate" => &["trunc"],
        _ => &[],
    };
    words
        .iter()
        .find(|word| **word != name && known.contains(word))
        .map(|word| format!("Did you mean `{word}`?"))
}

/// The name in scope that a misspelled one stands for. Many short names lie one letter apart, so a
/// name needs four letters for each mistake.
pub(crate) fn misspelled<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let wanted = name.to_lowercase();
    let length = wanted.chars().count();
    let allowed = if length < 3 { 0 } else { length / 3 };
    known
        .filter(|candidate| !candidate.contains(['.', '$']) && !candidate.starts_with('_'))
        // The lengths rule out most names before the slower comparison.
        .filter(|candidate| candidate.chars().count().abs_diff(length) <= allowed)
        .filter_map(|candidate| {
            let mistakes = edit_distance(&wanted, &candidate.to_lowercase());
            (mistakes <= allowed).then_some((mistakes, candidate))
        })
        .min()
        .map(|(_, candidate)| candidate)
}

/// What to write instead of a name that `module` does not have. `known` holds the names it has.
pub(crate) fn export<'a>(
    module: &str,
    name: &str,
    known: impl Iterator<Item = &'a str>,
) -> Option<(String, Option<&'a str>)> {
    // The compiler writes these from a type, so a program calls them through the module.
    let (short, written): (_, &[&str]) = match module {
        "std.json" => ("json", &["decode", "encode", "schema", "value"]),
        "std.args" => ("args", &["decode", "help", "read"]),
        _ => ("", &[]),
    };
    let through = |name: &str| format!("Write `import {module}`, and call `{short}.{name}(...)`.");
    if written.contains(&name) {
        return Some((through(name), None));
    }
    if module.ends_with("fs") && matches!(name, "lines" | "readLines") {
        let hint = "Write `fs.readFile(path)?.lines()`, or `while let Some(line) := file.nextLine()? { ... }` after `using file := open(path)?` for a large file.";
        return Some((hint.into(), None));
    }
    let known: Vec<_> = known.collect();
    // `fs.readText` arrives with the short name of the module.
    let word = match (module.rsplit('.').next(), name) {
        (Some("fs"), "readText" | "readString" | "readAll" | "read") => "readFile",
        (Some("fs"), "writeText" | "writeString" | "write") => "writeFile",
        _ => name,
    };
    let word = known.iter().find(|other| **other == word).copied();
    let same_start = known.clone();
    if let Some(near) = word.or_else(|| misspelled(name, known.into_iter())) {
        return Some((format!("Did you mean `{near}`?"), Some(near)));
    }
    if let Some(near) = misspelled(name, written.iter().copied()) {
        return Some((through(near), None));
    }
    // `secureToken` where the module has `secureBytes` and `secureInt`.
    let first_word = |name: &str| {
        let end = name.find(|c: char| c.is_ascii_uppercase());
        end.filter(|end| *end >= 4)
            .map(|end| name[..end].to_owned())
    };
    if let Some(word) = first_word(name) {
        let alike = same_start
            .iter()
            .filter(|other| first_word(other).as_ref() == Some(&word));
        let alike: Vec<_> = alike.take(4).map(|other| format!("`{other}`")).collect();
        if !alike.is_empty() {
            return Some((format!("It has {}.", alike.join(", ")), None));
        }
    }
    let others: Vec<_> = modules_with(name)
        .into_iter()
        .filter(|other| *other != module)
        .map(|other| format!("`{other}`"))
        .collect();
    match others.as_slice() {
        [] => None,
        [one] => Some((format!("{one} has it."), None)),
        [first @ .., last] => Some((format!("{} and {last} have it.", first.join(", ")), None)),
    }
}

/// The standard modules that export `name`.
pub(crate) fn modules_with(name: &str) -> Vec<&'static str> {
    static TABLE: LazyLock<BTreeMap<String, Vec<String>>> = LazyLock::new(|| {
        serde_json::from_str::<serde_json::Value>(include_str!("module_names.json"))
            .expect("the table is JSON")
            .as_object()
            .into_iter()
            .flatten()
            .map(|(module, names)| {
                let names = names.as_array().into_iter().flatten();
                let names = names.filter_map(|name| name.as_str().map(str::to_owned));
                (module.clone(), names.collect())
            })
            .collect()
    });
    TABLE
        .iter()
        .filter(|(_, names)| names.iter().any(|known| known == name))
        .map(|(module, _)| module.as_str())
        .collect()
}

/// The known name a misspelled one most likely stands for: one typing mistake away, then one it
/// extends (`borderRadius` for `radius`), then a few mistakes away.
pub(crate) fn closest<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let wanted = name.to_lowercase();
    known
        .filter_map(|candidate| {
            let other = candidate.to_lowercase();
            let mistakes = edit_distance(&wanted, &other);
            let extends = other.len() >= 4
                && (wanted.starts_with(other.as_str()) || wanted.ends_with(other.as_str()));
            // One changed letter is a slip only where other letters stay.
            if mistakes <= 1 && mistakes < wanted.len().max(other.len()) {
                Some((0, mistakes, candidate))
            } else if extends {
                Some((1, wanted.len() - other.len(), candidate))
            } else {
                (mistakes <= wanted.chars().count() / 4).then_some((2, mistakes, candidate))
            }
        })
        .min()
        .map(|(_, _, candidate)| candidate)
}

/// The fewest inserted, removed, changed or swapped neighboring letters between two names.
pub(crate) fn edit_distance(left: &str, right: &str) -> usize {
    let left = left.chars().collect::<Vec<_>>();
    let right = right.chars().collect::<Vec<_>>();
    let mut rows = vec![vec![0; right.len() + 1]; left.len() + 1];
    for i in 0..=left.len() {
        for j in 0..=right.len() {
            if i == 0 || j == 0 {
                rows[i][j] = i + j;
                continue;
            }
            let changed = rows[i - 1][j - 1] + usize::from(left[i - 1] != right[j - 1]);
            let mut best = changed.min(rows[i - 1][j] + 1).min(rows[i][j - 1] + 1);
            if i > 1 && j > 1 && left[i - 1] == right[j - 2] && left[i - 2] == right[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[left.len()][right.len()]
}
