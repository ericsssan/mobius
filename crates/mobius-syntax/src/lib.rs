//! Mobius compiler: `mobius-syntax`.
//!
//! A logos lexer and a lossless rowan parser for the grammar in spec §1–§2.
//! Parsing never fails: syntax errors become diagnostics with stable codes
//! (spec §20) and `ERROR` nodes, and the tree always reproduces the source
//! text exactly.

mod grammar;
mod lexer;
mod parser;
mod syntax_kind;

pub use lexer::{Token, lex};
use mobius_diagnostics::Diagnostic;
pub use syntax_kind::{MobiusLanguage, SyntaxKind};

/// Name of this compiler component.
pub const COMPONENT: &str = "syntax";

pub type SyntaxNode = rowan::SyntaxNode<MobiusLanguage>;
pub type SyntaxToken = rowan::SyntaxToken<MobiusLanguage>;
pub type SyntaxElement = rowan::SyntaxElement<MobiusLanguage>;

/// The result of parsing one file.
#[derive(Clone)]
pub struct Parse {
    green: rowan::GreenNode,
    /// Lexical and syntax diagnostics, sorted by position.
    pub diagnostics: Vec<Diagnostic>,
    /// Errors found beyond the storage cap ([`mobius_diagnostics::MAX_STORED`]).
    pub dropped: usize,
}

impl Parse {
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// An indented dump of the tree, for tests and debugging.
    pub fn debug_tree(&self) -> String {
        let mut out = String::new();
        dump(&self.syntax(), 0, &mut out);
        out
    }
}

fn dump(node: &SyntaxNode, depth: usize, out: &mut String) {
    use std::fmt::Write;
    let _ = writeln!(
        out,
        "{:indent$}{:?}@{:?}",
        "",
        node.kind(),
        node.text_range(),
        indent = depth * 2
    );
    for child in node.children_with_tokens() {
        match child {
            rowan::NodeOrToken::Node(n) => dump(&n, depth + 1, out),
            rowan::NodeOrToken::Token(t) => {
                let _ = writeln!(
                    out,
                    "{:indent$}{:?}@{:?} {:?}",
                    "",
                    t.kind(),
                    t.text_range(),
                    t.text(),
                    indent = (depth + 1) * 2
                );
            }
        }
    }
}

/// Parse one source file.
pub fn parse(src: &str) -> Parse {
    let (tokens, lex_diags) = lex(src);
    let mut p = parser::Parser::new(src, &tokens);
    grammar::source_file(&mut p);
    let (green, parse_diags) = p.finish(&tokens);
    let dropped = lex_diags.dropped + parse_diags.dropped;
    let mut diagnostics = lex_diags.kept;
    diagnostics.extend(parse_diags.kept);
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    Parse {
        green,
        diagnostics,
        dropped,
    }
}

#[cfg(test)]
mod tests;
