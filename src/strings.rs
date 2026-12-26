//! String literal values: JSON escapes, block and raw strings, with original byte positions in errors.
use crate::{diagnostic::Diagnostic, source::Span};
use std::ops::Range;

/// How a string literal is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `"…"`: escapes, one line.
    Plain,
    /// `"""…"""`: escapes, several lines.
    Block,
    /// `r"…"`: no escapes, one line.
    Raw,
    /// `r"""…"""`: no escapes, several lines.
    RawBlock,
}

/// The shape of a string literal token, and the length of its opening delimiter.
pub(crate) fn shape(text: &str) -> Option<(Shape, usize)> {
    if text.starts_with("\"\"\"") {
        Some((Shape::Block, 3))
    } else if text.starts_with('"') {
        Some((Shape::Plain, 1))
    } else if text.starts_with("r\"\"\"") {
        Some((Shape::RawBlock, 4))
    } else if text.starts_with("r\"") {
        Some((Shape::Raw, 2))
    } else {
        None
    }
}

/// Whether a token's text is a string literal: `"…"`, `"""…"""`, `r"…"` or `r"""…"""`.
/// Format strings such as `f"…"` are separate, because they hold interpolations.
pub fn is_literal(text: &str) -> bool {
    shape(text).is_some()
}

/// The text between a string literal's delimiters, before any escape or block rule applies.
/// Text that is not a string literal gives an empty string.
pub fn content(text: &str) -> &str {
    match shape(text) {
        Some((shape, open)) => {
            let close = if matches!(shape, Shape::Block | Shape::RawBlock) {
                3
            } else {
                1
            };
            text.get(open..text.len().saturating_sub(close))
                .unwrap_or("")
        }
        None => "",
    }
}

/// The value of a string literal token, with its delimiters removed and its escapes decoded.
/// `offset` is where the token starts in the source, so errors point at the right characters.
pub fn literal_value(text: &str, offset: usize) -> Result<String, Diagnostic> {
    let Some((shape, open)) = shape(text) else {
        return Err(Diagnostic::new(
            "E_STRING_LITERAL",
            "This is not a string literal.",
            Span::new(offset, offset + text.len()),
        ));
    };
    let close = if matches!(shape, Shape::Block | Shape::RawBlock) {
        3
    } else {
        1
    };
    if text.len() < open + close || !text.ends_with(&"\"".repeat(close)) {
        return Err(Diagnostic::new(
            "E_STRING_LITERAL",
            "This string literal is not closed.",
            Span::new(offset, offset + text.len()),
        ));
    }
    let (start, end) = (open, text.len() - close);
    match shape {
        Shape::Plain => decode(&text[start..end], offset + start, false),
        Shape::Raw => Ok(text[start..end].to_owned()),
        Shape::Block => {
            let removals = block_removals(text, start, end, offset, false)?;
            decode_kept(text, start, end, &removals, offset, false, true)
        }
        Shape::RawBlock => {
            let removals = block_removals(text, start, end, offset, false)?;
            Ok(kept(start, end, &removals)
                .into_iter()
                .map(|range| &text[range])
                .collect())
        }
    }
}

/// The value of a literal piece of a block format string. Its line breaks stay, as in any
/// block string, and its escapes decode as usual.
pub fn decode_block(text: &str, offset: usize) -> Result<String, Diagnostic> {
    let mut output = String::with_capacity(text.len());
    scan(text, offset, true, true, Some(&mut output))?;
    Ok(output)
}

pub fn decode(text: &str, offset: usize, formatted: bool) -> Result<String, Diagnostic> {
    let mut output = String::with_capacity(text.len());
    scan(text, offset, formatted, false, Some(&mut output))?;
    Ok(output)
}

pub(crate) fn validate(text: &str, offset: usize, formatted: bool) -> Result<(), Diagnostic> {
    scan(text, offset, formatted, false, None)
}

/// The parts of `start..end` that a block string keeps, as ranges of the same text.
fn kept(start: usize, end: usize, removals: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut kept = vec![];
    let mut at = start;
    for removal in removals {
        if removal.end <= at || removal.start >= end {
            continue;
        }
        if removal.start > at {
            kept.push(at..removal.start);
        }
        at = at.max(removal.end);
    }
    if at < end {
        kept.push(at..end);
    }
    kept
}

