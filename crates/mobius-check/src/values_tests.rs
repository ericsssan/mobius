//! Values that take their type from a declaration: cases, literals of generic
//! structs and calls of methods.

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
fn a_method_with_arguments_gives_its_written_result() {
    let items = r#"struct Box<T> { v: T }
impl<T> Box<T> {
  fn get(self) T = self.v
  fn two(self: &Self, k: i64) i64 = k
  fn with(self, v: T) Box<T> = Box { v: v }
  fn make(v: T) Box<T> = Box { v: v }
  fn map<U>(self, f: fn(T) U) Box<U> = Box { v: f(self.v) }
  fn refr(self: &Self, k: i64) &T = &self.v
}
struct Pr<A, B> { a: A, b: B }
impl<X, Y> Pr<Y, X> { fn first(self, k: i64) Y = self.a }
trait Name { fn name(self: &Self, k: i64) String }
struct S { s: String }
impl Name for S { fn name(self: &Self, k: i64) String = "a".toString() }
impl S { fn view(self: &Self, k: i64) &str = self.s
  fn err(self: &Self, k: i64) !i64 = k }
fn take(s: String) {}
"#;
    let right = r#"
fn f(b: Box<i64>) i64 = b.with(2).get()
fn f(b: Box<i64>) Box<i64> = b.with(2)
fn f(b: Box<u8>) Box<u8> = b.with(2)
fn f() Box<i64> = Box.make(1)
fn f(b: Box<i64>) Box<bool> = b.map(x => x > 1)
fn f(s: S) String = s.name(1)
fn f(s: &S) &str = s.view(1)
fn f(p: Pr<i64, bool>) i64 = p.first(1)
fn f<T>(b: Box<T>) T = b.get()
fn f(b: &Box<i64>) &i64 = b.refr(1)
fn f(b: &Box<i64>) i64 = b.two(1) + 1
fn f<N: Name>(n: N) String = n.name(1)
fn f(s: S) !i64 = s.err(1)
fn f(b: &Box<i64>) u8 = b.two(1) as u8
fn f(b: Box<List<i64>>) { for x in b.get() { let y: i64 = x } }
fn f(s: S) { take(s.view(1).toString()) }
fn f(o: Box<Option<i64>>) i64 = match o.get() { Some(n) => n, None => 0 }"#;
    let wrong = r#"
fn f(b: Box<i64>) bool = b.get()
fn f(b: Box<i64>) Box<bool> = b.with(2)
fn f(b: Box<i64>) { let x = b.with("s") }
fn f(s: S) { let t: String = s.view(1) }
fn f(p: Pr<i64, bool>) bool = p.first(1)
fn f(s: S) i64 = s.name(1)
fn f(s: S) { take(s.view(1)) }
fn f(s: S) { s.err(1) }
fn f(b: &Box<i64>) bool = b.two(1) + 1
fn f(o: Box<Option<i64>>) i64 = match o.get() { Some(n) => n }
fn f(o: Box<Option<i64>>) bool = match o.get() { Some(n) => n, None => 1 }"#;
    check(items, right, wrong);
}

