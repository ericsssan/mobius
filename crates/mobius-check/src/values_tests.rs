//! Values that take their type from a declaration: cases and literals of
//! generic structs.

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
fn a_literal_of_a_generic_struct_has_a_type() {
    let items = r#"struct H<X> { f: X, n: i64 = 0 }
struct P2<X> { a: X, b: X }
struct L<X> { xs: List<X>, o: Option<X> }
type A1 = H<i64>
type A2<T> = H<T>
fn take(h: H<u8>) {}
"#;
    let right = r#"
fn f() { let h = H<i64>{ f: 1 }
    let n: i64 = h.f }
fn f() i64 { let h = H { f: 1 }
    h.f }
fn f() { take(H { f: 1 }) }
fn f() H<u8> = H { f: 1 }
fn f() { let xs: List<H<u8>> = [H { f: 1 }] }
fn f(b: bool) H<u8> = if b { H { f: 1 } } else { H { f: 2 } }
fn f(x: u8) { let p = P2 { a: 1, b: x }
    let n: u8 = p.a }
fn f() { let h = H { f: H { f: "s" } }
    let s: &str = h.f.f }
fn f<T>(t: T) H<T> = H { f: t }
fn f<T>(t: T) { let h = H<T>{ f: t } }
fn f(h: H<i64>) H<i64> = H { f: 2, ...h }
fn f(h: H<i64>) { let k = H { f: 2, ...h } }
fn f(s: String) { let h = H { f: &s } }
fn f() { let h = A2 { f: 1 }
    let n: i64 = h.f }
fn f() { let x: Option<H<u8>> = Some(H { f: 1 }) }
fn f(u: u8) { let l = L<u8>{ xs: [1, u], o: Some(2) } }
fn f(f: u8) { let h = H { f }
    let n: u8 = h.f }"#;
    let wrong = r#"
fn f() { let h = H<i64>{ f: "s" } }
fn f(x: i64) { let h = H { f: x }
    let s: &str = h.f }
fn f(x: u8) { let p = P2 { a: x, b: "s" } }
fn f() { let h = H<i64, i64>{ f: 1 } }
fn f(x: i64) { let h = H { f: H { f: x } }
    let s: &str = h.f.f }
fn f(x: u8) { let h = H { f: H { f: x } }
    let s: H<u8> = h }
fn f(x: u8) { let h = H { f: () => x }
    let s: H<fn() i64> = h }
fn f() { let h = H { n: 1 } }
fn f() { let h = H { f: 1, n: "s" } }
fn f() { let l = L<u8>{ xs: ["s"], o: None } }
fn f() { take(H { f: 300 }) }
fn f() { let h: H<u8> = H<i64>{ f: 1 } }
fn f() i64 = H<i64> { f: 1 }
fn f(h: H<i64>) { let k: i64 = A1 { f: 1 } }
fn f(f: u8) { let h = H { f }
    let n: bool = h.f }"#;
    check(items, right, wrong);
}

#[test]
fn programs_that_ran_with_a_value_of_a_wrong_type() {
    let literal = "struct H<X> { f: X }
fn main() { let h = H<i64>{ f: \"s\" }
    let n: i64 = h.f }
";
    let case = "enum T { A }\nfn main() { let y: i64 = T.A }\n";
    for src in [literal, case] {
        assert_eq!(codes(src), ["E0401"], "{src}");
    }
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
