//! Mobius compiler: `mobius-check`.
//!
//! M1 slices 1 and 2: a file is parsed (lexical and syntax diagnostics plus
//! the counts of spec §20.2); a file without syntax errors then gets name
//! resolution and type checking for functions, `let`/`var` and
//! ints/bools/strings (`typeck`), then move and borrow checking (`moves`,
//! spec §7.1–§7.6).

mod moves;
mod typeck;

use mobius_diagnostics::{Counts, Diagnostic};
use mobius_syntax::{SyntaxKind, SyntaxNode};

/// Name of this compiler component.
pub const COMPONENT: &str = "check";

pub struct CheckResult {
    pub diagnostics: Vec<Diagnostic>,
    pub counts: Counts,
    /// Errors found but not stored (see `mobius_diagnostics::MAX_STORED`).
    pub dropped: usize,
}

/// Check one source file.
pub fn check_source(src: &str) -> CheckResult {
    let parse = mobius_syntax::parse(src);
    let root = parse.syntax();
    let counts = count(&root);
    let mut diagnostics = parse.diagnostics;
    if diagnostics.is_empty() && parse.dropped == 0 {
        let (mut d, facts) = typeck::check(&root);
        d.extend(moves::check(&root, &facts));
        diagnostics = d;
        diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    }
    CheckResult {
        diagnostics,
        counts,
        dropped: parse.dropped,
    }
}

/// Panic sites (`!` unwraps and calls of `panic`, `todo`, `unimplemented`)
/// and `catch` sites.
fn count(root: &SyntaxNode) -> Counts {
    let mut c = Counts::default();
    for node in root.descendants() {
        match node.kind() {
            SyntaxKind::UNWRAP_EXPR => c.panic_sites += 1,
            SyntaxKind::CATCH_EXPR => c.catch_sites += 1,
            SyntaxKind::CALL_EXPR => {
                let callee = node.first_child();
                if let Some(callee) = callee.filter(|n| n.kind() == SyntaxKind::PATH_EXPR) {
                    let text = callee.text().to_string();
                    if matches!(text.trim(), "panic" | "todo" | "unimplemented") {
                        c.panic_sites += 1;
                    }
                }
            }
            _ => {}
        }
    }
    c
}

#[cfg(test)]
mod borrows_tests;
#[cfg(test)]
mod moves_tests;
#[cfg(test)]
mod typeck_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_sites() {
        let r = check_source(
            "fn parse(s: i32) !i32 = s\nfn load() !i32 = 1\nfn f(x: i32, s: i32) !i32 {\n    let a = load()!\n    let b = parse(s) catch 0\n    todo()\n    panic(\"no\")\n    a.b()!\n}\n",
        );
        assert!(r.diagnostics.is_empty());
        assert_eq!(
            r.counts,
            Counts {
                panic_sites: 4,
                catch_sites: 1,
                native_calls: 0
            }
        );
    }
}