/// Borrows, narrow literals, `never`, casts and operators.
#[test]
fn a_typed_value_keeps_its_uses() {
    let items = r#"struct P { n: i64 }
struct G<T> { v: T }
struct Two<A, B> { a: A, b: B }
trait Area { fn area(self: &Self, k: i64) i64 }
impl Area for P { fn area(self: &Self, k: i64) i64 = self.n * k }
impl P { fn w(self: &Self, k: i64) i64 = k
 fn u8s(self: &Self, k: i64) u8 = 3
 fn r(self: &Self, k: i64) &P = self
 fn dead(self: &Self, k: i64) never = panic("x")
 fn st(self: &Self, k: i64) &str = "a"
 fn so(self: &Self, k: i64) String = "a".toString()
 fn tw(self: &Self, k: i64) (i64, bool) = (k, true)
 fn no(self: &Self, k: i64) {}
 fn op(self: &Self, k: i64) Option<i64> = Some(k)
 fn m(self: &mut Self, k: i64) &mut i64 = &mut self.n }
impl<T> G<T> { fn g(self: &Self, k: i64) &T = &self.v
 fn mk(v: T) G<T> = G { v: v } }
"#;
    let right = r#"
fn f(p: P) i64 = p.w(1) + 2
fn f(p: P) i64 = p.area(1) * 2
fn f(p: P) i64 = p.u8s(1) as i64
fn f(p: P) i64 { if p.n > 1 { return 1 }
    p.dead(1) }
fn f(p: P, b: bool) i64 = if b { 1 } else { p.dead(1) }
fn f(p: P) { let (a, b) = p.tw(1)
    let c: i64 = a }
fn f(p: P) { p.no(1) }
fn f(p: P) i64 = p.op(1).unwrapOr(3)
fn f(p: P) { let n: i64 = p.op(1)! }
fn f(g: G<i64>) { let r: &i64 = g.g(1) }
fn f(g: G<String>) { let r: &String = g.g(1) }
fn f() { let g: G<u8> = G { v: 1 } }
fn f() { let g = G { v: 1 }
    let n: i64 = g.v }
fn f() { let g = G<u8> { v: 255 }
    let n: u8 = g.v }
fn f() f64 = G<f64> { v: 1.5 }.v
fn f() { let g: G<Option<i64>> = G { v: None } }
fn f(p: P) bool = p.w(1) == 3 && p.w(2) < 3
fn f(p: P) { let t: &str = p.st(1) }
fn f(p: &P) i64 = p.r(1).n
fn f(p: &P) i64 = p.r(1).w(2)
fn f(p: &P) { let q: &P = p.r(1) }
fn f(var p: P) { p.r(1)
    p.n = 2 }
fn f<T>(x: T) G<T> = G { v: x }
fn f<T>(x: T) G<T> = G<T> { v: x }
fn f(p: P) f64 = p.w(1) as f64
fn f(b: bool) { let g: G<i64> = if b { G { v: 1 } } else { G { v: 2 } } }
fn f() { let g: G<fn(i64) i64> = G { v: (x) => x + 1 } }
fn f(p: P) i64 = -p.w(1)
fn f(p: P) { let x: u8 = p.u8s(1) + 1 }
fn f() { let g = G { v: panic("x") } }
fn f() { var g = G<i64> { v: 1 }
    g.v += 2
    g = G { v: 3 } }
fn f() { let xs: List<G<u8>> = [G { v: 1 }, G { v: 2 }] }
fn f() Option<G<u8>> = Some(G { v: 1 })
fn f(xs: List<i64>) { let g: G<List<i64>> = G { v: xs } }
fn f() { let g: G<List<i64>> = G { v: [1, 2] } }
fn f() { let g: G<List<i64>> = G { v: [] } }
fn f() { let g: G<G<u8>> = G { v: G { v: 1 } } }"#;
    let wrong = r#"
fn f(p: P) bool = p.w(1)
fn f(p: P) { let s: String = p.w(1) }
fn f(p: P) { let s: String = p.st(1) }
fn f(p: P) bool = p.area(1)
fn f(p: P) u8 = p.w(1)
fn f(p: P) i64 = p.u8s(1)
fn f(p: P) i64 = p.op(1)
fn f() { let g: G<String> = G { v: 1 } }
fn f() i64 = G { v: "s" }.v
fn f() { let g = G<u8> { v: 300 } }
fn f() { let g = G<i64> { v: "s" } }
fn f() { let g = G<i64> { v: 1 }
    let b: bool = g.v }
fn f() { let g = G<i64, i64> { v: 1 } }
fn f() { let t = Two<i64> { a: 1, b: 2 } }
fn f<T>(x: T) G<i64> = G { v: x }
fn f(p: P) { if p.w(1) { } }
fn f(p: P) bool = p.w(1) + 1
fn f() { let g: G<G<u8>> = G { v: G { v: "s" } } }
fn f() i64 = G<i64> { v: 1 }
fn f(p: P) { let n: i64 = p.no(1) }"#;
    check(items, right, wrong);
}

