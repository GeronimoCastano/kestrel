//! A text with an unfinished line in it, made to parse.
//!
//! The checker gives no types to a text with a syntax error, and a file that somebody
//! works on has an unfinished line most of the time. The rest of the file still means
//! something, so the server checks a copy in which spaces stand for the lines that do not
//! parse. Every other character keeps its place, and so do the answers about it.

use crate::{
    lexer::{TokenKind, lex},
    parse_file,
};

/// How many lines may be unfinished. A text with more is not worth the time.
const ATTEMPTS: usize = 8;

/// The text with spaces for what does not parse, or `None` when the rest does not either.
pub(super) fn without_unfinished_lines(text: &str) -> Option<String> {
    without(text, line_around).or_else(|| without(text, declaration_around))
}

/// Blanks what `part` finds around the first error, until the text parses.
fn without(text: &str, part: fn(&str, usize) -> Option<(usize, usize)>) -> Option<String> {
    let mut copy = text.to_owned();
    for _ in 0..ATTEMPTS {
        let parsed = parse_file("-", copy.as_str());
        let Some(first) = parsed.diagnostics.iter().map(|d| d.span.start).min() else {
            return Some(copy);
        };
        let (start, end) = part(&copy, first.min(copy.len()))?;
        let blank = copy[start..end]
            .bytes()
            .map(|byte| if byte == b'\n' { '\n' } else { ' ' })
            .collect::<String>();
        copy.replace_range(start..end, &blank);
    }
    parse_file("-", copy.as_str()).is_ok().then_some(copy)
}

/// The line that an error is on, or the last one with text before it: the error of an
/// unfinished line is often what follows it. A line that opens a bracket goes with the lines
/// up to the one that closes it.
fn line_around(text: &str, at: usize) -> Option<(usize, usize)> {
    let before = text.get(..at)?;
    let here = before.rfind('\n').map_or(0, |found| found + 1);
    let written = |start: usize| !text[start..line_end(text, start)].trim().is_empty();
    let last = before[..here].trim_end().len();
    let above = text[..last].rfind('\n').map_or(0, |found| found + 1);
    let indent = |start: usize| text[start..].len() - text[start..].trim_start_matches(' ').len();
    // A closing bracket and the next declaration are where the parser misses the rest of the
    // line above. The bracket may also be left over, and then the line above is not inside it.
    let missed = last > 0
        && before[here..].trim().is_empty()
        && if text[at..].starts_with(['}', ')', ']']) {
            indent(above) > indent(here)
        } else {
            at == here && declares(&text[at..])
        };
    let start = if written(here) && !missed {
        here
    } else {
        above
    };
    if !written(start) {
        return None;
    }
    let end = line_end(text, start);
    Some((start, closing(text, start, end).unwrap_or(end)))
}

/// The body of the declaration that an error is in, or all of it when it has no body in braces
/// or the error is in its first line.
fn declaration_around(text: &str, at: usize) -> Option<(usize, usize)> {
    let written = |start: usize, end: usize| !text[start..end].trim().is_empty();
    let mut start = None;
    let mut end = text.len();
    let mut line = 0;
    for part in text.split_inclusive('\n') {
        // The first word of a declaration is where the parser misses the end of the last one.
        if declares(part) {
            if line >= at && start.is_some() {
                end = line;
                break;
            }
            start = Some(line);
        }
        line += part.len();
    }
    let start = start?;
    let body = text[start..end].find('{').and_then(|found| {
        let open = start + found + 1;
        let close = open + text[open..end].rfind("\n}")?;
        written(open, close).then_some((open, close))
    });
    body.or_else(|| written(start, end).then_some((start, end)))
}

/// The text with the brackets closed that the line around `at` leaves open, and a comma where
/// another item follows it. `None` when that does not parse either. What stands before `at`
/// keeps its place.
pub(super) fn with_line_closed(text: &str, at: usize) -> Option<String> {
    let start = text.get(..at)?.rfind('\n').map_or(0, |found| found + 1);
    let end = line_end(text, at);
    let mut open = vec![];
    let mut next = None;
    for token in lex(text).tokens {
        if token.is_trivia() || matches!(token.kind, TokenKind::Newline | TokenKind::Eof) {
            continue;
        }
        if token.span.start >= end {
            next = Some(token);
            break;
        }
        let written = &text[token.span.start..token.span.end];
        if token.kind != TokenKind::Symbol {
            continue;
        }
        match written {
            "(" => open.push((token.span.start, ")")),
            "[" => open.push((token.span.start, "]")),
            "{" => open.push((token.span.start, "}")),
            ")" | "]" | "}" if open.pop().is_none_or(|(_, close)| close != written) => {
                return None;
            }
            _ => {}
        }
    }
    let mut closed = text[..end].to_owned();
    while let Some((_, close)) = open.pop_if(|(place, _)| *place >= start) {
        closed.push_str(close);
    }
    let in_list = open.last().is_some_and(|(_, close)| *close != "}");
    if in_list && next.is_some_and(|token| token.kind != TokenKind::Symbol) {
        closed.push(',');
    }
    closed.push_str(&text[end..]);
    parse_file("-", closed.as_str()).is_ok().then_some(closed)
}

