//! The `mobius` command. M1 slice 1: `check` (syntax only), `--version`, `--help`.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use mobius_diagnostics::{Diagnostic, FileDiagnostics, Severity, sanitize_for_terminal};

/// Larger files are refused (token lengths are `u32`, and no Mobius module
/// should come near this).
const MAX_FILE_BYTES: u64 = 16 << 20;

mod query;
mod report;
mod test;

use mobius_diagnostics::json_string;
use report::Reporter;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "mobius {VERSION}\n\nUsage: mobius <command>\n\nCommands:\n  check <path> [--json]    report syntax, name and type errors of a file, or\n                           of a package directory (with mobius.toml)\n  check --explain <CODE>   explain a diagnostic code (case-insensitive, e.g. e0003)\n  build [<dir>] [--release]\n                           compile a package to target/<name>\n  run [<dir>] [--release] [-- <args>]\n                           build a package and run it\n  test [--release] [--timeout <seconds>] [<filter>]\n                           build and run the tests of the package in the\n                           current directory whose name contains <filter>\n  query type-at <file>:<line>:<col>\n                           print the type of the expression at a position\n\nbuild, run, test and query take --json for one JSON document on stdout\n\nNot yet implemented: fmt, doc, deps\n\nOptions:\n  --version  Print version\n  --help     Print help\n\nComponents: {}, {}, {}, {}, {}\n",
        mobius_syntax::COMPONENT,
        mobius_check::COMPONENT,
        mobius_ir::COMPONENT,
        mobius_codegen::COMPONENT,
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
    if std::fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
        return check_package(&path, json);
    }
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

/// `mobius check <dir>`: every module of the package (spec §15).
fn check_package(dir: &str, json: bool) -> ExitCode {
    let sources = match mobius_check::load_package(std::path::Path::new(dir)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("mobius: {}", shown(&e));
            return ExitCode::from(2);
        }
    };
    if report_package(dir, &sources, json) > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Check a package and print its diagnostics; returns the error count.
fn report_package(dir: &str, sources: &[mobius_check::ModuleSource], json: bool) -> usize {
    let results = mobius_check::check_package(sources);
    let mut counts = mobius_diagnostics::Counts::default();
    let mut errors = 0;
    for r in &results {
        counts.panic_sites += r.counts.panic_sites;
        counts.catch_sites += r.counts.catch_sites;
        counts.native_calls += r.counts.native_calls;
        errors += r
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
            + r.dropped;
    }
    let fds: Vec<FileDiagnostics> = sources
        .iter()
        .zip(&results)
        .map(|(s, r)| FileDiagnostics {
            path: &s.path,
            src: &s.src,
            diagnostics: &r.diagnostics,
            dropped: r.dropped,
        })
        .collect();
    if json {
        println!("{}", mobius_diagnostics::to_json(&fds, counts));
    } else {
        let stderr = std::io::stderr();
        let color = stderr.is_terminal() && std::env::var_os("NO_COLOR").is_none();
        let mut out = std::io::BufWriter::new(stderr.lock());
        for fd in &fds {
            let _ = mobius_diagnostics::render_human(fd, color, &mut out);
        }
        if errors > 0 {
            let s = if errors == 1 { "" } else { "s" };
            let _ = writeln!(out, "mobius: {}: {errors} error{s}", shown(dir));
        }
        let _ = out.flush();
    }
    errors
}

/// The `mobius run --json` fields when the program did not run.
const RUN_NOT_RUN: &str = ",\"executable\":null,\"exitCode\":null,\"stdout\":\"\",\"stderr\":\"\",\"stdoutTruncated\":false,\"stderrTruncated\":false";

/// `mobius build` and `mobius run` options.
struct BuildArgs {
    dir: String,
    release: bool,
    run_args: Vec<String>,
}

fn build_args(cmd: &str, args: &[String], rep: &mut Reporter) -> Result<BuildArgs, ExitCode> {
    let mut b = BuildArgs {
        dir: ".".into(),
        release: false,
        run_args: Vec::new(),
    };
    let mut dir = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--release" => b.release = true,
            "--json" => {}
            // Nothing is sandboxed before M2 (spec §10), so there is
            // nothing to turn off yet.
            "--no-sandbox" if cmd == "run" => {}
            "--" if cmd == "run" => {
                b.run_args = it.by_ref().cloned().collect();
            }
            s if s.starts_with('-') => {
                return Err(build_usage(cmd, &format!("unknown option `{s}`"), rep));
            }
            s => {
                if dir.is_some() {
                    return Err(build_usage(
                        cmd,
                        &format!("`{cmd}` takes one package directory"),
                        rep,
                    ));
                }
                dir = Some(s.to_string());
            }
        }
    }
    if let Some(d) = dir {
        b.dir = d;
    }
    Ok(b)
}

