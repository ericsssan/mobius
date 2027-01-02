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
fn f() { let h = H { f: 1 }
    let s: &str = h.f }
fn f() { let p = P2 { a: 1, b: "s" } }
fn f() { let h = H<i64, i64>{ f: 1 } }
fn f() { let h = H { f: H { f: 1 } }
    let s: &str = h.f.f }
fn f() { let h = H { n: 1 } }
fn f() { let h = H { f: 1, n: "s" } }
fn f() { let l = L<u8>{ xs: ["s"], o: None } }
fn f() { take(H { f: 300 }) }
fn f() { let h: H<u8> = H<i64>{ f: 1 } }
fn f() i64 = H { f: 1 }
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
fn f() i64 = G { v: 1 }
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

const PLACES: &str = "struct H<T> { f: T }
struct W<A> { a: A, b: A }
struct X<A> { a: H<A>, b: List<A>, c: Option<A>, d: (A, i64), e: fn() A, g: fn(A) A }
enum C<A> { V(a: H<A>, b: (A, i64), c: fn() A), N }
fn two<A>(a: A, b: A) {}
fn read(h: &H<u8>) {}
fn write(h: &mut H<u8>) {}
fn h8() H<u8> = H { f: 1 }
fn b8() u8 = 1
fn id8(x: u8) u8 = x
fn no() bool = true
fn stop8() never = panic(\"a\")
";

/// The code of `body` in a function with a `c: bool` and a `y: u8`.
fn in_places(body: &str) -> Vec<&'static str> {
    codes(&format!("{PLACES}fn f(c: bool, y: u8) {{\n{body}\n}}\n"))
}

/// Two values beside each other, in both orders.
#[test]
fn a_number_takes_the_type_of_the_value_beside_it() {
    let places = [
        "two(@, #)",
        "let q = @ == #",
        "let q = [@, #]",
        "let q = [@, #, @]",
        "let q = if c { @ } else { # }",
        "let q = match y { 0 => @, 1 => #, _ => @ }",
        "let q = loop { if c { break @ }\n break # }",
        "let q = W { a: @, b: # }",
        "let q = [W { a: @, b: @ }, W { a: #, b: @ }]",
        "let q = [() => @, () => #]",
    ];
    for (known, right, wrong) in [
        ("h8()", "H { f: 1 }", "H { f: 300 }"),
        ("h8()", "H { f: 1 }", "H { f: -1 }"),
        ("h8()", "H { f: 1 }", "H { f: 1.5 }"),
        ("h8()", "H { f: 1 }", "H { f: true }"),
        ("Some(y)", "Some(1)", "Some(300)"),
        ("[y]", "[1]", "[300]"),
        ("[[y]]", "[[1]]", "[[\"a\"]]"),
        ("Some(h8())", "Some(H { f: 1 })", "Some(H { f: -(300) })"),
        ("H { f: [y] }", "H { f: [1] }", "H { f: [y, 300] }"),
        ("H { f: 1 }", "H { f: 2 }", "H { f: \"a\" }"),
    ] {
        for place in places {
            for (a, b) in [(known, right), (right, known)] {
                let body = place.replace('@', a).replace('#', b);
                assert_eq!(in_places(&body), [""; 0], "{body}");
            }
            for (a, b) in [(known, wrong), (wrong, known)] {
                let body = place.replace('@', a).replace('#', b);
                let found = in_places(&body);
                let known = |c: &&str| ["E0101", "E0401"].contains(c);
                assert!(!found.is_empty() && found.iter().all(known), "{body}");
            }
        }
    }
}

/// What a function that never returns gives can be any type.
#[test]
fn a_function_that_never_returns_takes_the_type_beside_it() {
    for place in [
        "two(@, #)",
        "let q = @ == #",
        "let q = [@, #]",
        "let q = if c { @ } else { # }",
        "let q = () => { if c { return @ }\n # }",
    ] {
        for value in ["Some(?)", "H { f: ? }", "[?]"] {
            let fill = |a: &str, b: &str| {
                let body = place.replace('@', &value.replace('?', a));
                let body = body.replace('#', &value.replace('?', b));
                (in_places(&body), body)
            };
            for (a, b) in [("b8", "stop8"), ("stop8", "b8"), ("stop8", "stop8")] {
                let (found, body) = fill(a, b);
                assert_eq!(found, [""; 0], "{body}");
            }
            for (a, b) in [("b8", "no"), ("no", "b8")] {
                let (found, body) = fill(a, b);
                assert!(!found.is_empty(), "{body}");
            }
        }
    }
    // In a type that is not built again, it still is the type it was.
    for value in ["v", "[v]", "Some(v)", "H { f: v }"] {
        let want = value.replace('v', "Fs").replace("[Fs]", "List<Fs>");
        let want = want
            .replace("Some(Fs)", "Option<Fs>")
            .replace("H { f: Fs }", "H<Fs>");
        let src = format!(
            "{PLACES}error E {{ Bad }}\nfn g(x: {want}) {{}}\nfn f(v: E!fn() never) {{ g({value}) }}\n"
        );
        assert_eq!(codes(&src), ["E0401"], "{src}");
    }
}

