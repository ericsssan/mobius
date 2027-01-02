//! Values that take their type from a declaration: cases.

use crate::check_source;

fn codes(src: &str) -> Vec<&'static str> {
    let found = check_source(src).diagnostics;
    found.iter().map(|d| d.code).collect()
}

/// Each function of `right` is accepted after `items`, and each of `wrong`
/// has an error.
fn check(items: &str, right: &str, wrong: &str) {
    let functions = |list: &str| -> Vec<String> {
        let list = list.trim().split("\nfn ");
        list.map(|f| format!("fn {}\n", f.trim_start_matches("fn ")))
            .collect()
    };
    for function in functions(right) {
        assert_eq!(codes(&format!("{items}{function}")), [""; 0], "{function}");
    }
    for function in functions(wrong) {
        let found = codes(&format!("{items}{function}"));
        let known = |c: &&str| ["E0101", "E0309", "E0401", "E0404", "E0501", "E0807"].contains(c);
        assert!(
            found.len() == 1 && found.iter().all(known),
            "{function}{found:?}"
        );
    }
}

#[test]
fn a_case_has_the_type_of_its_enum() {
    let items = r#"enum C { A, B(n: i64), D(x: i64, s: String) }
enum Opt<T> { Som(v: T), Non }
type AC = C
struct S { c: C }
struct P { n: i64 }
fn take(c: C) {}
fn takei(n: i64) {}
"#;
    let right = r#"
fn f() { let y: C = C.A }
fn f() { let y: C = C.B(1) }
fn f() C = C.A
fn f() C = C.B(1)
fn f() { take(C.A)
    take(C.B(2)) }
fn f() { let y: AC = C.A }
fn f() { let y: C = AC.A }
fn f() { let y: C = AC.B(1) }
fn f() { let o: Option<i64> = Option.None }
fn f() { let o: Option<u8> = Option.Some(1) }
fn f() { let o: Opt<i64> = Opt.Non }
fn f() { let o: Opt<u8> = Opt.Som(1) }
fn f() { let s = S { c: C.A } }
fn f() List<C> = [C.A, C.B(1)]
fn f() Option<C> = Some(C.A)
fn f(b: bool) C = if b { C.A } else { C.B(1) }
fn f(c: C) bool = match c { C.A => true, _ => false }
fn f() { var c = C.A
    c = C.B(3) }
fn f(c: &C) &C = c
fn f() { let f: fn(i64) C = C.B }
fn f() List<C> = [1, 2].map(C.B)
fn f() { let o: Opt<Opt<u8>> = Opt.Som(Opt.Som(1)) }"#;
    let wrong = r#"
fn f() { let y: i64 = C.A }
fn f() { let y: i64 = C.B(1) }
fn f() i64 = C.A
fn f() i64 = C.B(1)
fn f() { takei(C.A) }
fn f() { let y: P = C.A }
fn f() { let y: i64 = AC.A }
fn f() { let y: i64 = AC.B(1) }
fn f() { let o: i64 = Option.Some(1) }
fn f() { let o: Option<i64> = Option.Some("s") }
fn f() { let o: i64 = Opt.Som(1) }
fn f() { let o: Opt<i64> = Opt.Som("s") }
fn f() { let y: C = C.B("s") }
fn f() List<i64> = [C.A]
fn f() Option<i64> = Some(C.A)
fn f(b: bool) i64 = if b { C.A } else { 2 }
fn f() { var n = 1
    n = C.A }
fn f() { let y: C = C.D(x: 1, s: 2) }
fn f() { let o: Opt<u8> = Opt.Som(300) }"#;
    check(items, right, wrong);
}

#[test]
fn a_program_that_ran_with_a_case_as_a_number() {
    let case = "enum T { A }\nfn main() { let y: i64 = T.A }\n";
    assert_eq!(codes(case), ["E0401"]);
}

/// Each value holds the one before it twice, so the type written out doubles.
#[test]
fn types_that_share_parts_are_read_once() {
    let items = "struct P<A, B> { a: A, b: B }
fn pair<A, B>(a: A, b: B) P<A, B> = P { a: a, b: b }
";
    for (make, count) in [("P { a: @, b: @ }", 30), ("pair(@, @)", 30)] {
        let lines = (1..count).map(|i| {
            let last = format!("a{}.clone()", i - 1);
            format!("    let a{i} = {}\n", make.replace('@', &last))
        });
        let body: String = lines.collect();
        let src = format!(
            "{items}fn f() {{\n    let a0 = {}\n{body}}}\n",
            make.replace('@', "1")
        );
        assert_eq!(codes(&src), [""; 0], "{make}");
    }
}
