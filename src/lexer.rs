use crate::{diagnostic::Diagnostic, source::Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Word,
    Integer,
    Double,
    String,
    FormatString,
    Symbol,
    Whitespace,
    Newline,
    Comment,
    Invalid,
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn is_trivia(self) -> bool {
        matches!(self.kind, TokenKind::Whitespace | TokenKind::Comment)
    }
}

#[derive(Debug)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn lex(text: &str) -> Lexed {
    lex_range(text, 0, text.len())
}

pub(crate) fn lex_range(text: &str, start: usize, end: usize) -> Lexed {
    let mut tokens = Vec::new();
    let mut diagnostics = Vec::new();
    let mut i = start;
    let bytes = text.as_bytes();
    // A byte-order mark opens text from Windows tools: Notepad writes one, and Windows
    // PowerShell sends one ahead of piped input. It is not part of the program.
    if i == 0 && text[..end].starts_with('\u{feff}') {
        i = '\u{feff}'.len_utf8();
    }
    while i < end {
        let start = i;
        let ch = text[i..end].chars().next().unwrap();
        let kind = match ch {
            '\n' => {
                i += 1;
                TokenKind::Newline
            }
            '\r' => {
                i += 1;
                if i < end && bytes[i] == b'\n' {
                    i += 1;
                }
                TokenKind::Newline
            }
            c if c.is_whitespace() => {
                i += c.len_utf8();
                while i < end {
                    let c = text[i..end].chars().next().unwrap();
                    if !c.is_whitespace() || matches!(c, '\n' | '\r') {
                        break;
                    }
                    i += c.len_utf8();
                }
                TokenKind::Whitespace
            }
            '/' if text[i..end].starts_with("//") => {
                while i < end && !matches!(bytes[i], b'\n' | b'\r') {
                    i += 1;
                }
                TokenKind::Comment
            }
            '"' | 'f' | 'r' if opening(&text[i..end]).is_some() => {
                let (formatted, raw, block, open) =
                    opening(&text[i..end]).unwrap_or((false, false, false, 1));
                let content = i + open;
                let (next, closed) = if block && raw {
                    raw_block_end(text, content, end)
                } else if block {
                    block_end(text, content, end, formatted, 0)
                } else if raw {
                    raw_end(text, content, end)
                } else {
                    string_end(text, i + usize::from(formatted), end, formatted, 0)
                };
                i = next;
                if !closed && block {
                    diagnostics.push(
                        Diagnostic::new(
                            "E_UNCLOSED_STRING",
                            "This block string is missing its closing \"\"\".",
                            Span::new(start, content),
                        )
                        .with_hint(
                            "Close the block string with three double quotes on their own line.",
                        ),
                    );
                } else if !closed {
                    diagnostics.push(
                        Diagnostic::new(
                            "E_UNCLOSED_STRING",
                            "This string is missing its closing quote.",
                            Span::new(start, i),
                        )
                        .with_hint("Close the string with a double quote."),
                    );
                } else {
                    let result = if block {
                        crate::strings::validate_block(text, content, i - 3, formatted, raw)
                    } else if raw {
                        Ok(())
                    } else if formatted {
                        crate::strings::validate_formatted(text, content, i - 1)
                    } else {
                        crate::strings::validate(&text[content..i - 1], content, false)
                    };
                    if let Err(error) = result {
                        diagnostics.push(error);
                    }
                }
                if formatted {
                    TokenKind::FormatString
                } else {
                    TokenKind::String
                }
            }
            '0'..='9' => {
                i += 1;
                if ch == '0' && i < end && matches!(bytes[i], b'x' | b'X') {
                    i += 1;
                    let digits = i;
                    while i < end && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                        i += 1;
                    }
                    if digits == i || !valid_digits(&text[digits..i], 16) {
                        diagnostics.push(Diagnostic::new(
                            "E_NUMBER",
                            "Expected hexadecimal digits after 0x.",
                            Span::new(start, i),
                        ));
                    }
                    TokenKind::Integer
                } else if ch == '0' && i < end && matches!(bytes[i], b'b' | b'B') {
                    i += 1;
                    let digits = i;
                    // Every decimal digit is taken, so `0b2` is one literal with a clear error.
                    while i < end && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                    let spelled = &text[digits..i];
                    if let Some(digit) = spelled.chars().find(|c| !matches!(c, '0' | '1' | '_')) {
                        diagnostics.push(
                            Diagnostic::new(
                                "E_NUMBER",
                                format!("`{digit}` is not a binary digit."),
                                Span::new(start, i),
                            )
                            .with_hint("Binary literals use only 0 and 1, such as 0b1010. Write 0x for hexadecimal."),
                        );
                    } else if spelled.chars().all(|c| c == '_') {
                        diagnostics.push(
                            Diagnostic::new(
                                "E_NUMBER",
                                "Expected binary digits after 0b.",
                                Span::new(start, i),
                            )
                            .with_hint("Write 0b followed by 0s and 1s, such as 0b1111_0000."),
                        );
                    } else if !valid_digits(spelled, 2) {
                        diagnostics.push(
                            Diagnostic::new(
                                "E_NUMBER",
                                "Put a single underscore between binary digits.",
                                Span::new(start, i),
                            )
                            .with_hint("Write 0b1111_0000. Underscores separate digits and never start or end the literal."),
                        );
                    }
                    TokenKind::Integer
                } else {
                    while i < end && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                    let mut kind = TokenKind::Integer;
                    if i + 1 < end && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                        kind = TokenKind::Double;
                        i += 1;
                        while i < end && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                            i += 1;
                        }
                    }
                    if text[start..i]
                        .split('.')
                        .any(|part| !valid_digits(part, 10))
                    {
                        diagnostics.push(Diagnostic::new(
                            "E_NUMBER",
                            "Put a single underscore between digits.",
                            Span::new(start, i),
                        ));
                    }
                    if i < end && matches!(bytes[i], b'e' | b'E') {
                        kind = TokenKind::Double;
                        i += 1;
                        if i < end && matches!(bytes[i], b'+' | b'-') {
                            i += 1;
                        }
                        let digits = i;
                        while i < end && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                            i += 1;
                        }
                        if !valid_digits(&text[digits..i], 10) {
                            diagnostics.push(Diagnostic::new("E_NUMBER", "An exponent needs decimal digits, with single underscores only between digits.", Span::new(start, i)).with_hint("Write an exponent such as 1e3, 2.5e-4 or 1E+10."));
                        }
                    }
                    kind
                }
            }
            c if crate::identifiers::start(c) => {
                i += c.len_utf8();
                while i < end {
                    let c = text[i..end].chars().next().unwrap();
                    // U+1D9C is a modifier letter, so the identifier table
                    // accepts it; set complement needs it as its own token.
                    if !crate::identifiers::continuation(c) || c == '\u{1d9c}' {
                        break;
                    }
                    i += c.len_utf8();
                }
                TokenKind::Word
            }
            '\\' => {
                i += 1;
                while i < end {
                    let c = text[i..end].chars().next().unwrap();
                    if !crate::identifiers::continuation(c) {
                        break;
                    }
                    i += c.len_utf8();
                }
                TokenKind::Symbol
            }
            c if "(){}[],:;.@?+-*/%&|^!~=<>∈⊆→∧∨¬∀∃∅₀".contains(c) => {
                const PAIRS: &[&str] = &[
                    ":=", "=>", "->", "|>", "==", "!=", "<=", ">=", "&&", "||", "**", "<<", ">>",
                    "..=", "..", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=",
                ];
                if let Some(pair) = PAIRS.iter().find(|pair| text[i..end].starts_with(**pair)) {
                    i += pair.len();
                } else {
                    i += c.len_utf8();
                }
                TokenKind::Symbol
            }
            // The subscripted family operators are one token, so the parser
            // can recognize `⋃₀ F` without a second lookahead for `₀`.
            c if (c == '⋃' || c == '⋂') && text[i + c.len_utf8()..end].starts_with('₀') => {
                i += c.len_utf8() + '₀'.len_utf8();
                TokenKind::Symbol
            }
            _ if is_math_symbol(ch) => {
                // Mathematical operators can become declared symbols. Letters,
                // marks, emoji and other runes keep their own diagnostics.
                i += ch.len_utf8();
                TokenKind::Symbol
            }
            _ => {
                let line = &text[i..end];
                let line = &line[..line.find('\n').unwrap_or(line.len())];
                let quoted = |quote: char| line[1..].find(quote).map(|close| &line[1..close + 1]);
                let hint = match ch {
                    // One error for the whole text, and not one for each of its words.
                    '\'' | '`' if quoted(ch).is_some() => {
                        let inner = quoted(ch).unwrap_or_default();
                        i += inner.len() + 2;
                        let formatted = if inner.contains("${") { "f" } else { "" };
                        let inner = inner.replace("${", "{").replace('"', "\\\"");
                        Some(format!(
                            "Write text in double quotes: `{formatted}\"{inner}\"`."
                        ))
                    }
                    '#' => {
                        i += line.trim_end().len();
                        Some("A comment starts with `//`.".into())
                    }
                    _ => {
                        i += ch.len_utf8();
                        None
                    }
                };
                let mut diagnostic = Diagnostic::new(
                    "E_CHARACTER",
                    format!("Unexpected character {ch:?}."),
                    Span::new(start, i),
                );
                diagnostic.hint = hint;
                diagnostics.push(diagnostic);
                TokenKind::Invalid
            }
        };
        tokens.push(Token {
            kind,
            span: Span::new(start, i),
        });
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(end, end),
    });
    Lexed {
        tokens,
        diagnostics,
    }
}

