//! The lexer: logos for ordinary tokens, plus hand-written scanning for the
//! context-dependent parts of spec §1.5 (string templates with nested braces,
//! raw strings, character literals, tuple indices after `.`, and `&mut`).

use logos::Logos;
use mobius_diagnostics::{Diagnostic, DiagnosticBag, clip};

use crate::SyntaxKind::{self, *};

#[derive(Logos, Clone, Copy, Debug, PartialEq, Eq)]
enum Raw {
    #[regex(r"[ \t\u{FEFF}]+")]
    Whitespace,
    /// `\n`, `\r\n`, or a lone `\r`.
    #[token("\n")]
    #[token("\r\n")]
    #[token("\r")]
    Newline,
    #[regex(r"//[^\n]*", allow_greedy = true)]
    Comment,
    #[regex(r"///[^\n]*", allow_greedy = true)]
    DocComment,

    #[regex(r"[0-9][0-9_]*")]
    #[regex(r"0x[0-9a-fA-F_]*")]
    #[regex(r"0o[0-7_]*")]
    #[regex(r"0b[01_]*")]
    Int,
    #[regex(r"[0-9][0-9_]*\.[0-9][0-9_]*([eE][+-]?[0-9][0-9_]*)?")]
    #[regex(r"[0-9][0-9_]*[eE][+-]?[0-9][0-9_]*")]
    Float,

    #[regex(r"[\p{XID_Start}_][\p{XID_Continue}]*")]
    Ident,
    #[token("_", priority = 10)]
    Underscore,

    #[token("+")]
    Plus,
    #[token("-")]
    Minus,
    #[token("*")]
    Star,
    #[token("/")]
    Slash,
    #[token("%")]
    Percent,
    #[token("+%")]
    PlusPercent,
    #[token("-%")]
    MinusPercent,
    #[token("*%")]
    StarPercent,
    #[token("==")]
    Eq2,
    #[token("!=")]
    Neq,
    #[token("<")]
    Lt,
    #[token("<=")]
    LtEq,
    #[token(">")]
    Gt,
    #[token(">=")]
    GtEq,
    #[token("&&")]
    Amp2,
    #[token("||")]
    Pipe2,
    #[token("!")]
    Bang,
    #[token("&")]
    Amp,
    #[token("|")]
    Pipe,
    #[token("^")]
    Caret,
    #[token("~")]
    Tilde,
    #[token("<<")]
    Shl,
    #[token("=")]
    Eq,
    #[token("+=")]
    PlusEq,
    #[token("-=")]
    MinusEq,
    #[token("*=")]
    StarEq,
    #[token("/=")]
    SlashEq,
    #[token("%=")]
    PercentEq,
    #[token(".")]
    Dot,
    #[token("?.")]
    QDot,
    #[token("??")]
    Qq,
    #[token("|>")]
    PipeGt,
    #[token("?")]
    Question,
    #[token("=>")]
    FatArrow,
    #[token("..")]
    Dot2,
    #[token("..=")]
    Dot2Eq,
    #[token("...")]
    Dot3,
    #[token(":")]
    Colon,
    #[token(",")]
    Comma,
    #[token("(")]
    LParen,
    #[token(")")]
    RParen,
    #[token("[")]
    LBrack,
    #[token("]")]
    RBrack,
    #[token("{")]
    LBrace,
    #[token("}")]
    RBrace,
    #[token("@")]
    At,
    #[token(";")]
    Semicolon,
    #[token("->")]
    ThinArrow,
    #[token("::")]
    Colon2,
}

