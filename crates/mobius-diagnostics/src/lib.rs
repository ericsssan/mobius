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

    /// A warning with `code`. Panics in debug builds if `code` is not registered.
    pub fn warning(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        Diagnostic {
            severity: Severity::Warning,
            ..Diagnostic::error(code, message, span)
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

/// Maps byte offsets to 1-based line and column (column in Unicode scalar
/// values). Lookups cost O(log n) plus at most one 1 KiB scan, so long lines
/// stay cheap.
pub struct LineIndex<'a> {
    src: &'a str,
    line_starts: Vec<usize>,
    /// `(byte offset, chars before it)` at char boundaries about every 1 KiB.
    checkpoints: Vec<(usize, usize)>,
}

const CHECKPOINT: usize = 1024;

impl<'a> LineIndex<'a> {
    pub fn new(src: &'a str) -> Self {
        let mut line_starts = vec![0];
        // Line breaks are `\n`, `\r\n` and a lone `\r`, as in the lexer.
        let b = src.as_bytes();
        line_starts.extend((0..b.len()).filter_map(|i| match b[i] {
            b'\n' => Some(i + 1),
            b'\r' if b.get(i + 1) != Some(&b'\n') => Some(i + 1),
            _ => None,
        }));
        let mut checkpoints = vec![(0, 0)];
        let mut next = CHECKPOINT;
        for (n, (i, _)) in src.char_indices().enumerate() {
            if i >= next {
                checkpoints.push((i, n));
                next = i + CHECKPOINT;
            }
        }
        LineIndex {
            src,
            line_starts,
            checkpoints,
        }
    }

    fn floor_boundary(&self, mut offset: usize) -> usize {
        offset = offset.min(self.src.len());
        while !self.src.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn chars_before(&self, offset: usize) -> usize {
        let i = self.checkpoints.partition_point(|&(b, _)| b <= offset) - 1;
        let (b, n) = self.checkpoints[i];
        n + self.src[b..offset].chars().count()
    }

    /// 0-based line number holding `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= offset) - 1
    }

    /// Byte range of line `line` (0-based), without its newline.
    pub fn line_range(&self, line: usize) -> Span {
        let start = self.line_starts[line];
        let end = match self.line_starts.get(line + 1) {
            Some(&n) if n >= 2 && &self.src.as_bytes()[n - 2..n] == b"\r\n" => n - 2,
            Some(&n) => n - 1,
            None => self.src.len(),
        };
        start..end
    }

    /// `(line, col)`, both 1-based.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let offset = self.floor_boundary(offset);
        let line = self.line_of(offset);
        let start = self.line_starts[line];
        let col = self.chars_before(offset) - self.chars_before(start);
        (line + 1, col + 1)
    }
}

/// At most this many diagnostics are reported per file; the rest are counted.
pub const MAX_DIAGNOSTICS: usize = 100;

/// At most this many diagnostics are stored per producer (lexer, parser);
/// the rest are only counted, so memory stays bounded on hostile input.
pub const MAX_STORED: usize = 1000;

/// A diagnostic list that stores at most [`MAX_STORED`] entries.
#[derive(Default)]
pub struct DiagnosticBag {
    pub kept: Vec<Diagnostic>,
    /// Diagnostics dropped after the cap (all errors).
    pub dropped: usize,
}

impl DiagnosticBag {
    pub fn push(&mut self, d: Diagnostic) {
        if self.kept.len() < MAX_STORED {
            self.kept.push(d);
        } else {
            self.dropped += 1;
        }
    }

