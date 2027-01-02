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

/// An integer token with an optional leading minus. Parentheses may group
/// the whole literal or the operand of the minus.
pub fn integer_literal(node: &SyntaxNode) -> Option<(bool, SyntaxToken)> {
    use SyntaxKind as K;

    fn ungroup(mut node: SyntaxNode) -> Option<SyntaxNode> {
        while node.kind() == K::PAREN_EXPR {
            node = node.first_child()?;
        }
        Some(node)
    }

    let mut literal = ungroup(node.clone())?;
    let negative = literal.kind() == K::PREFIX_EXPR
        && literal
            .children_with_tokens()
            .find(|e| !e.kind().is_trivia())
            .is_some_and(|e| e.kind() == K::MINUS);
    if negative {
        literal = ungroup(literal.first_child()?)?;
    }
    if literal.kind() != K::LITERAL {
        return None;
    }
    let token = literal.first_token()?;
    (token.kind() == K::INT).then_some((negative, token))
}

/// The loop that a `break` or `continue` acts on. The value of `while`,
/// `while let` and `for` is evaluated in the loop around them. A lambda, a
/// `defer` body and an item have no loop around them.
pub fn jump_target(jump: &SyntaxNode) -> Option<SyntaxNode> {
    use SyntaxKind as K;

    let mut inner = jump.clone();
    loop {
        let node = inner.parent()?;
        match node.kind() {
            K::LOOP_EXPR => return Some(node),
            K::WHILE_EXPR | K::FOR_EXPR if node.last_child().as_ref() == Some(&inner) => {
                return Some(node);
            }
            K::LAMBDA
            | K::DEFER_STMT
            | K::FN_DECL
            | K::STRUCT_DECL
            | K::CONST_DECL
            | K::TEST_DECL => return None,
            _ => inner = node,
        }
    }
}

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

/// The text of a string literal piece, escapes decoded.
pub fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('u') => {
                let mut hex = String::new();
                if it.peek() == Some(&'{') {
                    it.next();
                    for h in it.by_ref() {
                        if h == '}' {
                            break;
                        }
                        hex.push(h);
                    }
                }
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// The name of a `test` declaration, escapes decoded (spec §17).
pub fn test_name(n: &SyntaxNode) -> String {
    if let Some(t) = n
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::STRING)
    {
        let text = t.text();
        return unescape(text.get(1..text.len().saturating_sub(1)).unwrap_or(""));
    }
    if let Some(t) = n
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::RAW_STRING)
    {
        let text = t.text().trim_start_matches('r');
        let hashes = text.len() - text.trim_start_matches('#').len();
        let inner = &text[hashes..text.len().saturating_sub(hashes)];
        return inner
            .strip_prefix('"')
            .and_then(|i| i.strip_suffix('"'))
            .unwrap_or(inner)
            .to_string();
    }
    String::new()
}
