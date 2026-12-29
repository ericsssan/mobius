//! `mobius check`: output snapshots, exit codes and the eval cases under docs/eval.
//! Run with `UPDATE_SNAPSHOTS=1` to rewrite the snapshots.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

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

/// A private temp dir removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mobius-cli-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn no_escapes(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    for bad in ['\u{1b}', '\u{7}', '\u{9b}', '\u{202E}', '\u{200B}'] {
        assert!(!text.contains(bad), "{bad:?} in {text:?}");
    }
}

#[test]
fn cli_messages_are_sanitized() {
    let tmp = TempDir::new("sanitize");
    let name = "a\u{1b}[31m\u{202E}.mob";
    std::fs::write(tmp.0.join(name), "fn f() {\n    x;\n}\n").unwrap();
    let out = mobius(&tmp.0, &["check", name]);
    assert_eq!(out.status.code(), Some(1));
    no_escapes(&out.stderr);
    assert!(String::from_utf8_lossy(&out.stderr).contains("1 error"));
    for args in [
        &["check", "missing\u{1b}]0;x\u{7}.mob"][..],
        &["check", "--explain", "E\u{1b}[2J"],
        &["check", "--b\u{1b}[2J"],
        &["bu\u{1b}[2Jild"],
    ] {
        let out = mobius(&tmp.0, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        no_escapes(&out.stderr);
        no_escapes(&out.stdout);
    }
}

#[test]
fn explain_is_case_insensitive() {
    let out = mobius(&snapshots(), &["check", "--explain", "e0003"]);
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn invalid_utf8_is_a_json_diagnostic() {
    let tmp = TempDir::new("utf8");
    std::fs::write(tmp.0.join("bad.mob"), b"fn f() {}\n\xff\xfe\n").unwrap();
    let out = mobius(&tmp.0, &["check", "--json", "bad.mob"]);
    assert_eq!(out.status.code(), Some(1));
    let json = String::from_utf8(out.stdout).unwrap();
    assert!(json.starts_with("{\"version\":1,"), "{json}");
    assert!(json.contains("\"code\":\"E0012\""), "{json}");
    assert!(json.contains("\"offset\":10"), "{json}");
    assert!(json.contains("found a 1-byte invalid sequence"), "{json}");
    let out = mobius(&tmp.0, &["check", "bad.mob"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid UTF-8 at byte 10"));
}

#[test]
fn oversized_files_are_refused() {
    let tmp = TempDir::new("size");
    let f = std::fs::File::create(tmp.0.join("big.mob")).unwrap();
    f.set_len((16 << 20) + 1).unwrap(); // sparse: no real disk writes
    let out = mobius(&tmp.0, &["check", "big.mob"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("larger than 16 MiB"));
}

#[test]
fn exactly_16_mib_is_read() {
    let tmp = TempDir::new("size-edge");
    let f = std::fs::File::create(tmp.0.join("edge.mob")).unwrap();
    f.set_len(16 << 20).unwrap(); // sparse: no real disk writes
    let out = mobius(&tmp.0, &["check", "edge.mob"]);
    // Read and checked (NUL bytes are diagnostics), not refused as a usage error.
    assert_eq!(out.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("larger than"));
}

#[test]
fn many_errors_stay_small() {
    let tmp = TempDir::new("many");
    std::fs::write(
        tmp.0.join("semi.mob"),
        format!("fn f() {{\n{}\n}}\n", ";".repeat(10_000)),
    )
    .unwrap();
    let out = mobius(&tmp.0, &["check", "semi.mob"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.len() < 200_000, "{} bytes", out.stderr.len());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("more diagnostics not shown"));
    assert!(stderr.contains("10000 errors"));
}

#[cfg(unix)]
#[test]
fn unbounded_devices_are_refused() {
    for dev in ["/dev/zero", "/dev/null"] {
        let out = mobius(&snapshots(), &["check", dev]);
        assert_eq!(out.status.code(), Some(2), "{dev}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("not a regular file"),
            "{dev}"
        );
    }
    // A symlink to a device is refused too.
    let tmp = TempDir::new("dev");
    std::os::unix::fs::symlink("/dev/zero", tmp.0.join("sym.mob")).unwrap();
    let out = mobius(&tmp.0, &["check", "sym.mob"]);
    assert_eq!(out.status.code(), Some(2));
}

/// A FIFO with no writer is refused before it is opened, so it cannot hang.
#[cfg(unix)]
#[test]
fn writerless_fifo_is_refused() {
    let tmp = TempDir::new("fifo");
    let fifo = tmp.0.join("pipe.mob");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let out = mobius(&tmp.0, &["check", "pipe.mob"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a regular file"));
}

/// A symlink to a writerless FIFO is refused too.
#[cfg(unix)]
#[test]
fn symlink_to_fifo_is_refused() {
    let tmp = TempDir::new("fifosym");
    let fifo = tmp.0.join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    std::os::unix::fs::symlink(&fifo, tmp.0.join("sym.mob")).unwrap();
    let out = mobius(&tmp.0, &["check", "sym.mob"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a regular file"));
}

#[cfg(unix)]
#[test]
fn non_utf8_file_names_are_refused() {
    use std::os::unix::ffi::OsStrExt;
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .arg("check")
        .arg(std::ffi::OsStr::from_bytes(b"a\xff.mob"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("is not valid UTF-8"));
}

#[test]
fn long_tokens_are_clipped_in_messages() {
    let tmp = TempDir::new("clip");
    let name = "x".repeat(10_000);
    std::fs::write(
        tmp.0.join("a.mob"),
        format!("fn f() {{\n    a {name}\n}}\n"),
    )
    .unwrap();
    let out = mobius(&tmp.0, &["check", "--json", "a.mob"]);
    let json = String::from_utf8(out.stdout).unwrap();
    assert!(json.contains("…"), "{json}");
    assert!(json.len() < 5_000, "{} bytes", json.len());
}

#[test]
fn json_positions_with_lone_cr() {
    let tmp = TempDir::new("cr");
    std::fs::write(
        tmp.0.join("cr.mob"),
        "fn main() {\r let a = 1;\r let b = )\r}",
    )
    .unwrap();
    let out = mobius(&tmp.0, &["check", "--json", "cr.mob"]);
    let json = String::from_utf8(out.stdout).unwrap();
    assert!(
        json.contains("\"start\":{\"line\":2,\"col\":11,\"offset\":22}"),
        "{json}"
    );
    assert!(
        json.contains("\"start\":{\"line\":3,\"col\":10,\"offset\":33}"),
        "{json}"
    );
}

#[test]
fn type_errors_json() {
    let out = mobius(&snapshots(), &["check", "--json", "types.mob"]);
    assert_eq!(out.status.code(), Some(1));
    assert_snapshot("types.json", &String::from_utf8(out.stdout).unwrap());
}

#[test]
fn struct_errors_json() {
    let out = mobius(&snapshots(), &["check", "--json", "structs.mob"]);
    assert_eq!(out.status.code(), Some(1));
    assert_snapshot("structs.json", &String::from_utf8(out.stdout).unwrap());
}

/// A fresh package directory under the target dir with the given files.
fn package(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for (path, src) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    dir
}

#[test]
fn package_directory_is_checked() {
    let ok = package(
        "pkg-ok",
        &[
            ("mobius.toml", "[package]\nname = \"app\"\n"),
            (
                "src/main.mob",
                "import app.util\npub fn main() {\n    let n: i64 = util.two()\n}\n",
            ),
            ("src/util.mob", "pub fn two() i64 = 2\n"),
        ],
    );
    let out = mobius(&ok, &["check", "--json", "."]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let bad = package(
        "pkg-bad",
        &[
            ("mobius.toml", "[package]\nname = \"app\"\n"),
            (
                "src/main.mob",
                "import app.util\npub fn main() {\n    let n: i64 = util.hidden()\n}\n",
            ),
            ("src/util.mob", "fn hidden() i64 = 2\n"),
        ],
    );
    let out = mobius(&bad, &["check", "--json", "."]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("\"E1505\""), "{stdout}");
    assert!(stdout.contains("main.mob"), "{stdout}");
}

#[test]
fn package_without_manifest_exits_two() {
    let dir = package("pkg-none", &[("src/main.mob", "pub fn main() {}\n")]);
    let out = mobius(&dir, &["check", "."]);
    assert_eq!(out.status.code(), Some(2));
}

/// A generic type that doubles its argument at each level is rejected within
/// 30 seconds and, on Linux, within 1 GB of address space.
#[test]
fn doubling_generic_types_are_rejected_in_bounded_time_and_memory() {
    let script = if cfg!(target_os = "linux") {
        r#"ulimit -v 1048576 && exec "$0" check --json "$1""#
    } else {
        r#"exec "$0" check --json "$1""#
    };
    for (name, src, codes) in [
        (
            "doubling_struct.mob",
            "struct A<T> { n: List<A<Map<T, T>>> }\nfn f(a: A<i64>) {}\n",
            &["E0311"][..],
        ),
        (
            "doubling_enum.mob",
            "enum E<T> { A(a: E<Map<T, T>>), B }\nfn f(e: E<i64>) {}\n",
            &["E0311", "E0313"][..],
        ),
        (
            "doubling_fn.mob",
            "struct A<T> { n: List<A<fn(T, T) T>> }\nfn f(a: A<i64>) {}\n",
            &["E0311"][..],
        ),
    ] {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::write(dir.join(name), src).unwrap();
        let mut child = Command::new("sh")
            .current_dir(dir)
            .args(["-c", script, env!("CARGO_BIN_EXE_mobius"), name])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("run mobius");
        let deadline = Instant::now() + Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{name}: still running after 30 seconds");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        for code in codes {
            assert!(stdout.contains(&format!("\"{code}\"")), "{name}: {stdout}");
        }
        assert!(
            stdout.contains(&format!("\"summary\":{{\"errors\":{},", codes.len())),
            "{name}: {stdout}"
        );
    }
}
