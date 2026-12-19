//! `mobius test [filter]` (spec §17): build every test of the package whose
//! name contains `filter` into its own executable and run each in its own
//! process.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use mobius_diagnostics::json_string;

use crate::report::{self, Reporter};
use crate::{check_for_build, emit, lower, shown};

/// How one test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
}

/// The result of one test, independent of how it is reported.
pub struct TestResult {
    pub name: String,
    /// Where the `test` keyword is: path, 1-based line and column.
    pub file: String,
    pub line: usize,
    pub col: usize,
    pub outcome: Outcome,
    /// Why it failed (`panicked`, `returned an error`, ...); empty on a pass.
    pub reason: String,
    /// What the test wrote to stdout, then stderr.
    pub output: String,
    /// Whether stdout or stderr went over the 1 MiB cap.
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

/// A whole run: the results of the selected tests, in source order.
pub struct Summary {
    pub results: Vec<TestResult>,
    pub filtered_out: usize,
}

impl TestResult {
    /// `path:line:col` of the `test` keyword.
    pub fn location(&self) -> String {
        format!("{}:{}:{}", self.file, self.line, self.col)
    }
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Skipped => "skipped",
        }
    }
}

impl Summary {
    /// The `tests` and `totals` fields of `mobius test --json` (§20.3).
    fn json_fields(&self) -> String {
        let tests: Vec<String> = self
            .results
            .iter()
            .map(|r| {
                format!(
                    "{{\"name\":{},\"file\":{},\"line\":{},\"col\":{},\"outcome\":\"{}\",\"reason\":{},\"output\":{},\"stdoutTruncated\":{},\"stderrTruncated\":{}}}",
                    json_string(&r.name),
                    json_string(&r.file),
                    r.line,
                    r.col,
                    r.outcome.as_str(),
                    json_string(&r.reason),
                    json_string(&r.output),
                    r.stdout_truncated,
                    r.stderr_truncated
                )
            })
            .collect();
        format!(
            ",\"tests\":[{}],\"totals\":{{\"passed\":{},\"failed\":{},\"skipped\":{},\"filteredOut\":{}}}",
            tests.join(","),
            self.count(Outcome::Passed),
            self.count(Outcome::Failed),
            self.count(Outcome::Skipped),
            self.filtered_out
        )
    }

    fn count(&self, o: Outcome) -> usize {
        self.results.iter().filter(|r| r.outcome == o).count()
    }

    /// A failed or skipped test fails the run (§17: tests are never skipped
    /// silently, and the trust file's `allowSkip` arrives in M2).
    pub fn ok(&self) -> bool {
        self.count(Outcome::Passed) == self.results.len()
    }
}

struct TestArgs {
    release: bool,
    filter: Option<String>,
    timeout: Duration,
}

/// Default per-test time limit (`--timeout <seconds>` changes it).
const DEFAULT_TIMEOUT: u64 = 60;

/// Each of a test's stdout and stderr is kept up to this size.
const OUTPUT_CAP: usize = 1 << 20;

const NO_TESTS: &str =
    ",\"tests\":[],\"totals\":{\"passed\":0,\"failed\":0,\"skipped\":0,\"filteredOut\":0}";

fn usage(msg: &str, rep: &mut Reporter) -> ExitCode {
    if rep.json {
        rep.error(report::USAGE, msg);
        rep.finish("test", false, NO_TESTS);
    } else {
        eprintln!(
            "mobius: {}\n\nUsage: mobius test [--release] [--timeout <seconds>] [--json] [<filter>]",
            shown(msg)
        );
    }
    ExitCode::from(2)
}

fn parse(args: &[String], rep: &mut Reporter) -> Result<TestArgs, ExitCode> {
    let mut t = TestArgs {
        release: false,
        filter: None,
        timeout: Duration::from_secs(DEFAULT_TIMEOUT),
    };
    let mut filter = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--release" => t.release = true,
            "--timeout" => match it.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(n) if n > 0 => t.timeout = Duration::from_secs(n),
                _ => {
                    return Err(usage(
                        "`--timeout` needs a whole number of seconds above 0",
                        rep,
                    ));
                }
            },
            // Nothing is sandboxed before M2 (spec §10), so there is
            // nothing to turn off yet.
            "--no-sandbox" => {}
            "--json" => {}
            s if s.starts_with('-') && s != "-" => {
                return Err(usage(&format!("unknown option `{s}`"), rep));
            }
            s => {
                if filter.is_some() {
                    return Err(usage("`test` takes one filter", rep));
                }
                filter = Some(s.to_string());
            }
        }
    }
    t.filter = filter;
    Ok(t)
}

