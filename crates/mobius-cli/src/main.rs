//! The `mobius` command. Only `--version` and `--help` work in this skeleton.

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "mobius {VERSION}\n\nUsage: mobius <command>\n\nCommands (not yet implemented): build, run, test, check, query, fmt, doc, deps\n\nOptions:\n  --version  Print version\n  --help     Print help\n\nComponents: {}, {}, {}, {}, {}\n",
        mobius_syntax::COMPONENT,
        mobius_check::COMPONENT,
        mobius_ir::COMPONENT,
        mobius_codegen_c::COMPONENT,
        mobius_diagnostics::COMPONENT,
    )
}

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--version" | "-V") => {
            println!("mobius {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") | None => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        Some(cmd) => {
            eprintln!("mobius: command `{cmd}` is not implemented yet");
            ExitCode::from(2)
        }
    }
}