    pub fn last(&self) -> Option<&Diagnostic> {
        self.kept.last()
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
    /// Errors found but not stored (see [`MAX_STORED`]); counted in the summary.
    pub dropped: usize,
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
            c if c.is_control() || is_invisible(c) => {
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
    let d = diagnostics_json(files);
    format!(
        "{{\"version\":1,\"diagnostics\":[{}],\"truncated\":{},\"summary\":{{\"errors\":{},\"warnings\":{}}},\"counts\":{{\"panicSites\":{},\"catchSites\":{},\"nativeCalls\":{}}}}}",
        d.items,
        d.truncated,
        d.errors,
        d.warnings,
        counts.panic_sites,
        counts.catch_sites,
        counts.native_calls
    )
}

/// The diagnostic objects of spec §20.2 for some files, ready to go
/// between `[` and `]`, with the totals for `summary` and `truncated`.
pub struct JsonDiagnostics {
    pub items: String,
    pub errors: usize,
    pub warnings: usize,
    pub truncated: usize,
}

/// A JSON string literal for `s`, escaped as spec §20.2 asks.
pub fn json_string(s: &str) -> String {
    let mut out = String::new();
    json_str(&mut out, s);
    out
}

/// An error that belongs to no source file (a usage error, a package that
/// cannot be read, a linker failure): `file` and `span` are `null`.
pub fn tool_diagnostic_json(code: &str, message: &str) -> String {
    format!(
        "{{\"code\":{},\"severity\":\"error\",\"message\":{},\"file\":null,\"span\":null,\"labels\":[],\"notes\":[],\"fixes\":[],\"explain\":{}}}",
        json_string(code),
        json_string(message),
        json_string(&format!("mobius check --explain {code}"))
    )
}

/// The span object of spec §20.2 for `span` in `src`.
pub fn span_json(src: &str, span: &Span) -> String {
    let mut out = String::new();
    json_span(&mut out, &LineIndex::new(src), span);
    out
}

/// See [`JsonDiagnostics`].
pub fn diagnostics_json(files: &[FileDiagnostics]) -> JsonDiagnostics {
    let mut out = String::new();
    let (mut errors, mut warnings) = (0, 0);
    let mut truncated = 0usize;
    let mut first = true;
    for f in files {
        errors += f.dropped;
        truncated += f.dropped;
        let idx = LineIndex::new(f.src);
        for (i, d) in f.diagnostics.iter().enumerate() {
            match d.severity {
                Severity::Error => errors += 1,
                Severity::Warning => warnings += 1,
                Severity::Note => {}
            }
            if i >= MAX_DIAGNOSTICS {
                truncated += 1;
                continue;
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
    JsonDiagnostics {
        items: out,
        errors,
        warnings,
        truncated,
    }
}

/// The source line holding the first edit, after applying `fix`. Only the
/// lines the edits touch are rewritten, and long lines are shortened.
fn fixed_line(src: &str, idx: &LineIndex, fix: &Fix) -> Option<String> {
    let first = fix.edits.iter().map(|e| e.span.start).min()?;
    let last = fix.edits.iter().map(|e| e.span.end).max()?;
    let lines = idx.line_range(idx.line_of(first)).start..idx.line_range(idx.line_of(last)).end;
    let local = Fix {
        message: String::new(),
        applicability: fix.applicability,
        edits: fix
            .edits
            .iter()
            .map(|e| Edit {
                span: e.span.start - lines.start..e.span.end - lines.start,
                replacement: e.replacement.clone(),
            })
            .collect(),
    };
    let fixed = apply_fix(&src[lines.clone()], &local);
    // An insertion that starts on a new line (added match arms, say) is
    // shown by its own first line, not the line it is appended to.
    let lead = fix
        .edits
        .iter()
        .filter(|e| e.span.start == first && e.replacement.starts_with('\n'))
        .map(|e| e.replacement.len() - e.replacement.trim_start().len())
        .next()
        .unwrap_or(0);
    let first = first - lines.start + lead;
    let line_start = fixed[..first].rfind('\n').map_or(0, |i| i + 1);
    let line_end = fixed[first..].find('\n').map_or(fixed.len(), |i| first + i);
    let line = fixed[line_start..line_end].trim();
    Some(if line.chars().count() > 200 {
        let head: String = line.chars().take(200).collect();
        format!("{head}…")
    } else {
        line.to_string()
    })
}

/// Source text quoted in a message, cut to 60 characters.
pub fn clip(s: &str) -> std::borrow::Cow<'_, str> {
    const MAX: usize = 60;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => std::borrow::Cow::Owned(format!("{}…", &s[..i])),
        None => std::borrow::Cow::Borrowed(s),
    }
}

/// Invisible formatting characters that can hide or reorder text: bidi
/// controls ("Trojan Source"), zero-width characters, the BOM, the soft
/// hyphen, and the Unicode line and paragraph separators.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{00AD}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{180E}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// Characters that could drive or spoof a terminal: C0 and C1 controls
/// (except tab and newline), DEL, a carriage return not before a newline,
/// and the invisible characters of [`is_invisible`].
fn is_unsafe_char(c: char, next: Option<char>) -> bool {
    match c {
        '\t' | '\n' => false,
        '\r' => next != Some('\n'),
        c => c.is_control() || is_invisible(c),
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

/// Source text for display: a lone `\r` (a line break for the lexer) becomes
/// `\n` so ariadne numbers lines the same way; then [`sanitize_for_terminal`].
fn sanitize_source(s: &str) -> std::borrow::Cow<'_, str> {
    let b = s.as_bytes();
    let lone_cr = (0..b.len()).any(|i| b[i] == b'\r' && b.get(i + 1) != Some(&b'\n'));
    if !lone_cr {
        return sanitize_for_terminal(s);
    }
    let mut t = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        t.push(if c == '\r' && chars.peek() != Some(&'\n') {
            '\n'
        } else {
            c
        });
    }
    std::borrow::Cow::Owned(sanitize_for_terminal(&t).into_owned())
}

/// Bytes of context shown on each side of a diagnostic on a long line.
const CONTEXT: usize = 120;

fn floor_char(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Render diagnostics for humans with ariadne, streaming to `out`. Each
/// report shows only an excerpt around its span, so output grows with the
/// number of diagnostics, not with file size; at most [`MAX_DIAGNOSTICS`] are
/// shown; and all text goes through [`sanitize_for_terminal`].
pub fn render_human(
    file: &FileDiagnostics,
    color: bool,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    use ariadne::{Config, IndexType, Label as ALabel, Report, ReportKind, Source};
    let src = file.src;
    let idx = LineIndex::new(src);
    let path = sanitize_for_terminal(file.path);
    let path: &str = &path;
    let clean = |s: &str| sanitize_for_terminal(s).into_owned();
    let full = sanitize_source(src);
    let mut full_cache = (path.to_string(), Source::from(&*full));
    for d in file.diagnostics.iter().take(MAX_DIAGNOSTICS) {
        let kind = match d.severity {
            Severity::Error => ReportKind::Error,
            Severity::Warning => ReportKind::Warning,
            Severity::Note => ReportKind::Advice,
        };
        // Excerpt: the span's lines, cut to CONTEXT bytes around the span.
        let start = floor_char(src, d.span.start);
        let span_end = ceil_char(src, d.span.end.max(start).min(start + 4 * CONTEXT));
        let first_line = idx.line_of(start);
        let lines = idx.line_range(first_line).start..idx.line_range(idx.line_of(span_end)).end;
        let ws = floor_char(src, lines.start.max(start.saturating_sub(CONTEXT)));
        let we = ceil_char(src, lines.end.min(span_end + CONTEXT)).max(span_end);
        // Short lines are shown from the whole file (true line numbers).
        // A long line gets its own excerpt source, named after the real
        // position, so the output stays proportional to CONTEXT.
        let shortened = ws > lines.start || we < lines.end;
        // Labels are drawn only inside this bounded window (shown either way).
        let window = ws..we;
        let (lname, ws) = if shortened {
            let (l, c) = idx.line_col(start);
            (format!("{path} (excerpt of line {l}, column {c})"), ws)
        } else {
            (path.to_string(), 0)
        };
        let excerpt = if shortened {
            Some(sanitize_source(&src[ws..we]))
        } else {
            None
        };
        let mut excerpt_cache = excerpt.as_deref().map(|e| (lname.clone(), Source::from(e)));
        let local = start - ws..span_end - ws;
        let id = &lname;
        let mut b = Report::build(kind, (id.clone(), local.clone()))
            .with_config(
                Config::default()
                    .with_color(color)
                    .with_index_type(IndexType::Byte),
            )
            .with_code(d.code)
            .with_message(clean(&d.message));
        // The title of the code, where the diagnostic has no label of its own.
        if d.labels.iter().all(|l| l.span != d.span) {
            let title = lookup(d.code).map_or("here", |c| c.title);
            let label = ALabel::new((id.clone(), local)).with_message(title);
            b = b.with_label(label.with_order(-1));
        }
        for l in &d.labels {
            if l.span.start >= window.start && l.span.end <= window.end {
                b = b.with_label(
                    ALabel::new((id.clone(), l.span.start - ws..l.span.end - ws))
                        .with_message(clean(&l.message)),
                );
            } else {
                let (line, col) = idx.line_col(l.span.start);
                b = b.with_note(format!("{line}:{col}: {}", clean(&l.message)));
            }
        }
        for n in &d.notes {
            b = b.with_note(clean(n));
        }
        for fix in &d.fixes {
            b = b.with_help(clean(&match fixed_line(src, &idx, fix) {
                Some(line) if !line.is_empty() => format!("{}: `{line}`", fix.message),
                _ => fix.message.clone(),
            }));
        }
        match excerpt_cache.as_mut() {
            Some(cache) => b.finish().write(cache, &mut *out)?,
            None => b.finish().write(&mut full_cache, &mut *out)?,
        }
    }
    let hidden = file.diagnostics.len().saturating_sub(MAX_DIAGNOSTICS) + file.dropped;
    if hidden > 0 {
        writeln!(out, "... and {hidden} more diagnostics not shown")?;
    }
    Ok(())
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
        let mut buf = Vec::new();
        render_human(
            &FileDiagnostics {
                path: "a\u{1b}.mob",
                src,
                diagnostics: &diags,
                dropped: 0,
            },
            false,
            &mut buf,
        )
        .unwrap();
        let out = String::from_utf8(buf).unwrap();
        assert!(!out.contains('\u{1b}') && !out.contains('\u{7}') && !out.contains('\u{202E}'));
        let json = to_json(
            &[FileDiagnostics {
                path: "a.mob",
                src,
                diagnostics: &diags,
                dropped: 0,
            }],
            Counts::default(),
        );
        assert!(json.contains("\\u001b") && !json.contains('\u{1b}'));
    }

    #[test]
    fn invisible_characters_are_sanitized_and_escaped() {
        assert_eq!(clip(&"x".repeat(100)).chars().count(), 61);
        assert_eq!(clip("short"), "short");
        for c in [
            '\u{180E}', '\u{FFF9}', '\u{FFFB}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}',
            '\u{FEFF}', '\u{2028}', '\u{2029}', '\u{202E}',
        ] {
            let s = format!("a{c}b");
            let clean = sanitize_for_terminal(&s);
            assert!(!clean.contains(c) && clean.len() == s.len(), "{c:?}");
            let mut out = String::new();
            json_str(&mut out, &s);
            assert!(!out.contains(c), "{c:?} in {out}");
            assert!(out.contains("\\u"), "{out}");
        }
    }

    fn render(src: &str, diags: &[Diagnostic]) -> String {
        let mut buf = Vec::new();
        render_human(
            &FileDiagnostics {
                path: "a.mob",
                src,
                diagnostics: diags,
                dropped: 0,
            },
            false,
            &mut buf,
        )
        .unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn human_output_is_bounded() {
        // 20k diagnostics on one 20 KB line: output must not grow with n^2.
        let n = 20_000;
        let src = ";".repeat(n);
        let diags: Vec<Diagnostic> = (0..n)
            .map(|i| {
                Diagnostic::error("E0006", "Mobius has no semicolons", i..i + 1).with_fix(
                    "remove the semicolon",
                    Applicability::MachineApplicable,
                    vec![Edit {
                        span: i..i + 1,
                        replacement: String::new(),
                    }],
                )
            })
            .collect();
        let out = render(&src, &diags);
        assert!(out.len() < 200_000, "{} bytes", out.len());
        assert!(out.contains(&format!(
            "... and {} more diagnostics not shown",
            n - MAX_DIAGNOSTICS
        )));
        assert!(
            out.contains("a.mob (excerpt of line 1, column 1)"),
            "{}",
            &out[..400]
        );
        let json = to_json(
            &[FileDiagnostics {
                path: "a.mob",
                src: &src,
                diagnostics: &diags,
                dropped: 5,
            }],
            Counts::default(),
        );
        assert!(json.contains(&format!(
            "\"truncated\":{},\"summary\":{{\"errors\":{}",
            n - MAX_DIAGNOSTICS + 5,
            n + 5
        )));
    }

    #[test]
    fn far_labels_become_notes() {
        let src = "x\n".repeat(50_000);
        let d = Diagnostic::error("E0011", "unclosed", 0..1)
            .with_label(0..src.len(), "whole file")
            .with_label(src.len() - 2..src.len() - 1, "far away");
        let out = render(&src, &[d]);
        assert!(out.len() < 5_000, "{} bytes", out.len());
        assert!(
            out.contains("1:1: whole file") && out.contains("50000:1: far away"),
            "{out}"
        );
    }

    #[test]
    fn lone_cr_breaks_lines_everywhere() {
        let src = "fn main() {\r let a = 1;\r let b = )\r}";
        let idx = LineIndex::new(src);
        assert_eq!(idx.line_col(22), (2, 11));
        assert_eq!(idx.line_col(33), (3, 10));
        let crlf = "a\r\nbc\r\n";
        let idx = LineIndex::new(crlf);
        assert_eq!(idx.line_col(3), (2, 1));
        assert_eq!(idx.line_range(0), 0..1);
        let d = [Diagnostic::error("E0001", "x", 33..34)];
        let out = render(src, &d);
        assert!(
            out.contains("a.mob:3:10") && out.contains(" 3 │  let b = )"),
            "{out}"
        );
    }

    #[test]
    fn line_col_on_long_lines() {
        let src = format!("x\n{}é{}", "a".repeat(5000), "b".repeat(5000));
        let idx = LineIndex::new(&src);
        assert_eq!(idx.line_col(2 + 5000), (2, 5001));
        assert_eq!(idx.line_col(2 + 5002 + 100), (2, 5102));
        assert_eq!(idx.line_col(src.len()), (2, 10002));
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
                dropped: 0,
            }],
            Counts::default(),
        );
        assert_eq!(
            json,
            "{\"version\":1,\"diagnostics\":[{\"code\":\"E0006\",\"severity\":\"error\",\"message\":\"unexpected `;`\",\"file\":\"a\\\"b.mob\",\"span\":{\"start\":{\"line\":1,\"col\":10,\"offset\":9},\"end\":{\"line\":1,\"col\":11,\"offset\":10}},\"labels\":[],\"notes\":[],\"fixes\":[{\"message\":\"remove the semicolon\",\"applicability\":\"machine-applicable\",\"edits\":[{\"file\":\"a\\\"b.mob\",\"span\":{\"start\":{\"line\":1,\"col\":10,\"offset\":9},\"end\":{\"line\":1,\"col\":11,\"offset\":10}},\"replacement\":\"\"}]}],\"explain\":\"mobius check --explain E0006\"}],\"truncated\":0,\"summary\":{\"errors\":1,\"warnings\":0},\"counts\":{\"panicSites\":0,\"catchSites\":0,\"nativeCalls\":0}}"
        );
        assert_eq!(apply_fix(src, &diags[0].fixes[0]), "let x = 1\n");
    }

    #[test]
    fn fixed_line_shows_inserted_line() {
        let src = "match s {\n    A => 0\n}\n";
        let fix = Fix {
            message: String::new(),
            applicability: Applicability::MachineApplicable,
            edits: vec![Edit {
                span: 20..20,
                replacement: "\n    B => todo()".into(),
            }],
        };
        let idx = LineIndex::new(src);
        assert_eq!(fixed_line(src, &idx, &fix).as_deref(), Some("B => todo()"));
    }
}
