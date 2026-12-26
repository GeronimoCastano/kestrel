//! Cuts the C of a large program into parts that Clang compiles at the same time. Together the
//! parts are the program: each long function is in one of them, and so is each variable, while
//! types, constants and short functions are in all, where Clang can still inline them.
//!
//! It reads the finished C, so the runtime files need no marks. A variable that ended up in two
//! parts would be two variables, which `tests/native_parts.rs` looks for in the object files.
use std::collections::HashSet;

/// A function of this many lines or fewer is in every part.
const SHORT: usize = 40;
/// Clang needs about a second for this many lines of long functions.
const LINES_PER_PART: usize = 10_000;
const HIDDEN: &str = "__attribute__((visibility(\"hidden\"))) ";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Function,
    Declaration,
}

/// Something at the top level of the file. `brace` is where the body or initializer opens.
struct Item {
    kind: Kind,
    start: usize,
    brace: Option<usize>,
    end: usize,
}

/// What a part has in place of an item.
enum Change {
    /// The first part owns it.
    Variable,
    /// This part owns the function, and the others declare it.
    Function(usize),
    /// The declaration of such a function.
    Prototype,
}

/// Whether the functions of the program, without the runtime, are enough for two parts.
pub fn is_large(source: &str) -> bool {
    items(source.as_bytes()).is_some_and(|items| long_lines(source, &items) >= 2 * LINES_PER_PART)
}

/// The parts of `source`, at most `most`, or `None` for a program that one part suits.
pub fn split(source: &str, most: usize) -> Option<Vec<String>> {
    let items = items(source.as_bytes())?;
    let count = (long_lines(source, &items) / LINES_PER_PART).min(most);
    (count >= 2).then(|| cut(source, &items, count))
}

fn long_lines(source: &str, items: &[Item]) -> usize {
    items.iter().filter_map(|item| long(source, item)).sum()
}

/// The parts of a program of any size.
pub fn split_into(source: &str, count: usize) -> Option<Vec<String>> {
    Some(cut(source, &items(source.as_bytes())?, count))
}

/// The lines of a function of the program that is long enough to be in one part only.
fn long(source: &str, item: &Item) -> Option<usize> {
    if item.kind != Kind::Function || !name(source, item)?.starts_with("k_fn_") {
        return None;
    }
    let body = &source[item.brace?..item.end];
    let lines = body.bytes().filter(|b| *b == b'\n').count();
    (lines > SHORT).then_some(lines)
}

fn cut(source: &str, items: &[Item], count: usize) -> Vec<String> {
    let total = long_lines(source, items);
    let mut changes = vec![];
    let mut names = HashSet::new();
    let mut before = 0;
    for item in items {
        let text = &source[item.start..item.end];
        let change = match item.kind {
            Kind::Function => {
                let body = &source[item.brace.unwrap_or(item.end)..item.end];
                let owner = if let Some(lines) = long(source, item) {
                    let owner = before * count / total;
                    before += lines;
                    Some(owner)
                } else if static_at(text).is_none() || keeps_state(body) {
                    Some(0)
                } else {
                    None
                };
                owner.map(|owner| {
                    names.extend(name(source, item));
                    Change::Function(owner)
                })
            }
            Kind::Declaration => is_variable(source, item).then_some(Change::Variable),
        };
        changes.push(change);
    }
    for (item, change) in items.iter().zip(&mut changes) {
        if item.kind == Kind::Declaration
            && change.is_none()
            && static_at(&source[item.start..item.end]).is_some()
            && name(source, item).is_some_and(|name| names.contains(name))
        {
            *change = Some(Change::Prototype);
        }
    }
    let part = |part: usize| {
        let mut output = String::with_capacity(source.len());
        let mut at = 0;
        for (item, change) in items.iter().zip(&changes) {
            let Some(change) = change else { continue };
            output.push_str(&source[at..item.start]);
            at = item.end;
            let mut text = source[item.start..item.end].to_owned();
            if let Some(at) = static_at(&text) {
                text.replace_range(at..at + "static ".len(), "");
            }
            match change {
                Change::Variable if part > 0 => {
                    output.push_str("extern ");
                    output.push_str(HIDDEN);
                    without_initializers(&text, &mut output);
                }
                Change::Function(owner) if *owner != part => {
                    output.push_str(HIDDEN);
                    let head = item.brace.unwrap_or(item.end) - (item.end - text.len());
                    output.push_str(text[..head].trim_end());
                    output.push(';');
                }
                _ => {
                    output.push_str(HIDDEN);
                    output.push_str(&text);
                }
            }
        }
        output.push_str(&source[at..]);
        output
    };
    (0..count).map(part).collect()
}

