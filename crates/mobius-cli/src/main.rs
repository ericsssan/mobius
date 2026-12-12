//! The `mobius` command. M1 slice 1: `check` (syntax only), `--version`, `--help`.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use mobius_diagnostics::{FileDiagnostics, Severity};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "mobius {VERSION}\n\nUsage: mobius <command>\n\nCommands:\n  check <file> [--json]    report syntax errors (type checking is not implemented yet)\n  check --explain <CODE>   explain a diagnostic code\n\nNot yet implemented: build, run, test, query, fmt, doc, deps\n\nOptions:\n  --version  Print version\n  --help     Print help\n\nComponents: {}, {}, {}, {}, {}\n",
        mobius_syntax::COMPONENT,
        mobius_check::COMPONENT,
        mobius_ir::COMPONENT,
        mobius_codegen_c::COMPONENT,
        mobius_diagnostics::COMPONENT,
    )
}

fn usage_error(msg: &str) -> ExitCode {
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
    let src = match std::fs::read(&path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => {
                eprintln!(
                    "mobius: {path} is not valid UTF-8 (byte {})",
                    e.utf8_error().valid_up_to()
                );
                return ExitCode::from(2);
            }
        },
        Err(e) => {
            eprintln!("mobius: cannot read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let result = mobius_check::check_source(&src);
    let fd = FileDiagnostics {
        path: &path,
        src: &src,
        diagnostics: &result.diagnostics,
    };
    let errors = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    if json {
        println!("{}", mobius_diagnostics::to_json(&[fd], result.counts));
    } else {
        let stderr = std::io::stderr();
        let color = stderr.is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let mut out = stderr.lock();
        let _ = out.write_all(mobius_diagnostics::render_human(&fd, color).as_bytes());
        if errors > 0 {
            let s = if errors == 1 { "" } else { "s" };
            let _ = writeln!(out, "mobius: {path}: {errors} error{s}");
        }
    }
    if errors > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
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
            eprintln!("mobius: command `{cmd}` is not implemented yet");
            ExitCode::from(2)
        }
    }
}