/// Decodes the kept parts of `text[start..end]`, reporting positions from `offset`.
fn decode_kept(
    text: &str,
    start: usize,
    end: usize,
    removals: &[Range<usize>],
    offset: usize,
    formatted: bool,
    block: bool,
) -> Result<String, Diagnostic> {
    let mut output = String::new();
    for range in kept(start, end, removals) {
        scan(
            &text[range.clone()],
            offset + range.start,
            formatted,
            block,
            Some(&mut output),
        )?;
    }
    Ok(output)
}

/// The bytes that a block string leaves out of its content `text[start..end]`, as ranges
/// of `text`. The newline that opens the block goes, and so does the newline before a
/// closing delimiter that has its own line, along with that delimiter's indentation. Each
/// later line loses that indentation, and a blank line becomes empty. A carriage return of
/// a CRLF pair goes, so every line break reads as `\n`. A line that is indented less than
/// the closing delimiter is an error. `offset` locates errors in the source. A format
/// string's interpolations are skipped: their lines are code, not text.
pub(crate) fn block_removals(
    text: &str,
    start: usize,
    end: usize,
    offset: usize,
    formatted: bool,
) -> Result<Vec<Range<usize>>, Diagnostic> {
    let bytes = text.as_bytes();
    let mut newlines = vec![];
    let mut carriage_returns = vec![];
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'\n' => {
                newlines.push(i);
                i += 1;
            }
            b'\r' if i + 1 < end && bytes[i + 1] == b'\n' => {
                carriage_returns.push(i);
                i += 1;
            }
            b'{' if formatted => {
                if i + 1 < end && bytes[i + 1] == b'{' {
                    i += 2;
                    continue;
                }
                let Some(close) = crate::lexer::interpolation_end(text, i + 1, end, 0) else {
                    break;
                };
                i = close + 1;
            }
            _ => i += 1,
        }
    }
    let mut removals: Vec<Range<usize>> = carriage_returns.iter().map(|&at| at..at + 1).collect();
    if start < end && bytes[start] == b'\n' {
        removals.push(start..start + 1);
    } else if start + 1 < end && bytes[start] == b'\r' && bytes[start + 1] == b'\n' {
        removals.push(start..start + 2);
    }
    let mut body_end = end;
    let mut indent = start..start;
    if let Some(&newline) = newlines.last()
        && bytes[newline + 1..end]
            .iter()
            .all(|byte| matches!(byte, b' ' | b'\t'))
    {
        removals.push(newline..end);
        body_end = newline;
        indent = newline + 1..end;
    }
    let indent_bytes = &bytes[indent.clone()];
    if !indent_bytes.is_empty() {
        for (index, &newline) in newlines.iter().enumerate() {
            if newline >= body_end {
                break;
            }
            let line_start = newline + 1;
            let line_end = newlines
                .get(index + 1)
                .copied()
                .filter(|next| *next < body_end)
                .unwrap_or(body_end);
            let line = &bytes[line_start..line_end];
            if line.starts_with(indent_bytes) {
                removals.push(line_start..line_start + indent_bytes.len());
            } else if line.iter().all(|byte| matches!(byte, b' ' | b'\t' | b'\r')) {
                removals.push(line_start..line_end);
            } else {
                return Err(Diagnostic::new(
                    "E_STRING_INDENT",
                    "This line of a block string is indented less than its closing delimiter.",
                    Span::new(offset + line_start, offset + line_end),
                )
                .with_hint(
                    "Indent every line to match the closing \"\"\", or move the closing \"\"\" left.",
                ));
            }
        }
    }
    removals.retain(|removal| removal.start < removal.end);
    removals.sort_by_key(|removal| removal.start);
    let mut merged: Vec<Range<usize>> = vec![];
    for removal in removals {
        match merged.last_mut() {
            Some(last) if removal.start <= last.end => last.end = last.end.max(removal.end),
            _ => merged.push(removal),
        }
    }
    Ok(merged)
}