fn convert(raw: Raw) -> SyntaxKind {
    match raw {
        Raw::Whitespace => WHITESPACE,
        Raw::Newline => NEWLINE,
        Raw::Comment => COMMENT,
        Raw::DocComment => DOC_COMMENT,
        Raw::Int => INT,
        Raw::Float => FLOAT,
        Raw::Ident => IDENT,
        Raw::Underscore => UNDERSCORE,
        Raw::Plus => PLUS,
        Raw::Minus => MINUS,
        Raw::Star => STAR,
        Raw::Slash => SLASH,
        Raw::Percent => PERCENT,
        Raw::PlusPercent => PLUS_PERCENT,
        Raw::MinusPercent => MINUS_PERCENT,
        Raw::StarPercent => STAR_PERCENT,
        Raw::Eq2 => EQ2,
        Raw::Neq => NEQ,
        Raw::Lt => LT,
        Raw::LtEq => LTEQ,
        Raw::Gt => GT,
        Raw::GtEq => GTEQ,
        Raw::Amp2 => AMP2,
        Raw::Pipe2 => PIPE2,
        Raw::Bang => BANG,
        Raw::Amp => AMP,
        Raw::Pipe => PIPE,
        Raw::Caret => CARET,
        Raw::Tilde => TILDE,
        Raw::Shl => SHL,
        Raw::Eq => EQ,
        Raw::PlusEq => PLUS_EQ,
        Raw::MinusEq => MINUS_EQ,
        Raw::StarEq => STAR_EQ,
        Raw::SlashEq => SLASH_EQ,
        Raw::PercentEq => PERCENT_EQ,
        Raw::Dot => DOT,
        Raw::QDot => QDOT,
        Raw::Qq => QQ,
        Raw::PipeGt => PIPE_GT,
        Raw::Question => QUESTION,
        Raw::FatArrow => FAT_ARROW,
        Raw::Dot2 => DOT2,
        Raw::Dot2Eq => DOT2EQ,
        Raw::Dot3 => DOT3,
        Raw::Colon => COLON,
        Raw::Comma => COMMA,
        Raw::LParen => L_PAREN,
        Raw::RParen => R_PAREN,
        Raw::LBrack => L_BRACK,
        Raw::RBrack => R_BRACK,
        Raw::LBrace => L_BRACE,
        Raw::RBrace => R_BRACE,
        Raw::At => AT,
        Raw::Semicolon => SEMICOLON,
        Raw::ThinArrow => THIN_ARROW,
        Raw::Colon2 => COLON2,
    }
}

/// One lexed token: kind and byte length. Tokens cover the source exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub len: u32,
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

enum StrEnd {
    Quote,
    Interp,
    Unterminated,
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    diags: DiagnosticBag,
    /// Brace depth inside each open template interpolation.
    templates: Vec<u32>,
    last_significant: Option<SyntaxKind>,
}