pub fn test(args: &[String]) -> ExitCode {
    let mut rep = Reporter::new(report::wants_json(args));
    let t = match parse(args, &mut rep) {
        Ok(t) => t,
        Err(code) => return code,
    };
    let json = rep.json;
    let mut quiet = |_: &TestResult| {};
    let done: &mut dyn FnMut(&TestResult) = if json { &mut quiet } else { &mut print_line };
    let summary = match run_tests(".", &t, done, &mut rep) {
        Ok(s) => s,
        Err(code) => {
            rep.finish("test", false, NO_TESTS);
            return code;
        }
    };
    if !json {
        report_human(&summary);
    }
    let code = if summary.results.is_empty() {
        match &t.filter {
            // A filter that selects nothing is most likely a typo.
            Some(f) => {
                rep.error(
                    report::NOT_FOUND,
                    &format!(
                        "no test name contains `{f}` ({} filtered out)",
                        summary.filtered_out
                    ),
                );
                1
            }
            None => {
                if !json {
                    eprintln!("mobius: warning: the package has no tests");
                }
                0
            }
        }
    } else if summary.ok() {
        0
    } else {
        1
    };
    rep.finish("test", code == 0, &summary.json_fields());
    ExitCode::from(code)
}

/// Check the package, build the selected tests and run them, calling
/// `done` as each test finishes. Nothing runs unless the package checks and
/// every selected test builds.
fn run_tests(
    dir: &str,
    t: &TestArgs,
    done: &mut dyn FnMut(&TestResult),
    rep: &mut Reporter,
) -> Result<Summary, ExitCode> {
    let c = check_for_build(dir, rep)?;
    let tests = mobius_ir::discover_tests(&c.modules);
    let filter = t.filter.as_deref().unwrap_or("");
    let selected: Vec<usize> = (0..tests.len())
        .filter(|&i| tests[i].name.contains(filter))
        .collect();
    let target = Path::new(dir).join("target");
    for p in [target.clone(), target.join("test")] {
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            rep.error(
                report::IO,
                &format!("refusing to build: {} is a symbolic link", p.display()),
            );
            return Err(ExitCode::from(1));
        }
    }
    // A fresh directory per run: a stale or concurrent build never runs.
    remove_stale_runs(&target.join("test"));
    let run_dir = RunDir::new(&target.join("test"), rep)?;
    let mut exes: Vec<PathBuf> = Vec::new();
    for &i in &selected {
        let opts = mobius_ir::BuildOptions {
            release: t.release,
            test: Some(i),
        };
        let prog = lower(dir, &c, opts, rep)?;
        exes.push(emit(&prog, &run_dir.0, &format!("{}-{i}", c.name), rep)?);
    }
    if !selected.is_empty() && !rep.json {
        println!(
            "running {} test{}",
            selected.len(),
            if selected.len() == 1 { "" } else { "s" }
        );
    }
    let mut results = Vec::new();
    for (&i, exe) in selected.iter().zip(&exes) {
        let decl = &tests[i];
        let src = &c.sources[decl.module];
        let (line, col) = mobius_diagnostics::LineIndex::new(&src.src).line_col(decl.span.start);
        let at = (src.path.clone(), line, col);
        let r = run_one(dir, exe, decl.name.clone(), at, t.timeout);
        done(&r);
        results.push(r);
    }
    Ok(Summary {
        filtered_out: tests.len() - selected.len(),
        results,
    })
}

/// Remove `run-<pid>-*` directories left by an interrupted run (Ctrl-C
/// skips [`RunDir`]'s cleanup), but only when that process is gone.
fn remove_stale_runs(parent: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix("run-"))
            .and_then(|n| n.split('-').next())
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && pid != std::process::id() && !alive(pid) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Whether process `pid` exists. Anything unclear counts as alive, so a
/// live run's directory is never removed.
#[cfg(unix)]
fn alive(pid: u32) -> bool {
    match Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
    {
        Ok(o) if o.status.success() => true,
        // `kill -0` fails for a missing process with "No such process"; a
        // process of another user fails with "Operation not permitted".
        Ok(o) => !String::from_utf8_lossy(&o.stderr)
            .to_ascii_lowercase()
            .contains("no such process"),
        Err(_) => true,
    }
}

#[cfg(not(unix))]
fn alive(_pid: u32) -> bool {
    true
}