/// Checks a block string whose content is `text[start..end]`: its indentation, and its
/// escapes unless it is raw. `formatted` selects the format-string rules for braces.
pub(crate) fn validate_block(
    text: &str,
    start: usize,
    end: usize,
    formatted: bool,
    raw: bool,
) -> Result<(), Diagnostic> {
    let removals = block_removals(text, start, end, 0, formatted)?;
    if raw {
        Ok(())
    } else if formatted {
        validate_formatted_in(text, start, end, &removals, true)
    } else {
        for range in kept(start, end, &removals) {
            scan(&text[range.clone()], range.start, false, true, None)?;
        }
        Ok(())
    }
}

fn error(offset: usize, start: usize, end: usize, message: &str) -> Diagnostic {
    Diagnostic::new(
        "E_STRING_ESCAPE",
        message,
        Span::new(offset + start, offset + end),
    )
    .with_hint("Use \\n, \\t, \\\", \\\\, \\u03bb or \\u{1F600}.")
}

/// The index after the escape whose backslash stands at `at`. The braces of `\u{1F600}` belong to the
/// escape, so a formatted text finds no value in them.
pub(crate) fn escape_end(text: &str, at: usize) -> usize {
    let rest = &text[at + 1..];
    if let Some(digits) = rest.strip_prefix("u{") {
        let count = digits.bytes().take_while(u8::is_ascii_hexdigit).count();
        if digits.as_bytes().get(count) == Some(&b'}') {
            return at + 3 + count + 1;
        }
    }
    at + 1 + rest.chars().next().map_or(0, char::len_utf8)
}

fn hex(text: &str, offset: usize, start: usize) -> Result<u32, Diagnostic> {
    let end = (start + 4).min(text.len());
    let digits = &text.as_bytes()[start..end];
    if digits.len() != 4 || !digits.iter().all(u8::is_ascii_hexdigit) {
        let mut boundary = end;
        while !text.is_char_boundary(boundary) {
            boundary += 1;
        }
        return Err(error(
            offset,
            start.saturating_sub(2),
            boundary,
            "A Unicode escape needs four hexadecimal digits, or a number in braces.",
        ));
    }
    Ok(digits.iter().fold(0, |n, digit| {
        n * 16 + (*digit as char).to_digit(16).unwrap()
    }))
}

fn scan(
    text: &str,
    offset: usize,
    formatted: bool,
    block: bool,
    mut output: Option<&mut String>,
) -> Result<(), Diagnostic> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let ch = if bytes[i] == b'\\' {
            i += 1;
            let Some(escape) = bytes.get(i).copied() else {
                return Err(error(
                    offset,
                    start,
                    i,
                    "This escape is missing its final character.",
                ));
            };
            i += 1;
            match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{0008}',
                b'f' => '\u{000c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' if bytes.get(i) == Some(&b'{') => {
                    let close = escape_end(text, start);
                    let digits = text.get(i + 1..close - 1).unwrap_or("");
                    let scalar = u32::from_str_radix(digits, 16)
                        .ok()
                        .and_then(char::from_u32);
                    let Some(scalar) = scalar.filter(|_| digits.len() <= 6) else {
                        let shown = bytes[i..]
                            .iter()
                            .position(|byte| matches!(byte, b'}' | b'"' | b'\n'));
                        let end = shown.map_or(text.len(), |length| i + length);
                        return Err(error(
                            offset,
                            start,
                            end,
                            "The braces hold the number of a Unicode character, from 0 to 10FFFF.",
                        ));
                    };
                    i = close;
                    scalar
                }
                b'u' => {
                    let first = hex(text, offset, i)?;
                    i += 4;
                    let scalar = if (0xd800..=0xdbff).contains(&first) {
                        if !text.as_bytes()[i..].starts_with(b"\\u") {
                            return Err(error(
                                offset,
                                start,
                                i,
                                "A high Unicode surrogate needs a following low surrogate.",
                            ));
                        }
                        let second = hex(text, offset, i + 2)?;
                        if !(0xdc00..=0xdfff).contains(&second) {
                            return Err(error(
                                offset,
                                start,
                                i + 6,
                                "The second Unicode escape must be a low surrogate.",
                            ));
                        }
                        i += 6;
                        0x10000 + ((first - 0xd800) << 10) + second - 0xdc00
                    } else if (0xdc00..=0xdfff).contains(&first) {
                        return Err(error(
                            offset,
                            start,
                            i,
                            "A low Unicode surrogate needs a preceding high surrogate.",
                        ));
                    } else {
                        first
                    };
                    char::from_u32(scalar).unwrap()
                }
                _ => {
                    let end = start + 1 + text[start + 1..].chars().next().unwrap().len_utf8();
                    return Err(error(
                        offset,
                        start,
                        end,
                        "This is not a JSON string escape.",
                    ));
                }
            }
        } else {
            let ch = text[i..].chars().next().unwrap();
            // A block string keeps its line breaks and tabs; other control characters stay errors.
            if ch < '\u{0020}' && !(block && matches!(ch, '\n' | '\t')) {
                return Err(error(
                    offset,
                    i,
                    i + ch.len_utf8(),
                    "A control character must be written as a JSON escape.",
                ));
            }
            i += ch.len_utf8();
            if formatted && matches!(ch, '{' | '}') && bytes.get(i) == Some(&(ch as u8)) {
                i += 1;
            }
            ch
        };
        if let Some(out) = &mut output {
            out.push(ch);
        }
    }
    Ok(())
}

