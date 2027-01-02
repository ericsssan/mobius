//! `mobius test` (spec §17): tests are discovered, built one executable
//! each, run, and reported per test; any failure or skip exits 1.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Write a package named `name` with `src/main.mob`.
fn package(name: &str, src: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("test")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("mobius.toml"),
        format!("[package]\nname = \"{name}\"\n"),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.mob"), src).unwrap();
    dir
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn mobius_test(name: &str, src: &str, args: &[&str]) -> Run {
    let dir = package(name, src);
    test_package(&dir, args)
}

fn test_package(dir: &Path, args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(dir)
        .arg("test")
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run mobius");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

const MIXED: &str = r#"fn add(a: i32, b: i32) i32 = a + b

error Bad { Nope }

fn fails() Bad!i32 = error.Nope

test "add small" {
    assert(add(1, 2) == 3)
    assertEq(add(1, 2), 3)
    assertEq("a${add(1, 1)}", "a2")
    caps.stdio.stdout().print("quiet when passing")
}

test "add wrong" {
    print("shown on failure")
    assertEq(add(1, 2), 4)
}

test "returns an error" {
    let x = try fails()
    assertEq(x, 1)
}
"#;

#[test]
fn passing_tests_exit_zero_and_hide_their_output() {
    let r = mobius_test(
        "passing",
        "fn sq(x: i64) i64 = x * x\n\ntest \"squares\" {\n    assertEq(sq(4), 16)\n    print(\"hidden\")\n}\n\ntest \"bools\" {\n    assertEq(sq(2) > 3, true)\n}\n",
        &[],
    );
    assert_eq!(
        r.code,
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        r.stdout,
        r.stderr
    );
    assert_eq!(
        r.stdout,
        "running 2 tests\ntest \"squares\" ... ok\ntest \"bools\" ... ok\n\ntest result: ok. 2 passed; 0 failed; 0 skipped; 0 filtered out\n"
    );
}

#[test]
fn test_blocks_use_imported_distinct_integers() {
    let dir = package(
        "fare",
        r#"import fare.tariff as tariff

test "two-zone fare" {
    let fare: tariff.Cents = tariff.tripFare(2)
    assertEq(fare as u64, 275)
}
"#,
    );
    std::fs::write(
        dir.join("src/tariff.mob"),
        r#"pub distinct Cents = u64

pub fn tripFare(zones: u64) Cents = (125 + 75 * zones) as Cents

test "base fare" {
    assertEq(tripFare(0) as u64, 125)
}
"#,
    )
    .unwrap();
    let r = test_package(&dir, &[]);
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
    assert!(r.stdout.contains("test \"two-zone fare\" ... ok\n"));
    assert!(r.stdout.contains("test \"base fare\" ... ok\n"));
}

#[test]
fn failing_tests_exit_one_with_their_output() {
    let r = mobius_test("failing", MIXED, &[]);
    assert_eq!(r.code, Some(1), "stderr:\n{}", r.stderr);
    assert!(
        r.stdout.contains("test \"add small\" ... ok\n"),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains("test \"add wrong\" ... FAILED\n"),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout.contains("test \"returns an error\" ... FAILED\n"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("main.mob:14:1 panicked ----\nshown on failure\npanic: assertEq failed\n  left: 3\n right: 4\n"), "{}", r.stdout);
    assert!(
        r.stdout
            .contains("main.mob:19:1 returned an error ----\nerror: Nope\n"),
        "{}",
        r.stdout
    );
    assert!(!r.stdout.contains("quiet when passing"), "{}", r.stdout);
    assert!(
        r.stdout
            .ends_with("test result: FAILED. 1 passed; 2 failed; 0 skipped; 0 filtered out\n"),
        "{}",
        r.stdout
    );
}

#[test]
fn a_filter_selects_tests_by_name_substring() {
    let r = mobius_test("filtered", MIXED, &["add"]);
    assert_eq!(r.code, Some(1), "stderr:\n{}", r.stderr);
    assert!(!r.stdout.contains("returns an error"), "{}", r.stdout);
    assert!(
        r.stdout
            .ends_with("1 passed; 1 failed; 0 skipped; 1 filtered out\n"),
        "{}",
        r.stdout
    );

    let r = mobius_test("filtered-pass", MIXED, &["small"]);
    assert_eq!(r.code, Some(0), "stdout:\n{}", r.stdout);
    assert!(
        r.stdout
            .starts_with("running 1 test\ntest \"add small\" ... ok\n"),
        "{}",
        r.stdout
    );
    assert!(
        r.stdout
            .ends_with("1 passed; 0 failed; 0 skipped; 2 filtered out\n"),
        "{}",
        r.stdout
    );
}

#[test]
fn a_filter_matching_nothing_fails_and_no_tests_warns() {
    let r = mobius_test("filtered-none", MIXED, &["nothing matches"]);
    assert_eq!(r.code, Some(1), "{}", r.stdout);
    assert!(
        r.stderr
            .contains("no test name contains `nothing matches` (3 filtered out)"),
        "{}",
        r.stderr
    );

    let r = mobius_test("no-tests", "fn f() i32 = 1\n", &[]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(
        r.stderr.contains("warning: the package has no tests"),
        "{}",
        r.stderr
    );
}

#[test]
fn a_test_over_its_time_limit_is_killed_and_fails() {
    let r = mobius_test(
        "timeout",
        "test \"spins\" {\n    print(\"started\")\n    while true {\n    }\n}\n",
        &["--timeout", "1"],
    );
    assert_eq!(r.code, Some(1), "{}", r.stderr);
    assert!(
        r.stdout
            .contains("test \"spins\" ... FAILED (timed out after 1 s)\n"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("started\n"), "{}", r.stdout);
    for bad in ["0", "x"] {
        let r = mobius_test(
            "timeout-usage",
            "test \"t\" {\n    assert(true)\n}\n",
            &["--timeout", bad],
        );
        assert_eq!(r.code, Some(2));
    }
}

#[test]
fn each_result_line_is_printed_when_its_test_finishes() {
    use std::io::BufRead;
    let dir = package(
        "streaming",
        "test \"fast\" {\n    assert(true)\n}\n\ntest \"slow\" {\n    while true {\n    }\n}\n",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .args(["test", "--timeout", "20"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines();
    loop {
        let l = lines.next().expect("a line").unwrap();
        if l == "test \"fast\" ... ok" {
            break;
        }
    }
    // The slow test is still running when the fast one has been reported.
    assert!(child.try_wait().unwrap().is_none());
    child.kill().unwrap();
    let _ = child.wait();
}

#[test]
fn test_output_is_capped_and_escaped() {
    let line = "x".repeat(100);
    let src = format!(
        "test \"loud\" {{\n    print(\"\\u{{1b}}[31mred\")\n    for i in 0..20000 {{\n        print(\"{line}\")\n    }}\n    assert(false)\n}}\n"
    );
    let r = mobius_test("loud", &src, &[]);
    assert_eq!(r.code, Some(1), "{}", r.stderr);
    assert!(
        r.stdout.contains("[output truncated at 1 MiB]"),
        "{}",
        r.stdout.len()
    );
    assert!(r.stdout.len() < (1 << 20) + 4096, "{}", r.stdout.len());
    assert!(!r.stdout.contains('\u{1b}'));
    assert!(r.stdout.contains("?[31mred"), "{}", &r.stdout[..300]);
}

#[test]
fn duplicate_test_names_are_a_check_error() {
    let r = mobius_test(
        "duplicate",
        "test \"same\" {\n    assert(true)\n}\n\ntest \"same\" {\n    assert(true)\n}\n",
        &[],
    );
    assert_eq!(r.code, Some(1));
    assert!(r.stderr.contains("E1807"), "{}", r.stderr);
    assert!(r.stderr.contains("main.mob:1"), "{}", r.stderr);
    assert!(!r.stdout.contains("running"), "{}", r.stdout);
}

#[test]
fn a_skipped_test_fails_the_run() {
    let r = mobius_test(
        "skipped",
        "test \"later\" {\n    skip(\"needs M2\")\n}\n",
        &[],
    );
    assert_eq!(r.code, Some(1));
    assert!(
        r.stdout.contains("test \"later\" ... skipped\n"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("skipped: needs M2\n"), "{}", r.stdout);
    assert!(r.stdout.contains("error[E1707]"), "{}", r.stdout);
}

#[test]
fn a_package_with_check_errors_runs_nothing() {
    let r = mobius_test(
        "check-error",
        "test \"t\" {\n    print(\"ran\")\n    assertEq(1, \"one\")\n}\n",
        &[],
    );
    assert_eq!(r.code, Some(1));
    assert!(r.stderr.contains("E0401"), "{}", r.stderr);
    assert!(!r.stdout.contains("ran"), "{}", r.stdout);
    assert!(!r.stdout.contains("running"), "{}", r.stdout);
}

#[test]
fn tests_get_no_file_system_before_the_sandbox() {
    let r = mobius_test(
        "fs-gap",
        "test \"reads\" {\n    let t = try caps.fs.readToString(\"mobius.toml\")\n    assert(t.len() > 0)\n}\n",
        &[],
    );
    assert_eq!(r.code, Some(1));
    assert!(r.stderr.contains("E1805"), "{}", r.stderr);
    assert!(!r.stdout.contains("running"), "{}", r.stdout);
}

#[test]
fn test_blocks_use_their_capabilities() {
    let r = mobius_test(
        "caps",
        "test \"env\" {\n    match caps.env.get(\"MOBIUS_E2E_UNSET\") {\n        \
         Some(_) => assert(false),\n        None => {}\n    }\n}\n",
        &[],
    );
    assert_eq!(r.code, Some(0), "{}\n{}", r.stdout, r.stderr);
}

#[test]
fn unsupported_test_kinds_fail_the_build() {
    let r = mobius_test(
        "deterministic",
        "test \"sim\" deterministic {\n    assert(true)\n}\n",
        &[],
    );
    assert_eq!(r.code, Some(1), "stdout:\n{}", r.stdout);
    assert!(
        r.stderr.contains("E1805") && r.stderr.contains("deterministic"),
        "{}",
        r.stderr
    );
}

#[test]
fn unknown_options_are_usage_errors() {
    for args in [&["--seeds", "3"][..], &["a", "b"]] {
        let r = mobius_test("usage", "test \"t\" {\n    assert(true)\n}\n", args);
        assert_eq!(r.code, Some(2), "{args:?}: {}", r.stderr);
    }
}

#[test]
fn a_run_removes_directories_left_by_dead_runs_only() {
    let src = "test \"t\" {\n    assert(true)\n}\n";
    let dir = package("stale", src);
    let runs = dir.join("target/test");
    std::fs::create_dir_all(&runs).unwrap();
    // A pid far above any real one is not alive; our own is.
    let dead = runs.join("run-99999999-1");
    let live = runs.join(format!("run-{}-1", std::process::id()));
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::create_dir_all(&live).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .arg("test")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(!dead.exists());
    assert!(live.exists());
    // The run's own directory is gone too.
    let left: Vec<_> = std::fs::read_dir(&runs).unwrap().flatten().collect();
    assert_eq!(left.len(), 1);
}