/// The position after a comment, string or character that starts at `at`.
fn skip(bytes: &[u8], at: usize) -> Option<usize> {
    let rest = &bytes[at..];
    if rest.starts_with(b"/*") {
        let end = rest[2..].windows(2).position(|pair| pair == b"*/")?;
        return Some(at + end + 4);
    }
    if rest.starts_with(b"//") {
        return Some(at + rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len()));
    }
    let quote = rest[0];
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut i = at + 1;
    while i < bytes.len() && bytes[i] != quote {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    Some(i + 1)
}

/// The items at the top level, or `None` when the braces do not close.
fn items(bytes: &[u8]) -> Option<Vec<Item>> {
    let mut items = vec![];
    let mut start = None;
    let mut brace = None;
    let mut depth = 0usize;
    let mut line_start = true;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if byte == b'#' && line_start {
            // A directive ends with its line, unless a backslash carries it on.
            while i < bytes.len() && (bytes[i] != b'\n' || bytes[i - 1] == b'\\') {
                i += 1;
            }
            continue;
        }
        line_start = false;
        if let Some(end) = skip(bytes, i) {
            i = end;
            continue;
        }
        let first = *start.get_or_insert(i);
        i += 1;
        match byte {
            b'{' => {
                if depth == 0 && brace.is_none() {
                    brace = Some(i - 1);
                }
                depth += 1;
            }
            b'}' => {
                depth = depth.checked_sub(1)?;
                let head = &bytes[first..brace?];
                if depth == 0 && head.trim_ascii_end().ends_with(b")") && !assigns(head) {
                    items.push(Item {
                        kind: Kind::Function,
                        start: first,
                        brace: brace.take(),
                        end: i,
                    });
                    start = None;
                }
            }
            b';' if depth == 0 => {
                items.push(Item {
                    kind: Kind::Declaration,
                    start: first,
                    brace: brace.take(),
                    end: i,
                });
                start = None;
            }
            _ => {}
        }
    }
    (depth == 0).then_some(items)
}

/// Whether text has a `=` outside parentheses.
fn assigns(text: &[u8]) -> bool {
    let mut depth = 0;
    text.iter().any(|byte| {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        depth == 0 && *byte == b'='
    })
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Where a declaration says `static`, which is not always its first word.
fn static_at(text: &str) -> Option<usize> {
    let head = &text[..text.find(['=', '{', ';']).unwrap_or(text.len())];
    head.match_indices("static ")
        .map(|(at, _)| at)
        .find(|at| *at == 0 || !is_word(head.as_bytes()[at - 1]))
}

fn first_word(text: &str) -> &str {
    let end = text.bytes().position(|b| !is_word(b));
    &text[..end.unwrap_or(text.len())]
}

/// The function that an item defines or declares: the first word before a parenthesis, past any
/// attributes. `None` for a variable, also for one that holds a function.
fn name<'a>(source: &'a str, item: &Item) -> Option<&'a str> {
    let end = item.brace.unwrap_or(item.end);
    let text = &source[item.start..end];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' {
            return None;
        }
        if !is_word(bytes[i]) {
            i += 1;
            continue;
        }
        let word = first_word(&text[i..]);
        i += word.len();
        let open = i + bytes[i..].iter().take_while(|b| **b == b' ').count();
        if bytes.get(open) != Some(&b'(') {
            continue;
        }
        if !matches!(word, "__attribute__" | "_Alignas" | "_Atomic") {
            let holds_function = bytes[open + 1..].trim_ascii_start().starts_with(b"*");
            return (!holds_function).then_some(word);
        }
        let mut depth = 0;
        i = open;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
            if depth == 0 {
                break;
            }
        }
    }
    None
}

/// Whether a declaration makes a variable that can change.
fn is_variable(source: &str, item: &Item) -> bool {
    let text = &source[item.start..item.end];
    match first_word(text) {
        "typedef" | "extern" | "_Static_assert" => false,
        // `struct Name { .. };` and `struct Name;` declare a type.
        "struct" | "union" | "enum" => false,
        _ => name(source, item).is_none() && (static_at(text).is_none() || !is_constant(text)),
    }
}

/// Whether the variable itself is constant. `const char *text` may point elsewhere later, and the
/// `const` of a field or of a parameter says nothing about the variable.
fn is_constant(declaration: &str) -> bool {
    let mut constant = false;
    let mut depth = 0;
    let mut i = 0;
    while i < declaration.len() {
        let byte = declaration.as_bytes()[i];
        if let Some(end) = skip(declaration.as_bytes(), i) {
            i = end;
            continue;
        }
        if is_word(byte) {
            let word = first_word(&declaration[i..]);
            constant |= depth == 0 && word == "const";
            i += word.len();
            continue;
        }
        match byte {
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => depth -= 1,
            b'=' | b';' if depth == 0 => break,
            b'*' if depth == 0 => constant = false,
            _ => {}
        }
        i += 1;
    }
    constant
}