/// The radix and digits of an integer literal with a base prefix: `0x` or `0X`
/// for hexadecimal, `0b` or `0B` for binary. Decimal text has no prefix, and a
/// sign must already be removed. Underscores stay in the digits.
pub(crate) fn based_digits(text: &str) -> Option<(u32, &str)> {
    if let Some(digits) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some((16, digits))
    } else {
        text.strip_prefix("0b")
            .or_else(|| text.strip_prefix("0B"))
            .map(|digits| (2, digits))
    }
}

/// Numeric classification shared by expression and pattern checking. A hex
/// digit e/E is part of an integer, including in a negative pattern.
pub(crate) fn is_double_literal(text: &str) -> bool {
    let digits = text
        .strip_prefix('-')
        .or_else(|| text.strip_prefix('+'))
        .unwrap_or(text);
    !digits.starts_with("0x") && !digits.starts_with("0X") && digits.contains(['.', 'e', 'E'])
}

/// The exact fraction that a decimal such as `0.75` or `1.5e3` writes, in lowest
/// terms. `None` when a side of it does not fit an Int.
pub(crate) fn decimal_fraction(text: &str) -> Option<(i64, i64)> {
    let text = text.replace('_', "").to_lowercase();
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let part = part.trim_end_matches('0');
    let mut top = format!("{whole}{part}").parse::<i64>().ok()?;
    let shift = exponent.parse::<i64>().ok()? - i64::try_from(part.len()).ok()?;
    let power = 10i64.checked_pow(u32::try_from(shift.unsigned_abs()).ok()?);
    if top == 0 {
        return Some((0, 1));
    }
    if shift >= 0 {
        return Some((top.checked_mul(power?)?, 1));
    }
    let mut bottom = power?;
    for prime in [2, 5] {
        while top % prime == 0 && bottom % prime == 0 {
            top /= prime;
            bottom /= prime;
        }
    }
    Some((top, bottom))
}

