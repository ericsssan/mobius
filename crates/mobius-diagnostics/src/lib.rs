//! Mobius compiler: `mobius-diagnostics`.
//!
//! Diagnostics with stable codes (spec §20), rendered for humans with
//! ariadne or as the JSON object of spec §20.2.

use std::fmt::Write as _;
use std::ops::Range;

mod codes;
pub use codes::{CODES, CodeInfo, RETIRED, lookup};

/// Name of this compiler component.
pub const COMPONENT: &str = "diagnostics";

/// A byte range into one source file. `end` is exclusive.
pub type Span = Range<usize>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applicability {
    /// Safe to apply automatically.
    MachineApplicable,
    MaybeIncorrect,
    HasPlaceholders,
}

impl Applicability {
    pub fn as_str(self) -> &'static str {
        match self {
            Applicability::MachineApplicable => "machine-applicable",
            Applicability::MaybeIncorrect => "maybe-incorrect",
            Applicability::HasPlaceholders => "has-placeholders",
        }
    }
}

/// One text replacement. Edits within one fix never overlap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub span: Span,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub message: String,
    pub applicability: Applicability,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub span: Span,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Stable code such as `E0003`; always present in [`CODES`].
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    pub span: Span,
    pub labels: Vec<Label>,
    pub notes: Vec<String>,
    pub fixes: Vec<Fix>,
}

impl Diagnostic {
    /// An error with `code`. Panics in debug builds if `code` is not registered.
    pub fn error(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        debug_assert!(
            lookup(code).is_some(),
            "unregistered diagnostic code {code}"
        );
        Diagnostic {
            code,
            severity: Severity::Error,
            message: message.into(),
            span,
            labels: Vec::new(),
            notes: Vec::new(),
            fixes: Vec::new(),
        }
    }

    pub fn with_label(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
        });
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn with_fix(
        mut self,
        message: impl Into<String>,
        applicability: Applicability,
        edits: Vec<Edit>,
    ) -> Self {
        self.fixes.push(Fix {
            message: message.into(),
            applicability,
            edits,
        });
        self
    }
}

/// Apply every edit of `fix` to `src`.
pub fn apply_fix(src: &str, fix: &Fix) -> String {
    let mut edits: Vec<&Edit> = fix.edits.iter().collect();
    edits.sort_by_key(|e| (e.span.start, e.span.end));
    let mut out = String::with_capacity(src.len());
    let mut pos = 0;
    for e in edits {
        out.push_str(&src[pos..e.span.start]);
        out.push_str(&e.replacement);
        pos = e.span.end;
    }
    out.push_str(&src[pos..]);
    out
}

/// Maps byte offsets to 1-based line and column (column in Unicode scalar values).
pub struct LineIndex<'a> {
    src: &'a str,
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    pub fn new(src: &'a str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
        LineIndex { src, line_starts }
    }

    /// `(line, col)`, both 1-based.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.src.len());
        let line = self.line_starts.partition_point(|&s| s <= offset) - 1;
        let start = self.line_starts[line];
        let col = self.src[start..offset].chars().count();
        (line + 1, col + 1)
    }
}

/// Syntactic counts reported in `--json` output (spec §20.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub panic_sites: u32,
    pub catch_sites: u32,
    pub native_calls: u32,
}

/// Diagnostics for one file.
pub struct FileDiagnostics<'a> {
    pub path: &'a str,
    pub src: &'a str,
    pub diagnostics: &'a [Diagnostic],
}

fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn json_span(out: &mut String, idx: &LineIndex, span: &Span) {
    let (sl, sc) = idx.line_col(span.start);
    let (el, ec) = idx.line_col(span.end);
    let _ = write!(
        out,
        "{{\"start\":{{\"line\":{sl},\"col\":{sc},\"offset\":{}}},\"end\":{{\"line\":{el},\"col\":{ec},\"offset\":{}}}}}",
        span.start, span.end
    );
}

