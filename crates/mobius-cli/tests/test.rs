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
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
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

    let r = mobius_test("filtered-none", MIXED, &["nothing matches"]);
    assert_eq!(r.code, Some(0));
    assert!(
        r.stdout
            .ends_with("0 passed; 0 failed; 0 skipped; 3 filtered out\n"),
        "{}",
        r.stdout
    );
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
fn unknown_options_and_json_are_usage_errors() {
    for args in [&["--json"][..], &["--seeds", "3"], &["a", "b"]] {
        let r = mobius_test("usage", "test \"t\" {\n    assert(true)\n}\n", args);
        assert_eq!(r.code, Some(2), "{args:?}: {}", r.stderr);
    }
}