fn build_usage(cmd: &str, msg: &str, rep: &mut Reporter) -> ExitCode {
    if rep.json {
        rep.error(report::USAGE, msg);
        let extra = if cmd == "run" {
            RUN_NOT_RUN
        } else {
            ",\"executable\":null"
        };
        rep.finish(cmd, false, extra);
    } else {
        eprintln!(
            "mobius: {}\n\nUsage: mobius {cmd} [<dir>] [--release] [--json]{}",
            shown(msg),
            if cmd == "run" { " [-- <args>]" } else { "" }
        );
    }
    ExitCode::from(2)
}

/// A loaded package that `mobius check` passes with no errors.
struct Checked {
    sources: Vec<mobius_check::ModuleSource>,
    /// `(path, package, module name, source)` per module, for lowering.
    modules: Vec<(String, String, String, String)>,
    /// The package name; it names files under `target/`.
    name: String,
}

/// Load and check a package; only one with no check errors is returned.
fn check_for_build(dir: &str, rep: &mut Reporter) -> Result<Checked, ExitCode> {
    let sources = match mobius_check::load_package(std::path::Path::new(dir)) {
        Ok(s) => s,
        Err(e) => {
            rep.error(report::IO, &e);
            return Err(ExitCode::from(2));
        }
    };
    let results = mobius_check::check_package(&sources);
    let errors: usize = results
        .iter()
        .map(|r| {
            r.diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count()
                + r.dropped
        })
        .sum();
    let fds: Vec<FileDiagnostics> = sources
        .iter()
        .zip(&results)
        .map(|(s, r)| FileDiagnostics {
            path: &s.path,
            src: &s.src,
            diagnostics: &r.diagnostics,
            dropped: r.dropped,
        })
        .collect();
    rep.files(dir, &fds, errors);
    if errors > 0 {
        return Err(ExitCode::from(1));
    }
    let modules = sources
        .iter()
        .map(|s| {
            (
                s.path.clone(),
                s.package.clone(),
                s.name.clone(),
                s.src.clone(),
            )
        })
        .collect();
    let name = sources
        .iter()
        .map(|s| s.package.as_str())
        .find(|p| !p.contains('.'))
        .unwrap_or("main")
        .to_string();
    // The name becomes a file name under target/: it must not be able to
    // point anywhere else.
    let valid = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !valid {
        rep.error(
            report::IO,
            &format!(
                "package name `{name}` in mobius.toml is not an identifier; it names the executable in target/"
            ),
        );
        return Err(ExitCode::from(2));
    }
    Ok(Checked {
        sources,
        modules,
        name,
    })
}

/// Lower a checked package, reporting lowering diagnostics on failure.
fn lower(
    dir: &str,
    c: &Checked,
    opts: mobius_ir::BuildOptions,
    rep: &mut Reporter,
) -> Result<mobius_ir::Program, ExitCode> {
    match mobius_ir::lower_package(&c.modules, opts) {
        Ok(p) => Ok(p),
        Err(diags) => {
            let per_module: Vec<Vec<Diagnostic>> = (0..c.sources.len())
                .map(|i| {
                    diags
                        .iter()
                        .filter(|(m, _)| *m == i)
                        .map(|(_, d)| d.clone())
                        .collect()
                })
                .collect();
            let fds: Vec<FileDiagnostics> = c
                .sources
                .iter()
                .zip(&per_module)
                .filter(|(_, d)| !d.is_empty())
                .map(|(s, d)| FileDiagnostics {
                    path: &s.path,
                    src: &s.src,
                    diagnostics: d,
                    dropped: 0,
                })
                .collect();
            rep.files(dir, &fds, diags.len());
            Err(ExitCode::from(1))
        }
    }
}

/// Compile and link `prog` to `<target>/<name>`, refusing symlinks.
/// The caller guards any directories between the package and `target`.
fn emit(
    prog: &mobius_ir::Program,
    target: &std::path::Path,
    name: &str,
    rep: &mut Reporter,
) -> Result<std::path::PathBuf, ExitCode> {
    let obj = target.join(format!("{name}.o"));
    let exe = target.join(name);
    // A planted symlink would make the build write somewhere else.
    for p in [target, exe.as_path(), obj.as_path()] {
        if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
            rep.error(
                report::IO,
                &format!("refusing to build: {} is a symbolic link", p.display()),
            );
            return Err(ExitCode::from(1));
        }
    }
    if let Err(e) = std::fs::create_dir_all(target) {
        rep.error(
            report::IO,
            &format!("cannot create {}: {e}", target.display()),
        );
        return Err(ExitCode::from(1));
    }
    // Build under unique names and rename into place, so a failed build
    // never leaves a half-written file under the real name.
    let tag = format!(".{name}.{}.tmp", std::process::id());
    let tmp_obj = target.join(format!("{tag}.o"));
    let tmp_exe = target.join(&tag);
    let _ = std::fs::remove_file(&tmp_obj);
    let _ = std::fs::remove_file(&tmp_exe);
    let built = mobius_codegen::compile(prog, &tmp_obj)
        .and_then(|()| mobius_codegen::link(&tmp_obj, &tmp_exe))
        .and_then(|()| {
            std::fs::rename(&tmp_exe, &exe)
                .map_err(|e| format!("cannot move the executable into {}: {e}", exe.display()))
        });
    let _ = std::fs::remove_file(&tmp_obj);
    if let Err(e) = built {
        let _ = std::fs::remove_file(&tmp_exe);
        // An older executable must not look like the result of this build.
        let removed = std::fs::remove_file(&exe).is_ok();
        if rep.json {
            let also = if removed {
                format!("; removed the previous {}", exe.display())
            } else {
                String::new()
            };
            rep.error(report::IO, &format!("build failed: {e}{also}"));
        } else {
            rep.error(report::IO, &format!("build failed: {e}"));
            if removed {
                rep.error(
                    report::IO,
                    &format!("removed the previous {}", exe.display()),
                );
            }
        }
        return Err(ExitCode::from(1));
    }
    Ok(exe)
}