/// Resolve a dotted source name independently of trivia between its tokens.
pub fn path_name(text: &str) -> String {
    if !text.chars().any(char::is_whitespace) && !text.contains("//") {
        return text.into();
    }
    lex(text)
        .tokens
        .into_iter()
        .filter(|token| {
            !token.is_trivia() && !matches!(token.kind, TokenKind::Newline | TokenKind::Eof)
        })
        .map(|token| &text[token.span.range()])
        .collect()
}

/// Ranges that carry mathematical operators. A declaration can claim one of
/// these as an infix symbol; typography elsewhere stays an error.
fn is_math_symbol(c: char) -> bool {
    matches!(c,
        '\u{00ac}' | '\u{00b1}' | '\u{00d7}' | '\u{00f7}'
        | '\u{2190}'..='\u{21ff}'
        | '\u{2200}'..='\u{22ff}'
        | '\u{1d9c}'
        | '\u{2080}'
        | '\u{27f0}'..='\u{27ff}'
        | '\u{2980}'..='\u{29ff}'
        | '\u{2a00}'..='\u{2aff}'
    )
}

fn valid_digits(text: &str, radix: u32) -> bool {
    !text.is_empty()
        && !text.starts_with('_')
        && !text.ends_with('_')
        && !text.contains("__")
        && text.chars().all(|c| c == '_' || c.is_digit(radix))
}