/// The `mobius check --json` object (spec §20.2), on one line.
pub fn to_json(files: &[FileDiagnostics], counts: Counts) -> String {
    let mut out = String::from("{\"version\":1,\"diagnostics\":[");
    let (mut errors, mut warnings) = (0, 0);
    let mut first = true;
    for f in files {
        let idx = LineIndex::new(f.src);
        for d in f.diagnostics {
            match d.severity {
                Severity::Error => errors += 1,
                Severity::Warning => warnings += 1,
                Severity::Note => {}
            }
            if !first {
                out.push(',');
            }
            first = false;
            out.push_str("{\"code\":");
            json_str(&mut out, d.code);
            out.push_str(",\"severity\":");
            json_str(&mut out, d.severity.as_str());
            out.push_str(",\"message\":");
            json_str(&mut out, &d.message);
            out.push_str(",\"file\":");
            json_str(&mut out, f.path);
            out.push_str(",\"span\":");
            json_span(&mut out, &idx, &d.span);
            out.push_str(",\"labels\":[");
            for (i, l) in d.labels.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"span\":");
                json_span(&mut out, &idx, &l.span);
                out.push_str(",\"message\":");
                json_str(&mut out, &l.message);
                out.push('}');
            }
            out.push_str("],\"notes\":[");
            for (i, n) in d.notes.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_str(&mut out, n);
            }
            out.push_str("],\"fixes\":[");
            for (i, fix) in d.fixes.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str("{\"message\":");
                json_str(&mut out, &fix.message);
                out.push_str(",\"applicability\":");
                json_str(&mut out, fix.applicability.as_str());
                out.push_str(",\"edits\":[");
                for (j, e) in fix.edits.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    out.push_str("{\"file\":");
                    json_str(&mut out, f.path);
                    out.push_str(",\"span\":");
                    json_span(&mut out, &idx, &e.span);
                    out.push_str(",\"replacement\":");
                    json_str(&mut out, &e.replacement);
                    out.push('}');
                }
                out.push_str("]}");
            }
            out.push_str("],\"explain\":");
            json_str(&mut out, &format!("mobius check --explain {}", d.code));
            out.push('}');
        }
    }
    let _ = write!(
        out,
        "],\"summary\":{{\"errors\":{errors},\"warnings\":{warnings}}},\"counts\":{{\"panicSites\":{},\"catchSites\":{},\"nativeCalls\":{}}}}}",
        counts.panic_sites, counts.catch_sites, counts.native_calls
    );
    out
}

/// The source line holding the first edit, after applying `fix`.
fn fixed_line(src: &str, fix: &Fix) -> Option<String> {
    let first = fix.edits.iter().map(|e| e.span.start).min()?;
    let fixed = apply_fix(src, fix);
    // Edits before `first` are none, so `first` is the same offset in `fixed`.
    let line_start = fixed[..first].rfind('\n').map_or(0, |i| i + 1);
    let line_end = fixed[first..].find('\n').map_or(fixed.len(), |i| first + i);
    Some(fixed[line_start..line_end].trim().to_string())
}

/// Characters that could drive or spoof a terminal: C0 and C1 controls
/// (except tab and newline), DEL, a carriage return not before a newline,
/// and bidirectional-text controls ("Trojan Source").
fn is_unsafe_char(c: char, next: Option<char>) -> bool {
    match c {
        '\t' | '\n' => false,
        '\r' => next != Some('\n'),
        '\u{200E}' | '\u{200F}' | '\u{061C}' => true,
        '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => true,
        c => c.is_control(),
    }
}

/// Replace unsafe characters with `?`s of the same UTF-8 length, so byte
/// offsets into the text stay valid.
pub fn sanitize_for_terminal(s: &str) -> std::borrow::Cow<'_, str> {
    let mut chars = s.chars().peekable();
    let mut out: Option<String> = None;
    let mut pos = 0;
    while let Some(c) = chars.next() {
        if is_unsafe_char(c, chars.peek().copied()) {
            let o = out.get_or_insert_with(|| s[..pos].to_string());
            o.extend(std::iter::repeat_n('?', c.len_utf8()));
        } else if let Some(o) = out.as_mut() {
            o.push(c);
        }
        pos += c.len_utf8();
    }
    match out {
        Some(o) => std::borrow::Cow::Owned(o),
        None => std::borrow::Cow::Borrowed(s),
    }
}

