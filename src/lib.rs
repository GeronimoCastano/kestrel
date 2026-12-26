mod actions;
pub mod checker;
pub mod completions;
pub mod contracts;
pub mod core;
pub mod describe;
pub mod diagnostic;
pub mod doc;
pub mod doctor;
mod familiar;
pub use familiar::uncalled_main;
pub mod formatter;
pub mod game;
pub mod hot;
pub mod hover;
mod identifiers;
pub mod interop;
mod kernel;
pub mod lexer;
pub mod lsp;
pub mod modules;
pub mod native;
pub mod navigation;
mod numerical;
pub mod ownership;
mod package_lock;
pub mod parser;
pub mod paths;
mod probability;
pub mod proof;
pub mod proof_cache;
pub mod resolution;
pub mod resources;
pub mod scaffold;
pub mod search;
pub mod server;
pub mod session;
pub mod source;
pub mod strings;
pub mod syntax;
mod target;
pub use target::cross as cross_target;
pub use target::set_target;
pub mod testing;
pub mod types;

use diagnostic::Diagnostic;
use lexer::Token;
use source::SourceFile;
use syntax::Node;

#[derive(Debug)]
pub struct Parsed {
    pub source: SourceFile,
    pub tokens: Vec<Token>,
    pub root: Node,
    pub diagnostics: Vec<Diagnostic>,
    /// The branches of every item-level `when` that this host did not select.
    /// The checker still checks them.
    pub(crate) inactive_items: Vec<Vec<Node>>,
}

impl Parsed {
    pub fn is_ok(&self) -> bool {
        self.diagnostics.is_empty()
    }

    pub fn reconstructed_source(&self) -> String {
        self.tokens
            .iter()
            .map(|token| self.source.slice(token.span))
            .collect()
    }
}

pub fn parse_file(name: impl Into<String>, text: impl Into<String>) -> Parsed {
    parse(name, text, false)
}

pub fn parse_project(name: impl Into<String>, text: impl Into<String>) -> Parsed {
    parse(name, text, true)
}

/// One entry of a session. An entry that is `boundary` makes the session a boundary file,
/// and every later entry is parsed as part of it.
pub(crate) fn parse_session_entry(
    name: impl Into<String>,
    text: impl Into<String>,
    values: &std::collections::BTreeSet<String>,
    boundary: bool,
) -> Parsed {
    parse_with_values(name, text, false, values, boundary)
}

fn parse(name: impl Into<String>, text: impl Into<String>, project: bool) -> Parsed {
    parse_with_values(name, text, project, &Default::default(), false)
}

fn parse_with_values(
    name: impl Into<String>,
    text: impl Into<String>,
    project: bool,
    values: &std::collections::BTreeSet<String>,
    boundary: bool,
) -> Parsed {
    let source = SourceFile::new(name, text);
    let lexed = lexer::lex(&source.text);
    let (root, mut diagnostics) =
        parser::parse_tokens_with_values(&source.text, &lexed.tokens, project, values, boundary);
    diagnostics.splice(0..0, lexed.diagnostics);
    lexer::quotes_in_raw_strings(&source.text, &lexed.tokens, &mut diagnostics);
    let expanded = target::expand_items(root.children, &source);
    diagnostics.extend(expanded.diagnostics);
    Parsed {
        source,
        tokens: lexed.tokens,
        root: Node::new(root.kind, root.span, expanded.selected),
        diagnostics,
        inactive_items: expanded.inactive,
    }
}