pub(crate) fn string_end(
    text: &str,
    quote: usize,
    end: usize,
    formatted: bool,
    depth: usize,
) -> (usize, bool) {
    if depth > 64 {
        return (end, false);
    }
    let bytes = text.as_bytes();
    let mut i = quote + 1;
    while i < end {
        match bytes[i] {
            b'\\' => i = crate::strings::escape_end(text, i).min(end),
            b'"' => return (i + 1, true),
            b'\n' | b'\r' => return (i, false),
            b'{' if formatted => {
                if i + 1 < end && bytes[i + 1] == b'{' {
                    i += 2;
                    continue;
                }
                let Some(close) = interpolation_end(text, i + 1, end, depth + 1) else {
                    let recovery = text[i..end]
                        .find(['\r', '\n'])
                        .map(|offset| i + offset)
                        .unwrap_or(end);
                    return (recovery, false);
                };
                i = close + 1;
            }
            b'}' if formatted && i + 1 < end && bytes[i + 1] == b'}' => i += 2,
            _ => i += text[i..end].chars().next().unwrap().len_utf8(),
        }
    }
    (i, false)
}

/// Reads the start of a string token. A leading `f` makes a format string and a leading `r`
/// makes a raw string; `"""` opens a block. Returns (formatted, raw, block, opening length).
fn opening(text: &str) -> Option<(bool, bool, bool, usize)> {
    let (prefix, formatted, raw) = if text.starts_with('f') {
        (1, true, false)
    } else if text.starts_with('r') {
        (1, false, true)
    } else {
        (0, false, false)
    };
    let rest = &text[prefix..];
    if rest.starts_with("\"\"\"") {
        Some((formatted, raw, true, prefix + 3))
    } else if rest.starts_with('"') {
        Some((formatted, raw, false, prefix + 1))
    } else {
        None
    }
}

/// The end of a block string whose content starts at `content`: the index after its closing
/// `"""`, and whether it closed. A backslash escapes the next character, as in `"…"`.
pub(crate) fn block_end(
    text: &str,
    content: usize,
    end: usize,
    formatted: bool,
    depth: usize,
) -> (usize, bool) {
    if depth > 64 {
        return (end, false);
    }
    let bytes = text.as_bytes();
    let mut i = content;
    while i < end {
        match bytes[i] {
            b'\\' => i = crate::strings::escape_end(text, i).min(end),
            b'"' if text[i..end].starts_with("\"\"\"") => return (i + 3, true),
            b'{' if formatted => {
                if i + 1 < end && bytes[i + 1] == b'{' {
                    i += 2;
                    continue;
                }
                let Some(close) = interpolation_end(text, i + 1, end, depth + 1) else {
                    return (end, false);
                };
                i = close + 1;
            }
            b'}' if formatted && i + 1 < end && bytes[i + 1] == b'}' => i += 2,
            _ => i += text[i..end].chars().next().unwrap().len_utf8(),
        }
    }
    (end, false)
}