impl<'a> Lexer<'a> {
    fn push(&mut self, kind: SyntaxKind, len: usize) {
        self.tokens.push(Token {
            kind,
            len: len as u32,
        });
        if !kind.is_trivia() {
            self.last_significant = Some(kind);
        }
        self.pos += len;
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    /// Scan string content from `start` (just after `"` or `}`), validating escapes.
    fn scan_string_body(&mut self, start: usize) -> (usize, StrEnd) {
        let bytes = self.src.as_bytes();
        let mut i = start;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => return (i + 1, StrEnd::Quote),
                b'\n' => return (i, StrEnd::Unterminated),
                b'$' if bytes.get(i + 1) == Some(&b'{') => return (i + 2, StrEnd::Interp),
                b'\\' => i = self.scan_escape(i),
                _ => i += 1,
            }
        }
        (i, StrEnd::Unterminated)
    }

    /// Validate the escape at `i` (a backslash); return the index after it.
    fn scan_escape(&mut self, i: usize) -> usize {
        let src = self.src;
        let Some(c) = src[i + 1..].chars().next() else {
            return i + 1;
        };
        match c {
            'n' | 't' | 'r' | '0' | '\\' | '"' | '\'' | '$' => i + 2,
            'u' if src[i + 2..].starts_with('{') => {
                let body_start = i + 3;
                let close = src[body_start..]
                    .find(|c: char| !c.is_ascii_hexdigit())
                    .map(|n| body_start + n);
                match close {
                    Some(end) if src.as_bytes()[end] == b'}' => {
                        let hex = &src[body_start..end];
                        let ok = !hex.is_empty()
                            && hex.len() <= 6
                            && u32::from_str_radix(hex, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .is_some();
                        if !ok {
                            self.diags.push(Diagnostic::error(
                                "E0103",
                                format!("invalid unicode escape `\\u{{{}}}`", clip(hex)),
                                i..end + 1,
                            ).with_note("`\\u{...}` takes 1 to 6 hex digits naming a Unicode scalar value"));
                        }
                        end + 1
                    }
                    _ => {
                        let end = close.unwrap_or(src.len());
                        self.diags.push(
                            Diagnostic::error("E0103", "unterminated unicode escape", i..end)
                                .with_note("write `\\u{` hex digits `}`"),
                        );
                        end
                    }
                }
            }
            '\n' => {
                self.diags.push(Diagnostic::error(
                    "E0103",
                    "invalid escape `\\` at end of line",
                    i..i + 1,
                ));
                i + 1
            }
            c => {
                let end = i + 1 + c.len_utf8();
                self.diags.push(
                    Diagnostic::error("E0103", format!("invalid escape `\\{c}`"), i..end)
                        .with_note("valid escapes: \\n \\t \\r \\0 \\\\ \\\" \\' \\$ \\u{...}"),
                );
                end
            }
        }
    }

    /// A string part starting at `self.pos`; `skip` is the opening delimiter length.
    fn string_part(&mut self, skip: usize, from_template: bool) {
        let start = self.pos;
        let (end, how) = self.scan_string_body(start + skip);
        let kind = match (how, from_template) {
            (StrEnd::Quote, false) => STRING,
            (StrEnd::Quote, true) => {
                self.templates.pop();
                TEMPLATE_END
            }
            (StrEnd::Interp, false) => {
                self.templates.push(0);
                TEMPLATE_START
            }
            (StrEnd::Interp, true) => TEMPLATE_MID,
            (StrEnd::Unterminated, t) => {
                self.diags.push(
                    Diagnostic::error("E0102", "unterminated string literal", start..end)
                        .with_note("a string literal ends on the line it starts; use `\"\"\"` for a multi-line raw string"),
                );
                if t {
                    self.templates.pop();
                    TEMPLATE_END
                } else {
                    STRING
                }
            }
        };
        self.push(kind, end - start);
    }

    fn raw_string(&mut self) {
        let start = self.pos;
        let len = match self.src[start + 3..].find("\"\"\"") {
            Some(n) => n + 6,
            None => {
                self.diags.push(Diagnostic::error(
                    "E0102",
                    "unterminated raw string literal",
                    start..start + 3,
                ));
                self.src.len() - start
            }
        };
        self.push(RAW_STRING, len);
    }

    fn char_lit(&mut self) {
        let start = self.pos;
        let bytes = self.src.as_bytes();
        let mut i = start + 1;
        let mut count = 0;
        loop {
            match bytes.get(i) {
                None | Some(b'\n') => {
                    self.diags.push(Diagnostic::error(
                        "E0102",
                        "unterminated character literal",
                        start..i,
                    ));
                    break;
                }
                Some(b'\'') => {
                    i += 1;
                    if count != 1 {
                        let msg = if count == 0 {
                            "empty character literal"
                        } else {
                            "character literal holds more than one character"
                        };
                        self.diags.push(
                            Diagnostic::error("E0104", msg, start..i)
                                .with_note("use a string literal `\"...\"` for text"),
                        );
                    }
                    break;
                }
                Some(b'\\') => {
                    i = self.scan_escape(i);
                    count += 1;
                }
                Some(_) => {
                    i += self.src[i..].chars().next().map_or(1, char::len_utf8);
                    count += 1;
                }
            }
        }
        self.push(CHAR, i - start);
    }

    fn check_number(&mut self, kind: SyntaxKind, start: usize, mut end: usize) -> usize {
        // Letters glued to a number make it malformed (`0b102`, `12px`, `1u8`).
        let tail: usize = self.src[end..]
            .chars()
            .take_while(|&c| is_ident_continue(c))
            .map(char::len_utf8)
            .sum();
        let text = &self.src[start..end];
        if tail > 0 {
            end += tail;
            self.diags.push(
                Diagnostic::error(
                    "E0105",
                    format!("malformed number literal `{}`", clip(&self.src[start..end])),
                    start..end,
                )
                .with_note(
                    "literals have no suffix; the type comes from context (`let x: u8 = 1`)",
                ),
            );
            return end;
        }
        if kind == INT {
            let (radix, digits) = match text.get(..2) {
                Some("0x") => (16, &text[2..]),
                Some("0o") => (8, &text[2..]),
                Some("0b") => (2, &text[2..]),
                _ => (10, text),
            };
            let digits: String = digits.chars().filter(|&c| c != '_').collect();
            if digits.is_empty() {
                self.diags.push(Diagnostic::error(
                    "E0105",
                    format!("`{}` has no digits", clip(text)),
                    start..end,
                ));
            } else if u128::from_str_radix(&digits, radix).is_err() {
                self.diags.push(
                    Diagnostic::error(
                        "E0101",
                        format!(
                            "integer literal `{}` does not fit any integer type",
                            clip(text)
                        ),
                        start..end,
                    )
                    .with_note("the largest integer type is u128"),
                );
            }
        }
        end
    }

    fn run(&mut self) {
        while self.pos < self.src.len() {
            let rest = self.rest();
            let first = rest.as_bytes()[0];
            // Tuple index after `.`/`?.`: `t.0.1` is `t` `.0` `.1`.
            if first.is_ascii_digit() && matches!(self.last_significant, Some(DOT | QDOT)) {
                let n = rest.bytes().take_while(u8::is_ascii_digit).count();
                self.push(INT, n);
                continue;
            }
            match first {
                b'"' if rest.starts_with("\"\"\"") => {
                    self.raw_string();
                    continue;
                }
                b'"' => {
                    self.string_part(1, false);
                    continue;
                }
                b'\'' => {
                    self.char_lit();
                    continue;
                }
                b'{' if !self.templates.is_empty() => {
                    *self.templates.last_mut().unwrap() += 1;
                    self.push(L_BRACE, 1);
                    continue;
                }
                b'}' if !self.templates.is_empty() => {
                    let depth = self.templates.last_mut().unwrap();
                    if *depth == 0 {
                        self.string_part(1, true);
                    } else {
                        *depth -= 1;
                        self.push(R_BRACE, 1);
                    }
                    continue;
                }
                b'&' if rest.starts_with("&mut")
                    && !rest[4..].chars().next().is_some_and(is_ident_continue) =>
                {
                    self.push(AMP_MUT, 4);
                    continue;
                }
                _ => {}
            }
            let mut lex = Raw::lexer(rest);
            let start = self.pos;
            match lex.next() {
                Some(Ok(raw)) => {
                    let mut kind = convert(raw);
                    let mut end = start + lex.span().end;
                    if kind == IDENT {
                        kind = SyntaxKind::from_keyword(&self.src[start..end]).unwrap_or(IDENT);
                    } else if kind == INT || kind == FLOAT {
                        end = self.check_number(kind, start, end);
                    }
                    self.push(kind, end - start);
                }
                Some(Err(())) | None => {
                    let c = rest.chars().next().unwrap();
                    let len = c.len_utf8().max(lex.span().end.min(c.len_utf8()));
                    self.diags.push(Diagnostic::error(
                        "E0012",
                        format!(
                            "invalid character `{}` (U+{:04X})",
                            c.escape_debug(),
                            c as u32
                        ),
                        start..start + len,
                    ));
                    self.push(ERROR_TOKEN, len);
                }
            }
        }
    }
}

