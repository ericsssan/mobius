//! Event-based parser infrastructure. The grammar (in `grammar.rs`) emits
//! start/token/finish events over the significant tokens; `build_tree` turns
//! them into a lossless rowan tree by re-inserting trivia.

use mobius_diagnostics::{Diagnostic, DiagnosticBag, Edit, Span};
use rowan::{GreenNode, GreenNodeBuilder};

use crate::SyntaxKind::{self, *};
use crate::lexer::Token;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tok {
    pub kind: SyntaxKind,
    pub start: usize,
    pub end: usize,
    /// A newline appears between the previous significant token and this one.
    pub nl_before: bool,
}

enum Event {
    Start {
        kind: SyntaxKind,
        forward_parent: Option<usize>,
    },
    /// `n` significant tokens glued into one tree token of `kind`.
    Token {
        kind: SyntaxKind,
        n: u8,
    },
    Finish,
    Tombstone,
}

pub(crate) struct Parser<'s> {
    pub src: &'s str,
    toks: Vec<Tok>,
    pos: usize,
    events: Vec<Event>,
    pub diags: DiagnosticBag,
    /// Newline sensitivity per open delimiter: `true` inside `{ }` and at top level.
    nl_stack: Vec<bool>,
    /// In an `if`/`while`/`for`/`match` head: `path {` is not a struct literal.
    pub no_struct: bool,
    /// Current nesting depth of guarded grammar functions.
    pub depth: u32,
    pub too_deep_reported: bool,
    fuel: u32,
}

/// Lookahead calls allowed without consuming a token before the parser
/// assumes it is stuck (a bug) and panics instead of looping forever.
const FUEL: u32 = 1 << 16;

pub(crate) struct Marker {
    pos: usize,
    armed: bool,
}

impl Drop for Marker {
    fn drop(&mut self) {
        if self.armed && !std::thread::panicking() {
            panic!("marker must be completed or abandoned");
        }
    }
}

impl Marker {
    pub fn complete(mut self, p: &mut Parser, kind: SyntaxKind) -> CompletedMarker {
        self.armed = false;
        match &mut p.events[self.pos] {
            Event::Start { kind: k, .. } => *k = kind,
            _ => unreachable!(),
        }
        p.events.push(Event::Finish);
        CompletedMarker {
            pos: self.pos,
            kind,
        }
    }