#[test]
fn programs_that_ran_with_a_value_of_a_wrong_type() {
    let add = "struct P { n: i64 }
impl P { fn add(self: &Self, k: i64) i64 = self.n + k }
fn main() { let p = P { n: 1 }
    let s: String = p.add(1) }
";
    let view = "struct P { s: String }
impl P { fn view(self: &Self, k: i64) &str = self.s }
fn keep(s: String) i64 = s.len()
fn f(p: P) { let s: String = p.view(1)
    let n = keep(s) }
";
    let literal = "struct H<X> { f: X }
fn main() { let h = H<i64>{ f: \"s\" }
    let n: i64 = h.f }
";
    let case = "enum T { A }\nfn main() { let y: i64 = T.A }\n";
    for src in [add, view, literal, case] {
        assert_eq!(codes(src), ["E0401"], "{src}");
    }
}

/// Each value holds the one before it twice, so the type written out doubles.
#[test]
fn types_that_share_parts_are_read_once() {
    let items = "struct P<A, B> { a: A, b: B }
fn pair<A, B>(a: A, b: B) P<A, B> = P { a: a, b: b }
fn same<T>(a: T, b: T) T = a
struct Q { n: i64 }
impl Q { fn id<U>(self: &Self, u: U) U = u }
";
    let uses = "let b = P { a: a29.clone(), b: a29.clone() }
    var c = same(b.clone(), b.clone())
    c = q.id(b)
";
    for (make, count) in [("P { a: @, b: @ }", 30), ("pair(@, @)", 30)] {
        let lines = (1..count).map(|i| {
            let last = format!("a{}.clone()", i - 1);
            format!("    let a{i} = {}\n", make.replace('@', &last))
        });
        let body: String = lines.collect();
        let src = format!(
            "{items}fn f(q: &Q) {{\n    let a0 = {}\n{body}    {uses}}}\n",
            make.replace('@', "1")
        );
        assert_eq!(codes(&src), [""; 0], "{make}");
    }
}

/// A slot of a tuple takes a capability from where a plain field does.
#[test]
fn a_capability_in_a_tuple_field_comes_from_one() {
    let items = "error Bad { A }
struct P { c: (Fs, i64) }
struct N { c: (i64, (Fs, u8)) }
struct G<T> { c: (Fs, T) }
struct C { n: i64 }
impl C { fn pair(self: &Self, fs: Fs) (Fs, i64) = (fs, 1) }
fn pair(fs: Fs) (Fs, i64) = (fs, 1)
fn tried(fs: Fs) Bad!(Fs, i64) = (fs, 1)
fn maybe(fs: Fs) Option<(Fs, i64)> = Some((fs, 1))
";
    let codes = |body: &str| {
        let params = "fs: Fs, xs: List<i64>, y: u8, b: bool, t: (Fs, i64), p: P, c: &C";
        codes(&format!(
            "{items}fn f({params}) {{\nlet w = xs.handle()\n{body}\n}}\n"
        ))
    };
    for body in [
        "P { c: (@, 1) }",
        "P { c: if b { t } else { (@, 1) } }",
        "P { c: { (@, 1) } }",
        "N { c: (1, (@, y)) }",
        "G { c: (@, y) }",
        "G<u8> { c: (@, 1) }",
        "{ let u = (@, 1)\nP { c: u } }",
        "{ let c = (@, 1)\nP { c: c } }",
    ] {
        let value = |v: &str| codes(&format!("let q = {}", body.replace('@', v)));
        assert_eq!(value("fs"), [""; 0], "{body}");
        assert_eq!(value("w"), ["E0401"], "{body}");
        assert_eq!(value("\"a\""), ["E0401"], "{body}");
    }
    for value in [
        "t",
        "p.c",
        "pair(fs)",
        "c.pair(fs)",
        "maybe(fs)!",
        "tried(fs) catch t",
        "loop { break pair(fs) }",
        "match b { true => t, false => pair(fs) }",
        "panic(\"a\")",
    ] {
        let body = format!("let q = P {{ c: {value} }}");
        assert_eq!(codes(&body), [""; 0], "{body}");
    }
}

#[test]
fn a_capability_in_a_nested_tuple_comes_from_one() {
    let items = r#"
struct P { c: ((Fs, i64), i64) }
fn clocks() ((Clock, i64), i64) = todo()
fn files() ((Fs, i64), i64) = todo()
"#;
    let right = "
fn f() { let p = P { c: files() } }
fn f(fs: Fs, b: bool) { let p = P { c: (if b { (fs, 1) } else { (fs, 2) }, 1) } }";
    let wrong = "
fn f() { let p = P { c: clocks() } }
fn f(c: Clock) { let p = P { c: ((c, 1), 1) } }
fn f(fs: Fs, c: Clock, b: bool) { let p = P { c: (if b { (fs, 1) } else { (c, 1) }, 1) } }";
    check(items, right, wrong);

    let src = format!("{items}fn f(c: Clock) {{ let p = P {{ c: ((c, 1), 1) }} }}\n");
    let message = "mismatched types: expected Fs, found Clock";
    assert_eq!(check_source(&src).diagnostics[0].message, message);
}

#[test]
fn every_field_of_a_case_is_compared() {
    let items = r#"
struct H<T> { f: T }
struct Q<X, Y> { a: X, b: Y }
enum E<T> { C(n: T, x: Option<T>), L(n: T, x: List<T>), H(n: T, x: H<T>), K(n: T, x: List<H<T>>),
    Q(n: T, x: Q<T, String>), S(n: T, x: String), Fs(n: T, x: Fs) }
enum E2<T, U> { C(u: U, x: Option<T>) }
type A<U> = E2<i64, U>
fn some(h: H<u8>) Option<String> = None
fn flag(h: H<u8>) bool = true
fn clock(h: H<u8>) Clock = todo()
"#;
    let right = r#"
fn f(y: u8) { let e = E.H(1 as u8, H { f: y }) }
fn f(y: u8) { let e = E.K(x: [H { f: y }], n: 1 as u8) }
fn f(y: u8) { let e: E<u8> = E.H(1, H { f: y }) }
fn f(x: i64) { let e = E.H(1, H { f: x }) }
fn f(s: String) { let e = E.Q(1, Q { a: 2, b: s }) }
fn f() { let e = E.H(1, H { f: 2 }) }
fn f() { let e = E.S(1, "a".toString()) }
fn f(fs: Fs) { let e = E.Fs(1, fs) }"#;
    let wrong = r#"
fn f(y: u8) { let e = E.H(1, H { f: y }) }
fn f(y: u8) { let e = E.K(1, [H { f: y }]) }
fn f(y: u8, q: H<u8>) { let e = E.K(1, [H { f: y }, q]) }
fn f(b: bool, s: String, q: H<String>) { let e = E.H(1, if b { H { f: s } } else { q }) }
fn f(b: bool, c: Clock, q: H<Clock>) { let e = E.H(1, if b { H { f: c } } else { q }) }
fn f(b: bool, y: u8, q: H<u8>) { let e = E.H(1, match b { true => H { f: y }, false => q }) }
fn f(b: bool, x: i64, q: Q<i64, bool>) { let e = E.Q(1, if b { Q { a: x, b: true } } else { q }) }
fn f(b: bool, y: u8, q: Q<u8, bool>) { let e = E.Q(1, if b { Q { a: y, b: true } } else { q }) }
fn f() { let e = E.C(1, some(H<u8> { f: 1 })) }
fn f() { let e = E.S(1, flag(H<u8> { f: 1 })) }
fn f() { let e = E.Fs(1, clock(H<u8> { f: 1 })) }
fn f() { let e = E.C(1, Some(H<u8> { f: 1 } == H<u8> { f: 1 })) }
fn f() { let e = E.C(1, Some(H<u8> { f: 1 }.f as u8)) }
fn f() { let e = E.C(1, Some(["a"][H<u8> { f: 0 }.f])) }
fn f() { let e = E.C(1, Some([H<u8> { f: 1 }.f, 1])) }
fn f() { let e = E.L(1, [!H<bool> { f: true }.f]) }
fn f(b: bool) { let e = A.C(b, Some(H<u8> { f: 1 } == H<u8> { f: 1 })) }"#;
    check(items, right, wrong);

    let src = format!("{items}fn f(y: u8) {{ let e = E.H(1, H {{ f: y }}) }}\n");
    let found = check_source(&src).diagnostics;
    let note = "`1` is an `i64` here; write another number type, as in `1 as u8`";
    assert_eq!(found[0].notes, [note]);
    let src = format!("{items}fn f() {{ let e = E.S(1, true) }}\n");
    assert_eq!(check_source(&src).diagnostics[0].notes, [""; 0]);
}

/// The type of a literal is that of the value that all others fit.
#[test]
fn a_literal_has_the_widest_type_of_its_values() {
    let items = "error A { X }\nerror B { Y }\nstruct P<T> { a: T, b: T, c: T }\n";
    let params = "y: u8, a: A!u8, b: B!u8, ab: A | B!u8, o: Option<u8>, oa: Option<A!u8>";
    for (values, right) in [
        (["y", "a", "y"], true),
        (["y", "a", "ab"], true),
        (["a", "b", "ab"], true),
        (["Some(y)", "Some(a)", "Some(y)"], true),
        (["Some(y)", "oa", "Some(y)"], true),
        (["[Some(y)]", "[Some(a)]", "[Some(y)]"], true),
        (["Some(y)", "Some(a)", "Some(ab)"], true),
        // None of these lists all the sets, and an `Option<u8>` is not an
        // `Option<A!u8>`.
        (["a", "b", "y"], false),
        (["y", "A.X", "y"], false),
        (["o", "oa", "Some(y)"], false),
        (["o", "Some(a)", "o"], false),
        (["Some(y)", "Some(a)", "Some(true)"], false),
    ] {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let given = [0, 1, 2].map(|i| format!("{}: {}", ["a", "b", "c"][i], values[order[i]]));
            let body = format!("let p = P {{ {} }}", given.join(", "));
            let found = codes(&format!("{items}fn f({params}) {{\n{body}\n}}\n"));
            assert!(found.is_empty() == right, "{body}: {found:?}");
        }
    }
}