/// Every field in turn is the one that says the type, before or after the
/// others.
#[test]
fn each_field_can_say_the_arguments_of_a_literal() {
    let open = [
        "H { f: 1 }",
        "[1, 2]",
        "None",
        "(1, 2)",
        "() => 1",
        "x => x",
    ];
    let known = ["h8()", "[1, y]", "Some(y)", "(y, 2)", "b8", "id8"];
    let wrong = [
        "H { f: true }",
        "[true]",
        "Some(300)",
        "(true, 2)",
        "no",
        "(x: bool) => x",
    ];
    let names = ["a", "b", "c", "d", "e", "g"];
    let literal = |values: &[&str], order: &mut dyn Iterator<Item = usize>| {
        let fields: Vec<_> = order
            .map(|i| format!("{}: {}", names[i], values[i]))
            .collect();
        format!("X {{ {} }}", fields.join(", "))
    };
    for i in 0..names.len() {
        let mut values = open;
        values[i] = known[i];
        for literal in [
            literal(&values, &mut (0..6)),
            literal(&values, &mut (0..6).rev()),
        ] {
            let right = format!("let q = {literal}\nlet z: X<u8> = q");
            assert_eq!(in_places(&right), [""; 0], "{right}");
            let other = right.replace("X<u8>", "X<i64>");
            assert_eq!(in_places(&other), ["E0401"], "{other}");
        }
        for (j, &bad) in wrong.iter().enumerate().filter(|(j, _)| *j != i) {
            let mut values = values;
            values[j] = bad;
            for literal in [
                literal(&values, &mut (0..6)),
                literal(&values, &mut (0..6).rev()),
            ] {
                let found = in_places(&format!("let q = {literal}"));
                assert!(!found.is_empty(), "{literal}");
            }
        }
    }
    for (body, expected) in [
        (
            "let q = C.V(H { f: 1 }, (y, 2), () => 1)\nlet z: C<u8> = q",
            &[][..],
        ),
        ("let q = C.V(h8(), (true, 2), b8)", &["E0401"]),
        ("let q = W { a: 1, b: 2 }\nlet z: W<i64> = q", &[]),
        ("let q = W { a: 1, b: 2 }\nlet z: W<u8> = q", &["E0401"]),
        ("let h = h8()\nlet q = H { ...h }\nlet z: H<u8> = q", &[]),
        ("let h = h8()\nlet q = H { ...h, f: 300 }", &["E0101"]),
    ] {
        assert_eq!(in_places(body), expected, "{body}");
    }
}

#[test]
fn a_literal_in_a_literal_is_checked_once() {
    let deep = (0..40).fold("y".to_string(), |v, _| format!("H {{ f: {v} }}"));
    assert_eq!(in_places(&format!("let q = {deep}")), [""; 0]);
    let wide = (0..40).fold("1".to_string(), |v, _| format!("[{v}]"));
    assert_eq!(in_places(&format!("let q = {wide}")), [""; 0]);
}

/// Each table of types, and a value that is in it when its number is settled.
const TABLES: [(&str, &str); 10] = [
    ("value_types", "let q = [H { f: 1 }, h8()]"),
    ("call_args", "two(H { f: 1 }, h8())"),
    ("shared_pointees", "read(&H { f: 1 })"),
    ("exclusive_pointees", "write(&mut H { f: 1 })"),
    ("noncopy_reference_pointees", "read(&H { f: 1 })"),
    ("checked_expression_items", "let q = [() => 1, () => y]"),
    (
        "checked_inner_items",
        "let q = () => [[H { f: 1 }], [h8()]]",
    ),
    ("callback_items", "let q = [() => 1, () => y]"),
    (
        "callback_iterable_items",
        "let q = [(n: u8) => [H { f: 1 }], (n: u8) => [h8()]]",
    ),
    (
        "callback_option_items",
        "let q = [(n: u8) => Some(1), (n: u8) => Some(n)]",
    ),
];

#[test]
fn a_table_that_is_not_settled_is_an_internal_error() {
    use crate::typeck::open::FORGOTTEN;
    for (table, body) in TABLES {
        assert_eq!(in_places(body), [""; 0], "{body}");
        FORGOTTEN.set(table);
        let found = std::panic::catch_unwind(|| in_places(body));
        FORGOTTEN.set("");
        let error = found.expect_err(table);
        let message = error.downcast_ref::<String>().expect("a message");
        assert!(message.starts_with(table), "{table}: {message}");
    }
}

