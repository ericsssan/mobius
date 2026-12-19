//! Output of `build`, `run`, `test` and `query`: human text on stderr as
//! before, or with `--json` one JSON document on stdout (spec §20.3).

use std::io::{IsTerminal, Write};

use mobius_diagnostics::{FileDiagnostics, diagnostics_json, json_string, tool_diagnostic_json};

use crate::shown;

/// A command-line usage error (exit code 2).
pub const USAGE: &str = "E1808";
/// A package or file that cannot be read, or a build that cannot write or
/// link its output.
pub const IO: &str = "E1809";
/// Nothing matched: no typed expression at a query position, or no test
/// name containing the filter.
pub const NOT_FOUND: &str = "E1810";
/// A query or option that is not implemented yet.
pub const UNSUPPORTED: &str = "E1811";
/// A bug in the compiler itself: it panicked.
pub const INTERNAL: &str = "E1812";

/// Under `--json`, make an internal panic print one JSON document with
/// E1812 (and nothing on stderr), then exit 101.
pub fn json_panics(command: String) {
    std::panic::set_hook(Box::new(move |info| {
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let at = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let mut rep = Reporter::new(true);
        rep.error(
            INTERNAL,
            &format!("internal compiler error{at}: {what}; please report it"),
        );
        rep.finish(&command, false, "");
        let _ = std::io::stdout().flush();
        std::process::exit(101);
    }));
    // Lets the tests reach the hook; not compiled into release builds at all.
    #[cfg(debug_assertions)]
    if std::env::var_os("MOBIUS_TEST_INTERNAL_PANIC").is_some() {
        panic!("forced by MOBIUS_TEST_INTERNAL_PANIC");
    }
}

pub struct Reporter {
    pub json: bool,
    items: Vec<String>,
    errors: usize,
    warnings: usize,
    truncated: usize,
}

impl Reporter {
    pub fn new(json: bool) -> Self {
        Reporter {
            json,
            items: Vec::new(),
            errors: 0,
            warnings: 0,
            truncated: 0,
        }
    }

    /// An error with no source location: `mobius: <msg>` on stderr, or a
    /// diagnostic with `file` and `span` null.
    pub fn error(&mut self, code: &str, msg: &str) {
        if self.json {
            self.items.push(tool_diagnostic_json(code, msg));
            self.errors += 1;
        } else {
            eprintln!("mobius: {}", shown(msg));
        }
    }

    /// Diagnostics of source files. In human form they are rendered, then
    /// `mobius: <dir>: N errors` when `errors` is above 0.
    pub fn files(&mut self, dir: &str, fds: &[FileDiagnostics], errors: usize) {
        if self.json {
            let d = diagnostics_json(fds);
            if !d.items.is_empty() {
                self.items.push(d.items);
            }
            self.errors += d.errors;
            self.warnings += d.warnings;
            self.truncated += d.truncated;
            return;
        }
        let stderr = std::io::stderr();
        let color = stderr.is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let mut out = std::io::BufWriter::new(stderr.lock());
        for fd in fds {
            let _ = mobius_diagnostics::render_human(fd, color, &mut out);
        }
        if errors > 0 {
            let s = if errors == 1 { "" } else { "s" };
            let _ = writeln!(out, "mobius: {}: {errors} error{s}", shown(dir));
        }
        let _ = out.flush();
    }

    /// Print the JSON document (only with `--json`): the common fields,
    /// then `extra`, which is empty or starts with `,`.
    pub fn finish(&self, command: &str, ok: bool, extra: &str) {
        if !self.json {
            return;
        }
        println!(
            "{{\"version\":1,\"command\":{},\"ok\":{ok},\"diagnostics\":[{}],\"truncated\":{},\"summary\":{{\"errors\":{},\"warnings\":{}}}{extra}}}",
            json_string(command),
            self.items.join(","),
            self.truncated,
            self.errors,
            self.warnings,
        );
    }
}

/// Whether `--json` comes before any `--` in `args`.
pub fn wants_json(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--json")
}