/// A literal with a number, and one named as a local is, has no type yet.
#[test]
fn the_parts_of_a_literal_give_its_type() {
    let items = r#"
error A { X }
struct H<T> { f: T }
struct P<T> { a: T, b: T }
struct S3<T> { a: T, b: T, c: T }
struct P2<A, B> { a: A, b: B, c: A }
struct D<A, B> { a: A, b: B }
struct M<T> { m: Map<String, T> }
struct F<T> { f: fn(T) bool }
type Swapped<X, Y> = D<Y, X>
fn byte(x: u8) bool = true
"#;
    let right = r#"
fn f(y: u8) { let p = P { a: [panic("a")], b: [y] } }
fn f(s: String) { let p = P { a: &s, b: "x" } }
fn f(s: String) { let p = P { a: "x", b: &s } }
fn f(y: u8, r: &u8) P<u8> { let p = P { a: r, b: y }
    p }
fn f(y: u8, r: &u8) P<u8> { let p = P { b: y, a: r }
    p }
fn f(H: i64) { let h: i64 = H { f: 1 == 2 } }
fn f() { let h: i64 = H { f: 1 } }
fn f() { let h: i64 = H { f: 1.5 } }
fn f(y: u8, e: A!u8, t: bool) { let p = P2 { a: Some(y), b: t, c: Some(e) } }
fn f(y: u8, e: P<A!u8>) P<A!u8> { let p = P { a: y, ...e }
    p }
fn f() { let d = Swapped<i64, String> { a: "s".toString(), b: 1 } }"#;
    let wrong = r#"
fn f() { let h = H { f: 1 == 2 }
    let s: i64 = h }
fn f(s: String) { let p = P { a: s, b: "x" } }
fn f(s: String) { let p = P { a: "x", b: s } }
fn f(y: u8, t: bool) { let s = S3 { a: y, b: y, c: t } }
fn f(m: Map<String, u8>) { let m = M { m: m }
    let s: i64 = m }
fn f() { let g = F { f: byte }
    let s: i64 = g }"#;
    check(items, right, wrong);

    // A parameter in a tuple of a function type counts as one.
    let open = "struct Q { n: i64 }
impl Q { fn id<U>(self: &Self, u: U) U = u }
fn f<T>(q: &Q) { let f: fn((T, i64)) bool = q.id(q.n) }";
    assert_eq!(codes(open), ["E0401"]);
}

