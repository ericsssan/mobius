//! `mobius test [filter]` (spec §17): build every test of the package whose
//! name contains `filter` into its own executable and run each in its own
//! process.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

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
    /// `path:line:col` of the `test` keyword.
    pub location: String,
    pub outcome: Outcome,
    /// Why it failed (`panicked`, `returned an error`, ...); empty on a pass.
    pub reason: String,
    /// What the test wrote to stdout, then stderr.
    pub output: String,
}

/// A whole run: the results of the selected tests, in source order.
pub struct Summary {
    pub results: Vec<TestResult>,
    pub filtered_out: usize,
}

impl Summary {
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

fn usage(msg: &str) -> ExitCode {
    eprintln!(
        "mobius: {}\n\nUsage: mobius test [--release] [--timeout <seconds>] [<filter>]",
        shown(msg)
    );
    ExitCode::from(2)
}

fn parse(args: &[String]) -> Result<TestArgs, ExitCode> {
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
                _ => return Err(usage("`--timeout` needs a whole number of seconds above 0")),
            },
            // Nothing is sandboxed before M2 (spec §10), so there is
            // nothing to turn off yet.
            "--no-sandbox" => {}
            "--json" => {
                return Err(usage("`mobius test --json` is not implemented yet"));
            }
            s if s.starts_with('-') && s != "-" => {
                return Err(usage(&format!("unknown option `{s}`")));
            }
            s => {
                if filter.is_some() {
                    return Err(usage("`test` takes one filter"));
                }
                filter = Some(s.to_string());
            }
        }
    }
    t.filter = filter;
    Ok(t)
}

pub fn test(args: &[String]) -> ExitCode {
    let t = match parse(args) {
        Ok(t) => t,
        Err(code) => return code,
    };
    let summary = match run_tests(".", &t, &mut print_line) {
        Ok(s) => s,
        Err(code) => return code,
    };
    report_human(&summary);
    if summary.results.is_empty() {
        return match &t.filter {
            // A filter that selects nothing is most likely a typo.
            Some(f) => {
                eprintln!(
                    "mobius: no test name contains `{}` ({} filtered out)",
                    shown(f),
                    summary.filtered_out
                );
                ExitCode::from(1)
            }
            None => {
                eprintln!("mobius: warning: the package has no tests");
                ExitCode::SUCCESS
            }
        };
    }
    if summary.ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Check the package, build the selected tests and run them, calling
/// `done` as each test finishes. Nothing runs unless the package checks and
/// every selected test builds.
fn run_tests(
    dir: &str,
    t: &TestArgs,
    done: &mut dyn FnMut(&TestResult),
) -> Result<Summary, ExitCode> {
    let c = check_for_build(dir)?;
    let tests = mobius_ir::discover_tests(&c.modules);
    let filter = t.filter.as_deref().unwrap_or("");
    let selected: Vec<usize> = (0..tests.len())
        .filter(|&i| tests[i].name.contains(filter))
        .collect();
    let target = Path::new(dir).join("target");
    for p in [target.clone(), target.join("test")] {
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            eprintln!(
                "mobius: refusing to build: {} is a symbolic link",
                shown(&p.display().to_string())
            );
            return Err(ExitCode::from(1));
        }
    }
    // A fresh directory per run: a stale or concurrent build never runs.
    remove_stale_runs(&target.join("test"));
    let run_dir = RunDir::new(&target.join("test"))?;
    let mut exes: Vec<PathBuf> = Vec::new();
    for &i in &selected {
        let opts = mobius_ir::BuildOptions {
            release: t.release,
            test: Some(i),
        };
        let prog = lower(dir, &c, opts)?;
        exes.push(emit(&prog, &run_dir.0, &format!("{}-{i}", c.name))?);
    }
    if !selected.is_empty() {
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
        let location = {
            let before = &src.src[..decl.span.start];
            let line = before.matches('\n').count() + 1;
            let col = decl.span.start - before.rfind('\n').map_or(0, |n| n + 1) + 1;
            format!("{}:{line}:{col}", src.path)
        };
        let r = run_one(dir, exe, decl.name.clone(), location, t.timeout);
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
    fn new(parent: &Path) -> Result<RunDir, ExitCode> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let p = parent.join(format!("run-{}-{nanos}", std::process::id()));
        // `create_dir` (not `_all`) on the leaf fails if it already exists.
        let made = std::fs::create_dir_all(parent).and_then(|()| std::fs::create_dir(&p));
        if let Err(e) = made {
            eprintln!(
                "mobius: cannot create {}: {}",
                shown(&p.display().to_string()),
                shown(&e.to_string())
            );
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
fn capped(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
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
        s
    })
}

fn run_one(dir: &str, exe: &Path, name: String, location: String, limit: Duration) -> TestResult {
    let fail = |reason: String, output: String| TestResult {
        name: name.clone(),
        location: location.clone(),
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
        Err(e) => return fail(format!("could not be started: {e}"), String::new()),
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
    let mut output = out.join().unwrap_or_default();
    output.push_str(&err.join().unwrap_or_default());
    let Some(status) = status else {
        return fail(format!("timed out after {} s", limit.as_secs()), output);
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
        name,
        location,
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
                shown(&r.location),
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