/// Render diagnostics for humans with ariadne. Source text, messages and
/// paths are passed through [`sanitize_for_terminal`] first.
pub fn render_human(file: &FileDiagnostics, color: bool) -> String {
    use ariadne::{Config, IndexType, Label as ALabel, Report, ReportKind, Source};
    let mut out = Vec::new();
    let src = sanitize_for_terminal(file.src);
    let path = sanitize_for_terminal(file.path);
    let path: &str = &path;
    let clean = |s: &str| sanitize_for_terminal(s).into_owned();
    let mut cache = (path, Source::from(&*src));
    for d in file.diagnostics {
        let kind = match d.severity {
            Severity::Error => ReportKind::Error,
            Severity::Warning => ReportKind::Warning,
            Severity::Note => ReportKind::Advice,
        };
        let mut b = Report::build(kind, (path, d.span.clone()))
            .with_config(
                Config::default()
                    .with_color(color)
                    .with_index_type(IndexType::Byte),
            )
            .with_code(d.code)
            .with_message(clean(&d.message))
            .with_label(
                ALabel::new((path, d.span.clone()))
                    .with_message(lookup(d.code).map_or("here", |c| c.title))
                    .with_order(-1),
            );
        for l in &d.labels {
            b = b.with_label(ALabel::new((path, l.span.clone())).with_message(clean(&l.message)));
        }
        for n in &d.notes {
            b = b.with_note(clean(n));
        }
        for fix in &d.fixes {
            b = b.with_help(clean(&match fixed_line(file.src, fix) {
                Some(line) if !line.is_empty() => format!("{}: `{line}`", fix.message),
                _ => fix.message.clone(),
            }));
        }
        let _ = b.finish().write(&mut cache, &mut out);
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_output_is_sanitized() {
        let src = "let s = \"\u{1b}[2J\u{202E}x\u{85}\"\r\n";
        assert_eq!(sanitize_for_terminal(src), "let s = \"?[2J???x??\"\r\n");
        assert_eq!(sanitize_for_terminal(src).len(), src.len());
        let diags = [Diagnostic::error("E0001", "bad \u{1b}]0;title\u{7}", 0..3)];
        let out = render_human(
            &FileDiagnostics {
                path: "a\u{1b}.mob",
                src,
                diagnostics: &diags,
            },
            false,
        );
        assert!(!out.contains('\u{1b}') && !out.contains('\u{7}') && !out.contains('\u{202E}'));
        let json = to_json(
            &[FileDiagnostics {
                path: "a.mob",
                src,
                diagnostics: &diags,
            }],
            Counts::default(),
        );
        assert!(json.contains("\\u001b") && !json.contains('\u{1b}'));
    }

    #[test]
    fn line_col_counts_scalars() {
        let idx = LineIndex::new("ab\nçd\n");
        assert_eq!(idx.line_col(0), (1, 1));
        assert_eq!(idx.line_col(3), (2, 1));
        assert_eq!(idx.line_col(5), (2, 2));
        assert_eq!(idx.line_col(7), (3, 1));
    }

    #[test]
    fn json_shape() {
        let src = "let x = 1;\n";
        let d = Diagnostic::error("E0006", "unexpected `;`", 9..10).with_fix(
            "remove the semicolon",
            Applicability::MachineApplicable,
            vec![Edit {
                span: 9..10,
                replacement: String::new(),
            }],
        );
        let diags = [d];
        let json = to_json(
            &[FileDiagnostics {
                path: "a\"b.mob",
                src,
                diagnostics: &diags,
            }],
            Counts::default(),
        );
        assert_eq!(
            json,
            "{\"version\":1,\"diagnostics\":[{\"code\":\"E0006\",\"severity\":\"error\",\"message\":\"unexpected `;`\",\"file\":\"a\\\"b.mob\",\"span\":{\"start\":{\"line\":1,\"col\":10,\"offset\":9},\"end\":{\"line\":1,\"col\":11,\"offset\":10}},\"labels\":[],\"notes\":[],\"fixes\":[{\"message\":\"remove the semicolon\",\"applicability\":\"machine-applicable\",\"edits\":[{\"file\":\"a\\\"b.mob\",\"span\":{\"start\":{\"line\":1,\"col\":10,\"offset\":9},\"end\":{\"line\":1,\"col\":11,\"offset\":10}},\"replacement\":\"\"}]}],\"explain\":\"mobius check --explain E0006\"}],\"summary\":{\"errors\":1,\"warnings\":0},\"counts\":{\"panicSites\":0,\"catchSites\":0,\"nativeCalls\":0}}"
        );
        assert_eq!(apply_fix(src, &diags[0].fixes[0]), "let x = 1\n");
    }
}