/// Check, lower, compile and link a package; returns the executable.
fn build_package(b: &BuildArgs, rep: &mut Reporter) -> Result<std::path::PathBuf, ExitCode> {
    let c = check_for_build(&b.dir, rep)?;
    let opts = mobius_ir::BuildOptions {
        release: b.release,
        test: None,
    };
    let prog = lower(&b.dir, &c, opts, rep)?;
    emit(
        &prog,
        &std::path::Path::new(&b.dir).join("target"),
        &c.name,
        rep,
    )
}

fn build(args: &[String]) -> ExitCode {
    let mut rep = Reporter::new(report::wants_json(args));
    let b = match build_args("build", args, &mut rep) {
        Ok(b) => b,
        Err(code) => return code,
    };
    match build_package(&b, &mut rep) {
        Ok(exe) => {
            let exe = exe.display().to_string();
            if rep.json {
                rep.finish(
                    "build",
                    true,
                    &format!(",\"executable\":{}", json_string(&exe)),
                );
            } else {
                eprintln!("mobius: built {}", shown(&exe));
            }
            ExitCode::SUCCESS
        }
        Err(code) => {
            rep.finish("build", false, ",\"executable\":null");
            code
        }
    }
}

fn run(args: &[String]) -> ExitCode {
    let mut rep = Reporter::new(report::wants_json(args));
    let b = match build_args("run", args, &mut rep) {
        Ok(b) => b,
        Err(code) => return code,
    };
    let exe = match build_package(&b, &mut rep) {
        Ok(exe) => exe,
        Err(code) => {
            rep.finish("run", false, RUN_NOT_RUN);
            return code;
        }
    };
    let mut cmd = std::process::Command::new(&exe);
    cmd.args(&b.run_args);
    if !rep.json {
        return match cmd.status() {
            // A program killed by a signal has no exit code; report it like
            // a panic (spec §19).
            Ok(st) => ExitCode::from(st.code().map_or(101, |c| c as u8)),
            Err(e) => {
                rep.error(report::IO, &format!("cannot run {}: {e}", exe.display()));
                ExitCode::from(1)
            }
        };
    }
    // With `--json` the program's output goes into the document, so stdout
    // stays one JSON value.
    let child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            rep.error(report::IO, &format!("cannot run {}: {e}", exe.display()));
            rep.finish("run", false, RUN_NOT_RUN);
            return ExitCode::from(1);
        }
    };
    let out = test::capped(child.stdout.take().expect("piped stdout"));
    let err = test::capped(child.stderr.take().expect("piped stderr"));
    let code = child.wait().ok().map_or(101, |st| st.code().unwrap_or(101));
    let (stdout, stdout_truncated) = out.join().unwrap_or_default();
    let (stderr, stderr_truncated) = err.join().unwrap_or_default();
    rep.finish(
        "run",
        code == 0,
        &format!(
            ",\"executable\":{},\"exitCode\":{code},\"stdout\":{},\"stderr\":{},\"stdoutTruncated\":{stdout_truncated},\"stderrTruncated\":{stderr_truncated}",
            json_string(&exe.display().to_string()),
            json_string(&stdout),
            json_string(&stderr)
        ),
    );
    ExitCode::from(code as u8)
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
    let cmd = args.first().map(String::as_str);
    if let Some(c @ ("build" | "run" | "test" | "query")) = cmd {
        if report::wants_json(&args[1..]) {
            report::json_panics(c.to_string());
        }
    }
    match cmd {
        Some("--version" | "-V") => {
            println!("mobius {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") | None => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        Some("check") => check(&args[1..]),
        Some("build") => build(&args[1..]),
        Some("run") => run(&args[1..]),
        Some("test") => test::test(&args[1..]),
        Some("query") => query::query(&args[1..]),
        Some(cmd) => {
            eprintln!("mobius: command `{}` is not implemented yet", shown(cmd));
            ExitCode::from(2)
        }
    }
}