/// Validate only literal chunks; the parser lexes interpolation expressions separately.
pub(crate) fn validate_formatted(text: &str, start: usize, end: usize) -> Result<(), Diagnostic> {
    validate_formatted_in(text, start, end, &[], false)
}

/// Validates the literal chunks of `text[start..end]` apart from the bytes that a block
/// string drops, and allows the line breaks of a block.
fn validate_formatted_in(
    text: &str,
    start: usize,
    end: usize,
    removals: &[Range<usize>],
    block: bool,
) -> Result<(), Diagnostic> {
    let mut i = start;
    let mut chunk = start;
    let bytes = text.as_bytes();
    while i < end {
        if bytes[i] == b'\\' {
            i = escape_end(text, i).min(end);
        } else if matches!(bytes[i], b'{' | b'}') && bytes.get(i + 1) == Some(&bytes[i]) {
            i += 2;
        } else if bytes[i] == b'{' {
            validate_chunk(text, chunk, i, removals, block)?;
            let Some(close) = crate::lexer::interpolation_end(text, i + 1, end, 0) else {
                return Ok(());
            };
            i = close + 1;
            chunk = i;
        } else {
            i += text[i..end].chars().next().unwrap().len_utf8();
        }
    }
    validate_chunk(text, chunk, end, removals, block)
}

fn validate_chunk(
    text: &str,
    from: usize,
    to: usize,
    removals: &[Range<usize>],
    block: bool,
) -> Result<(), Diagnostic> {
    for range in kept(from, to, removals) {
        scan(&text[range.clone()], range.start, true, block, None)?;
    }
    Ok(())
}

/// What a format spec such as `>8,.2f` asks of its value (Python's mini-language).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatKind {
    /// `{x:?}`: the debug view.
    Debug,
    /// `{x:.2f}`: the original fixed-point fast path.
    Fixed(u32),
    /// Only fill, alignment, width or precision: any Text value.
    Text,
    /// A float presentation (`e f g %`) or a sign, `#` or grouping: Int, Nat or double.
    Number,
    /// An integer presentation (`d x X o b c`): Int or Nat.
    Integer,
}

