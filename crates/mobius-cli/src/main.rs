//! The `mobius` command. M1 slice 1: `check` (syntax only), `--version`, `--help`.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use mobius_diagnostics::{Diagnostic, FileDiagnostics, Severity, sanitize_for_terminal};

/// Larger files are refused (token lengths are `u32`, and no Mobius module
/// should come near this).
const MAX_FILE_BYTES: u64 = 16 << 20;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "mobius {VERSION}\n\nUsage: mobius <command>\n\nCommands:\n  check <file> [--json]    report syntax errors (type checking is not implemented yet)\n  check --explain <CODE>   explain a diagnostic code (case-insensitive, e.g. e0003)\n\nNot yet implemented: build, run, test, query, fmt, doc, deps\n\nOptions:\n  --version  Print version\n  --help     Print help\n\nComponents: {}, {}, {}, {}, {}\n",
        mobius_syntax::COMPONENT,
        mobius_check::COMPONENT,
        mobius_ir::COMPONENT,
        mobius_codegen_c::COMPONENT,
        mobius_diagnostics::COMPONENT,
    )
}

/// Text from the command line or the file system, made safe to print.
fn shown(s: &str) -> String {
    sanitize_for_terminal(s).into_owned()
}

fn usage_error(msg: &str) -> ExitCode {
    let msg = shown(msg);
    eprintln!(
        "mobius: {msg}\n\nUsage: mobius check <file> [--json] | mobius check --explain <CODE>"
    );
    ExitCode::from(2)
}

fn check(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut explain = None;
    let mut file = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--explain" => match it.next() {
                Some(code) => explain = Some(code.clone()),
                None => return usage_error("`--explain` needs a code, e.g. `--explain E0003`"),
            },
            s if s.starts_with('-') && s != "-" => {
                return usage_error(&format!("unknown option `{s}`"));
            }
            s => {
                if file.is_some() {
                    return usage_error("`check` takes one file");
                }
                file = Some(s.to_string());
            }
        }
    }
    if let Some(code) = explain {
        if code.is_empty() || code.len() > 8 || !code.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return usage_error("a diagnostic code looks like `E0003`");
        }
        return match mobius_diagnostics::lookup(&code.to_ascii_uppercase()) {
            Some(info) => {
                println!("{}: {}\n\n{}", info.code, info.title, info.explain);
                ExitCode::SUCCESS
            }
            None => usage_error(&format!("unknown diagnostic code `{code}`")),
        };
    }
    let Some(path) = file else {
        return usage_error("`check` needs a file");
    };
    let shown_path = shown(&path);
    match std::fs::metadata(&path) {
        Ok(m) if m.len() > MAX_FILE_BYTES => {
            eprintln!(
                "mobius: {shown_path} is larger than {} MiB",
                MAX_FILE_BYTES >> 20
            );
            return ExitCode::from(2);
        }
        // Refuse non-regular files before opening: opening a FIFO with no
        // writer would block forever.
        Ok(m) if !m.is_file() => {
            eprintln!("mobius: cannot read {shown_path}: not a regular file");
            return ExitCode::from(2);
        }
        Ok(_) => {}
        Err(e) => {
            eprintln!(
                "mobius: cannot read {shown_path}: {}",
                shown(&e.to_string())
            );
            return ExitCode::from(2);
        }
    }
    // Read at most one byte past the cap: devices, FIFOs and /dev/stdin
    // report a size of 0, so the metadata check above is only a fast path.
    // Only regular files: checked on the opened handle, so a swap between the
    // metadata call and the open cannot slip a device or FIFO in.
    let read = std::fs::File::open(&path).and_then(|f| {
        use std::io::Read;
        if !f.metadata()?.is_file() {
            return Err(std::io::Error::other("not a regular file"));
        }
        let mut bytes = Vec::new();
        f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    let src = match read {
        Ok(bytes) if bytes.len() as u64 > MAX_FILE_BYTES => {
            eprintln!(
                "mobius: {shown_path} is larger than {} MiB",
                MAX_FILE_BYTES >> 20
            );
            return ExitCode::from(2);
        }
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => return invalid_utf8(&path, e, json),
        },
        Err(e) => {
            eprintln!(
                "mobius: cannot read {shown_path}: {}",
                shown(&e.to_string())
            );
            return ExitCode::from(2);
        }
    };
    let result = mobius_check::check_source(&src);
    let fd = FileDiagnostics {
        path: &path,
        src: &src,
        diagnostics: &result.diagnostics,
        dropped: result.dropped,
    };
    let errors = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count()
        + result.dropped;
    if json {
        println!("{}", mobius_diagnostics::to_json(&[fd], result.counts));
    } else {
        let stderr = std::io::stderr();
        let color = stderr.is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let mut out = std::io::BufWriter::new(stderr.lock());
        let _ = mobius_diagnostics::render_human(&fd, color, &mut out);
        if errors > 0 {
            let s = if errors == 1 { "" } else { "s" };
            let _ = writeln!(out, "mobius: {shown_path}: {errors} error{s}");
        }
        let _ = out.flush();
    }
    if errors > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// A file that is not UTF-8 gets an E0012 diagnostic at the first bad byte,
/// in JSON too, so a harness always gets the format it asked for.
fn invalid_utf8(path: &str, e: std::string::FromUtf8Error, json: bool) -> ExitCode {
    let at = e.utf8_error().valid_up_to();
    let bytes = e.as_bytes();
    let bad = match e.utf8_error().error_len() {
        Some(n) => format!("a {n}-byte invalid sequence"),
        None => "a sequence cut off by the end of the file".to_string(),
    };
    // Diagnostics need a str; use the valid prefix and point just past it.
    let prefix = std::str::from_utf8(&bytes[..at]).unwrap_or("");
    let d = Diagnostic::error("E0012", format!("invalid UTF-8 at byte {at}"), at..at)
        .with_note(format!("source files are UTF-8 (spec §1.1); found {bad}"));
    let diags = [d];
    let fd = FileDiagnostics {
        path,
        src: prefix,
        diagnostics: &diags,
        dropped: 0,
    };
    if json {
        println!(
            "{}",
            mobius_diagnostics::to_json(&[fd], mobius_diagnostics::Counts::default())
        );
    } else {
        eprintln!(
            "mobius: {}: invalid UTF-8 at byte {at} (E0012)",
            shown(path)
        );
    }
    ExitCode::from(1)
}

fn main() -> ExitCode {
    let mut args = Vec::new();
    for a in std::env::args_os().skip(1) {
        match a.into_string() {
            Ok(s) => args.push(s),
            Err(a) => {
                return usage_error(&format!(
                    "argument `{}` is not valid UTF-8; rename the file",
                    a.to_string_lossy()
                ));
            }
        }
    }
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("mobius {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") | None => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        Some("check") => check(&args[1..]),
        Some(cmd) => {
            eprintln!("mobius: command `{}` is not implemented yet", shown(cmd));
            ExitCode::from(2)
        }
    }
}