/// Kill a timed-out test and everything it started: on Unix each test is
/// its own process group.
fn kill_test(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// `target/test/run-<pid>-<nanos>`, removed when the run ends.
struct RunDir(PathBuf);

impl RunDir {
    fn new(parent: &Path, rep: &mut Reporter) -> Result<RunDir, ExitCode> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let p = parent.join(format!("run-{}-{nanos}", std::process::id()));
        // `create_dir` (not `_all`) on the leaf fails if it already exists.
        let made = std::fs::create_dir_all(parent).and_then(|()| std::fs::create_dir(&p));
        if let Err(e) = made {
            rep.error(report::IO, &format!("cannot create {}: {e}", p.display()));
            return Err(ExitCode::from(1));
        }
        Ok(RunDir(p))
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Read a stream to its end, keeping at most [`OUTPUT_CAP`] bytes.
/// Also says whether anything was cut off.
pub fn capped(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<(String, bool)> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 8192];
        let mut truncated = false;
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = OUTPUT_CAP - kept.len();
                    if n > room {
                        truncated = true;
                    }
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
        let mut s = String::from_utf8_lossy(&kept).into_owned();
        if truncated {
            if !s.ends_with('\n') {
                s.push('\n');
            }
            s.push_str("[output truncated at 1 MiB]\n");
        }
        (s, truncated)
    })
}

fn run_one(
    dir: &str,
    exe: &Path,
    name: String,
    (file, line, col): (String, usize, usize),
    limit: Duration,
) -> TestResult {
    let fail = |reason: String, output: String, (so, se): (bool, bool)| TestResult {
        stdout_truncated: so,
        stderr_truncated: se,
        name: name.clone(),
        file: file.clone(),
        line,
        col,
        outcome: Outcome::Failed,
        reason,
        output,
    };
    let mut cmd = Command::new(exe);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return fail(
                format!("could not be started: {e}"),
                String::new(),
                (false, false),
            );
        }
    };
    let out = capped(child.stdout.take().expect("piped stdout"));
    let err = capped(child.stderr.take().expect("piped stderr"));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() >= limit => {
                kill_test(&mut child);
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                break child.wait().ok();
            }
        }
    };
    let (mut output, stdout_truncated) = out.join().unwrap_or_default();
    let (err_text, stderr_truncated) = err.join().unwrap_or_default();
    output.push_str(&err_text);
    let truncated = (stdout_truncated, stderr_truncated);
    let Some(status) = status else {
        return fail(
            format!("timed out after {} s", limit.as_secs()),
            output,
            truncated,
        );
    };
    let (outcome, reason) = match status.code() {
        Some(0) => (Outcome::Passed, String::new()),
        Some(c) if c == i32::from(mobius_ir::SKIP_EXIT) => {
            (Outcome::Skipped, "skipped".to_string())
        }
        Some(1) => (Outcome::Failed, "returned an error".to_string()),
        Some(101) => (Outcome::Failed, "panicked".to_string()),
        Some(c) => (Outcome::Failed, format!("exited with code {c}")),
        // Killed by a signal, e.g. a stack overflow (spec §19).
        None => (Outcome::Failed, "was killed by a signal".to_string()),
    };
    TestResult {
        stdout_truncated: truncated.0,
        stderr_truncated: truncated.1,
        name,
        file,
        line,
        col,
        outcome,
        reason,
        output,
    }
}

/// One line per test, printed as soon as it finishes.
fn print_line(r: &TestResult) {
    use std::io::Write;
    let status = match r.outcome {
        Outcome::Passed => "ok".to_string(),
        Outcome::Failed if r.reason.starts_with("timed out") => format!("FAILED ({})", r.reason),
        Outcome::Failed => "FAILED".to_string(),
        Outcome::Skipped => "skipped".to_string(),
    };
    println!("test {:?} ... {status}", shown(&r.name));
    let _ = std::io::stdout().flush();
}

/// The end of the human report on stdout: the output of each test that did
/// not pass (control characters escaped), then a summary line.
fn report_human(s: &Summary) {
    let bad: Vec<&TestResult> = s
        .results
        .iter()
        .filter(|r| r.outcome != Outcome::Passed)
        .collect();
    if !bad.is_empty() {
        println!();
        for r in &bad {
            println!(
                "---- {:?} at {} {} ----",
                shown(&r.name),
                shown(&r.location()),
                r.reason
            );
            print!("{}", shown(&r.output));
            if !r.output.is_empty() && !r.output.ends_with('\n') {
                println!();
            }
        }
    }
    let skipped = s.count(Outcome::Skipped);
    if skipped > 0 {
        println!();
        println!(
            "error[E1707]: {skipped} test{} skipped; a skipped test fails the run (spec §17), and the trust file's `allowSkip` is not supported until M2",
            if skipped == 1 { " was" } else { "s were" }
        );
    }
    println!();
    println!(
        "test result: {}. {} passed; {} failed; {skipped} skipped; {} filtered out",
        if s.ok() { "ok" } else { "FAILED" },
        s.count(Outcome::Passed),
        s.count(Outcome::Failed),
        s.filtered_out
    );
}