    pub fn abandon(mut self, p: &mut Parser) {
        self.armed = false;
        if self.pos == p.events.len() - 1 {
            p.events.pop();
        } else {
            p.events[self.pos] = Event::Tombstone;
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct CompletedMarker {
    pos: usize,
    pub kind: SyntaxKind,
}

impl CompletedMarker {
    /// Start a new node that wraps this one.
    pub fn precede(self, p: &mut Parser) -> Marker {
        let m = p.start();
        match &mut p.events[self.pos] {
            Event::Start { forward_parent, .. } => *forward_parent = Some(m.pos),
            _ => unreachable!(),
        }
        m
    }

    /// Take the node away right after it was completed: what it holds belongs
    /// to the node around it. `first` is the event its first token starts at.
    pub fn dissolve(self, p: &mut Parser, first: usize) {
        p.events.pop();
        let mut at = first;
        while at != self.pos {
            let Event::Start { forward_parent, .. } = &mut p.events[at] else {
                unreachable!()
            };
            let Some(next) = *forward_parent else {
                unreachable!()
            };
            if next == self.pos {
                *forward_parent = None;
            }
            at = next;
        }
        p.events[self.pos] = Event::Tombstone;
    }
}

impl<'s> Parser<'s> {
    pub fn new(src: &'s str, raw: &[Token]) -> Self {
        let mut toks = Vec::new();
        let mut pos = 0;
        let mut nl = true;
        for t in raw {
            let end = pos + t.len as usize;
            if t.kind == NEWLINE {
                nl = true;
            } else if !t.kind.is_trivia() {
                toks.push(Tok {
                    kind: t.kind,
                    start: pos,
                    end,
                    nl_before: nl,
                });
                nl = false;
            }
            pos = end;
        }
        toks.push(Tok {
            kind: EOF,
            start: src.len(),
            end: src.len(),
            nl_before: true,
        });
        Parser {
            src,
            toks,
            pos: 0,
            events: Vec::new(),
            diags: DiagnosticBag::default(),
            nl_stack: vec![true],
            no_struct: false,
            depth: 0,
            too_deep_reported: false,
            fuel: FUEL,
        }
    }

    /// The position of the next event.
    pub fn event(&self) -> usize {
        self.events.len()
    }

    fn tok(&self, n: usize) -> Tok {
        self.toks[(self.pos + n).min(self.toks.len() - 1)]
    }

    pub fn nth(&mut self, n: usize) -> SyntaxKind {
        if self.fuel == 0 {
            panic!("parser made no progress at offset {}", self.tok(0).start);
        }
        self.fuel -= 1;
        self.tok(n).kind
    }

    pub fn current(&mut self) -> SyntaxKind {
        self.nth(0)
    }

    pub fn at(&mut self, k: SyntaxKind) -> bool {
        self.current() == k
    }

    pub fn at_eof(&mut self) -> bool {
        self.at(EOF)
    }

    pub fn cur_span(&self) -> Span {
        let t = self.tok(0);
        t.start..t.end
    }

    pub fn nth_span(&self, n: usize) -> Span {
        let t = self.tok(n);
        t.start..t.end
    }

    pub fn nth_text(&self, n: usize) -> &'s str {
        let t = self.tok(n);
        &self.src[t.start..t.end]
    }

    /// End offset of the last consumed significant token.
    pub fn prev_end(&self) -> usize {
        if self.pos == 0 {
            0
        } else {
            self.toks[self.pos - 1].end
        }
    }

    pub fn prev_kind(&self) -> Option<SyntaxKind> {
        self.pos.checked_sub(1).map(|i| self.toks[i].kind)
    }

    /// Whether token `n` ahead is glued to the token before it (no trivia).
    pub fn nth_adjacent(&self, n: usize) -> bool {
        let i = self.pos + n;
        i > 0 && i < self.toks.len() && self.toks[i - 1].end == self.toks[i].start
    }

    /// Absolute token index of the current token, for lookahead scans.
    pub fn index(&self) -> usize {
        self.pos
    }

    pub fn kind_at(&self, i: usize) -> SyntaxKind {
        self.toks[i.min(self.toks.len() - 1)].kind
    }

    pub fn tok_at(&self, i: usize) -> Tok {
        self.toks[i.min(self.toks.len() - 1)]
    }

    /// A newline separates the current token from the previous one, and
    /// newlines matter here (not inside `( )` or `[ ]`).
    pub fn at_nl(&self) -> bool {
        self.tok(0).nl_before && *self.nl_stack.last().unwrap()
    }

    pub fn raw_nl_before(&self) -> bool {
        self.tok(0).nl_before
    }

    pub fn push_nl(&mut self, sensitive: bool) {
        self.nl_stack.push(sensitive);
    }

    pub fn pop_nl(&mut self) {
        self.nl_stack.pop();
    }

    pub fn start(&mut self) -> Marker {
        let pos = self.events.len();
        self.events.push(Event::Start {
            kind: ERROR,
            forward_parent: None,
        });
        Marker { pos, armed: true }
    }

    pub fn bump_any(&mut self) {
        let k = self.tok(0).kind;
        if k == EOF {
            return;
        }
        self.bump_n(k, 1);
    }

    pub fn bump(&mut self, k: SyntaxKind) {
        assert!(self.at(k), "bump {k:?} at {:?}", self.tok(0).kind);
        self.bump_any();
    }

    /// Consume `n` significant tokens as one tree token of `kind`.
    pub fn bump_n(&mut self, kind: SyntaxKind, n: u8) {
        self.fuel = FUEL;
        self.pos += n as usize;
        self.events.push(Event::Token { kind, n });
    }

    pub fn eat(&mut self, k: SyntaxKind) -> bool {
        if self.at(k) {
            self.bump_any();
            true
        } else {
            false
        }
    }

    pub fn found(&mut self) -> String {
        if self.at_nl() && !self.at_eof() {
            return "end of line".into();
        }
        self.found_token()
    }

    /// The current token, ignoring line position.
    pub fn found_token(&mut self) -> String {
        let k = self.current();
        match k {
            IDENT | INT | FLOAT => format!("`{}`", mobius_diagnostics::clip(self.nth_text(0))),
            _ => k.describe().to_string(),
        }
    }

    pub fn error_at(&mut self, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::error("E0001", msg, span));
    }

    /// E0001 "expected X, found Y" at the current token, without consuming it.
    pub fn error_expected(&mut self, what: &str) {
        // The lexer already reported invalid characters.
        if self.at(ERROR_TOKEN) {
            return;
        }
        let found = self.found();
        let span = if self.at_nl() || self.at_eof() {
            self.prev_end()..self.prev_end()
        } else {
            self.cur_span()
        };
        // One error per position keeps cascades down.
        if self
            .diags
            .last()
            .is_some_and(|d| d.span == span && d.code == "E0001")
        {
            return;
        }
        self.error_at(span, format!("expected {what}, found {found}"));
    }

    pub fn expect(&mut self, k: SyntaxKind) -> bool {
        if self.eat(k) {
            return true;
        }
        self.error_expected(k.describe());
        false
    }

    /// Expect a closing delimiter; at end of file, report E0011 at the opener.
    pub fn expect_closing(&mut self, k: SyntaxKind, open: Span) -> bool {
        if self.eat(k) {
            return true;
        }
        if self.at_eof() {
            let d = Diagnostic::error(
                "E0011",
                format!("unclosed `{}`", self.src[open.clone()].trim()),
                open.clone(),
            )
            .with_label(
                self.src.len()..self.src.len(),
                format!("expected {} before the end of the file", k.describe()),
            );
            self.diags.push(d);
        } else {
            self.error_expected(k.describe());
        }
        false
    }

    /// Wrap the current token in an ERROR node (consuming it) after reporting.
    pub fn err_and_bump(&mut self, what: &str) {
        self.error_expected(what);
        if !self.at_eof() {
            let m = self.start();
            self.bump_any();
            m.complete(self, ERROR);
        }
    }

    pub fn push_diag(&mut self, d: Diagnostic) {
        self.diags.push(d);
    }

    /// E0003 fix: move the operator at the current token to the end of the previous line.
    pub fn leading_operator_fix(&self, op: Span) -> Vec<Edit> {
        let op_text = &self.src[op.clone()];
        let after = self.tok(1).start.max(op.end);
        vec![
            Edit {
                span: self.prev_end()..self.prev_end(),
                replacement: format!(" {op_text}"),
            },
            Edit {
                span: op.start..after,
                replacement: String::new(),
            },
        ]
    }

    pub fn finish(self, raw: &[Token]) -> (GreenNode, DiagnosticBag) {
        (build_tree(self.src, raw, self.events), self.diags)
    }
}

fn build_tree(src: &str, raw: &[Token], mut events: Vec<Event>) -> GreenNode {
    let mut b = GreenNodeBuilder::new();
    let mut ri = 0; // raw token index
    let mut offset = 0;
    let mut depth = 0usize;
    let eat_trivia = |b: &mut GreenNodeBuilder, ri: &mut usize, offset: &mut usize| {
        while *ri < raw.len() && raw[*ri].kind.is_trivia() {
            let len = raw[*ri].len as usize;
            b.token(raw[*ri].kind.into(), &src[*offset..*offset + len]);
            *offset += len;
            *ri += 1;
        }
    };
    let mut parents = Vec::new();
    for i in 0..events.len() {
        match std::mem::replace(&mut events[i], Event::Tombstone) {
            Event::Start {
                kind,
                forward_parent,
            } => {
                parents.push(kind);
                let mut fp = forward_parent;
                while let Some(j) = fp {
                    match std::mem::replace(&mut events[j], Event::Tombstone) {
                        Event::Start {
                            kind,
                            forward_parent,
                        } => {
                            parents.push(kind);
                            fp = forward_parent;
                        }
                        _ => unreachable!(),
                    }
                }
                // Trivia before a node belongs to the parent, except at the root.
                if depth > 0 {
                    eat_trivia(&mut b, &mut ri, &mut offset);
                }
                for k in parents.drain(..).rev() {
                    b.start_node(k.into());
                    depth += 1;
                }
            }
            Event::Finish => {
                depth -= 1;
                if depth == 0 {
                    eat_trivia(&mut b, &mut ri, &mut offset);
                    // Any tokens the grammar never consumed (should not happen).
                    while ri < raw.len() {
                        let len = raw[ri].len as usize;
                        b.token(raw[ri].kind.into(), &src[offset..offset + len]);
                        offset += len;
                        ri += 1;
                    }
                }
                b.finish_node();
            }
            Event::Token { kind, n } => {
                eat_trivia(&mut b, &mut ri, &mut offset);
                let start = offset;
                for _ in 0..n {
                    eat_trivia_skip(raw, &mut ri, &mut offset);
                }
                b.token(kind.into(), &src[start..offset]);
            }
            Event::Tombstone => {}
        }
    }
    b.finish()
}

/// Advance over one significant raw token (used for glued tokens like `>>`).
fn eat_trivia_skip(raw: &[Token], ri: &mut usize, offset: &mut usize) {
    *offset += raw[*ri].len as usize;
    *ri += 1;
}