/// Lex `src` into tokens that cover it exactly, plus lexical diagnostics.
pub fn lex(src: &str) -> (Vec<Token>, DiagnosticBag) {
    let mut lx = Lexer {
        src,
        pos: 0,
        tokens: Vec::new(),
        diags: DiagnosticBag::default(),
        templates: Vec::new(),
        last_significant: None,
    };
    lx.run();
    (lx.tokens, lx.diags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(SyntaxKind, String)> {
        let (toks, _) = lex(src);
        let mut pos = 0;
        toks.iter()
            .filter_map(|t| {
                let text = &src[pos..pos + t.len as usize];
                pos += t.len as usize;
                (!t.kind.is_trivia()).then(|| (t.kind, text.to_string()))
            })
            .collect()
    }

    fn ks(src: &str) -> Vec<SyntaxKind> {
        kinds(src).into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn floats_and_members() {
        assert_eq!(ks("1.seconds"), [INT, DOT, IDENT]);
        assert_eq!(ks("1.5"), [FLOAT]);
        assert_eq!(ks("t.0.1"), [IDENT, DOT, INT, DOT, INT]);
        assert_eq!(ks("0..10"), [INT, DOT2, INT]);
        assert_eq!(ks("1e-9 2.5E3"), [FLOAT, FLOAT]);
    }

    #[test]
    fn operators_longest_match() {
        assert_eq!(ks("x!=y"), [IDENT, NEQ, IDENT]);
        assert_eq!(ks("a ..= b ... c"), [IDENT, DOT2EQ, IDENT, DOT3, IDENT]);
        assert_eq!(ks("&mut x &mutex"), [AMP_MUT, IDENT, AMP, IDENT]);
        // `??` and `?.` are not Mobius syntax; they are lexed so the parser
        // can report E0014 and recover.
        assert_eq!(
            ks("x |> f() ?? y?.z"),
            [
                IDENT, PIPE_GT, IDENT, L_PAREN, R_PAREN, QQ, IDENT, QDOT, IDENT
            ]
        );
        assert_eq!(ks("a >> b"), [IDENT, GT, GT, IDENT]);
    }

    #[test]
    fn keywords_and_idents() {
        assert_eq!(
            ks("fn Self self _ _x é"),
            [FN_KW, SELF_TYPE_KW, SELF_KW, UNDERSCORE, IDENT, IDENT]
        );
    }

    #[test]
    fn templates_nest() {
        let k = kinds(r#""a ${email ?? "none"} b ${ {x}.y:?} c""#);
        let got: Vec<SyntaxKind> = k.iter().map(|x| x.0).collect();
        assert_eq!(
            got,
            [
                TEMPLATE_START,
                IDENT,
                QQ,
                STRING,
                TEMPLATE_MID,
                L_BRACE,
                IDENT,
                R_BRACE,
                DOT,
                IDENT,
                COLON,
                QUESTION,
                TEMPLATE_END
            ]
        );
        assert_eq!(k[0].1, "\"a ${");
        assert_eq!(k[4].1, "} b ${");
        assert_eq!(k[12].1, "} c\"");
    }

    #[test]
    fn literal_errors() {
        let codes = |s: &str| lex(s).1.kept.iter().map(|d| d.code).collect::<Vec<_>>();
        assert_eq!(codes(r#""abc"#), ["E0102"]);
        assert_eq!(codes(r#""a\qb""#), ["E0103"]);
        assert_eq!(codes(r#""\u{110000}""#), ["E0103"]);
        assert_eq!(codes("''"), ["E0104"]);
        assert_eq!(codes("'ab'"), ["E0104"]);
        assert_eq!(codes("'\\n'"), Vec::<&str>::new());
        assert_eq!(codes("0x"), ["E0105"]);
        assert_eq!(codes("12px"), ["E0105"]);
        assert_eq!(codes("340282366920938463463374607431768211456"), ["E0101"]);
        assert_eq!(
            codes("340282366920938463463374607431768211455"),
            Vec::<&str>::new()
        );
        assert_eq!(codes("#"), ["E0012"]);
    }

    #[test]
    fn lossless() {
        let src = "fn f() {\n  \"x${y}\" // c\n}\n\u{1F600}";
        let (toks, _) = lex(src);
        assert_eq!(
            toks.iter().map(|t| t.len as usize).sum::<usize>(),
            src.len()
        );
    }
}
