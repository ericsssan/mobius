//! One test per M1 slice-2 diagnostic, plus cases that must stay clean.

use crate::check_source;
use mobius_diagnostics::{Applicability, apply_fix};

fn codes(src: &str) -> Vec<&'static str> {
    check_source(src)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

fn fixed(src: &str) -> String {
    let r = check_source(src);
    let d = &r.diagnostics[0];
    apply_fix(src, &d.fixes[0])
}

#[test]
fn clean_program() {
    let src = r#"fn add(a: i32, b: i32) i32 = a + b
fn double(x: i64) i64 {
    var total = x
    total += x
    let good: bool = total > 0 && !false
    if good { return total }
    0
}
fn greet(name: &str) String = "hi ${name}"
fn log(s: &str) {
    let n: u8 = 255
    let m = -128
    let k: i8 = -128
    let r = add(1, 2)
    let shadow = r
    let shadow = shadow < 3
}
"#;
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn e0301_assign_to_let_fix_var() {
    let src = "fn f() {\n    let x = 1\n    x = 2\n}\n";
    assert_eq!(codes(src), ["E0301"]);
    let r = check_source(src);
    assert_eq!(
        r.diagnostics[0].fixes[0].applicability,
        Applicability::MachineApplicable
    );
    assert_eq!(fixed(src), "fn f() {\n    var x = 1\n    x = 2\n}\n");
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn e0301_compound_and_param() {
    assert_eq!(codes("fn f() {\n    let x = 1\n    x += 2\n}\n"), ["E0301"]);
    assert_eq!(codes("fn f(a: i32) {\n    a = 2\n}\n"), ["E0301"]);
    assert!(codes("fn f(var a: i32) {\n    a = 2\n}\n").is_empty());
}

#[test]
fn e0302_duplicate_item() {
    let r = check_source("fn f() {}\nfn f() {}\n");
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0302");
    assert_eq!(r.diagnostics[0].labels.len(), 1);
}

#[test]
fn e0308_unknown_name_with_suggestion() {
    let src = "fn f(count: i32) i32 = cuont + 1\n";
    assert_eq!(codes(src), ["E0308"]);
    assert_eq!(fixed(src), "fn f(count: i32) i32 = count + 1\n");
    assert_eq!(codes("fn f() {\n    zzz()\n}\n"), ["E0308"]);
    // A name is not in scope before its `let` or outside its block.
    assert_eq!(
        codes("fn f() {\n    { let a = 1 }\n    let b = a\n}\n"),
        ["E0308"]
    );
}

#[test]
fn names_resolve_in_other_constructs() {
    let src = r#"import std.io
struct User { name: String }
fn f(xs: i32) {
    let g = x => x
    for i in xs { log(i) }
    match xs { n => n }
    io.print("a")
    let s = xs |> trim() |> pad(xs)
    todo()
}
fn log(a: i32) {}
"#;
    assert!(codes(src).is_empty(), "{:?}", codes(src));
}

#[test]
fn e0401_let_annotation_fix_cast() {
    let src = "fn f(a: i32) {\n    let b: i64 = a\n}\n";
    assert_eq!(codes(src), ["E0401"]);
    let d = &check_source(src).diagnostics[0];
    assert_eq!(d.message, "mismatched types: expected i64, found i32");
    assert_eq!(fixed(src), "fn f(a: i32) {\n    let b: i64 = a as i64\n}\n");
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn e0401_operators_and_conditions() {
    assert_eq!(codes("fn f(a: i32, b: i64) bool = a < b\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: i32, b: u8) i32 = a + b\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: i32) bool = !a\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: i32) {\n    if a { }\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() bool = true && 1\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: u8) u8 = -a\n"), ["E0401"]);
}

#[test]
fn e0401_strings() {
    let r = check_source("fn f(a: &str, b: &str) {\n    let c = a + b\n}\n");
    assert_eq!(r.diagnostics[0].code, "E0401");
    assert!(r.diagnostics[0].notes[0].contains("template"));
    let src = "fn f() String = \"x\"\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(fixed(src), "fn f() String = \"x\".toString()\n");
}

#[test]
fn e0401_returns_and_calls() {
    assert_eq!(codes("fn f() i32 {\n    return true\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() i32 {\n    true\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() bool {\n    return\n}\n"), ["E0401"]);
    assert_eq!(
        codes("fn g(x: bool) {}\nfn f() {\n    g(1)\n}\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn g() i32 = 1\nfn f() bool = g()\n"), ["E0401"]);
    assert_eq!(
        codes("fn f() {\n    var s = \"a\"\n    s = 1\n}\n"),
        ["E0401"]
    );
}

#[test]
fn e0101_literal_out_of_range() {
    assert_eq!(codes("fn f() {\n    let a: u8 = 256\n}\n"), ["E0101"]);
    assert_eq!(codes("fn f() {\n    let a: i8 = -129\n}\n"), ["E0101"]);
    assert_eq!(codes("fn f() {\n    let a: u8 = -1\n}\n"), ["E0101"]);
    // An untyped literal defaults to `int` (i64).
    assert_eq!(
        codes("fn f() {\n    let a = 9223372036854775808\n}\n"),
        ["E0101"]
    );
    assert!(codes("fn f() {\n    let a = -9223372036854775808\n}\n").is_empty());
    // Above u128's maximum is out of range in every context.
    assert_eq!(
        codes("fn g(x: i32) {}\nfn f() {\n    g(340282366920938463463374607431768211456)\n}\n"),
        ["E0101"]
    );
}

#[test]
fn syntax_errors_skip_type_checking() {
    assert_eq!(codes("fn f() {\n    let x = 1;\n    x = y\n}\n"), ["E0006"]);
}

#[test]
fn e0401_body_without_value() {
    assert_eq!(codes("fn f() i32 {\n    let x = 1\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() i32 {\n}\n"), ["E0401"]);
    assert_eq!(
        codes("fn f(a: bool) i32 {\n    while a { }\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn f(a: bool) i32 {\n    if a { return 1 }\n}\n"),
        ["E0401"]
    );
    assert!(codes("fn g() i32 {\n    return 1\n}\n").is_empty());
    assert!(codes("fn g() {\n    let x = 1\n}\n").is_empty());
    assert!(codes("fn g() i32 {\n    panic(\"no\")\n}\n").is_empty());
}

#[test]
fn e0308_unknown_type_name() {
    assert_eq!(codes("fn f() {\n    let x: Foo = \"s\"\n}\n"), ["E0308"]);
    let src = "fn g(x: Strng) {}\n";
    assert_eq!(codes(src), ["E0308"]);
    assert_eq!(fixed(src), "fn g(x: String) {}\n");
    assert_eq!(codes("fn g() Foo? = null\n"), ["E0308"]);
    let ok = "struct User { age: i32 }\nfn g<T>(u: &User, t: T, fs: Fs, xs: List<i32>) User = u\n";
    assert!(codes(ok).is_empty(), "{:?}", codes(ok));
}

#[test]
fn e0309_argument_count() {
    let defs = "fn f(a: i32, b: i32) {}\nfn h(a: i32, b: i32 = 2) {}\n";
    let call = |c: &str| codes(&format!("{defs}fn m() {{\n    {c}\n}}\n"));
    assert_eq!(call("f(1, 2, 3)"), ["E0309"]);
    assert_eq!(call("f()"), ["E0309"]);
    assert_eq!(call("f(\"s\", 2, 3)"), ["E0309", "E0401"]);
    assert_eq!(call("f(\"s\")"), ["E0309", "E0401"]);
    assert!(call("h(1)").is_empty());
    assert_eq!(call("h()"), ["E0309"]);
    assert!(call("h(1, b: 3)").is_empty());
    assert_eq!(call("h(true, b: 3)"), ["E0401"]);
    let r = check_source(&format!("{defs}fn m() {{\n    h(1, 2, 3)\n}}\n"));
    assert_eq!(
        r.diagnostics[0].message,
        "`h` takes 1 to 2 arguments, found 3"
    );
}

#[test]
fn fn_value_is_not_a_primitive() {
    assert_eq!(codes("fn g() i32 = 1\nfn f() bool = g\n"), ["E0401"]);
    assert_eq!(codes("fn g() i32 = 1\nfn f() i32 = g + 1\n"), ["E0401"]);
    assert!(codes("fn g() i32 = 1\nfn f() {\n    let h = g\n}\n").is_empty());
}
