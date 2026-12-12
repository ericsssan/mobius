//! Snapshot tests: every `tests/fixtures/{ok,err}/*.mob` is parsed and its
//! diagnostics and tree are compared with the `.snap` file next to it.
//! Run with `UPDATE_SNAPSHOTS=1` to rewrite the snapshots.

use std::fmt::Write;
use std::path::Path;

fn render(src: &str) -> String {
    let parse = mobius_syntax::parse(src);
    assert_eq!(parse.syntax().to_string(), src, "tree is not lossless");
    let mut out = String::new();
    for d in &parse.diagnostics {
        let _ = writeln!(out, "{} {:?} {}", d.code, d.span, d.message);
        for fix in &d.fixes {
            let _ = writeln!(
                out,
                "  fix ({}): {}",
                fix.applicability.as_str(),
                fix.message
            );
            for e in &fix.edits {
                let _ = writeln!(out, "    {:?} -> {:?}", e.span, e.replacement);
            }
        }
    }
    out.push_str("---\n");
    out.push_str(&parse.debug_tree());
    out
}

fn run_dir(dir: &str, expect_errors: bool) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(dir);
    let update = std::env::var_os("UPDATE_SNAPSHOTS").is_some();
    let mut failures = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "mob"))
    {
        let src = std::fs::read_to_string(&path).unwrap();
        let actual = render(&src);
        let has_errors = !actual.starts_with("---\n");
        if has_errors != expect_errors {
            failures.push(format!(
                "{}: expected errors = {expect_errors}\n{}",
                path.display(),
                actual.split("---\n").next().unwrap()
            ));
        }
        let snap = path.with_extension("snap");
        if update {
            std::fs::write(&snap, &actual).unwrap();
            continue;
        }
        match std::fs::read_to_string(&snap) {
            Ok(expected) if expected == actual => {}
            Ok(_) => failures.push(format!(
                "{}: snapshot differs (run with UPDATE_SNAPSHOTS=1 and review the diff)",
                path.display()
            )),
            Err(_) => failures.push(format!("{}: missing snapshot", path.display())),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn ok_fixtures() {
    run_dir("ok", false);
}

#[test]
fn err_fixtures() {
    run_dir("err", true);
}