/// Whether a declaration starts at this line. A bracket or a comment there continues one.
fn declares(line: &str) -> bool {
    line.starts_with(|c: char| c.is_alphabetic() || c == '@')
}

fn line_end(text: &str, start: usize) -> usize {
    text[start..]
        .find('\n')
        .map_or(text.len(), |found| start + found)
}

/// The end of the line that closes a bracket which the line `start..end` leaves open.
fn closing(text: &str, start: usize, end: usize) -> Option<usize> {
    let mut open = vec![];
    for token in lex(&text[start..]).tokens {
        let at = start + token.span.start;
        if at >= end {
            // The next declaration is not part of this one.
            let first = at > 0 && text.as_bytes()[at - 1] == b'\n';
            if open.is_empty() || first && (declares(&text[at..]) || text[at..].starts_with('}')) {
                return None;
            }
        }
        if token.kind != TokenKind::Symbol {
            continue;
        }
        match &text[at..start + token.span.end] {
            "(" => open.push(")"),
            "[" => open.push("]"),
            "{" => open.push("}"),
            close @ (")" | "]" | "}") => {
                if open.pop() != Some(close) {
                    return None;
                }
                if open.is_empty() && at >= end {
                    return Some(line_end(text, at));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{with_line_closed, without_unfinished_lines};

    /// The copy parses, has the length of the text, and differs in spaces only.
    fn repaired(text: &str) -> String {
        let copy = without_unfinished_lines(text).unwrap_or_else(|| panic!("no copy of\n{text}"));
        assert!(crate::parse_file("-", copy.as_str()).is_ok(), "{copy}");
        assert_eq!(copy.len(), text.len());
        for (new, old) in copy.bytes().zip(text.bytes()) {
            assert!(new == old || new == b' ', "{copy}");
        }
        copy
    }

    #[test]
    fn an_unfinished_line_becomes_spaces() {
        let text = "function a() : Int {\n    let n := 1\n    n.\n    2\n}\nlet b := a()\n";
        let copy = repaired(text);
        assert!(copy.contains("let n := 1\n      \n    2\n}"), "{copy}");
        assert!(copy.contains("let b := a()"), "{copy}");
        let end = "function a(n : Int) : Int {\n    n.\n}\nfunction b() : Int = 1\n";
        assert!(repaired(end).contains("function b() : Int = 1"));
    }

    #[test]
    fn several_unfinished_lines_leave_the_others() {
        let text = "function a() : Int {\n    let x := 1 +\n}\nfunction b() : Int {\n    let y := (2\n    3\n}\nfunction c() : Int = 4\n";
        let copy = repaired(text);
        assert!(copy.contains("function a() : Int {"), "{copy}");
        assert!(copy.contains("function b() : Int {"), "{copy}");
        assert!(copy.contains("function c() : Int = 4"), "{copy}");
    }

    #[test]
    fn a_block_goes_with_the_line_that_opens_it() {
        let text = "function a(n : Int) : Int {\n    if n. {\n        print(n)\n    }\n    n + 1\n}\nfunction c() : Int = 4\n";
        let copy = repaired(text);
        assert!(copy.contains("    n + 1\n}"), "{copy}");
        assert!(copy.contains("function c() : Int = 4"), "{copy}");
    }

    #[test]
    fn a_call_on_several_lines_goes_with_its_declaration() {
        let text = "function a(n : Int) : Int =\n    [\n        n.max(1\n    ].length()\n\nfunction c() : Int = 4\n";
        let copy = repaired(text);
        assert!(copy.contains("function c() : Int = 4"), "{copy}");
        let header = "let one := 1\nfunction a(n : \n    m : Int = 2) : Int {\n    n\n}\nfunction c() : Int = 4\n";
        let copy = repaired(header);
        assert!(copy.contains("let one := 1"), "{copy}");
        assert!(copy.contains("function c() : Int = 4"), "{copy}");
    }

    #[test]
    fn letters_of_more_than_one_byte_keep_the_places() {
        repaired("let ñandú := \"ü\" +\nlet b := 1\n");
        repaired("function a() : String {\n    \"añ\" +\n}\n");
    }

    #[test]
    fn a_text_that_is_not_a_program_has_no_copy() {
        assert_eq!(without_unfinished_lines(&"} ) ]\n".repeat(40)), None);
    }

    #[test]
    fn a_line_with_open_brackets_is_closed() {
        let closed = |text: &str| {
            let at = text.find('|').expect("a cursor");
            with_line_closed(&text.replacen('|', "", 1), at)
        };
        assert_eq!(
            closed("let a := [\n    f(x => { x.go|\n    2,\n]\n").as_deref(),
            Some("let a := [\n    f(x => { x.go}),\n    2,\n]\n")
        );
        assert_eq!(
            closed("let a := [\n    f(x.go|\n]\n").as_deref(),
            Some("let a := [\n    f(x.go)\n]\n")
        );
        assert_eq!(
            closed("function a() : Int {\n    if b.go| {\n    1\n}\n").as_deref(),
            Some("function a() : Int {\n    if b.go {}\n    1\n}\n")
        );
        // A bracket too many, or a line that means nothing, stays as it is.
        assert_eq!(closed("let a := f(x.go|))\n"), None);
        assert_eq!(closed("let let := f(x.go|\n"), None);
    }
}
