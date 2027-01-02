//! The order in which the parts of a call run (spec §2.1, §2.4), seen in the
//! output of compiled programs.

use std::path::Path;
use std::process::Command;

/// `mobius run` a one-module package and return its stdout.
fn stdout_of(name: &str, src: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("eval_order")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("mobius.toml"),
        format!("[package]\nname = \"{name}\"\n"),
    )
    .unwrap();
    std::fs::write(dir.join("src/main.mob"), src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .arg("run")
        .env("NO_COLOR", "1")
        .output()
        .expect("run mobius");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// `C` and functions that print when they run.
const PRELUDE: &str = r#"
struct C { tag: i64 }

fn say(s: &str, v: i64) i64 {
    print(s)
    v
}

fn make(tag: i64) C {
    print("receiver")
    C { tag: tag }
}

impl C {
    fn two(self, a: i64, b: i64) void {
        print("run ${self.tag}: ${a} ${b}")
    }

    fn three(self, x: i64, y: i64 = say("default y", 8), z: i64 = 0) void {
        print("run ${self.tag}: ${x} ${y} ${z}")
    }
}
"#;

fn check(name: &str, main: &str, want: &[&str]) {
    let got = stdout_of(name, &format!("{main}\n{PRELUDE}"));
    assert_eq!(got.lines().collect::<Vec<_>>(), want);
}

#[test]
fn named_arguments_run_after_the_receiver_as_written() {
    check(
        "named",
        r#"pub fn main() {
    make(1).two(b: say("b", 2), a: say("a", 1))
}"#,
        &["receiver", "b", "a", "run 1: 1 2"],
    );
}

#[test]
fn a_piped_value_runs_before_the_receiver() {
    check(
        "pipe_struct",
        r#"pub fn main() {
    say("piped", 5) |> make(1).two(say("arg", 6))
}"#,
        &["piped", "receiver", "arg", "run 1: 5 6"],
    );
}

#[test]
fn a_piped_value_runs_before_a_built_in_receiver() {
    check(
        "pipe_builtin",
        r#"import std.io
import std.env

fn text(s: &str) &str {
    print("piped")
    s
}

fn out(w: io.Writer) io.Writer {
    print("writer")
    w
}

fn pick(e: env.Env) env.Env {
    print("env")
    e
}

pub fn main(caps: Caps) {
    text("printed") |> out(caps.stdio.stdout()).print()
    text("written\n") |> out(caps.stdio.stdout()).write()
    match text("MOBIUS_UNSET") |> pick(caps.env).get() {
        Some(_) => print("set")
        None => print("unset")
    }
}"#,
        &[
            "piped", "writer", "printed", "piped", "writer", "written", "piped", "env", "unset",
        ],
    );
}

#[test]
fn an_omitted_default_runs_after_the_arguments() {
    check(
        "default",
        r#"pub fn main() {
    make(1).three(x: 1, z: say("z", 3))
}"#,
        &["receiver", "z", "default y", "run 1: 1 8 3"],
    );
}

#[test]
fn piped_value_receiver_arguments_then_defaults() {
    check(
        "all",
        r#"fn four(a: i64, b: i64 = say("default b", 2), c: i64 = 0, d: i64 = say("default d", 4)) void {
    print("run ${a} ${b} ${c} ${d}")
}

pub fn main() {
    say("piped", 1) |> make(1).three(z: say("z", 3))
    say("piped", 5) |> four(c: say("c", 3))
}"#,
        &[
            "piped",
            "receiver",
            "z",
            "default y",
            "run 1: 1 8 3",
            "piped",
            "c",
            "default b",
            "default d",
            "run 5 2 3 4",
        ],
    );
}

#[test]
fn an_argument_that_reassigns_the_receiver_runs_after_it() {
    check(
        "reassign",
        r#"pub fn main() {
    var c = C { tag: 1 }
    c.two(b: {
        c = C { tag: 2 }
        20
    }, a: 10)
    c.three(x: 1, z: {
        c = C { tag: 3 }
        30
    })
    // A piped value comes before the receiver, so the call sees the new one.
    {
        c = C { tag: 4 }
        40
    } |> c.two(0)
}"#,
        &["run 1: 10 20", "default y", "run 2: 1 8 30", "run 4: 40 0"],
    );
}
