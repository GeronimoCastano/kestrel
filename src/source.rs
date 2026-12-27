use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn range(self) -> Range<usize> {
        self.start..self.end
    }
}

/// A source file's name. Every declaration identity carries one, and the checker copies those
/// identities constantly, so the copies share the text.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileName(std::sync::Arc<str>);

impl FileName {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl std::ops::Deref for FileName {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for FileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::fmt::Display for FileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.0)
    }
}
impl From<String> for FileName {
    fn from(name: String) -> Self {
        Self(name.into())
    }
}
impl From<&str> for FileName {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}
impl PartialEq<str> for FileName {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}
impl PartialEq<&str> for FileName {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl PartialEq<String> for FileName {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}
impl AsRef<std::ffi::OsStr> for FileName {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.as_str().as_ref()
    }
}
impl AsRef<std::path::Path> for FileName {
    fn as_ref(&self) -> &std::path::Path {
        self.as_str().as_ref()
    }
}

#[derive(Clone, Debug)]
pub struct SourceFile {
    pub name: FileName,
    /// The folder of the file an editor buffer stands for; the buffer itself is named `-`.
    pub(crate) buffer_folder: Option<std::path::PathBuf>,
    pub text: String,
    line_starts: Vec<usize>,
    /// Set when an earlier run checked these proofs, with the same imports. It
    /// holds where the theorems start whose assumptions presuppose something.
    pub(crate) proved: std::sync::OnceLock<Vec<usize>>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut line_starts = vec![0];
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' {
                i += 1;
                if bytes.get(i) == Some(&b'\n') {
                    i += 1;
                }
                line_starts.push(i);
            } else if bytes[i] == b'\n' {
                i += 1;
                line_starts.push(i);
            } else {
                i += 1;
            }
        }
        Self {
            name: name.into().into(),
            buffer_folder: None,
            text,
            line_starts,
            proved: Default::default(),
        }
    }

    /// The folder this file sits in, which `package` visibility compares.
    pub(crate) fn folder(&self) -> Option<&std::path::Path> {
        match &self.buffer_folder {
            Some(folder) => Some(folder),
            None => std::path::Path::new(&self.name).parent(),
        }
    }

    /// Whether a span holds the operator that calls `flatMap`.
    pub fn is_bind(&self, span: Span) -> bool {
        matches!(&self.text[span.range()], "≫" | "\\bind")
    }

    /// The text of a span. The operator `≫` reads as the method that it calls.
    pub fn slice(&self, span: Span) -> &str {
        if self.is_bind(span) {
            return "flatMap";
        }
        &self.text[span.range()]
    }

    /// One-based line and character column; spans themselves use UTF-8 bytes.
    pub fn position(&self, offset: usize) -> (usize, usize) {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        let line = self.line_starts.partition_point(|start| *start <= offset) - 1;
        let column = self.text[self.line_starts[line]..offset].chars().count();
        (line + 1, column + 1)
    }

    /// The byte offset of a one-based line and character column. A column past
    /// the end of its line stops at the line break.
    pub fn offset(&self, line: usize, column: usize) -> usize {
        let Some(&start) = self.line_starts.get(line.saturating_sub(1)) else {
            return self.text.len();
        };
        let mut offset = start;
        for ch in self.text[start..].chars().take(column.saturating_sub(1)) {
            if ch == '\n' || ch == '\r' {
                break;
            }
            offset += ch.len_utf8();
        }
        offset.min(self.text.len())
    }

    pub fn line(&self, line: usize) -> &str {
        let Some(&start) = self.line_starts.get(line.saturating_sub(1)) else {
            return "";
        };
        let end = self
            .line_starts
            .get(line)
            .copied()
            .unwrap_or(self.text.len());
        self.text[start..end].trim_end_matches(['\r', '\n'])
    }
}