/// Reads `[[fill]align][sign][#][0][width][,|_][.precision][type]`, or None when it is malformed.
pub fn format_kind(spec: &str) -> Option<FormatKind> {
    if spec == "?" {
        return Some(FormatKind::Debug);
    }
    if let Some(digits) = spec.strip_prefix('.').and_then(|s| s.strip_suffix('f'))
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return digits.parse().ok().map(FormatKind::Fixed);
    }
    let chars = spec.chars().collect::<Vec<_>>();
    let mut i = 0;
    if chars.len() >= 2 && "<>^=".contains(chars[1]) {
        i = 2;
    } else if chars.first().is_some_and(|c| "<>^=".contains(*c)) {
        i = 1;
    }
    let mut numeric = i > 0 && chars[i - 1] == '=';
    if chars.get(i).is_some_and(|c| "+- ".contains(*c)) {
        numeric = true;
        i += 1;
    }
    if chars.get(i) == Some(&'#') {
        numeric = true;
        i += 1;
    }
    while chars.get(i).is_some_and(char::is_ascii_digit) {
        i += 1;
    }
    if chars.get(i).is_some_and(|c| *c == ',' || *c == '_') {
        numeric = true;
        i += 1;
    }
    if chars.get(i) == Some(&'.') {
        i += 1;
        if !chars.get(i).is_some_and(char::is_ascii_digit) {
            return None;
        }
        while chars.get(i).is_some_and(char::is_ascii_digit) {
            i += 1;
        }
    }
    let kind = match chars.get(i) {
        None => {
            if numeric {
                FormatKind::Number
            } else {
                FormatKind::Text
            }
        }
        Some(c) if "dxXobc".contains(*c) => FormatKind::Integer,
        Some(c) if "eEfFgG%".contains(*c) => FormatKind::Number,
        Some('s') if !numeric => FormatKind::Text,
        Some(_) => return None,
    };
    (i + usize::from(chars.get(i).is_some()) == chars.len()).then_some(kind)
}

/// One part of a `"...".format(...)` template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplatePiece {
    Text(String),
    /// The argument's position and its format spec, if any.
    Slot(usize, Option<String>),
}

/// Reads `{}`, `{0}`, `{:>8}` and `{1:.2f}`; `{{` and `}}` are literal braces. As in
/// Python, a template numbers its slots either automatically or explicitly, not both.
pub fn template_pieces(template: &str) -> Result<Vec<TemplatePiece>, String> {
    let mut pieces = vec![];
    let mut text = String::new();
    let mut chars = template.chars().peekable();
    let mut automatic = 0;
    let mut numbering: Option<bool> = None;
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                text.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                text.push('}');
            }
            '}' => return Err("A `}` needs a matching `{`; write `}}` for a brace.".into()),
            '{' => {
                let mut inside = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => inside.push(c),
                        None => return Err("A `{` is never closed; write `{{` for a brace.".into()),
                    }
                }
                let (position, spec) = match inside.split_once(':') {
                    Some((position, spec)) => (position.trim().to_owned(), Some(spec.to_owned())),
                    None => (inside.trim().to_owned(), None),
                };
                if let Some(spec) = &spec
                    && format_kind(spec).is_none()
                {
                    return Err(format!("`{spec}` is not a format spec."));
                }
                let explicit = !position.is_empty();
                if numbering.is_some_and(|known| known != explicit) {
                    return Err("Number every slot, as in {0} {1}, or none, as in {} {}.".into());
                }
                numbering = Some(explicit);
                let index = if explicit {
                    position
                        .parse::<usize>()
                        .map_err(|_| format!("`{position}` is not an argument position."))?
                } else {
                    automatic += 1;
                    automatic - 1
                };
                if !text.is_empty() {
                    pieces.push(TemplatePiece::Text(std::mem::take(&mut text)));
                }
                pieces.push(TemplatePiece::Slot(index, spec));
            }
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        pieces.push(TemplatePiece::Text(text));
    }
    Ok(pieces)
}

/// The words of a camelCase name in lower case, with `separator` between them: with `-`, `outDir`
/// becomes `out-dir` and `HTTPPort` becomes `http-port`. Underscores become separators too.
pub(crate) fn separated(name: &str, separator: char) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '_' {
            out.push(separator);
        } else if ch.is_uppercase() {
            let before = index.checked_sub(1).map(|i| chars[i]);
            let after = chars.get(index + 1).copied();
            let starts_word = match before {
                Some(prev) if prev.is_lowercase() || prev.is_ascii_digit() => true,
                Some(prev) => prev.is_uppercase() && after.is_some_and(char::is_lowercase),
                None => false,
            };
            if starts_word {
                out.push(separator);
            }
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// A snake_case name with its numbers as words of their own, so `line1` becomes `line_1`.
pub(crate) fn numbers_apart(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_digit() && out.ends_with(|last: char| last != '_' && !last.is_ascii_digit())
        {
            out.push('_');
        }
        out.push(ch);
    }
    out
}