/// Whether a function body has a `static` variable that can change.
fn keeps_state(body: &str) -> bool {
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(end) = skip(bytes, i) {
            i = end;
        } else if is_word(bytes[i]) {
            let word = first_word(&body[i..]);
            if word == "static" && !is_constant(&body[i..]) {
                return true;
            }
            i += word.len();
        } else {
            i += 1;
        }
    }
    false
}

/// Copies a declaration without the values that it gives its variables.
fn without_initializers(text: &str, output: &mut String) {
    let bytes = text.as_bytes();
    let (mut i, mut from, mut depth) = (0, 0, 0);
    let mut in_value = false;
    while i < bytes.len() {
        if let Some(end) = skip(bytes, i) {
            i = end;
            continue;
        }
        match bytes[i] {
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => depth -= 1,
            b'=' if depth == 0 && !in_value => {
                output.push_str(text[from..i].trim_end());
                in_value = true;
            }
            b',' | b';' if depth == 0 && in_value => {
                from = i;
                in_value = false;
            }
            _ => {}
        }
        i += 1;
    }
    output.push_str(&text[from..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(long: usize) -> String {
        let mut source = String::from(
            "#include <stdio.h>\n#define TWICE(x) \\\n    ((x) * 2)\n\
             /* A brace { in a comment. */\n\
             typedef struct { int x; } Pair;\nstruct Later;\n\
             static const int limits[] = { 1, 2 };\n\
             static const char *title = \"a;b{\", *other = \"c\";\n\
             static _Thread_local int depth = 0;\n\
             static int (*hook)(int) = NULL;\n\
             static struct { int (*run)(const char *, const int); } calls;\n\
             static __attribute__((unused)) int k_short(int x) { return TWICE(x); }\n\
             _Noreturn static void k_stop(void);\n\
             _Noreturn static void k_stop(void) { static int stops; stops++; for (;;) {} }\n\
             static int k_next(void) { static int count; return ++count; }\n\
             static const char *k_word(void) { static const char *const words[] = { \"a\" }; return words[0]; }\n",
        );
        for i in 0..long {
            source += &format!("static int k_fn_{i}(int x);\n");
        }
        for i in 0..long {
            source += &format!("static int k_fn_{i}(int x) {{\n");
            source += &"    x += 1;\n".repeat(5_000);
            source += "    return x;\n}\n";
        }
        source + "int main(void) { return k_fn_0(1); }\n"
    }

    #[test]
    fn each_long_function_and_variable_has_one_owner() {
        let source = program(8);
        let parts = split(&source, 8).unwrap();
        assert_eq!(parts.len(), 4);
        for i in 0..8 {
            let body = format!("int k_fn_{i}(int x) {{");
            let declared = format!("{HIDDEN}int k_fn_{i}(int x);");
            assert_eq!(parts.iter().filter(|part| part.contains(&body)).count(), 1);
            assert!(parts.iter().all(|part| part.contains(&declared)));
        }
        assert!(parts[0].contains("int main(void) {"));
        assert!(parts[0].contains(&format!(
            "{HIDDEN}const char *title = \"a;b{{\", *other = \"c\";"
        )));
        for part in &parts[1..] {
            assert!(part.contains(&format!("extern {HIDDEN}const char *title, *other;")));
            assert!(part.contains(&format!("extern {HIDDEN}_Thread_local int depth;")));
            assert!(part.contains(&format!("extern {HIDDEN}int (*hook)(int);")));
            assert!(part.contains(&format!("extern {HIDDEN}struct {{ int (*run)")));
            assert!(part.contains(&format!("{HIDDEN}int k_next(void);")));
            assert!(part.contains(&format!("{HIDDEN}int main(void);")));
            assert!(part.contains(&format!("{HIDDEN}_Noreturn void k_stop(void);")));
            assert!(part.contains("static const int limits[] = { 1, 2 };"));
            assert!(part.contains("static const char *k_word(void) {"));
            assert!(part.contains("int k_short(int x) { return TWICE(x); }"));
        }
    }

    #[test]
    fn a_small_program_stays_whole() {
        assert!(!is_large(&program(1)) && is_large(&program(8)));
        assert!(split(&program(1), 8).is_none());
        assert!(split(&program(8), 1).is_none());
    }
}