/// `r"say \"hi\""` ends at its second quote, and the rest of the line reads as code. One error
/// that says so replaces the errors of that line.
pub(crate) fn quotes_in_raw_strings(
    text: &str,
    tokens: &[Token],
    diagnostics: &mut Vec<Diagnostic>,
) {
    if diagnostics.is_empty() {
        return;
    }
    for token in tokens
        .iter()
        .filter(|token| token.kind == TokenKind::String)
    {
        let literal = &text[token.span.range()];
        let Some((_, true, false, open)) = opening(literal) else {
            continue;
        };
        let goes_on = text[token.span.end..]
            .starts_with(|ch: char| !ch.is_whitespace() && !")],;:}.".contains(ch));
        if literal.len() < open + 2 || !literal.ends_with("\\\"") || !goes_on {
            continue;
        }
        let line = text[token.span.start..]
            .find('\n')
            .map_or(text.len(), |offset| token.span.start + offset);
        let within =
            |error: &Diagnostic| error.span.start >= token.span.start && error.span.start <= line;
        let Some(first) = diagnostics.iter().position(within) else {
            continue;
        };
        diagnostics.retain(|error| !within(error));
        diagnostics.insert(
            first,
            Diagnostic::new(
                "E_STRING_ESCAPE",
                "A raw string ends at its next quote, also after a backslash.",
                Span::new(token.span.end - 2, token.span.end),
            )
            .with_hint("Write `r\"\"\"...\"\"\"` for a raw text with quotes in it."),
        );
        return;
    }
}

/// The end of a one-line raw string: after its closing quote, or at the line break that
/// leaves it unclosed. Nothing inside is an escape.
pub(crate) fn raw_end(text: &str, content: usize, end: usize) -> (usize, bool) {
    match text[content..end].find(['"', '\n', '\r']) {
        Some(offset) if text.as_bytes()[content + offset] == b'"' => (content + offset + 1, true),
        Some(offset) => (content + offset, false),
        None => (end, false),
    }
}

/// The end of a raw block: after its first closing `"""`. Nothing inside is an escape.
pub(crate) fn raw_block_end(text: &str, content: usize, end: usize) -> (usize, bool) {
    match text[content..end].find("\"\"\"") {
        Some(offset) => (content + offset + 3, true),
        None => (end, false),
    }
}

/// The end of any string token that starts at `i`, for an interpolation that holds one.
fn literal_end(text: &str, i: usize, end: usize, depth: usize) -> Option<usize> {
    let (formatted, raw, block, open) = opening(&text[i..end])?;
    let content = i + open;
    let (next, closed) = if block && raw {
        raw_block_end(text, content, end)
    } else if block {
        block_end(text, content, end, formatted, depth)
    } else if raw {
        raw_end(text, content, end)
    } else {
        string_end(text, i + usize::from(formatted), end, formatted, depth)
    };
    closed.then_some(next)
}

pub(crate) fn interpolation_end(
    text: &str,
    start: usize,
    end: usize,
    depth: usize,
) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut braces = 0;
    let mut i = start;
    while i < end {
        match bytes[i] {
            b'"' => {
                i = literal_end(text, i, end, depth)?;
            }
            b'f' | b'r'
                if i + 1 < end
                    && bytes[i + 1] == b'"'
                    && (i == 0
                        || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_') =>
            {
                i = literal_end(text, i, end, depth)?;
            }
            b'/' if i + 1 < end && bytes[i + 1] == b'/' => {
                while i < end && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'{' => {
                braces += 1;
                i += 1;
            }
            b'}' if braces == 0 => return Some(i),
            b'}' => {
                braces -= 1;
                i += 1;
            }
            _ => i += text[i..end].chars().next().unwrap().len_utf8(),
        }
    }
    None
}