/// A new table by span is settled with the others, or named here with the
/// reason why no number in it can be open.
#[test]
fn every_table_of_types_is_settled() {
    let source = include_str!("typeck.rs");
    let fields = source
        .split("\nstruct Checker<")
        .nth(1)
        .expect("the checker");
    let fields = fields.split("\n}\n").next().expect("its fields");
    let plain = [
        "BorrowAccess",
        "Option",
        "Ownership",
        "Owner",
        "SelfMode",
        "Span",
        "Storage",
        "SyntaxNode",
        "Vec",
        "bool",
        "usize",
        "CaseCall",
        "BorrowedOptionBinding",
    ];
    let named = [
        // The open and the settled values themselves.
        "open",
        "settled",
        // Receivers: nothing beside a receiver gives it a type.
        "method_recv",
        "borrowed_field_receivers",
        "enumerated",
        "iterator_values",
        // Results of calls, which have no open number.
        "checked_method_results",
        "call_ref_access",
        "option_call_results",
        "method_ref_results",
        "method_callees",
        "cap_rets",
        // Values with a type that is declared or a type parameter.
        "declared_results",
        "param_values",
        "scalar_referents",
        "indexed_tuple_items",
        "borrowed_struct_places",
        // Filled for a lambda only where its result is wanted.
        "contextual_lambda_bodies",
        // `expect_argument` asks the branch again.
        "untyped_joins",
    ];
    let mut tables = 0;
    for field in fields.lines().map(str::trim) {
        let Some((name, held)) = field.split_once(": HashMap<Span, ") else {
            continue;
        };
        let mut types = held
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty());
        if types.all(|t| plain.contains(&t)) {
            continue;
        }
        let settled = TABLES.iter().any(|(table, _)| *table == name);
        assert!(settled != named.contains(&name), "{name}");
        tables += usize::from(settled);
    }
    assert_eq!(tables, TABLES.len());
}

/// Beside an open number too, a value without a type is no capability.
#[test]
fn nothing_untyped_is_a_capability_in_a_literal() {
    let items = "struct H<T> { c: Fs, n: T }
struct O<T> { c: Option<Fs>, n: T }
struct M<T> { c: Map<i64, Fs>, n: T }
struct L<T> { c: List<Fs>, n: T }
struct T2<T> { c: (i64, (Fs, u8)), n: T }
struct P { c: (Fs, i64) }
struct F { c: (Fs, fn() u8) }
struct N { c: (i64, (Fs, u8)) }
struct G<T> { c: (Fs, T, fn() u8) }
enum D<T> { V(c: (Fs, fn() u8), n: T) }
fn stop() never = panic(\"a\")
enum E<T> { V(c: (Fs, i64), n: T) }
";
    for place in [
        "let q = H { c: @, n: 1 }",
        "let q = [H { c: fs, n: 1 }, #]",
        "let q = [#, H { c: fs, n: 1 }]",
        "let q = [Some(H { c: fs, n: 1 }), Some(#)]",
        "let q = O { c: Some(@), n: 1 }",
        "let q = L { c: [@], n: 1 }",
        "let q = T2 { c: (1, (@, 2)), n: 1 }",
        "let q = P { c: (@, 1) }",
        "let q = P { c: if c { (fs, 1) } else { (@, 1) } }",
        "let t = (@, 1)\nlet q = P { c: t }",
        "let t = (@, stop)\nlet q = F { c: t }",
        "let u = (@, y)\nlet t = (1, u)\nlet q = T2 { c: t, n: 1 }",
        "let t = (@, 1, stop)\nlet q = G { c: t }",
        "let t = (@, stop)\nlet q = D.V(t, 1)",
        "let q = E.V((@, 1), 1)",
        "let q: E<u8> = E.V((@, 1), 1)",
    ] {
        let check = |value: &str, whole: &str| {
            let body = place.replace('@', value).replace('#', whole);
            let params = "fs: Fs, c: bool, xs: List<i64>, y: u8";
            let src = format!("{items}fn f({params}) {{\nlet w = xs.handle()\n{body}\n}}\n");
            (codes(&src), src)
        };
        let (found, src) = check("fs", "H { c: fs, n: 2 }");
        assert_eq!(found, [""; 0], "{src}");
        for (value, whole) in [("w", "w"), ("\"a\"", "\"a\"")] {
            let (found, src) = check(value, whole);
            assert_eq!(found, ["E0401"], "{src}");
        }
    }
    for body in [
        "M { c: xs.handle(), n: 1 }",
        "{ let t = (1, xs.handle())\nT2 { c: t, n: 1 } }",
        "{ let t = (1, xs.handle())\nN { c: t } }",
        "P { c: if c { (fs, 1) } }",
        "P { c: {} }",
    ] {
        let src = format!("{items}fn f(fs: Fs, c: bool, xs: List<i64>) {{ let q = {body} }}\n");
        assert_eq!(codes(&src), ["E0401"], "{src}");
    }
}
