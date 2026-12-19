//! `mobius test [filter]` (spec §17): build every test of the package whose
//! name contains `filter` into its own executable and run each in its own
//! process.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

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
    filter: String,
}

fn usage(msg: &str) -> ExitCode {
    eprintln!(
        "mobius: {}\n\nUsage: mobius test [--release] [<filter>]",
        shown(msg)
    );
    ExitCode::from(2)
}

fn parse(args: &[String]) -> Result<TestArgs, ExitCode> {
    let mut t = TestArgs {
        release: false,
        filter: String::new(),
    };
    let mut filter = None;
    for a in args {
        match a.as_str() {
            "--release" => t.release = true,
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
    if let Some(f) = filter {
        t.filter = f;
    }
    Ok(t)
}

pub fn test(args: &[String]) -> ExitCode {
    let t = match parse(args) {
        Ok(t) => t,
        Err(code) => return code,
    };
    match run_tests(".", &t) {
        Ok(summary) => {
            report_human(&summary);
            if summary.ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(code) => code,
    }
}

/// Check the package, build the selected tests and run them. Nothing runs
/// unless the package checks and every selected test builds.
fn run_tests(dir: &str, t: &TestArgs) -> Result<Summary, ExitCode> {
    let c = check_for_build(dir)?;
    let tests = mobius_ir::discover_tests(&c.modules);
    let selected: Vec<usize> = (0..tests.len())
        .filter(|&i| tests[i].name.contains(&t.filter))
        .collect();
    let target = Path::new(dir).join("target");
    if std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
        eprintln!(
            "mobius: refusing to build: {} is a symbolic link",
            shown(&target.display().to_string())
        );
        return Err(ExitCode::from(1));
    }
    let target = target.join("test");
    let mut exes: Vec<PathBuf> = Vec::new();
    for &i in &selected {
        let opts = mobius_ir::BuildOptions {
            release: t.release,
            test: Some(i),
        };
        let prog = lower(dir, &c, opts)?;
        exes.push(emit(&prog, &target, &format!("{}-{i}", c.name))?);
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
        results.push(run_one(dir, exe, decl.name.clone(), location));
    }
    Ok(Summary {
        filtered_out: tests.len() - selected.len(),
        results,
    })
}

fn run_one(dir: &str, exe: &Path, name: String, location: String) -> TestResult {
    let out = Command::new(exe)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output();
    let (outcome, reason, output) = match out {
        Ok(o) => {
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            let (outcome, reason) = match o.status.code() {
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
            (outcome, reason, text)
        }
        Err(e) => (
            Outcome::Failed,
            format!("could not be started: {e}"),
            String::new(),
        ),
    };
    TestResult {
        name,
        location,
        outcome,
        reason,
        output,
    }
}

/// The human report on stdout: one line per test, then the output of each
/// test that did not pass, then a summary line.
fn report_human(s: &Summary) {
    let n = s.results.len();
    println!("running {n} test{}", if n == 1 { "" } else { "s" });
    for r in &s.results {
        let status = match r.outcome {
            Outcome::Passed => "ok",
            Outcome::Failed => "FAILED",
            Outcome::Skipped => "skipped",
        };
        println!("test {:?} ... {status}", shown(&r.name));
    }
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
