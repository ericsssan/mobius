//! `mobius check`: output snapshots, exit codes and the eval cases under docs/eval.
//! Run with `UPDATE_SNAPSHOTS=1` to rewrite the snapshots.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn mobius(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(dir)
        .args(args)
        .env_remove("NO_COLOR")
        .output()
        .expect("run mobius")
}

fn snapshots() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots")
}

fn assert_snapshot(name: &str, actual: &str) {
    let path = snapshots().join(name);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        actual, expected,
        "{name} differs (UPDATE_SNAPSHOTS=1 to rewrite)"
    );
}

#[test]
fn human_output() {
    let out = mobius(&snapshots(), &["check", "input.mob"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_snapshot("input.txt", &String::from_utf8(out.stderr).unwrap());
}

#[test]
fn json_output() {
    let out = mobius(&snapshots(), &["check", "--json", "input.mob"]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.starts_with("{\"version\":1,"));
    assert_snapshot("input.json", &stdout);
}

#[test]
fn clean_file_exits_zero() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/eval/tasks/101-newline-continuation/reference/src");
    let out = mobius(&dir, &["check", "--json", "main.mob"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("\"summary\":{\"errors\":0,\"warnings\":0}")
    );
    let out = mobius(&dir, &["check", "main.mob"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
}

#[test]
fn usage_errors_exit_two() {
    let dir = snapshots();
    assert_eq!(mobius(&dir, &["check"]).status.code(), Some(2));
    assert_eq!(
        mobius(&dir, &["check", "missing.mob"]).status.code(),
        Some(2)
    );
    assert_eq!(
        mobius(&dir, &["check", "--bogus", "input.mob"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        mobius(&dir, &["check", "--explain", "E9999"]).status.code(),
        Some(2)
    );
}

#[test]
fn explain() {
    let out = mobius(&snapshots(), &["check", "--explain", "E0005"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("E0005: pipe into something that is not a call"));
}

fn expect_codes(task_toml: &str) -> Vec<String> {
    let line = task_toml
        .lines()
        .find(|l| l.starts_with("expect_codes"))
        .expect("expect_codes in task.toml");
    let list = &line[line.find('[').unwrap() + 1..line.rfind(']').unwrap()];
    list.split(',')
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Check-graded eval tasks: the starter fails with exactly the listed codes
/// and the reference solution passes.
#[test]
fn eval_tasks() {
    let tasks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/eval/tasks");
    let mut n = 0;
    for entry in std::fs::read_dir(&tasks).unwrap() {
        let dir = entry.unwrap().path();
        let toml = std::fs::read_to_string(dir.join("task.toml")).unwrap();
        if !toml.contains("grade = \"check\"") {
            continue;
        }
        n += 1;
        let starter = mobius(&dir.join("starter/src"), &["check", "--json", "main.mob"]);
        assert_eq!(starter.status.code(), Some(1), "{}", dir.display());
        let json = String::from_utf8(starter.stdout).unwrap();
        let codes: Vec<String> = json
            .match_indices("{\"code\":\"")
            .map(|(i, m)| json[i + m.len()..i + m.len() + 5].to_string())
            .collect();
        assert_eq!(codes, expect_codes(&toml), "{}", dir.display());
        let reference = mobius(&dir.join("reference/src"), &["check", "main.mob"]);
        assert_eq!(
            reference.status.code(),
            Some(0),
            "{}: {}",
            dir.display(),
            String::from_utf8_lossy(&reference.stderr)
        );
    }
    assert!(n >= 3);
}