#[test]
fn a_method_result_follows_its_receiver() {
    let items = r#"
struct Box<T> { v: T }
struct Pr<A, B> { a: A, b: B }
enum C { A, B(n: i64) }
impl<T> Box<T> { fn own(self, k: i64) T = self.v
  fn me(self, k: i64) Self = self
  fn id<T>(self: &Self, x: T) T = x }
impl<X, Y> Pr<Y, X> { fn second(self, k: i64) X = self.b }
"#;
    let right = r#"
fn f(a: Box<u8>, b: Box<bool>) { let x: u8 = a.own(1)
    let y: bool = b.own(1) }
fn f(p: Pr<u8, bool>) bool = p.second(1)
fn f(b: Box<u8>) bool = b.id(true)
fn f(b: Box<u8>) Box<u8> = b.me(1)"#;
    let wrong = r#"
fn f(p: Pr<u8, bool>) u8 = p.second(1)
fn f(b: Box<u8>) i64 = b.me(1)
fn f(b: Box<u8>) Box<bool> = b.me(1)
fn f() { let y: bool = (C.B)(1) }"#;
    check(items, right, wrong);
}

/// Two values for one type parameter, in fields of each form and in places
/// with two sides, in both orders: a known type beside the same one, another
/// one, a value without a type, one that never comes, and a number.
#[test]
fn values_beside_each_other_agree_on_a_type_parameter() {
    let items = "struct Pr<X> { p: X }
struct Q { n: i64 }
impl Q { fn id<X>(self: &Self, x: X) X = x }
fn two<A>(a: A, b: A) {}
";
    let codes = |decl: &str, body: &str| {
        let params = "y: u8, t: bool, c: bool, q: &Q";
        codes(&format!("{items}{decl}fn f({params}) {{\n{body}\n}}\n"))
    };
    let fields = [
        ("T", "@"),
        ("List<T>", "[@]"),
        ("Option<T>", "Some(@)"),
        ("Pr<T>", "Pr { p: @ }"),
        ("fn() T", "() => @"),
    ];
    let mut checked = 0;
    let mut expect = |found: Vec<&str>, right: bool, program: &str| {
        assert_eq!(found.is_empty(), right, "{program}: {found:?}");
        checked += 1;
    };
    for (a, known) in fields {
        for (b, other) in fields {
            for (value, right, typed) in [
                ("y", true, true),
                ("t", false, false),
                ("q.id(y)", true, true),
                ("panic(\"a\")", true, false),
                ("1", true, false),
            ] {
                let (one, two) = (known.replace('@', "y"), other.replace('@', value));
                for (decl, values) in [
                    (format!("struct S<T> {{ a: {a}, b: {b} }}\n"), "S { # }"),
                    (format!("enum S<T> {{ C(a: {a}, b: {b}), D }}\n"), "S.C(#)"),
                ] {
                    // A case takes its arguments from a field of type `T`.
                    let simple = a == "T" && b != "fn() T" && value != "1";
                    if values == "S.C(#)" && !simple {
                        continue;
                    }
                    for given in [format!("a: {one}, b: {two}"), format!("b: {two}, a: {one}")] {
                        let made = values.replace('#', &given);
                        let program = format!("{decl}let s = {made}");
                        expect(codes(&decl, &format!("let s = {made}")), right, &program);
                        for (to, fits) in [("u8", true), ("bool", false)] {
                            if typed {
                                let body = format!("let s = {made}\nlet r: S<{to}> = s");
                                expect(codes(&decl, &body), fits, &program);
                            }
                        }
                    }
                }
            }
        }
    }
    // `u8` fits `Bad!u8`, and not the other way round.
    let union = "error Bad { X }\nfn r() Bad!u8 = 1\n";
    for (a, known) in [fields[0], fields[1], fields[4]] {
        for (b, other) in [fields[0], fields[1], fields[4]] {
            let decl = format!("{union}struct S<T> {{ a: {a}, b: {b}, c: T }}\n");
            for (c, right) in [("y", true), ("t", false)] {
                let (one, two) = (known.replace('@', "y"), other.replace('@', "r()"));
                let given = [format!("a: {one}"), format!("b: {two}"), format!("c: {c}")];
                for order in [
                    [0, 1, 2],
                    [0, 2, 1],
                    [1, 0, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ] {
                    let body = format!("let s = S {{ {} }}", order.map(|i| &*given[i]).join(", "));
                    expect(codes(&decl, &body), right, &format!("{decl}{body}"));
                }
            }
        }
    }
    for place in [
        "two(@, #)",
        "let s = @ == #",
        "let s = [@, #]",
        "let s = if c { @ } else { # }",
        "let s = match y { 0 => @, _ => # }",
        "let s = loop { if c { break @ }\nbreak # }",
    ] {
        for (value, right) in [("y", true), ("t", false), ("q.id(y)", true), ("1", true)] {
            for (one, two) in [("y", value), (value, "y")] {
                let literal = |v: &str| format!("Pr {{ p: {v} }}");
                let body = place
                    .replace('@', &literal(one))
                    .replace('#', &literal(two));
                expect(codes("", &body), right, &body);
            }
        }
    }
    assert!(checked > 500, "{checked}");
}

#[test]
fn a_reference_does_not_give_a_literal_its_type() {
    let items = r#"
error A { X }
struct P<T> { a: T, b: T }
struct O<T> { x: Option<T>, a: T }
struct L<T> { x: List<T>, a: T }
struct N { v: u8 }
struct B<T> { v: T }
"#;
    let right = r#"
fn f(y: u8, r: &u8) u8 = P { a: r, b: y }.b
fn f(e: A!u8, r: &u8) { let p = P { a: r, b: e } }
fn f() { var n = N { v: 1 }
    let b = B { v: &mut n }
    b.v.v = 2 }"#;
    // The first value of each literal of one type is not enough to refuse it.
    let wrong = r#"
fn f(o: Option<bool>, r: &u8) { let p = O { x: o, a: r } }
fn f(o: Option<bool>, r: &u8) { let p = O { a: r, x: o } }
fn f(o: List<Clock>, r: &Fs) { let p = L { x: o, a: r } }
fn f(y: u8, r: &u8) { let s: String = P { a: y, b: r } }
fn f(y: u8, r: &u8) { let s: String = P { a: r, b: y } }
fn f(r: &u8, t: &bool) { let p = P { a: r, b: t } }
fn f(y: u8, e: A!u8) { let p = P { a: y, b: &e } }"#;
    check(items, right, wrong);
}

#[test]
fn cases_of_two_error_sets_do_not_mix_in_the_breaks_of_a_loop() {
    let src = "error E { B(n: i64) }
error G { C }
fn f(k: bool) { let x = loop { break { if k { break E.B(n: 3) }
    G.C } } }
";
    assert_eq!(codes(src), ["E0401"]);
}
