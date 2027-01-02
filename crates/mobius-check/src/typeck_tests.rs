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

const WRITES: &str = "struct P { n: i64, name: String, tags: List<i64> }
struct W { inner: P, ps: List<P> }
struct H { p: P }
struct G<T> { p: P, t: T }
enum E { A(p: P), B }
type M = &mut P
type Ints = []i64
impl H { fn get(self: &Self) &P = &self.p
fn mut(self: &mut Self) &mut P = &mut self.p }
impl<T> G<T> { fn mut(self: &mut Self) &mut P = &mut self.p }
trait Z { fn z(self) }
fn mk() P = P { n: 1, name: \"a\".toString(), tags: [1] }
fn pick(a: &P) &P = a
fn pickMut(a: &mut P) &mut P = a
fn slice(a: &mut List<i64>) &mut []i64 = &mut a[0..1]
fn dup(a: &P) P = a.clone()
fn id<T>(x: T) T = x
";

#[test]
#[rustfmt::skip]
fn writes_through_a_shared_reference_are_e0301() {
    for src in [
        // Parameters.
        "fn f(p: &P) { p.n = 1 }",
        "fn f(p: &P) { p.n += 1 }",
        "fn f(p: &P) { (p).n = 1 }",
        "fn f(p: &P) { p.name = \"b\".toString() }",
        "fn f(w: &W) { w.inner.n = 1 }",
        "fn f(xs: &List<i64>) { xs[0] = 1 }",
        "fn f(xs: &List<P>, q: P) { xs[0] = q }",
        "fn f(m: &Map<i64, i64>) { m[0] = 1 }",
        "fn f(xs: []i64) { xs[0] = 1 }",
        "fn f(x: &(i64, i64)) { x.0 = 1 }",
        "fn f(p: &P) { let g = () => { p.n = 1 }\ng() }",
        // Locals.
        "fn f() { let p = mk()\nlet r = &p\nr.n = 1 }",
        "fn f(a: P) { let r: &P = &a\nr.n = 1 }",
        "fn f(p: &P) { let q = p\nq.n = 1 }",
        "fn f(w: &W) { let q = &w.inner\nq.n = 1 }",
        "fn f(w: &W) { let p = &w.ps[0]\np.n = 1 }",
        // `self`, which is owned or borrowed.
        "impl P { fn set(self: &P) { self.n = 1 } }",
        "impl P { fn set(self: &Self) { self.n = 1 } }",
        "impl P { fn set(self) { self.n = 1 } }",
        "impl W { fn set(self) { self.inner.n = 1 } }",
        "impl P { fn set(self: (&Self)) { self.n = 1 } }",
        "impl P { fn set(self: Self) { self.n = 1 } }",
        "impl P { fn set(self: &P) { self.tags[0] = 1 } }",
        "impl<T> G<T> { fn set(self: &Self) { self.p.n = 1 } }",
        "impl Z for &P { fn z(self) { self.n = 1 } }",
        "impl Z for (M, i64) { fn z(self) { self.1 = 1 } }",
        "impl Z for (M, P) { fn z(self) { self.1.n = 1 } }",
        // Results.
        "fn f(a: &P) { pick(a).n = 1 }",
        "fn f(a: &P) { let r = pick(a)\nr.n = 1 }",
        "fn f(h: &H) { h.get().n = 1 }",
        "fn f(xs: &List<P>) { xs.first()!.n = 1 }",
        "fn f(xs: &List<P>) { xs.get(0)!.n = 1 }",
        "fn f(o: Option<&P>) { o!.n = 1 }",
        "fn f(o: Option<&P>) { o.unwrap().n = 1 }",
    ] {
        assert_eq!(codes(&format!("{WRITES}{src}")), ["E0301"], "{src}");
    }
}

#[test]
#[rustfmt::skip]
fn writes_through_a_mutable_reference_or_an_owned_var_are_accepted() {
    for src in [
        // Parameters, their fields and elements.
        "fn f(p: &mut P) { p.n = 1\np.tags[0] = 2 }",
        "fn f(w: &mut W) { w.ps[0].n = 1\nw.inner.tags[0] = 2 }",
        "fn f(var w: W) { w.ps[0].n = 1 }",
        "fn f(r: M) { r.n = 1\nlet s = r\ns.n = 2 }",
        "fn f(m: &mut Map<i64, i64>) { m[1] = 2 }",
        "fn f(var m: Map<i64, i64>) { m[1] = 2 }",
        "fn f(m: &mut Map<i64, P>) { m.getMut(1)!.n = 1 }",
        "fn f(s: &mut []P) { s[0].n = 1 }",
        "fn f(s: &mut Ints) { s[0] = 1\nlet t = s\nt[0] = 2 }",
        "fn f(t: (&mut P, i64)) { let (p, n) = t\np.n = n\nt.0.n = 2 }",
        "fn f() { var a = mk()\nlet g = (p: &mut P) => { p.n = 1 }\ng(&mut a) }",
        // Locals. A `var` that holds a `&T` may be bound again.
        "fn f(w: &mut W) { let p = &mut w.inner\np.n = 1 }",
        "fn f(w: &mut W) { let v = w\nv.inner.n = 1 }",
        "fn f(a: &P, b: &P) i64 { var r = a\nr = b\nr.n }",
        "fn f() { var a = mk()\nvar b = mk()\nvar r = &mut a\nr.n = 1\nr = &mut b\nr.n = 2 }",
        "fn f(b: &P) { var b = b.clone()\nb.n = 1 }",
        "fn f(b: &P) { var t = b.tags.clone()\nt[0] = 1 }",
        "fn f(b: &P) { var a = mk()\nlet b = &mut a\nb.n = 1 }",
        "fn f(a: &P) { var t = (a.n, 1)\nt.0 = 2 }",
        "fn f() { var a = mk()\nvar b = mk()\nlet x = &a\n{ let x = &mut b\nx.n = 1 } }",
        "fn f() { var xs = [1, 2, 3]\nlet s = &mut xs[0..2]\ns[0] = 1 }",
        "fn f() { var a = mk()\n(&mut a).n = 1\n(a).n = 2 }",
        // A `&mut` next to a `&`, or in a value with one.
        "fn f(b: &P) { var a = mk()\nlet t = (&mut a, b)\nt.0.n = 1 }",
        "fn f() { var a = mk()\nlet b = mk()\nlet (x, y) = (&mut a, &b)\nx.n = y.n }",
        "fn f(xs: &mut List<P>, ys: &List<P>) { for (x, y) in xs.iterMut().zip(ys.iter()) { x.n = y.n } }",
        // `self`.
        "impl<T> G<T> { fn set(self: &mut Self) { self.p.n = 1\nself.p.tags[0] = 2 } }",
        "impl<T> G<T> { fn set(self: &mut G<T>) { self.p.n = 1 } }",
        "impl P { fn set(self: M) { self.n = 1 } }",
        "impl P { fn set(self: (&mut Self)) { self.n = 1 } }",
        "impl Z for &mut P { fn z(self) { self.n = 1\nself.tags[0] = 2 } }",
        "impl Z for M { fn z(self: Self) { self.n = 1 } }",
        "impl Z for &mut []i64 { fn z(self) { self[0] = 1 } }",
        "impl Z for (M, i64) { fn z(self) { self.0.n = 1 } }",
        "impl Z for [2]&mut P { fn z(self) { self[0].n = 1 } }",
        "impl P { fn set(self: &mut Self) { let me = self\nme.n = 1 } }",
        "impl P { fn set(self: &mut Self) { let g = () => { self.n = 1 }\ng() } }",
        "impl P { fn f(self) { var q = mk()\nq.n = 2 } }",
        // Results.
        "fn f() { var a = mk()\npickMut(&mut a).n = 1\nlet r = pickMut(&mut a)\nr.n = 2 }",
        "fn f() { var a = mk()\nid(&mut a).n = 1\nlet r = id(&mut a)\nr.n = 2 }",
        "fn f() { var h = H { p: mk() }\nh.mut().n = 1\nlet r = h.mut()\nr.n = 2 }",
        "fn f() { var g = G { p: mk(), t: 1 }\ng.mut().n = 1\nlet r = g.mut()\nr.n = 2 }",
        "fn f(a: &P) { var c = dup(a)\nc.n = 1\ndup(a).n = 2 }",
        "fn f() { var xs = [1, 2, 3]\nvar s = slice(&mut xs)\ns[0] = 1\nslice(&mut xs)[0] = 2 }",
        "fn f(c: bool, a: &mut P, b: &mut P) { let r = if c { a } else { b }\nr.n = 1 }",
        "fn f(xs: &mut List<P>) { xs.getMut(0).unwrap().n = 1\nlet p = xs.getMut(0)!\np.n = 2 }",
        "fn f(xs: &mut List<P>) { var it = xs.iterMut()\nit.next()!.n = 1\nwhile let Some(p) = it.next() { p.n = 2 } }",
        // Payloads and items.
        "fn f(var o: Option<P>) { o!.n = 1 }",
        "fn f(o: Option<&mut P>) { o!.n = 1 }",
        "fn f(o: Option<&mut P>) { if let Some(p) = o { p.n = 1 } }",
        "fn f(o: &mut Option<P>) { match o { Some(p) => { p.n = 1 }, None => {} } }",
        "fn f(e: &mut E) { match e { A(p) => { p.n = 1 }, B => {} } }",
        "fn f(xs: &mut List<P>) { for p in xs { p.n = 1 } }",
        "fn f(xs: &mut List<P>) { for p in xs.iterMut().filter(q => q.n == 1) { p.n = 2 } }",
        "fn f() { var xs = [mk()]\nfor p in &mut xs { p.n = 1 } }",
    ] {
        assert_eq!(codes(&format!("{WRITES}{src}")), Vec::<&str>::new(), "{src}");
    }
}

#[test]
fn if_let_typed_binding_stays_in_success_branch() {
    for failure in [
        "",
        "else { let failed: bool = value }",
        "else if value { let failed: bool = value }",
    ] {
        let src = format!(
            "fn next(flag: bool) Option<i64> = if flag {{ Some(1) }} else {{ None }}
fn f(value: bool) {{
    if let Some(value) = next(value) {{
        let first: i64 = value
        let second: i64 = value
    }} {failure}
    let joined: bool = value
}}
"
        );
        assert_eq!(codes(&src), Vec::<&str>::new(), "{failure}");
        assert_eq!(codes(&src.replace("first: i64", "first: bool")), ["E0401"]);
        assert_eq!(
            codes(&src.replace("joined: bool", "joined: i64")),
            ["E0401"]
        );
        if !failure.is_empty() {
            assert_eq!(
                codes(&src.replace("failed: bool", "failed: i64")),
                ["E0401"]
            );
        }
    }
}

#[test]
fn while_let_payload_types() {
    for (condition, expected) in [
        ("Some(1)", Some("i64")),
        ("xs.get(0)", Some("i64")),
        ("Some(&item)", None),
    ] {
        let src = format!(
            "fn f(xs: List<i64>, item: i64) {{
    while let Some(payload) = {condition} {{
        print(payload)
        break
    }}
}}
"
        );
        let offset = src.find("payload").unwrap();
        let source = crate::ModuleSource {
            path: String::new(),
            package: String::new(),
            name: String::new(),
            src,
        };
        let result = crate::type_at(&[source], 0, offset);
        assert!(
            result.check.diagnostics.is_empty(),
            "{condition}: {:?}",
            result.check.diagnostics
        );
        assert_eq!(
            result
                .found
                .as_ref()
                .filter(|(span, _)| *span == (offset..offset + "payload".len()))
                .map(|(_, ty)| ty.as_str()),
            expected,
            "{condition}"
        );
    }
}

#[test]
fn while_let_user_enum_payload_is_type_checked() {
    for (ty, expected) in [("i64", &[][..]), ("bool", &["E0401"][..])] {
        let src = format!(
            "enum Step {{ Next(n: i64), Done }}
fn f(step: Step) {{
    while let Next(payload) = step {{
        let value: {ty} = payload
        break
    }}
}}
"
        );
        assert_eq!(codes(&src), expected, "{ty}");
    }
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
fn declared_string_shadows_std_string() {
    let src = "struct String {\n    n: i64\n}\nimpl String {\n    fn get(self) i64 = self.n\n}\nfn make() String = String { n: 1 }\nfn f() i64 {\n    let s: String = make()\n    s.get()\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    assert_eq!(
        codes(&format!("{src}fn bad() String = \"std ${{1}}\"\n")),
        ["E0401"]
    );
}

#[test]
fn declared_string_enum_shadows_std_string() {
    assert_eq!(
        codes("enum String { Value }\nfn f(s: String) String = s\n"),
        Vec::<&str>::new()
    );
    assert_eq!(
        codes("enum String { Value }\nfn f() String = \"std ${1}\"\n"),
        ["E0401"]
    );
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
    assert_eq!(
        codes("fn f() {\n    let x = 5\n    (x) = 6\n}\n"),
        ["E0301"]
    );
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
    let src = r#"import std.json
struct User { name: String }
fn f(xs: i32) {
    let g = (x: i32) => x
    for i in 0..3 { log(xs) }
    match xs { n => log(n) }
    json.parse("a")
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
fn generic_bodies_check_reference_returns() {
    for (declaration, reference, source) in [
        (
            "fn pick<T>(u: &mut User, x: T, flag: bool)",
            "&mut User",
            "u",
        ),
        ("fn pick<T>(u: &User, x: T, flag: bool)", "&User", "u"),
        ("fn pick<T>(u: &str, x: T, flag: bool)", "&str", "u"),
        (
            "impl User { fn pick<T>(self: &mut Self, x: T, flag: bool)",
            "&mut Self",
            "self",
        ),
    ] {
        let end = if source == "self" { " }" } else { "" };
        for body in [
            "= VALUE",
            "{ let result = VALUE\n result }",
            "{ return (VALUE) }",
            "{ if flag { return VALUE }\n SOURCE }",
            "= match flag { true => VALUE, false => SOURCE }",
        ] {
            for (value, expected) in [(source, &[][..]), ("x", &["E0401"][..])] {
                let body = body.replace("VALUE", value).replace("SOURCE", source);
                let src =
                    format!("struct User {{ age: i64 }}\n{declaration} {reference} {body}{end}");
                assert_eq!(codes(&src), expected, "{src}");
            }
        }
    }
}

#[test]
fn generic_values_cannot_satisfy_reference_expectations() {
    for (result, body) in [
        ("&mut User", "{ let result: &mut User = VALUE\n result }"),
        ("&mut User", "{ var result = u\n result = VALUE\n result }"),
        (
            "&mut User",
            "{ var result = (u)\n if flag { result = VALUE }\n result }",
        ),
        (
            "&mut User",
            "{ let alias = u\n var result = alias\n result = VALUE\n result }",
        ),
        ("&mut User", "= relay(VALUE)"),
        ("Option<&mut User>", "= Some(VALUE)"),
        (
            "Option<&mut User>",
            "{ let copy = Some(VALUE)\n return copy }",
        ),
        (
            "Option<&mut User>",
            "= match flag { true => Some(VALUE), false => Some(u) }",
        ),
        (
            "Option<&mut User>",
            "= if flag { Some(VALUE) } else { None }",
        ),
        ("Option<&str>", "= Some(VALUE)"),
    ] {
        let source = if result == "Option<&str>" {
            "&str"
        } else {
            "&mut User"
        };
        for (value, count) in [("u", 0), ("x", 1)] {
            let src = format!(
                "struct User {{ age: i64 }}\nfn relay(u: &mut User) &mut User = u\n\
                 fn pick<T>(u: {source}, x: T, flag: bool) {result} {}",
                body.replace("VALUE", value),
            );
            let report = check_source(&src);
            assert_eq!(
                report
                    .diagnostics
                    .iter()
                    .filter(|d| d.code == "E0401")
                    .count(),
                count,
                "{src}\n{:?}",
                report.diagnostics,
            );
            if count == 0 {
                assert!(
                    report.diagnostics.is_empty(),
                    "{src}\n{:?}",
                    report.diagnostics
                );
            }
        }
    }
}

#[test]
fn generic_impl_reference_expectations_use_the_instantiated_field_type() {
    for (receiver, result, body, expected) in [
        ("&mut Self", "&mut T", "= &mut self.v", &[][..]),
        ("Self", "&User", "= self.v", &["E0706", "E0401"][..]),
        ("&Self", "&User", "= self.v", &["E0401"][..]),
        ("&mut Self", "&mut User", "= self.v", &["E0401"][..]),
        (
            "&mut Self",
            "&mut User",
            "{ let alias = self\n alias.v }",
            &["E0401"][..],
        ),
        ("&Self", "&mut T", "= self.v", &["E0401"][..]),
    ] {
        let src = format!(
            "struct User {{ age: i64 }}\nstruct Box<V> {{ v: V }}\n\
             impl<T> Box<T> {{ fn pick(self: {receiver}) {result} {body} }}"
        );
        assert_eq!(codes(&src), expected, "{src}");
    }
}

#[test]
fn generic_self_field_returns_follow_receiver_access() {
    for (receiver, result) in [("Self", "T"), ("&Self", "&T"), ("&mut Self", "&mut T")] {
        for body in ["= self.v", "{ let alias = (self)\n alias.v }"] {
            let src = format!(
                "struct Box<V> {{ v: V }}\nfn free<T>(v: {result}) {result} = v\n\
                 impl<T> Box<T> {{ fn pick(self: {receiver}) {result} {body} }}"
            );
            assert!(codes(&src).is_empty(), "{src}");
        }
    }
}

#[test]
fn generic_values_cannot_satisfy_resolved_method_reference_parameters() {
    for call in [
        "direct(VALUE, true)",
        "direct(flag: true, u: VALUE)",
        "h.take(VALUE, true)",
        "h.take(flag: true, u: VALUE)",
    ] {
        for (value, expected) in [("u", &[][..]), ("x", &["E0401"][..])] {
            let src = format!(
                "struct User {{ age: i64 }}\nstruct Host {{ id: i64 }}\n\
                 fn direct(u: &mut User, flag: bool) {{}}\n\
                 impl Host {{ fn take(self: &Self, u: &mut User, flag: bool) {{}} }}\n\
                 fn call<T>(h: Host, u: &mut User, x: T) {{ {} }}",
                call.replace("VALUE", value),
            );
            let expected = if value == "x" && call.starts_with("direct") {
                &["E0401", "E0712"][..]
            } else {
                expected
            };
            assert_eq!(codes(&src), expected, "{src}");
        }
    }
}

#[test]
fn generic_method_arguments_resolve_on_borrowed_receivers() {
    let declarations = "
        struct User { age: i64 }
        struct Host { id: i64 }
        struct Other { id: i64 }
        type HostAlias = Host
        fn me(h: &mut Host) &mut Host = h
        impl Host {
            fn take(self: &mut Self, u: &mut User) {}
            fn set(self: &mut Self, u: &mut User) {}
            fn with_default(self: &Self, u: &mut User, flag: bool = true) {}
            fn optional(self: &Self, u: Option<&mut User>) {}
            fn generic<V>(self: &mut Self, value: V, u: &mut User) {}
            fn generic_ref<V>(self: &mut Self, u: &mut V) {}
            fn again(self: &mut Self) &mut Self = self
        }
        impl Other { fn take<V>(self: &mut Self, u: V) {} }
        trait Take { fn trait_take(self: &mut Self, u: &mut User) }
        impl Take for Host { fn trait_take(self: &mut Self, u: &mut User) {} }
    ";
    for (receiver, body) in [
        ("&mut Host", "h.take(VALUE)"),
        ("&mut Host", "h.take(u: VALUE)"),
        ("&Host", "h.with_default(VALUE)"),
        ("&Host", "h.with_default(flag: false, u: VALUE)"),
        ("&Host", "h.optional(Some(VALUE))"),
        ("&mut Host", "h.generic(true, VALUE)"),
        ("&mut Host", "h.generic(u: VALUE, value: true)"),
        ("&mut Host", "h.generic_ref(VALUE)"),
        ("&mut Host", "h.trait_take(u: VALUE)"),
        ("&mut HostAlias", "h.take(VALUE)"),
        ("&mut Host", "let alias = (h)\n alias.take(VALUE)"),
        ("&Host", "let alias = h\n alias.with_default(VALUE)"),
        ("&mut Host", "(me(h)).set(VALUE)"),
        ("&mut Host", "let alias = me(h)\n alias.set(VALUE)"),
        ("&mut Host", "h.again().set(VALUE)"),
    ] {
        for (value, expected) in [("u", &[][..]), ("x", &["E0401"][..])] {
            let body = body.replace("VALUE", value);
            let src = format!(
                "{declarations}\nfn call<T>(h: {receiver}, u: &mut User, x: T) {{ {body} }}"
            );
            assert_eq!(codes(&src), expected, "{receiver} / {body}");
        }
    }
    for (receiver, body) in [
        ("&mut Other", "h.take(x)"),
        ("T", "h.take(x)"),
        ("&Host", "h.optional(None)"),
    ] {
        let src = format!("{declarations}\nfn call<T>(h: {receiver}, x: T) {{ {body} }}");
        assert!(codes(&src).is_empty(), "{receiver} / {body}");
    }
}

#[test]
fn generic_method_arguments_use_checked_receiver_evidence() {
    let declarations = "
        struct User { age: i64 }
        struct Host { id: i64 }
        struct Parent { h: Host }
        struct Other { id: i64 }
        trait Taker { fn take(self: &Self, u: &mut User) }
        trait OtherTaker { fn take<V>(self: &Self, u: V) }
        impl Host { fn take(self: &mut Self, u: &mut User) {} }
        impl Other { fn take<V>(self: &mut Self, u: V) {} }
    ";
    for (generics, receiver, body, reject) in [
        ("H: Taker", "h: H", "h.take(VALUE)", true),
        ("H: Taker", "h: H", "h.take(u: VALUE)", true),
        ("H: Taker", "h: &H", "(h).take(VALUE)", true),
        ("H: Taker + OtherTaker", "h: H", "h.take(VALUE)", false),
        ("H", "h: H", "h.take(VALUE)", false),
        (
            "H",
            "initial: Parent",
            "var p = initial\n (&mut p.h).take(u: VALUE)",
            true,
        ),
        ("H", "p: &mut Parent", "(&mut p.h).take(VALUE)", true),
        (
            "H",
            "h: &mut Host",
            "var alias = h\n alias.take(VALUE)",
            true,
        ),
        (
            "H",
            "h: &mut Host, other: &mut Other",
            "var alias = h\n alias = other\n alias.take(VALUE)",
            false,
        ),
        (
            "H",
            "h: &mut Host, other: &mut Other",
            "var alias = h\n if true { let alias = other\n alias.take(VALUE) }",
            false,
        ),
        (
            "H",
            "h: &mut Host, other: &mut Other",
            "var alias = h\n if true { let alias = other\n alias.take(true) }\n alias.take(VALUE)",
            true,
        ),
    ] {
        for value in ["x", "u"] {
            let body = body.replace("VALUE", value);
            let src = format!(
                "{declarations}\nfn call<{generics}, T>({receiver}, x: T, u: &mut User) {{ {body} }}"
            );
            // `alias = other` assigns a `&mut Other` to a `&mut Host`.
            let assigns_other = body.contains("\n alias = other");
            let wrong_argument = value == "x" && (reject || assigns_other);
            let errors = usize::from(wrong_argument) + usize::from(assigns_other);
            let expected = vec!["E0401"; errors];
            assert_eq!(codes(&src), expected, "{generics} / {receiver} / {body}");
        }
    }
}

#[test]
fn generic_method_arguments_keep_trait_signature_diagnostics() {
    let caller = "
        fn call<H: Taker, T>(h: &H, x: T, y: T) {
            h.take(u: x, extra: Some(1))
            h.take(u: y, extra: Some(2))
        }
    ";
    for caller_first in [true, false] {
        for (option, expected) in [
            ("Option<i64,i64>", &["E0309"][..]),
            ("Option<i64>", &["E0401", "E0401"][..]),
        ] {
            let declaration =
                format!("trait Taker {{ fn take(self: &Self, u: &i64, extra: {option}) }}");
            let src = if caller_first {
                format!("{caller}\n{declaration}")
            } else {
                format!("{declaration}\n{caller}")
            };
            assert_eq!(codes(&src), expected, "{src}");
        }
    }
}

#[test]
fn generic_struct_field_types_are_checked_once_at_declaration() {
    let uses = [
        "",
        "fn one(a: Box<i64>) {}",
        "fn many(a: Box<i64>, b: Box<i64>, c: Box<String>) {}",
    ];
    for (field, expected) in [
        ("v: Option<i64, i64>", &["E0309"][..]),
        ("v: Option<T, T>", &["E0309"]),
        ("v: List<Option<T, T>>", &["E0309"]),
        ("v: fn(Option<T, T>) T", &["E0309"]),
        ("v: &T", &["E0703"]),
        ("v: T, v: T", &["E0302"]),
        ("v: Option<T>, w: List<Option<Box<T>>>", &[]),
    ] {
        for used in uses {
            let src = format!("struct Box<T> {{ {field} }}\n{used}");
            assert_eq!(codes(&src), expected, "{src}");
        }
    }
}

#[test]
fn unused_recursive_generic_structs_check() {
    for src in [
        "struct A<T> { n: List<A<List<T>>> }",
        "struct A<T> { n: List<B<List<T>>> }\nstruct B<T> { a: List<A<T>> }",
        "struct A<T> { m: Map<i64, A<Map<i64, T>>> }",
    ] {
        assert!(codes(src).is_empty(), "{src}");
    }
    let chain: String = (0..2000)
        .map(|i| format!("struct S{i}<T> {{ n: S{}<T> }}\n", i + 1))
        .collect();
    assert!(codes(&format!("{chain}struct S2000<T> {{ v: T }}")).is_empty());
}

#[test]
fn used_recursive_generic_structs_are_capped() {
    for decls in [
        "struct A<T> { n: List<A<List<T>>> }",
        "struct A<T> { n: List<B<List<T>>> }\nstruct B<T> { a: List<A<T>> }",
        "struct A<T> { m: Map<i64, A<Map<i64, T>>> }",
    ] {
        let src = format!("{decls}\nfn f(a: A<i64>) {{}}");
        assert_eq!(codes(&src), ["E0311"], "{src}");
    }
    let chain: String = (0..2000)
        .map(|i| format!("struct S{i}<T> {{ n: S{}<T> }}\n", i + 1))
        .collect();
    let src = format!("{chain}struct S2000<T> {{ v: T }}\nfn f(a: S0<i64>) {{}}");
    assert_eq!(codes(&src), ["E0311"]);
}

#[test]
fn a_type_too_deep_is_reported_where_diagnostics_are_dropped() {
    let s = "struct S<T> { next: List<S<List<T>>> }\n";
    let w = "struct W<T> { v: T, g: List<S<T>> }\n";
    for rest in [
        "type E = Option<S<i64>>\nfn main() { let x = E.None }",
        "type E = Option<S<i64>>\nfn main() {\n    let x = E.None\n    let y: Option<S<i64>> = None\n}",
        "enum P<A, B> { Both(a: A, b: B), Neither }\ntype Q<B> = P<S<i64>, B>\nfn main() { let x = Q.Neither }",
        &format!("{w}fn main() {{ let x = W {{ v: 1, g: [] }} }}"),
        &format!("{w}fn main() {{\n    let x = W {{ v: 1, g: [] }}\n    let n: bool = x.g\n}}"),
    ] {
        let src = format!("{s}{rest}");
        assert_eq!(codes(&src), ["E0311"], "{src}");
    }
}

/// A program with `n` instances of `P`, from 101 types for each of its two
/// arguments: `part` is written for each, 100 to a function `f`.
fn instances(decl: &str, n: usize, part: fn(usize, &str, &str) -> String, f: &str) -> String {
    let names: String = (0..101).map(|i| format!("struct S{i} {{}}\n")).collect();
    let parts: Vec<String> = (0..n)
        .map(|i| part(i, &format!("S{}", i / 101), &format!("S{}", i % 101)))
        .collect();
    let fns: String = (parts.chunks(100).enumerate())
        .map(|(i, c)| {
            f.replace("NAME", &format!("f{i}"))
                .replace("PARTS", &c.concat())
        })
        .collect();
    format!("{decl}\n{names}{fns}")
}

fn assert_written_instances_are_capped(decl: &str) {
    let part = |i, a: &str, b: &str| format!("a{i}: P<{a}, {b}>, ");
    let src = instances(decl, 10_000, part, "fn NAME(PARTS) {}\n");
    assert!(codes(&src).is_empty(), "{decl}");
    // Two types too many: said once, where the first of them is written.
    let src = instances(decl, 10_002, part, "fn NAME(PARTS) {}\n");
    assert_eq!(codes(&src), ["E0311"], "{decl}");
    let span = check_source(&src).diagnostics[0].span.clone();
    assert!(src[..span.start].ends_with("a10000: "), "{decl}");
}

fn assert_inferred_instances_are_capped(decl: &str, part: fn(usize, &str, &str) -> String) {
    let src = instances(decl, 10_001, part, "fn NAME() {\nPARTS}\n");
    assert_eq!(codes(&src), ["E0311"], "{decl}");
}

#[test]
fn written_generic_enum_instances_are_capped_once() {
    assert_written_instances_are_capped("enum P<A, B> { X(a: A, b: B), N }");
}

#[test]
fn written_generic_struct_instances_are_capped_once() {
    assert_written_instances_are_capped("struct P<A, B> { a: List<A>, b: List<B> }");
}

#[test]
fn instances_that_are_not_types_of_values_do_not_count() {
    // The literal and the call need only types that are there already.
    let part = |i, a: &str, b: &str| format!("a{i}: P<{a}, {b}>, ");
    let decl =
        "struct P<A, B> { a: List<A>, b: List<B> }\nimpl<A, B> P<A, B> { fn make() i64 { 1 } }";
    let mut src = instances(decl, 10_000, part, "fn NAME(PARTS) {}\n");
    src.push_str(
        "fn main() {\n    let n = P { a: [S0 {}], b: [S1 {}] }\n    let k = P.make()\n}\n",
    );
    assert!(codes(&src).is_empty());
}

#[test]
fn the_first_limit_that_a_file_goes_over_is_reported() {
    let src = "struct A<T> { n: List<A<List<T>>> }\nstruct B<T> { n: List<B<List<T>>> }
type E = Option<A<i64>>\ntype F = Option<B<i64>>
fn main() {\n    let x = E.None\n    let y = F.None\n}";
    let found = check_source(src).diagnostics;
    assert_eq!(found.len(), 1);
    assert!(found[0].message.starts_with("type `A` "), "{found:?}");
}

#[test]
fn inferred_generic_enum_instances_are_capped_once() {
    assert_inferred_instances_are_capped("enum P<A, B> { X(a: A, b: B), N }", |i, a, b| {
        format!("let a{i} = P.X({a} {{}}, {b} {{}})\n")
    });
}

#[test]
fn inferred_generic_struct_instances_are_capped_once() {
    assert_inferred_instances_are_capped("struct P<A, B> { a: A, b: B }", |i, a, b| {
        format!("let a{i} = P {{ a: {a} {{}}, b: {b} {{}} }}\n")
    });
}

#[test]
fn long_generic_struct_chains_leave_enum_instances_their_own_limit() {
    let chain = |n: usize| -> String {
        (0..n)
            .map(|i| format!("struct S{i}<T> {{ n: S{}<T> }}\n", i + 1))
            .collect()
    };

    // The end of a 31-struct chain holds an enum six instances deep.
    let mut decls = chain(30);
    decls.push_str("struct S30<T> { n: E5<T> }\n");
    for i in 1..=5 {
        decls.push_str(&format!("enum E{i}<T> {{ W{i}(e: E{}<T>) }}\n", i - 1));
    }
    decls.push_str("enum E0<T> { Z(a: T) }");
    let through_chain = "fn f(a: S0<i64>) {}";
    let direct = "fn g(e: E5<i64>) {
    match e { W5(a) => match a { W4(b) => match b { W3(c) => match c {
        W2(d) => match d { W1(x) => match x { Z(y) => { let z: String = y } } }
    } } } }
}";
    for (first, second) in [(through_chain, direct), (direct, through_chain)] {
        let src = format!("{decls}\n{first}\n{second}");
        assert_eq!(codes(&src), ["E0401"], "{src}");
    }

    // The end of a 32-struct chain holds an `Option`.
    let decls = format!("{}struct S31<T> {{ v: Option<T> }}", chain(31));
    let through_chain = "fn h(a: S0<i64>) {}";
    let direct = "fn d(a: S31<i64>) { let s: String = a.v }";
    for (first, second) in [(through_chain, direct), (direct, through_chain)] {
        let src = format!("{decls}\n{first}\n{second}");
        assert_eq!(codes(&src), ["E0401"], "{src}");
    }
}

#[test]
fn unused_generic_structs_add_no_field_candidates() {
    let decls = "struct S { val: i64 }
struct Box<V> { val: V }
struct W<U> { b: Box<String>, u: U }
type R = &S
fn take(x: i64) {}";
    for body in [
        "fn f(r: R) {\n    take(r.val)\n    take(r.val)\n}",
        "fn f(r: R) {\n    let g = () => r.val\n    take(r.val)\n}",
    ] {
        let src = format!("{decls}\n{body}");
        assert!(codes(&src).is_empty(), "{src}: {:?}", codes(&src));
    }
}

#[test]
fn unused_generic_structs_hide_no_diagnostics() {
    // A second instance of `Box` would make the receiver of `.v` ambiguous.
    for body in [
        "fn take(s: String) {}\nfn f(b: &Box<String>) {\n    take(b.v)\n}",
        "fn take(s: String) {}\nfn f(b: &Box<String>) {\n    let g = fn() { take(b.v) }\n}",
    ] {
        let src = format!("struct Box<V> {{ v: V }}\n{body}");
        let with_unused = format!("{src}\nstruct W<U> {{ b: Box<i64>, u: U }}");
        assert!(!codes(&src).is_empty(), "{src}");
        assert_eq!(codes(&with_unused), codes(&src), "{with_unused}");
    }
    // Unused declarations do not count against the instance limit.
    let grows = "enum E<T> { A(a: List<E<Option<T>>>) }\n";
    let unused: String = (0..400)
        .map(|i| format!("struct W{i}<U> {{ e: E<i64>, u: U }}\n"))
        .collect();
    let src = format!("{grows}{unused}fn f() {{ let x: i64 = true }}");
    assert_eq!(codes(&src), ["E0401"]);
}

#[test]
fn generic_struct_parameter_shadows_alias_in_error_union() {
    let src = "type T = Oops\nstruct S<T> { r: fn() T!i64, v: T }";
    // Only the alias's target is unknown.
    assert_eq!(codes(src), ["E0308"]);
}

#[test]
fn generic_method_arguments_do_not_select_ambiguous_trait_methods() {
    for (first, second) in [("&mut User", "i64"), ("i64", "&mut User")] {
        let src = format!(
            "struct User {{ age: i64 }}
             struct Host {{ id: i64 }}
             trait First {{ fn take(self: &mut Self, u: {first}) }}
             trait Second {{ fn take(self: &mut Self, u: {second}) }}
             impl First for Host {{ fn take(self: &mut Self, u: {first}) {{}} }}
             impl Second for Host {{ fn take(self: &mut Self, u: {second}) {{}} }}
             fn call<T>(h: &mut Host, x: T) {{ h.take(x) }}"
        );
        assert!(codes(&src).is_empty(), "{src}");
    }
}

#[test]
fn generic_bodies_can_return_generic_references() {
    assert!(
        codes(
            "struct User { age: i64 }
         fn pick<T>(value: &T) &T = value
         fn pick_mut<T>(value: &mut T) &mut T { return value }
         impl User { fn pick<T>(self: &mut Self, value: T) &mut Self {
             let identity = () => { return value }
             self
         } }"
        )
        .is_empty()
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
    let ok = "struct User { age: i32 }\nfn g<T>(u: &User, t: T, fs: Fs, xs: List<i32>) {}\n";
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

const USER: &str = "struct User {\n    name: String\n    age: i32 = 0\n}\n";

#[test]
fn structs_clean() {
    let src = format!(
        "{USER}struct Pair {{\n    a: User\n    b: User\n}}\nfn age(u: User) i32 = u.age
fn f(name: String) i32 {{
    var u = User {{ name, age: 3 }}
    u.age = 4
    u.age += 1
    let v = User {{ age: 5, ...u }}
    let p = Pair {{ a: v, b: User {{ name: \"x\".toString() }} }}
    let n: String = p.a.name
    let m = User.new(name: \"y\".toString())
    age(p.b) + p.a.age
}}
"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn e0308_unknown_field_in_literal_and_access() {
    let src = format!(
        "{USER}fn f() i32 {{\n    let u = User {{ name: \"a\".toString(), agee: 1 }}\n    u.aeg\n}}\n"
    );
    assert_eq!(codes(&src), ["E0308", "E0308"]);
    let r = check_source(&src);
    assert_eq!(
        r.diagnostics[0].message,
        "struct `User` has no field named `agee`"
    );
    assert_eq!(r.diagnostics[1].message, "no field `aeg` on type `User`");
    let once = fixed(&src);
    assert!(once.contains("age: 1"), "{once}");
}

#[test]
fn e0308_unknown_shorthand_field_value() {
    let src = format!("{USER}fn f() {{\n    let u = User {{ name }}\n}}\n");
    assert_eq!(codes(&src), ["E0308"]);
}

#[test]
fn e0310_field_twice() {
    let src =
        format!("{USER}fn f(n: String) {{\n    let u = User {{ name: n, age: 1, age: 2 }}\n}}\n");
    assert_eq!(codes(&src), ["E0310"]);
}

#[test]
fn e0404_missing_field() {
    let src = format!("{USER}fn f() {{\n    let u = User {{ age: 1 }}\n}}\n");
    assert_eq!(codes(&src), ["E0404"]);
    let r = check_source(&src);
    assert_eq!(
        r.diagnostics[0].message,
        "missing field `name` in `User` literal"
    );
}

#[test]
fn e0401_field_types() {
    let src = format!(
        "{USER}fn f(n: String) bool {{\n    let u = User {{ name: n, age: true }}\n    let w = User {{ ...5 }}\n    u.age\n}}\n"
    );
    assert_eq!(codes(&src), ["E0401", "E0401", "E0401"]);
    let lit = format!("{USER}fn f() {{\n    let u = User {{ name: \"a\" }}\n}}\n");
    assert_eq!(codes(&lit), ["E0401"]);
    assert!(codes(&fixed(&lit)).is_empty());
    assert_eq!(codes("struct S {\n    a: i32 = true\n}\n"), ["E0401"]);
    assert_eq!(codes("struct S {\n    a: u8 = 256\n}\n"), ["E0101"]);
}

#[test]
fn e0301_field_assign_on_let() {
    let src =
        format!("{USER}fn f(n: String) {{\n    let u = User {{ name: n }}\n    u.age = 2\n}}\n");
    assert_eq!(codes(&src), ["E0301"]);
    assert!(codes(&fixed(&src)).is_empty());
    let paren =
        format!("{USER}fn f(n: String) {{\n    let u = User {{ name: n }}\n    (u).age = 41\n}}\n");
    assert_eq!(codes(&paren), ["E0301"]);
    let param = format!("{USER}fn f(u: User) {{\n    u.age = 2\n}}\n");
    assert_eq!(codes(&param), ["E0301"]);
    let var_param = format!("{USER}fn f(var u: User) {{\n    u.age = 2\n}}\n");
    assert!(codes(&var_param).is_empty());
}

#[test]
fn issue_187_immutable_list_element_assignment() {
    let src = "fn f() {\n    let xs = [1, 2]\n    xs[0] = 3\n}";
    assert_eq!(codes(src), ["E0301"]);
    assert!(codes(&fixed(src)).is_empty());
    for target in ["xs[0][0] = 3", "(xs[0])[0] += 3"] {
        let src = format!("fn f() {{\n    let xs = [[1, 2]]\n    {target}\n}}");
        assert_eq!(codes(&src), ["E0301"], "{src}");
        assert!(codes(&fixed(&src)).is_empty(), "{src}");
    }
    let src = "fn f(xs: List<i64>) { xs[0] = 3 }";
    assert_eq!(codes(src), ["E0301"]);
    assert!(codes("fn f(xs: &mut List<i64>) { xs[0] = 3 }").is_empty());
}

#[test]
fn e0301_owned_tuple_and_array_writes() {
    for (binding, place) in [
        ("x = (1, 2)", "x.0"),
        ("x: (i64, i64) = (1, 2)", "x.1"),
        ("x = ((1, 2), 3)", "(x.0).1"),
        ("x: [2]i64 = [1, 2]", "x[i]"),
        ("x: [1][2]i64 = [[1, 2]]", "(x[0])[i]"),
        ("x: ([2]i64, i64) = ([1, 2], 3)", "(x.0)[i]"),
        ("x: [1](i64, i64) = [(1, 2)]", "x[0].1"),
    ] {
        for op in ["=", "+="] {
            let src = format!("fn f(i: i64) {{\n    let {binding}\n    {place} {op} 3\n}}");
            assert_eq!(codes(&src), ["E0301"], "{src}");
            assert_eq!(fixed(&src), src.replacen("let", "var", 1));
            assert!(codes(&fixed(&src)).is_empty(), "{src}");
        }
    }
}

#[test]
fn e0301_owned_aggregate_reference_controls() {
    for src in [
        "fn f(r: &mut (i64, i64)) {\n    let x = r\n    x.0 = 3\n}",
        "fn f(r: &mut [2]i64) {\n    let x = r\n    x[0] = 3\n}",
        "fn f(r: &mut [2]i64) {\n    let x: &mut [2]i64 = r\n    x[0] += 3\n}",
        "fn f(r: &mut i64) {\n    let x = (r, 2)\n    x.0 += 3\n}",
        "fn f(r: &mut (i64, i64)) {\n    let x = (r, 2)\n    (x.0).1 = 3\n}",
        "type R = &mut i64\nfn f(r: R) {\n    let x: (R, i64) = (r, 2)\n    x.0 += 3\n}",
        "fn f(r: []i64) {\n    let x = (r, 2)\n    (x.0)[0] = 3\n}",
    ] {
        assert!(codes(src).is_empty(), "{src}: {:?}", codes(src));
    }
}

#[test]
fn e0301_inferred_tuple_mutable_reference_writes() {
    let prelude = "fn relay(n: &mut i64) &mut i64 = n
fn identity<T>(value: T) T = value";
    for (setup, slot) in [
        ("", "relay(&mut n)"),
        ("let r = relay(&mut n)", "r"),
        ("var r = &mut n", "r"),
        ("", "identity(relay(&mut n))"),
        ("let r = identity(relay(&mut n))", "r"),
        (
            "",
            "match b { true => identity(relay(&mut n))\n false => identity(relay(&mut m)) }",
        ),
        (
            "",
            "if let Some(_) = choice { identity(relay(&mut n)) } else { identity(relay(&mut m)) }",
        ),
    ] {
        let src = format!(
            "{prelude}\nfn f(b: bool, choice: Option<i64>) {{\n    var n = 1\n    var m = 2\n    {setup}\n    let pair = ({slot}, 0)\n    pair.0 += 3\n}}"
        );
        let actual = check_source(&src).diagnostics;
        assert!(actual.is_empty(), "{src}: {actual:?}");
    }

    let src = format!(
        "{prelude}\nfn f(r: &mut i64) {{\n    let pair = (identity(relay(r)), 0)\n    pair.1 += 3\n}}"
    );
    assert_eq!(codes(&src), ["E0301"]);
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn issue_187_recursive_struct_layouts() {
    for decl in [
        "struct Node { next: Node }",
        "struct Node { next: (i64, Node) }",
        "struct Node { next: [1]Node }",
        "struct Node { next: Option<Node> }",
        "struct A<T> { n: Option<A<T>> }",
        "struct A<T> { n: Option<A<List<T>>> }",
        "type Link = Node\nstruct Node { next: Link }",
        "type Link<T> = Option<T>\nstruct Node { next: Link<Node> }",
        "struct Link<T> { next: T }\nstruct Node { next: Link<Node> }",
        "struct List<T> { next: T }\nstruct Node { next: List<Node> }",
    ] {
        assert_eq!(codes(decl), ["E0313"], "{decl}");
    }
    assert_eq!(
        codes("struct A { b: B }\nstruct B { a: A }"),
        ["E0313", "E0313"]
    );
    for decl in [
        "struct Node { kids: List<Node>, index: Map<i64, Node>, peers: Set<Node> }",
        "struct A { b: B }\nstruct B { a: List<A> }",
        "type Kids = List<Node>\nstruct Node { kids: Kids }",
        "type Kids<T> = List<T>\nstruct Node { kids: Kids<Node> }",
        "struct Link<T> { next: List<T> }\nstruct Node { next: Link<Node> }",
        "struct Node { visit: escaping fn(Node) Node }",
    ] {
        assert!(codes(decl).is_empty(), "{decl}");
    }
    assert_eq!(codes("struct Node { next: &Node }"), ["E0703"]);
}

#[test]
fn recursive_aggregate_layouts() {
    for (src, declarations) in [
        (
            "enum Node { End, Next(node: Node) }",
            &[("enum", "Node")][..],
        ),
        (
            "enum Node { End, Next(node: Option<Node>) }",
            &[("enum", "Node")][..],
        ),
        (
            "error Problem { Other(cause: Problem!i64) }",
            &[("error set", "Problem")][..],
        ),
        (
            "enum Link { End, Next(node: Node) }\nstruct Node { next: Link }",
            &[("enum", "Link"), ("struct", "Node")][..],
        ),
        (
            "enum State { Ready, Failed(problem: Problem) }\nerror Problem { Prior(state: State) }",
            &[("enum", "State"), ("error set", "Problem")][..],
        ),
        (
            "enum Slot<T> { Empty, Full(value: T) }\nenum Node { Next(node: Slot<Node>) }",
            &[("enum", "Node")][..],
        ),
    ] {
        let diagnostics = check_source(src).diagnostics;
        assert_eq!(
            diagnostics.len(),
            declarations.len(),
            "{src}: {diagnostics:?}"
        );
        for (diagnostic, (kind, name)) in diagnostics.iter().zip(declarations) {
            assert_eq!(diagnostic.code, "E0313", "{src}");
            assert_eq!(&src[diagnostic.span.clone()], *name);
            assert_eq!(
                diagnostic.message,
                format!("{kind} `{name}` contains itself by value")
            );
        }
    }
    for src in [
        "enum Node { End, Branch(children: List<Node>) }",
        "error Problem { Other(causes: List<Problem>) }",
        "enum State { Failed(problem: Problem) }\nerror Problem { Prior(states: List<State>) }",
        "enum Node { Visit(f: escaping fn(Node) Node) }",
    ] {
        assert!(codes(src).is_empty(), "{src}");
    }
}

#[test]
fn self_requires_an_impl_or_trait_function() {
    for src in [
        "struct Node { next: Self }",
        "enum Node { Next(next: List<Self>) }",
        "error Problem { Other(cause: Self) }",
        "type Alias = Self",
        "fn f(value: Self) {}",
        "fn f() { let value: Option<Self> = todo() }",
        "fn f() { Self }",
        "impl Self {}",
        "struct Node { value: i64 }\nimpl Node { fn f() { struct Local { next: Self } } }",
    ] {
        let diagnostics = check_source(src).diagnostics;
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("{src}: {diagnostics:?}");
        };
        assert_eq!(diagnostic.code, "E0308", "{src}");
        assert_eq!(&src[diagnostic.span.clone()], "Self");
    }
    for src in [
        "struct Node { value: i64 }\nimpl Node { fn copy(self: Self) Self = self }",
        "struct Node { value: i64 }\nimpl Node { fn make() Self = Node { value: 1 } }",
        "trait Copyable { fn copy(self: &Self) Self }\nstruct Node { value: i64 }\nimpl Copyable for Node { fn copy(self: &Self) Self = Node { value: 1 } }",
    ] {
        let diagnostics = check_source(src).diagnostics;
        assert!(diagnostics.is_empty(), "{src}: {diagnostics:?}");
    }
}

#[test]
fn issue_187_unknown_list_element_type() {
    let src = "fn f(x: List<Nope>) {}";
    let result = check_source(src);
    let [diagnostic] = result.diagnostics.as_slice() else {
        panic!("{:?}", result.diagnostics);
    };
    assert_eq!(diagnostic.code, "E0308");
    assert_eq!(&src[diagnostic.span.clone()], "Nope");
}

#[test]
fn e0302_duplicate_field_decl() {
    assert_eq!(codes("struct S {\n    a: i32\n    a: bool\n}\n"), ["E0302"]);
}

#[test]
fn e0703_borrow_field() {
    assert_eq!(
        codes("struct S {\n    name: &str\n    xs: []i32\n}\n"),
        ["E0703", "E0703"]
    );
    assert_eq!(codes("struct S {\n    name: str\n}\n"), ["E0703"]);
}

const GREET: &str =
    "fn greet(name: &str, greeting: &str = \"Hello\") String = \"${greeting}, ${name}\"\n";

#[test]
fn named_args_clean() {
    let src = format!(
        "{GREET}fn f() {{\n    let a = greet(\"Ada\")\n    let b = greet(\"Ada\", greeting: \"Hi\")\n    let c = greet(greeting: \"Hi\", name: \"Ada\")\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn e0303_positional_after_named() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(greeting: \"Hi\", \"Ada\")\n}}\n");
    assert_eq!(codes(&src), ["E0303"]);
}

#[test]
fn e0308_unknown_parameter_name() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(\"Ada\", greting: \"Hi\")\n}}\n");
    assert_eq!(codes(&src), ["E0308"]);
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn e0310_parameter_twice() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(\"Ada\", name: \"Bo\")\n}}\n");
    assert_eq!(codes(&src), ["E0310"]);
    let twice = format!("{GREET}fn f() {{\n    let a = greet(name: \"Ada\", name: \"Bo\")\n}}\n");
    assert_eq!(codes(&twice), ["E0310"]);
}

#[test]
fn e0309_missing_named_and_types() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(greeting: \"Hi\")\n}}\n");
    assert_eq!(codes(&src), ["E0309"]);
    let r = check_source(&src);
    assert_eq!(
        r.diagnostics[0].message,
        "`greet` is missing an argument for `name`"
    );
    let ty = format!("{GREET}fn f() {{\n    let a = greet(\"Ada\", greeting: 1)\n}}\n");
    assert_eq!(codes(&ty), ["E0401"]);
}

// ── Enum and match tests (slice 4) ──────────────────────────────────────

const SHAPE: &str = "enum Shape { Circle(r: f64), Rect(w: f64, h: f64), Empty }\n";

#[test]
fn enum_cases_clean() {
    // Enum declaration with cases is clean.
    assert!(codes(SHAPE).is_empty());
}

#[test]
fn enum_duplicate_case() {
    let src = "enum Color {\n    Red\n    Blue\n    Red\n}\n";
    assert_eq!(codes(src), ["E0302"]);
}

#[test]
fn match_on_enum_clean() {
    // Match on an enum-typed value with all cases covered is clean.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n        Empty => 0.0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_on_enum_missing_arm() {
    // Missing one case → E0501.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_on_enum_all_missing() {
    // No cases at all → E0501.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_case_not_in_enum() {
    // Case name doesn't exist in this enum.
    let src =
        format!("{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Triangle => 0\n    }}\n}}\n");
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_wrong_payload_count() {
    // Case expects 2 fields but pattern gives 1.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Rect(w) => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_wildcard_matches_all() {
    // Wildcard pattern matches every case → clean (but not exhaustive for
    // payload extraction; the arm body type is checked).
    let src =
        format!("{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 42\n    }}\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_identifier_matches_all() {
    // Identifier pattern matches every case (binds the value).
    let src =
        format!("{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        x => 42\n    }}\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_name_mismatch() {
    // Case name doesn't exist in this enum.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Triangle => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_on_non_enum() {
    // The arms give the function a value it has no result for.
    let src = "fn f(x: i32) {\n    match x { n => n }\n}\n";
    assert_eq!(codes(src), ["E0401"]);
    let src = "fn f(x: i32) i32 {\n    match x { n => n }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_struct_pattern_on_enum() {
    // Struct/tuple/slice patterns are not valid on enums.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        {{ r }} => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_tuple_pattern_on_enum() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        (r, w) => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_slice_pattern_on_enum() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        [a, b] => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn enum_type_annotation_resolves() {
    // A type annotation referencing an enum resolves to Ty::Enum, not Unknown.
    let src = format!("{SHAPE}fn f(s: Shape) {{\n    let x: Shape = Empty\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn enum_param_type_resolves() {
    // Function parameter typed as an enum resolves correctly.
    let src = format!("{SHAPE}fn f(s: Shape) {{\n    let e = s\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_exhaustive_with_wildcard() {
    // A single wildcard arm covers all cases → clean.
    let src = format!(
        "{SHAPE}fn describe(s: Shape) &str {{\n    match s {{\n        _ => \"unknown\"\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_payload_mismatch() {
    // Case expects 2 fields but pattern gives 0.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Rect => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn error_enum_cases_clean() {
    // Error declarations with cases are clean.
    let src = "enum FileError {\n    NotFound\n    PermissionDenied\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_error_enum() {
    // Match on an error enum.
    let src = "enum FileError {\n    NotFound\n    PermissionDenied\n}\nfn handle(e: FileError) {\n    match e {\n        NotFound => print(\"missing\")\n        PermissionDenied => print(\"denied\")\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_error_enum_missing() {
    // Missing arm on error enum → E0501.
    let src = "enum FileError {\n    NotFound\n    PermissionDenied\n}\nfn handle(e: FileError) {\n    match e {\n        NotFound => print(\"missing\")\n    }\n}\n".to_string();
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_multiple_cases_clean() {
    // Multiple enum declarations, each matched exhaustively.
    let src = format!(
        "{SHAPE}enum Color {{\n    Red\n    Blue\n    Green\n}}\nfn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n        Empty => 0.0\n    }}\n}}\nfn color_name(c: Color) &str {{\n    match c {{\n        Red => \"red\"\n        Blue => \"blue\"\n        Green => \"green\"\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_or_pattern_on_enum() {
    // Or-pattern (e.g., `Circle(_) | Empty`) matches multiple cases.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) | Empty => 0\n        Rect(_, _) => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_literal_pattern_on_enum() {
    // Literal/null patterns on enums (unit cases).
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_null_pattern_is_unknown_name() {
    // Mobius has no null (§9); `null` is not a catch-all binding either.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        null => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0308"]);
    let r = check_source(&src);
    assert!(r.diagnostics[0].notes[0].contains("Option<T>"));
}

#[test]
fn null_is_unknown_name() {
    let src = "fn f() i32 {\n    let x = null\n    0\n}\n";
    assert_eq!(codes(src), ["E0308"]);
    let r = check_source(src);
    assert_eq!(r.diagnostics[0].message, "cannot find `null` in this scope");
    assert!(r.diagnostics[0].notes[0].starts_with("Mobius has no null"));
}

#[test]
fn match_range_pattern_on_enum() {
    // A range pattern cannot match an enum value.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        -10..=-1 => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_rest_pattern_on_enum() {
    // Rest pattern in case payload.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Rect(..) => 0\n        Circle(_) => 1\n        Empty => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_ok_error_patterns() {
    // OK and error patterns on enums.
    let src = "enum Result<T, E> {\n    Ok(val: T)\n    Err(err: E)\n}\nfn f(r: Result<i32, String>) i32 {\n    match r {\n        Ok(v) => v\n        Err(_) => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_error_bind_pattern() {
    // A case and an error pattern cannot match a list.
    let src = "fn f(r: List<i32>) i32 {\n    match r {\n        Ok(v) => v\n        error e => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), ["E0501", "E0501"]);
}

#[test]
fn match_exhaustive_fix_inserts_placeholder() {
    // When E0501 fires, the fix should insert placeholder arms for missing cases.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0501");
    // The fix should contain placeholder for the missing `Empty` case.
    assert!(
        !r.diagnostics[0].fixes.is_empty(),
        "E0501 should have a fix"
    );
}

#[test]
fn match_exhaustive_fix_inserts_multiple_placeholders() {
    // When only one case is matched, fix should insert placeholders for all missing.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0501");
    assert!(
        !r.diagnostics[0].fixes.is_empty(),
        "E0501 should have a fix"
    );
}

#[test]
fn match_exhaustive_fix_is_machine_applicable() {
    // The exhaustiveness fix should be machine applicable.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics[0].code, "E0501");
    assert_eq!(
        r.diagnostics[0].fixes[0].applicability,
        Applicability::MachineApplicable
    );
}

#[test]
fn match_exhaustive_fix_applies_cleanly() {
    // Applying the fix should produce a clean program.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics[0].code, "E0501");
    let fixed = apply_fix(&src, &r.diagnostics[0].fixes[0]);
    assert!(
        codes(&fixed).is_empty(),
        "Fixed program should be clean: {:?}",
        codes(&fixed)
    );
}

#[test]
fn match_case_list_includes_all_cases() {
    // The error message should list all valid cases.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Triangle => 0\n        Empty => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert!(r.diagnostics[0].message.contains("Circle"));
    assert!(r.diagnostics[0].message.contains("Rect"));
}

#[test]
fn match_case_payload_count_message() {
    // The error message should mention the expected payload count.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Rect(w) => 0\n        Empty => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert!(r.diagnostics[0].message.contains("1"));
}

#[test]
fn match_unreachable_arm_warning() {
    // A wildcard arm followed by specific cases → W0502.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 0\n        Circle(_) => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_unreachable_arm_after_specific() {
    // Specific cases after a wildcard → unreachable.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) => 1\n        _ => 0\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_unreachable_fix_removes_arm() {
    // The W0502 fix should remove the unreachable arm.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 0\n        Circle(_) => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics[0].code, "W0502");
    let fixed = apply_fix(&src, &r.diagnostics[0].fixes[0]);
    // After removing the unreachable Circle arm, only _ remains → clean.
    assert!(
        codes(&fixed).is_empty(),
        "Fixed program should be clean: {:?}",
        codes(&fixed)
    );
}

#[test]
fn match_unit_case_no_payload() {
    // Unit cases (no payload) should work fine.
    let src = "enum Status {\n    Active\n    Inactive\n}\nfn f(s: Status) i32 {\n    match s {\n        Active => 1\n        Inactive => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_unit_case_with_payload_enum() {
    // Matching a unit case on an enum that has payload cases is allowed.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_no_payload_fields() {
    // Case pattern without payload fields on a case that has none.
    let src = "enum Status {\n    Active\n    Inactive\n}\nfn f(s: Status) i32 {\n    match s {\n        Active => 1\n        Inactive => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_payload_fields() {
    // Case pattern with payload fields matching the case definition.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) => 1\n        Rect(w, h) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_rest_fields() {
    // Rest pattern in case payload.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(..) => 1\n        Rect(..) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_field_names_rejected() {
    // Case payload patterns are positional (spec §2 grammar); `r: r` is a
    // parse error, not a named field.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r: r) => 1\n        Rect(w, h) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert!(codes(&src).contains(&"E0001"));
}

#[test]
fn match_case_with_guard() {
    // Match arm with guard condition.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) if r > 10.0 => 1\n        Circle(_) => 0\n        Rect(_, _) => 2\n        Empty => -1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_guard_missing() {
    // Missing case with guard → E0501.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) if r > 10.0 => 1\n        Circle(_) => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_case_with_guard_exhaustive() {
    // Guards don't affect exhaustiveness — all cases covered.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) if r > 10.0 => 1\n        Circle(_) => 0\n        Rect(_, _) => 2\n        Empty => -1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_tuple_payload() {
    // Case with tuple-like payload (multiple fields).
    let src = "enum Point {\n    Origin\n    Named(x: i32, y: i32)\n}\nfn f(p: Point) i32 {\n    match p {\n        Origin => 0\n        Named(x, y) => x + y\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_nested_enum() {
    // Nested enum types.
    let src = format!(
        "{SHAPE}enum Option<T> {{\n    Some(val: T)\n    None\n}}\nfn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) => 1\n        Rect(w, h) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

// ── Exhaustiveness, wildcards, optional and error-union patterns ────────

#[test]
fn match_missing_case_message_and_fix() {
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    let d = &r.diagnostics[0];
    assert_eq!(d.code, "E0501");
    assert_eq!(
        d.message,
        "match on enum `Shape` is not exhaustive: missing `Rect`, `Empty`"
    );
    assert_eq!(&src[d.span.clone()], "match");
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(..) => todo()\n        Empty => todo()\n    }}\n}}\n"
        )
    );
}

#[test]
fn match_bare_case_is_not_a_binding() {
    // `Empty` names the case, so it covers only `Empty`.
    let src =
        format!("{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n    }}\n}}\n");
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert!(
        r.diagnostics[0]
            .message
            .ends_with("missing `Circle`, `Rect`")
    );
}

#[test]
fn match_binding_covers_all_and_is_in_scope() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) Shape {{\n    match s {{\n        Empty => Empty\n        other => other\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_guarded_wildcard_does_not_cover() {
    let src = format!(
        "{SHAPE}fn f(s: Shape, b: bool) i32 {{\n    match s {{\n        _ if b => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_arm_after_wildcard_is_warning() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 0\n        Empty => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "W0502");
    assert_eq!(
        r.diagnostics[0].severity,
        mobius_diagnostics::Severity::Warning
    );
    assert_eq!(&src[r.diagnostics[0].span.clone()], "Empty => 1");
}

#[test]
fn match_repeated_case_is_unreachable() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        Circle(_) => 1\n        Rect(..) => 2\n        Empty => 3\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_arm_types_are_joined() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        _ => true\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0401"]);
}

#[test]
fn match_arm_body_checked_once() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => nope\n        _ => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0308"]);
}

#[test]
fn match_qualified_case_path() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Shape.Circle(_) => 1\n        Shape.Rect(..) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_error_union_patterns() {
    // `ok(p)`, `error.Case` and `error e` on `E!T` (§8.4) bind their names.
    let src = "error FileError {\n    NotFound\n    Denied\n}\nfn f(r: FileError!i32) i32 {\n    match r {\n        ok(v) => v\n        error.NotFound => 0\n        error e => 1\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_error_bind_in_scope() {
    let src = "error FileError {\n    NotFound\n}\nfn f(r: FileError!i32) {\n    match r {\n        ok(v) => print(\"${v}\")\n        error e => eprint(\"${e:?}\")\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_refutable_payload_does_not_cover_case() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(0.0) => 0\n        Rect(w, h) => 1\n        Empty => 2\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert!(r.diagnostics[0].message.ends_with("missing `Circle`"));
}

#[test]
fn match_binding_after_refutable_payload_is_reachable() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(0.0) => 0\n        Circle(r) => 1\n        Rect(..) => 2\n        Empty => 3\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

const WRAP: &str = "enum Color { Red, Blue }\nenum W { Wrap(c: Color), None2 }\n";

#[test]
fn match_nested_case_partial() {
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        None2 => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert!(r.diagnostics[0].message.ends_with("missing `Wrap(Blue)`"));
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn match_nested_cases_exhaustive_and_unreachable() {
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        Wrap(Blue) => 1\n        None2 => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        Wrap(Blue) => 1\n        Wrap(_) => 2\n        None2 => 3\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_literal_pattern_on_enum_rejected() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        0 => 0\n        _ => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert_eq!(
        r.diagnostics[0].message,
        "a literal pattern cannot match a value of enum `Shape`"
    );
}

#[test]
fn match_payload_binding_is_typed() {
    let src = "enum Boxed { Val(n: i32), Nothing }\nfn f(b: Boxed) bool {\n    match b {\n        Val(n) => n && true\n        Nothing => false\n    }\n}\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn match_result_checked_against_return_type() {
    let src = "enum Boxed { Val(n: i32), Nothing }\nfn f(b: Boxed) bool {\n    match b {\n        Val(n) => n\n        Nothing => 0\n    }\n}\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn match_fix_on_one_line() {
    let src = format!("{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0 }}\n");
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0, Rect(..) => todo(), Empty => todo() }}\n"
        )
    );
    let src = format!("{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0, }}\n");
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0, Rect(..) => todo(), Empty => todo(), }}\n"
        )
    );
}

#[test]
fn match_fix_with_trailing_commas() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) => 0,\n    }}\n}}\n"
    );
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) => 0,\n        Rect(..) => todo(),\n        Empty => todo(),\n    }}\n}}\n"
        )
    );
}

#[test]
fn match_qualified_case_wrong_enum() {
    let src = format!(
        "{SHAPE}enum Other {{ Circle(r: f64) }}\nfn f(s: Shape) i32 {{\n    match s {{\n        Other.Circle(r) => 0\n        _ => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_witness_names_payload_and_fix() {
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        None2 => 1\n    }}\n}}\n"
    );
    assert_eq!(
        fixed(&src),
        format!(
            "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        None2 => 1\n        Wrap(Blue) => todo()\n    }}\n}}\n"
        )
    );
    // Two payload fields: the witness keeps `_` for the covered one.
    let src = "enum C { R, B }\nenum P { Two(a: C, b: C), N }\nfn f(p: P) i32 {\n    match p {\n        Two(_, R) => 0\n        N => 1\n    }\n}\n";
    assert_eq!(
        check_source(src).diagnostics[0].message,
        "match on enum `P` is not exhaustive: missing `Two(_, B)`"
    );
    // A case with no arm at all keeps the `(..)` arm.
    let src = format!("{WRAP}fn f(w: W) i32 {{\n    match w {{\n        None2 => 1\n    }}\n}}\n");
    assert!(
        check_source(&src).diagnostics[0]
            .message
            .ends_with("missing `Wrap`")
    );
    assert!(fixed(&src).contains("Wrap(..) => todo()"));
}

#[test]
fn unwrap_needs_error_union_or_prelude_option() {
    let src = "fn f(x: i64) i64 = x!\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        check_source(src).diagnostics[0].message,
        "mismatched types: `!` unwraps an error union or prelude Option, found i64"
    );
}

// Generic enums and the prelude's Option<T> (spec §4.6, §9).

#[test]
fn option_exhaustive_match_is_clean() {
    let src = "fn get(x: i64) Option<i64> {\n    if x > 0 { return Some(x) }\n    None\n}\nfn show(o: Option<i64>) i64 = match o {\n    Some(v) => v + 1,\n    None => 0,\n}\nfn main() {\n    let a: Option<u8> = Some(255)\n    let b = Some(1)\n    let n: i64 = show(b) + show(None) + show(get(2))\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn option_missing_none() {
    let src = "fn f(o: Option<i64>) i64 {\n    match o {\n        Some(v) => v\n    }\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0501"]);
    assert!(r.diagnostics[0].message.ends_with("missing `None`"));
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn option_missing_some() {
    let src = "fn f(o: Option<i64>) i64 {\n    match o {\n        None => 0\n    }\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0501"]);
    assert!(r.diagnostics[0].message.ends_with("missing `Some`"));
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn option_nested_witness() {
    let src = "fn f(o: Option<Option<i64>>) i64 {\n    match o {\n        Some(Some(v)) => v\n        None => 0\n    }\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0501"]);
    assert_eq!(
        r.diagnostics[0].message,
        "match on enum `Option<Option<i64>>` is not exhaustive: missing `Some(None)`"
    );
    assert!(codes(&fixed(src)).is_empty());
    let full = "fn f(o: Option<Option<i64>>) i64 = match o {\n    Some(Some(v)) => v,\n    Some(None) => 1,\n    None => 0,\n}\nfn g() Option<Option<i64>> = Some(None)\n";
    assert_eq!(codes(full), Vec::<&str>::new());
}

#[test]
fn option_payload_binding_takes_substituted_type() {
    let src = "fn f(o: Option<bool>) i64 = match o {\n    Some(v) => v,\n    None => 0,\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0401"]);
    assert!(
        r.diagnostics[0]
            .message
            .starts_with("mismatched types: expected bool")
    );
}

#[test]
fn option_payload_mismatch() {
    let src = "fn f() {\n    let a: Option<i64> = Some(\"x\")\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        r.diagnostics[0].message,
        "mismatched types: expected i64, found &str"
    );
    let src = "fn f() {\n    let a = Some(1)\n    let b: Option<bool> = a\n}\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn option_none_without_expected_type() {
    let src = "fn f() {\n    let a = None\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0401"]);
    assert!(
        r.diagnostics[0]
            .message
            .starts_with("cannot infer the type of `None`")
    );
}

#[test]
fn user_generic_enum() {
    let src = "enum Either<L, R> { Left(l: L), Right(r: R) }\nfn f(e: Either<i64, bool>) i64 = match e {\n    Left(n) => n,\n    Right(b) => 0,\n}\nfn g() Either<i64, bool> = Right(true)\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = "enum Either<L, R> { Left(l: L), Right(r: R) }\nfn f(e: Either<i64, bool>) i64 = match e {\n    Left(n) => n,\n}\n";
    assert_eq!(codes(src), ["E0501"]);
}

#[test]
fn generic_enum_wrong_type_arg_count() {
    let src =
        "enum P<A, B> { Both(a: A, b: B), One(a: A) }\nfn f(a: Option<i64, bool>, b: P<i64>) {}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0309", "E0309"]);
    assert_eq!(
        r.diagnostics[0].message,
        "`Option` takes 1 type argument, found 2"
    );
    assert_eq!(
        r.diagnostics[1].message,
        "`P` takes 2 type arguments, found 1"
    );
}

#[test]
fn generic_enum_unfixed_type_params() {
    for (body, case) in [
        ("let x = 1 + None", "None"),
        ("let x = if true { None } else { None }", "None"),
        ("let x = One(1)", "One"),
        ("let x = Option.None", "None"),
    ] {
        let src =
            format!("enum P<A, B> {{ Both(a: A, b: B), One(a: A) }}\nfn f() {{\n    {body}\n}}\n");
        let r = check_source(&src);
        let cs = codes(&src);
        assert!(
            !cs.is_empty() && cs.iter().all(|&c| c == "E0401"),
            "{body}: {cs:?}"
        );
        assert!(
            r.diagnostics[0]
                .message
                .starts_with(&format!("cannot infer the type of `{case}`")),
            "{body}"
        );
    }
    // Fixed by the expected type, also through `if` and `match`.
    let src = "enum P<A, B> { Both(a: A, b: B), One(a: A) }\nfn f(b: bool) Option<i64> = if b { None } else { Some(1) }\nfn g(o: Option<i64>) Option<i64> = match o {\n    Some(v) => Some(v + 1),\n    None => None,\n}\nfn h() P<i64, bool> = One(1)\nstruct S { o: Option<i64> }\nfn k() S = S { o: None }\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn qualified_option_case_is_typed() {
    let src = "fn f() {\n    let a: Option<i64> = Option.Some(true)\n    let b: Option<i64> = Option.None\n    let c: Option<i64> = Option.Some(1)\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        r.diagnostics[0].message,
        "mismatched types: expected i64, found bool"
    );
}

#[test]
fn case_pattern_on_non_enum_payload() {
    let src = "fn f(o: Option<i64>) i64 = match o {\n    Some(None) => 0,\n    Some(v) => v,\n    None => 1,\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0501"]);
    assert_eq!(
        r.diagnostics[0].message,
        "case pattern `None` cannot match a value of type i64"
    );
    let src = "fn f(n: i64) i64 = match n {\n    Some(x) => x,\n    _ => 0,\n}\n";
    assert_eq!(codes(src), ["E0501"]);
}

#[test]
fn unreachable_fix_keeps_reachable_arms() {
    // Only the third arm is unreachable; removing it leaves a clean match.
    let src = "fn f(o: Option<Option<i64>>) i64 = match o {\n    Some(None) => 0,\n    Some(Some(v)) => v,\n    Some(x) => 2,\n    None => 1,\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["W0502"]);
    let out = fixed(src);
    assert_eq!(
        out,
        "fn f(o: Option<Option<i64>>) i64 = match o {\n    Some(None) => 0,\n    Some(Some(v)) => v,\n    None => 1,\n}\n"
    );
    assert!(codes(&out).is_empty());
    let _ = r;
}

#[test]
fn unknown_type_in_generic_args() {
    let src = "fn f(o: Option<Fooo>) {}\n";
    assert_eq!(codes(src), ["E0308"]);
}

#[test]
fn growing_generic_enum_is_capped() {
    // Each case grows its own type arguments: without a cap this would
    // create instances without bound.
    let src = "enum E<T> { A(a: List<E<Option<T>>>) }\nfn f(e: E<i64>) {}\n";
    let r = check_source(src);
    assert!(!r.diagnostics.is_empty());
    assert!(r.diagnostics.iter().all(|d| d.code == "E0311"));
}

#[test]
fn user_option_shadows_prelude() {
    let src = "enum Option { Some(n: i64), None }\nfn f(o: Option) i64 = match o {\n    Some(n) => n,\n    None => 0,\n}\nfn g() Option = None\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = "enum Option { Some(n: i64), None }\nfn f(o: Option) i64 = match o {\n    Some(n) => n,\n}\n";
    assert_eq!(codes(src), ["E0501"]);
}

#[test]
fn recursive_generic_enum() {
    let src = "enum Tree<T> { Branch(head: T, children: List<Tree<T>>), Leaf }\nfn len(t: Tree<i64>) i64 = match t {\n    Branch(h, children) => 1,\n    Leaf => 0,\n}\nfn one() Tree<i64> = Branch(1, [])\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = "enum Tree<T> { Branch(head: T, children: List<Tree<T>>), Leaf }\nfn bad() Tree<i64> = Branch(true, [])\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn two_parameter_enum_payload_types() {
    let src = "enum P<A, B> { Both(a: A, b: B), One(a: A) }\nfn f(p: P<i64, bool>) bool = match p {\n    Both(n, b) => b,\n    One(n) => n,\n}\n";
    let r = check_source(src);
    assert_eq!(codes(src), ["E0401"]);
    assert!(
        r.diagnostics[0]
            .message
            .starts_with("mismatched types: expected bool")
    );
    let src =
        "enum P<A, B> { Both(a: A, b: B), One(a: A) }\nfn g() P<i64, bool> = Both(1, \"x\")\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn none_branch_takes_type_of_other_branch() {
    for body in [
        "let r = if b { Some(1) } else { None }",
        "let r = if b { None } else { Some(1) }",
        "let r = match b {\n        true => Some(1),\n        false => None,\n    }",
        "let r = match b {\n        true => None,\n        false => Some(1),\n    }",
    ] {
        let src = format!(
            "fn f(b: bool) i64 {{\n    {body}\n    match r {{\n        Some(v) => v,\n        None => 0,\n    }}\n}}\n"
        );
        assert_eq!(codes(&src), Vec::<&str>::new(), "{body}");
        // r is an Option<i64>: matching it without `None` is not exhaustive.
        let src = format!(
            "fn f(b: bool) i64 {{\n    {body}\n    match r {{\n        Some(v) => v,\n    }}\n}}\n"
        );
        assert_eq!(codes(&src), ["E0501"], "{body}");
    }
}

#[test]
fn none_compared_with_option() {
    let src = "fn f(o: Option<i64>) bool = o == None\nfn g(o: Option<i64>) bool = None != o\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = "fn f() bool = None == None\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn list_literal_none_elements() {
    let src = "fn f(a: Option<i64>) {\n    let xs = [a, None]\n    let ys = [None, None]\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

// ---- §8 errors: error sets, error unions, try, catch ----

const LOAD: &str = "error LoadError {\n    NotFound(path: String)\n    Parse(line: i32)\n    Denied\n}\nerror FsError {\n    Io\n}\nfn load(n: i32) LoadError!i32 = n\nfn io() FsError!i32 = 1\nfn bump() LoadError!void = ok(())\n";

fn with_load(body: &str) -> Vec<&'static str> {
    codes(&format!("{LOAD}{body}"))
}

#[test]
fn error_unions_clean() {
    let src = "fn a(n: i32) LoadError!i32 {\n    if n < 0 { return error.Denied }\n    if n == 0 { return LoadError.Denied }\n    let v = try load(n)\n    let w = load(n) catch 0\n    let x = load(n) catch e => {\n        eprint(\"${e:?}\")\n        1\n    }\n    let y = load(n)!\n    v + w + x + y\n}\nfn b(n: i32) LoadError | FsError!i32 {\n    let v = try load(n)\n    let w = try io()\n    error.Parse(line: v + w)\n}\nfn c() !i32 {\n    try load(1)\n}\nfn d() LoadError!i32 = error.NotFound(\"x\".toString())\nfn e() {\n    load(1) catch e => return\n    bump() catch e => eprint(\"${e:?}\")\n    try2() catch e => panic(\"no\")\n}\nfn try2() LoadError!void = bump()\n";
    assert_eq!(with_load(src), Vec::<&str>::new());
}

#[test]
fn unwrap_gives_success_type() {
    assert_eq!(with_load("fn f() bool = load(1)!\n"), ["E0401"]);
    assert_eq!(with_load("fn f() i32 = load(1)!\n"), Vec::<&str>::new());
    // `x!` on anything that is not an error union stays E0401.
    assert_eq!(with_load("fn f(x: i32) i32 = x!\n"), ["E0401"]);
}

#[test]
fn union_coercions() {
    // A value of T wraps as success; a value of a set in E is an error.
    assert_eq!(with_load("fn f() LoadError!i32 = 3\n"), Vec::<&str>::new());
    assert_eq!(with_load("fn f() LoadError!i32 = true\n"), ["E0401"]);
    // A set that is not in E does not coerce.
    assert_eq!(with_load("fn f() LoadError!i32 = FsError.Io\n"), ["E0401"]);
    // A narrower union coerces into a wider one, not the other way round.
    assert_eq!(
        with_load("fn f() LoadError | FsError!i32 = io()\n"),
        Vec::<&str>::new()
    );
    assert_eq!(
        with_load("fn g() LoadError | FsError!i32 = 1\nfn f() FsError!i32 = g()\n"),
        ["E0401"]
    );
    // Only an error set may come before `!`.
    assert_eq!(with_load("fn f() i32!i32 = 1\n"), ["E0401"]);
    let enum_set = "enum Plain {\n    A\n}\nfn f() Plain!i32 = 1\n";
    assert_eq!(codes(enum_set), ["E0401"]);
    // `if` and `match` arms meet at the expected union.
    assert_eq!(
        with_load("fn f(b: bool) LoadError!i32 {\n    if b { 1 } else { error.Denied }\n}\n"),
        Vec::<&str>::new()
    );
}

#[test]
fn error_case_lookup() {
    assert_eq!(
        with_load("fn f() LoadError!i32 = error.Missing\n"),
        ["E0308"]
    );
    assert_eq!(
        with_load("fn f() LoadError!i32 = error.Parse(\"x\")\n"),
        ["E0401"]
    );
    assert_eq!(
        with_load("fn f() LoadError!i32 = error.Parse(1, 2)\n"),
        ["E0309"]
    );
    assert_eq!(with_load("fn f() i32 = error.Denied\n"), ["E0401"]);
    // `ok(v)` forces success.
    assert_eq!(
        with_load("fn f() LoadError!i32 = ok(1)\n"),
        Vec::<&str>::new()
    );
    assert_eq!(with_load("fn f() LoadError!i32 = ok(true)\n"), ["E0401"]);
}

#[test]
fn e0801_sets_share_a_case() {
    let src = "error A {\n    Gone\n}\nerror B {\n    Gone\n}\nfn f() A | B!i32 = 1\n";
    assert_eq!(codes(src), ["E0801"]);
    let ok = "error A {\n    Gone\n}\nerror B {\n    Lost\n}\nfn f() A | B!i32 = 1\n";
    assert!(codes(ok).is_empty());
}

#[test]
fn e0802_pub_fn_inferred_set() {
    assert_eq!(codes("pub fn f() !i32 = 1\n"), ["E0802"]);
    assert!(codes("fn f() !i32 = 1\n").is_empty());
    assert!(codes("pub fn main() !void {\n}\n").is_empty());
    // `!T` anywhere but a return type has nothing to infer from.
    assert_eq!(codes("fn f(x: !i32) {\n}\n"), ["E0802"]);
    assert_eq!(codes("fn f() {\n    let x: !i32 = 1\n}\n"), ["E0802"]);
}

#[test]
fn e0803_try_set_not_in_return_type() {
    let src = "fn f() LoadError!i32 {\n    try io()\n}\n";
    assert_eq!(with_load(src), ["E0803"]);
    let r = check_source(&format!("{LOAD}{src}"));
    assert!(r.diagnostics[0].message.contains("`FsError`"));
    // Inferred sets take whatever `try` brings.
    assert!(with_load("fn f() !i32 {\n    try io()\n}\n").is_empty());
}

#[test]
fn e0804_try_outside_error_union_function() {
    let src = "fn f() i32 {\n    try load(1)\n}\n";
    assert_eq!(with_load(src), ["E0804"]);
    assert_eq!(
        with_load("fn f() {\n    let x = try load(1)\n}\n"),
        ["E0804"]
    );
    // `try` on a value that is not an error union.
    assert_eq!(with_load("fn f(x: i32) LoadError!i32 = try x\n"), ["E0401"]);
}

#[test]
fn e0805_catch_on_non_union_fix_removes_try() {
    let src = format!("{LOAD}fn f() LoadError!i32 {{\n    try load(1) catch 0\n}}\n");
    assert_eq!(codes(&src), ["E0805"]);
    let out = fixed(&src);
    assert!(out.contains("    load(1) catch 0\n"), "{out}");
    assert!(codes(&out).is_empty());
    assert_eq!(with_load("fn f(x: i32) i32 = x catch 0\n"), ["E0805"]);
    // `x catch y catch z`: `x catch y` is `i32`, not a union.
    assert_eq!(
        with_load("fn f() i32 = load(1) catch 0 catch 1\n"),
        ["E0805"]
    );
}

#[test]
fn catch_types() {
    assert_eq!(with_load("fn f() i32 = load(1) catch true\n"), ["E0401"]);
    assert_eq!(
        with_load("fn f() i32 = load(1) catch e => true\n"),
        ["E0401"]
    );
    // The bound error has the operand's set.
    assert_eq!(
        with_load("fn f() i32 = load(1) catch e => {\n    let x: FsError = e\n    0\n}\n"),
        ["E0401"]
    );
}

#[test]
fn e0806_catch_swallows() {
    for h in ["catch _ => {}", "catch {}", "catch ()", "catch e => {}"] {
        assert_eq!(
            with_load(&format!("fn f() {{\n    bump() {h}\n}}\n")),
            ["E0806"],
            "{h}"
        );
    }
    // On `E!void`, a handler must diverge or use the error.
    assert_eq!(
        with_load("fn f() {\n    bump() catch e => print(\"x\")\n}\n"),
        ["E0806"]
    );
    assert_eq!(
        with_load("fn f() {\n    bump() catch e => {\n        let _ = e\n    }\n}\n"),
        ["E0806"]
    );
    assert_eq!(
        with_load("fn f() {\n    bump() catch print(\"x\")\n}\n"),
        ["E0806"]
    );
    assert!(with_load("fn f() {\n    bump() catch e => eprint(\"${e:?}\")\n}\n").is_empty());
    assert!(with_load("fn f() {\n    bump() catch return\n}\n").is_empty());
    // A fallback value handles a non-void error.
    assert!(with_load("fn f() i32 = load(1) catch _ => 0\n").is_empty());
}

#[test]
fn e0807_union_discarded() {
    assert_eq!(
        with_load("fn f() {\n    load(1)\n    print(\"x\")\n}\n"),
        ["E0807"]
    );
    assert_eq!(with_load("fn f() {\n    bump()\n}\n"), ["E0807"]);
    assert_eq!(with_load("fn f() {\n    let _ = load(1)\n}\n"), ["E0807"]);
    assert_eq!(
        with_load("fn f(b: bool) {\n    if b { load(1) } else { load(2) }\n    print(\"x\")\n}\n"),
        ["E0807", "E0807"]
    );
    assert!(with_load("fn f() LoadError!i32 {\n    load(1)\n}\n").is_empty());
    assert!(with_load("fn f() {\n    let x = load(1)\n    let y = x!\n}\n").is_empty());
}

#[test]
fn match_on_union_exhaustive() {
    let all = "fn f() i32 = match load(1) {\n    ok(v) => v\n    error.NotFound(_) => 0\n    error.Parse(l) => l\n    error.Denied => 2\n}\n";
    assert!(with_load(all).is_empty());
    let bind = "fn f() i32 = match load(1) {\n    ok(v) => v\n    error.NotFound(_) => 0\n    error e => 1\n}\n";
    assert!(with_load(bind).is_empty());
    let missing =
        format!("{LOAD}fn f() i32 = match load(1) {{\n    ok(v) => v\n    error.Denied => 2\n}}\n");
    let r = check_source(&missing);
    assert_eq!(r.diagnostics.len(), 1);
    let d = &r.diagnostics[0];
    assert_eq!(d.code, "E0501");
    assert!(
        d.message.contains("`error.NotFound`") && d.message.contains("`error.Parse`"),
        "{}",
        d.message
    );
    let out = fixed(&missing);
    assert!(codes(&out).is_empty(), "{out}");
    // The success case is required too.
    let no_ok = "fn f() i32 = match load(1) {\n    error e => 1\n}\n";
    let r = check_source(&format!("{LOAD}{no_ok}"));
    assert_eq!(r.diagnostics[0].code, "E0501");
    assert!(r.diagnostics[0].message.contains("`ok`"));
}

#[test]
fn match_on_union_patterns() {
    // Unknown error case, case pattern without `error.`, wrong arity.
    let bad = |arm: &str| {
        with_load(&format!(
            "fn f() i32 = match load(1) {{\n    ok(v) => v\n    {arm} => 0\n    error e => 1\n}}\n"
        ))
    };
    assert_eq!(bad("error.Io"), ["E0501"]);
    assert_eq!(bad("Denied"), ["E0501"]);
    assert_eq!(bad("error.Parse(a, b)"), ["E0501"]);
    // Unreachable after `error e`.
    let late = "fn f() i32 = match load(1) {\n    ok(v) => v\n    error e => 1\n    error.Denied => 0\n}\n";
    assert_eq!(with_load(late), ["W0502"]);
    // Nested patterns in `ok`: `ok(Some(x))` needs `ok(None)` too.
    let nested = "fn g() LoadError!Option<i32> = Some(1)\nfn f() i32 = match g() {\n    ok(Some(x)) => x\n    error e => 1\n}\n";
    let r = check_source(&format!("{LOAD}{nested}"));
    assert_eq!(
        r.diagnostics.len(),
        1,
        "{:?}",
        r.diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert!(
        r.diagnostics[0].message.contains("`ok(None)`"),
        "{}",
        r.diagnostics[0].message
    );
    // Bindings take the payload types.
    assert_eq!(
        with_load("fn f() bool = match load(1) {\n    ok(v) => v\n    error e => true\n}\n"),
        ["E0401"]
    );
    // An inferred set needs `error e` (or `_`).
    let inferred = "fn g() !i32 = load(1)\nfn f() i32 = match g() {\n    ok(v) => v\n    error.Denied => 0\n}\n";
    assert_eq!(with_load(inferred), ["E0501"]);
    // Error-union patterns on a plain value.
    assert_eq!(
        codes("fn f(x: i32) i32 = match x {\n    ok(v) => v\n    _ => 0\n}\n"),
        ["E0501"]
    );
}

#[test]
fn e0803_try_inferred_set_into_named_set() {
    let src = "fn g() !i32 {\n    try io()\n}\nfn f() LoadError!i32 {\n    try g()\n}\n";
    assert_eq!(with_load(src), ["E0803"]);
    let r = check_source(&format!("{LOAD}{src}"));
    assert!(
        r.diagnostics[0]
            .notes
            .iter()
            .any(|n| n.contains("not computed"))
    );
    // Into another inferred set it stays allowed.
    assert!(with_load("fn g() !i32 = io()\nfn f() !i32 {\n    try g()\n}\n").is_empty());
}

#[test]
fn w0801_duplicate_set_fix() {
    let src = format!("{LOAD}fn f() LoadError | LoadError!i32 = 1\n");
    assert_eq!(codes(&src), ["W0801"]);
    let out = fixed(&src);
    assert!(out.contains("fn f() LoadError!i32 = 1"), "{out}");
    assert!(codes(&out).is_empty());
}

#[test]
fn success_type_not_set_or_union() {
    assert_eq!(with_load("fn f() LoadError!LoadError = 1\n"), ["E0401"]);
    assert_eq!(with_load("fn f() LoadError!(FsError!i32) = 1\n"), ["E0401"]);
}

#[test]
fn union_mismatch_names_extra_set() {
    let src = format!("{LOAD}fn g() LoadError | FsError!i32 = 1\nfn f() FsError!i32 = g()\n");
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert!(
        r.diagnostics[0]
            .notes
            .iter()
            .any(|n| n.contains("error set `LoadError` is not in FsError!i32"))
    );
}

#[test]
fn alias_before_bang_suggests_inlining() {
    let src = format!("{LOAD}type Errs = LoadError\nfn f() Errs!i32 = 1\n");
    assert_eq!(codes(&src), ["E0401"]);
    assert!(fixed(&src).contains("fn f() LoadError!i32 = 1"));
}

#[test]
fn inferred_set_does_not_coerce_to_named_set() {
    let g = "fn g() !i32 {\n    try io()\n}\n";
    for f in [
        "fn f() LoadError!i32 {\n    g()\n}\n",
        "fn f() LoadError!i32 {\n    return g()\n}\n",
        "fn f() {\n    let x: LoadError!i32 = g()\n    let y = x!\n}\n",
    ] {
        let r = check_source(&format!("{LOAD}{g}{f}"));
        let c: Vec<_> = r.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(c, ["E0401"], "{f}");
        assert!(
            r.diagnostics[0]
                .notes
                .iter()
                .any(|n| n.contains("not known")),
            "{f}"
        );
    }
    assert!(with_load(&format!("{g}fn f() !i32 {{\n    g()\n}}\n")).is_empty());
}

#[test]
fn alias_fix_only_for_error_sets() {
    let chain = format!("{LOAD}type A = LoadError\ntype B = A\nfn f() B!i32 = 1\n");
    assert!(fixed(&chain).contains("fn f() A!i32 = 1"));
    let plain = format!("{LOAD}type N = i32\nfn f() N!i32 = 1\n");
    let r = check_source(&plain);
    assert_eq!(r.diagnostics[0].code, "E0401");
    assert!(r.diagnostics[0].fixes.is_empty());
}

#[test]
fn defer_clean() {
    let src = "fn close(n: i32) {}\nfn a(n: i32) LoadError!i32 {\n    let v = try load(n)\n    defer close(v)\n    errdefer close(v)\n    errdefer |e| eprint(\"${e:?}\")\n    defer {\n        var i = 0\n        while i < 3 {\n            i += 1\n            if i == 2 { break }\n        }\n        load(1) catch e => eprint(\"${e:?}\")\n    }\n    var m = 0\n    defer m += 1\n    v\n}\nfn b() !i32 {\n    errdefer close(1)\n    try load(1)\n}\nfn c() {\n    defer close(1)\n    while true {\n        defer close(2)\n        break\n    }\n}\n";
    assert_eq!(with_load(src), Vec::<&str>::new());
}

#[test]
fn e0808_errdefer_outside_error_union_function() {
    let r = check_source(&format!(
        "{LOAD}fn f() i32 {{\n    errdefer eprint(\"x\")\n    1\n}}\n"
    ));
    let c: Vec<_> = r.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(c, ["E0808"]);
    assert!(r.diagnostics[0].message.contains("`f`"));
    assert_eq!(
        with_load("fn f() {\n    errdefer |e| eprint(\"x\")\n}\n"),
        ["E0808"]
    );
    // `defer` is fine anywhere.
    assert!(with_load("fn f() i32 {\n    defer eprint(\"x\")\n    1\n}\n").is_empty());
}

#[test]
fn e0809_control_flow_leaves_defer() {
    let f = |body: &str| with_load(&format!("fn f() LoadError!i32 {{\n    {body}\n    1\n}}\n"));
    assert_eq!(f("defer return"), ["E0809"]);
    assert_eq!(f("defer { return 2 }"), ["E0809"]);
    // `try` reports E0809, not E0804.
    assert_eq!(f("errdefer try bump()"), ["E0809"]);
    assert_eq!(f("defer load(1) catch e => return e"), ["E0809"]);
    assert_eq!(f("while true {\n        defer break\n    }"), ["E0809"]);
    assert_eq!(
        f("while true {\n        defer { continue }\n    }"),
        ["E0809"]
    );
    // A loop inside the body may break out of itself, but not from its condition.
    assert!(f("defer while true { break }").is_empty());
    for jump in ["break", "continue"] {
        for body in [
            format!("while true {{\n        defer while ({jump}) {{ }}\n    }}"),
            format!(
                "while true {{\n        defer {{ while let Some(x) = Some({jump}) {{ }} }}\n    }}"
            ),
            format!("defer for i in 0..({jump}) {{ }}"),
            format!("errdefer {{ let x = if true {{ {jump} }} else {{ 1 }} }}"),
        ] {
            assert_eq!(f(&body), ["E0809"], "{body}");
        }
    }
    // `try` inside a defer of a function that does not return a union.
    assert_eq!(with_load("fn g() {\n    defer try bump()\n}\n"), ["E0809"]);
}

#[test]
fn e0809_break_or_continue_without_a_loop() {
    for jump in ["break", "continue"] {
        let value = format!("if true {{ {jump} }} else {{ 1 }}");
        for (src, looped) in [
            ("fn f() { let v = @ }", "fn f() { loop { let v = @ } }"),
            (
                "fn f() { while (@) < 1 { } }",
                "fn f() { while true { let v = @ } }",
            ),
            (
                "fn f() { while let Some(x) = Some(@) { } }",
                "fn f() { while let Some(x) = Some(1) { let v = @ } }",
            ),
            (
                "fn f() { for i in 0..(@) { } }",
                "fn f() { for i in 0..3 { let v = @ } }",
            ),
            (
                "fn f(a: i64 = @) { }",
                "fn f(a: i64 = loop { let v = @\n break 1 }) { }",
            ),
            (
                "const C: i64 = @",
                "const C: i64 = loop { let v = @\n break 1 }",
            ),
            (
                "struct S { a: i64 = @ }",
                "struct S { a: i64 = loop { let v = @\n break 1 } }",
            ),
            (
                "fn f() { loop { let g = (x: i64) => { let v = @ } } }",
                "fn f() { let g = (x: i64) => { loop { let v = @ } } }",
            ),
            (
                "test \"t\" { let v = @ }",
                "test \"t\" { loop { let v = @ } }",
            ),
            (
                "fn f() { loop { const C: i64 = @ } }",
                "fn f() { loop { let v = @ } }",
            ),
            (
                "fn f() { loop { test \"t\" { let v = @ } } }",
                "fn f() { loop { let v = @ } }",
            ),
            (
                "fn f() { loop { fn g() { let v = @ } } }",
                "fn f() { loop { let v = @ } }",
            ),
            (
                "fn f() { loop { struct S { a: i64 = @ } } }",
                "fn f() { loop { let v = @ } }",
            ),
        ] {
            let with = |src: &str, value: &str| codes(&format!("{}\n", src.replace('@', value)));
            assert_eq!(with(src, &value), ["E0809"], "{src}");
            // `break` without a value does not fit a loop with one.
            let value = match looped.contains("break 1") {
                true => value.replace("break", "break 2"),
                false => value.clone(),
            };
            assert!(with(looped, &value).is_empty(), "{looped}");
        }
    }
}

#[test]
fn a_break_in_a_loop_header_gives_the_outer_loop_its_value() {
    for header in [
        "while let Some(x) = Some(@) { }",
        "while (@) < 1 { }",
        "for i in 0..(@) { }",
    ] {
        let f = |ty: &str| {
            let header = header.replace('@', "if b { break 5 } else { 1 }");
            codes(&format!(
                "fn f(b: bool) {ty} {{\n    loop {{\n        {header}\n        break 1\n    }}\n}}\n"
            ))
        };
        assert!(f("i64").is_empty(), "{header}");
        let header = header.replace('@', "if b { break \"s\" } else { 1 }");
        let src = format!(
            "fn f(b: bool) {{\n    let x = loop {{\n        {header}\n        break 1\n    }}\n}}\n"
        );
        assert_eq!(codes(&src), ["E0401"], "{header}");
    }
}

#[test]
fn e0810_defer_inside_defer() {
    let f = |body: &str| with_load(&format!("fn f() LoadError!i32 {{\n    {body}\n    1\n}}\n"));
    assert_eq!(f("defer { defer eprint(\"x\") }"), ["E0810"]);
    assert_eq!(f("defer { errdefer eprint(\"x\") }"), ["E0810"]);
    assert_eq!(f("errdefer { defer eprint(\"x\") }"), ["E0810"]);
}

#[test]
fn defer_body_is_void() {
    // An error union discarded in a defer body is E0807.
    assert_eq!(with_load("fn f() {\n    defer bump()\n}\n"), ["E0807"]);
    assert_eq!(
        with_load("fn f() {\n    defer {\n        load(1)\n    }\n}\n"),
        ["E0807"]
    );
    // A defer is not a block's value.
    assert_eq!(with_load("fn f() i32 {\n    defer 1\n}\n"), ["E0401"]);
    // The body is typed: unknown names, bad assignments.
    assert_eq!(with_load("fn f() {\n    defer nope()\n}\n"), ["E0308"]);
    assert_eq!(
        with_load("fn f() {\n    let x = 1\n    defer x = 2\n}\n"),
        ["E0301"]
    );
}

#[test]
fn errdefer_binding_has_the_error_set() {
    // `e` is the function's single error set: a case of another set does not fit.
    assert_eq!(
        with_load(
            "fn f() LoadError!i32 {\n    errdefer |e| {\n        let x: FsError = e\n    }\n    1\n}\n"
        ),
        ["E0401"]
    );
    assert!(with_load("fn f() LoadError!i32 {\n    errdefer |e| {\n        let x: LoadError = e\n    }\n    1\n}\n").is_empty());
    // The binding is scoped to the body.
    assert_eq!(
        with_load("fn f() LoadError!i32 {\n    errdefer |e| eprint(\"x\")\n    e\n}\n"),
        ["E0308"]
    );
}

#[test]
fn defer_rules_stop_at_lambdas() {
    // A lambda is its own function: a defer in its body is not nested in
    // the outer defer (E0810), and its `errdefer` is not checked against
    // the outer function's return type (E0808).
    assert!(
        with_load("fn f() {\n    defer {\n        let g = (x: i32) => {\n            defer eprint(\"x\")\n        }\n    }\n}\n")
            .is_empty()
    );
    assert!(
        with_load(
            "fn f() {\n    let g = (x: i32) => {\n        errdefer eprint(\"x\")\n    }\n}\n"
        )
        .is_empty()
    );
}

#[test]
fn untyped_errdefer_binding_is_rejected_on_use() {
    let r = check_source(&format!(
        "{LOAD}fn f() LoadError | FsError!i32 {{\n    errdefer |e| eprint(\"${{e:?}}\")\n    1\n}}\n"
    ));
    let c: Vec<_> = r.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(c, ["E0401"]);
    assert!(r.diagnostics[0].notes[0].contains("error type not known yet"));
    assert_eq!(
        with_load(
            "fn f() !i32 {\n    errdefer |e| {\n        let x = e\n    }\n    try load(1)\n}\n"
        ),
        ["E0401"]
    );
    // Binding it without a use is fine.
    assert!(
        with_load("fn f() !i32 {\n    errdefer |e| eprint(\"x\")\n    try load(1)\n}\n").is_empty()
    );
}

#[test]
fn defer_rules_through_branches() {
    let f = |body: &str| {
        with_load(&format!(
            "fn f(c: bool) LoadError!i32 {{\n    {body}\n    1\n}}\n"
        ))
    };
    // A fallible cleanup must be handled.
    assert_eq!(f("defer bump()"), ["E0807"]);
    assert!(f("defer bump() catch e => eprint(\"${e:?}\")").is_empty());
    assert_eq!(f("defer if c { return 1 }"), ["E0809"]);
    assert_eq!(
        f("defer match c {\n        true => return 1,\n        false => eprint(\"x\"),\n    }"),
        ["E0809"]
    );
    assert_eq!(f("defer if c { defer eprint(\"x\") }"), ["E0810"]);
    // `x!` panics rather than leaving the body, so it is allowed.
    assert!(f("defer {\n        let v = load(1)!\n    }").is_empty());
}

// Slice 8: named and default arguments, lambdas, function values (§3).

fn greet(call: &str) -> Vec<&'static str> {
    codes(&format!("{GREET}fn main() {{\n    let s = {call}\n}}\n"))
}

#[test]
fn named_and_default_arguments() {
    assert!(greet("greet(\"Ada\")").is_empty());
    assert!(greet("greet(\"Ada\", greeting: \"Hi\")").is_empty());
    assert!(greet("greet(greeting: \"Hi\", name: \"Ada\")").is_empty());
    assert_eq!(greet("greet(greeting: \"Hi\", \"Ada\")"), ["E0303"]);
    assert_eq!(greet("greet(\"Ada\", gretting: \"Hi\")"), ["E0308"]);
    assert_eq!(greet("greet(\"Ada\", name: \"Bo\")"), ["E0310"]);
    assert_eq!(
        greet("greet(greeting: \"Hi\", greeting: \"Yo\", name: \"A\")"),
        ["E0310"]
    );
    assert_eq!(greet("greet(greeting: \"Hi\")"), ["E0309"]);
    assert_eq!(greet("greet(\"a\", \"b\", \"c\")"), ["E0309"]);
    assert_eq!(greet("greet(name: 1)"), ["E0401"]);
}

#[test]
fn unknown_argument_name_suggests_parameter() {
    let r = check_source(&format!(
        "{GREET}fn main() {{\n    let s = greet(\"Ada\", greting: \"Hi\")\n}}\n"
    ));
    assert_eq!(r.diagnostics[0].code, "E0308");
    let fixed = apply_fix(
        &format!("{GREET}fn main() {{\n    let s = greet(\"Ada\", greting: \"Hi\")\n}}\n"),
        &r.diagnostics[0].fixes[0],
    );
    assert!(fixed.contains("greeting: \"Hi\""));
}

#[test]
fn default_must_match_its_parameter() {
    assert_eq!(codes("fn f(n: i64 = \"x\") i64 = n\n"), ["E0401"]);
    assert_eq!(codes("fn f(n: u8 = 300) u8 = n\n"), ["E0101"]);
    assert!(codes("fn f(n: i64 = 1 + 2, s: &str = \"a\") i64 = n\n").is_empty());
    // A default does not see the other parameters (strict reading).
    assert_eq!(codes("fn f(a: i64, b: i64 = a) i64 = b\n"), ["E0308"]);
    // It may call items.
    assert!(codes("fn one() i64 = 1\nfn f(b: i64 = one()) i64 = b\n").is_empty());
}

#[test]
fn function_types_and_values() {
    let src = "fn inc(x: i64) i64 = x + 1\nfn apply(f: fn(i64) i64, x: i64) i64 = f(x)\nfn main() {\n    let a = apply(inc, 1)\n    let g: fn(i64) i64 = inc\n    let b: i64 = g(2)\n    let h = inc\n    let c = h(3) + a + b\n}\n";
    assert!(codes(src).is_empty());
    let f = |body: &str| {
        codes(&format!(
            "fn inc(x: i64) i64 = x + 1\nfn neg(b: bool) bool = !b\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    assert_eq!(f("let g: fn(i64) bool = inc"), ["E0401"]);
    assert_eq!(f("let g: fn(bool) i64 = inc"), ["E0401"]);
    assert_eq!(f("let g: fn(i64, i64) i64 = inc"), ["E0401"]);
    assert_eq!(f("let g: i64 = inc"), ["E0401"]);
    assert_eq!(f("let g = inc\n    let x: bool = g(1)"), ["E0401"]);
    assert_eq!(f("let g = inc\n    let x = g(true)"), ["E0401"]);
    assert_eq!(f("let g = inc\n    let x = g(1, 2)"), ["E0309"]);
    assert_eq!(f("let g = inc\n    let x = g()"), ["E0309"]);
    // A function value's type has no parameter names.
    assert_eq!(f("let g = inc\n    let x = g(x: 1)"), ["E0308"]);
    // Calling a value that is not a function.
    assert_eq!(f("let n = 1\n    let x = n(2)"), ["E0401"]);
    // `never` coerces in the result.
    assert!(
        codes(
            "fn stop(x: i64) never = panic(\"x\")\nfn main() {\n    let g: fn(i64) i64 = stop\n}\n"
        )
        .is_empty()
    );
}

#[test]
fn function_type_message_names_the_types() {
    let r = check_source(
        "fn inc(x: i64) i64 = x + 1\nfn main() {\n    let g: escaping fn(i64) bool = inc\n}\n",
    );
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(
        r.diagnostics[0].message,
        "mismatched types: expected escaping fn(i64) bool, found fn(i64) i64"
    );
}

#[test]
fn lambdas_take_types_from_the_expected_function() {
    let ok = "fn apply(f: fn(i64) i64, x: i64) i64 = f(x)\nfn main() {\n    let a = apply(x => x + 1, 1)\n    let b = apply((x) => { x * 2 }, 1)\n    let c = apply((x: i64) => x, 1)\n    let d: fn(i64, bool) i64 = (n, b) => if b { n } else { 0 }\n    let e: fn() i64 = () => 7\n    let f = (x: i64) => x > 0\n    let t: bool = f(1)\n}\n";
    assert!(codes(ok).is_empty());
    let f = |body: &str| {
        codes(&format!(
            "fn apply(f: fn(i64) i64, x: i64) i64 = f(x)\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    // The parameter's type comes from the function type.
    assert_eq!(
        f("let a = apply(x => if x == true { 1 } else { 2 }, 1)"),
        ["E0401"]
    );
    // The body must produce the result type.
    assert_eq!(f("let a = apply(x => true, 1)"), ["E0401"]);
    assert_eq!(f("let a = apply(x => { let y = x }, 1)"), ["E0401"]);
    // An annotation must agree with the function type.
    assert_eq!(f("let a = apply((x: bool) => 1, 1)"), ["E0401"]);
    // Wrong number of parameters.
    assert_eq!(f("let a = apply((x, y) => x, 1)"), ["E0401"]);
    assert_eq!(f("let a = apply(() => 1, 1)"), ["E0401"]);
    // A lambda without an expected type is typed from its annotations.
    assert_eq!(
        f("let g = (x: i64) => x\n    let b: bool = g(1)"),
        ["E0401"]
    );
    assert_eq!(f("let g = (x: i64) => x\n    let b = g(true)"), ["E0401"]);
}

#[test]
fn lambdas_capture_locals_with_their_types() {
    let f = |body: &str| {
        codes(&format!(
            "fn apply(f: fn(i64) i64, x: i64) i64 = f(x)\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    assert!(f("let k = 3\n    let a = apply(x => x * k, 1)").is_empty());
    assert_eq!(
        f("let k = true\n    let a = apply(x => x * k, 1)"),
        ["E0401"]
    );
    assert_eq!(f("let a = apply(x => x * nope, 1)"), ["E0308"]);
    // Re-assigning a captured `let` is still E0301.
    assert_eq!(
        f("let k = 3\n    let a = apply(x => {\n        k = 4\n        x\n    }, 1)"),
        ["E0301"]
    );
}

#[test]
fn return_and_try_in_a_lambda_refer_to_the_lambda() {
    let f = |body: &str| {
        with_load(&format!(
            "fn run(f: fn(i32) LoadError!i32) i32 = 0\nfn each(f: fn(i32) i32) i32 = 0\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    // `try` against the lambda's own error union, inside a void function.
    assert!(f("let a = run(x => try load(x))").is_empty());
    assert!(f("let a = run(x => {\n        let v = try load(x)\n        v + 1\n    })").is_empty());
    // `try` in a lambda returning i32 is E0804, even in a fallible function.
    assert_eq!(f("let a = each(x => try load(x))"), ["E0804"]);
    let r = check_source(&format!(
        "{LOAD}fn each(f: fn(i32) i32) i32 = 0\nfn g() LoadError!i32 {{\n    each(x => try load(x))\n}}\n"
    ));
    let c: Vec<_> = r.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(c, ["E0804"]);
    assert!(r.diagnostics[0].message.contains("a lambda"));
    // `try` with a set the lambda does not return is E0803.
    assert_eq!(f("let a = run(x => try io())"), ["E0803"]);
    // `return` returns from the lambda.
    assert!(f("let a = each(x => {\n        if x > 0 { return 1 }\n        2\n    })").is_empty());
    assert_eq!(
        f("let a = each(x => {\n        if x > 0 { return true }\n        2\n    })"),
        ["E0401"]
    );
    // A `return` in the lambda is not checked against `main`.
    assert!(f("let a = each(x => {\n        return 1\n    })").is_empty());
}

#[test]
fn discarded_union_in_a_lambda_body_is_e0807() {
    let f = |body: &str| {
        with_load(&format!(
            "fn each(f: fn(i32) i32) i32 = 0\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    assert_eq!(
        f("let a = each(x => {\n        load(x)\n        x\n    })"),
        ["E0807"]
    );
    assert_eq!(
        f("let g = (x: i32) => {\n        let _ = load(x)\n    }"),
        ["E0807"]
    );
    assert!(
        f("let a = each(x => {\n        load(x) catch e => return 0\n        x\n    })").is_empty()
    );
}

#[test]
fn errdefer_in_a_lambda_follows_the_lambda() {
    let f = |body: &str| {
        with_load(&format!(
            "fn run(f: fn(i32) LoadError!i32) i32 = 0\nfn each(f: fn(i32) i32) i32 = 0\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    assert!(f("let a = run(x => {\n        errdefer |e| eprint(\"${e:?}\")\n        try load(x)\n    })").is_empty());
    assert_eq!(
        f("let a = each(x => {\n        errdefer eprint(\"x\")\n        x\n    })"),
        ["E0808"]
    );
    // The binding has the lambda's error set.
    assert_eq!(
        f(
            "let a = run(x => {\n        errdefer |e| {\n            let n: i32 = e\n        }\n        try load(x)\n    })"
        ),
        ["E0401"]
    );
}

#[test]
fn untyped_lambda_needs_a_type() {
    let f = |body: &str| {
        with_load(&format!(
            "struct S {{ f: fn(i32) bool }}\nfn main() {{\n    {body}\n}}\n"
        ))
    };
    assert_eq!(f("let f = x => x + 1\n    let y: i32 = f(true)"), ["E0401"]);
    assert_eq!(f("let f = x => x + 1\n    let a: String = f(1)"), ["E0401"]);
    assert_eq!(f("let f = x => x\n    let s = S { f: f }"), ["E0401"]);
    assert_eq!(f("let f = () => try load(1)"), ["E0401"]);
    assert_eq!(
        with_load("fn g() escaping fn(i32) bool {\n    let f = x => x\n    f\n}\n"),
        ["E0401"]
    );
    // Typed parameters: the result comes from the body.
    assert_eq!(
        f("let f = (x: i32) => x + 1\n    let a: String = f(1)"),
        ["E0401"]
    );
    // A lambda passed straight to a method stays untyped for now, and its
    // type does not flow anywhere.
    assert!(f("let xs = 1\n    let v = xs.filter(x => x > 0)").is_empty());
    // The fix annotates each untyped parameter.
    let src = "fn main() {\n    let f = (a, b: i32) => b\n    let g = x => x\n}\n";
    let r = check_source(src);
    assert_eq!(r.diagnostics.len(), 2);
    assert_eq!(
        apply_fix(src, &r.diagnostics[0].fixes[0]),
        "fn main() {\n    let f = (a: Type, b: i32) => b\n    let g = x => x\n}\n"
    );
    assert_eq!(
        apply_fix(src, &r.diagnostics[1].fixes[0]),
        "fn main() {\n    let f = (a, b: i32) => b\n    let g = (x: Type) => x\n}\n"
    );
}

#[test]
fn default_cannot_return_or_try() {
    assert_eq!(
        with_load("fn f(n: i32 = return 1) LoadError!i32 = n\n"),
        ["E0809"]
    );
    assert_eq!(
        with_load("fn f(n: i32 = try load(1)) LoadError!i32 = n\n"),
        ["E0809"]
    );
}

#[test]
fn function_value_call_notes_dropped_defaults() {
    let r = check_source(
        "fn greet(n: i64, g: i64 = 1) i64 = n\nfn main() {\n    let h = greet\n    let x = h(1)\n}\n",
    );
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0309");
    assert!(r.diagnostics[0].message.starts_with("`h` takes"));
    assert!(r.diagnostics[0].notes[0].contains("defaults"));
}

#[test]
fn list_literals_take_the_expected_element_type() {
    let f = |body: &str| codes(&format!("fn main() {{\n    {body}\n}}\n"));
    assert!(f("let fs: []fn(i32) i32 = [x => x]").is_empty());
    assert!(f("let fs: []fn(i32) i32 = [x => x, (y: i32) => y + 1]").is_empty());
    assert_eq!(f("let fs: []fn(i32) i32 = [x => true]"), ["E0401"]);
    assert_eq!(f("let xs: []i32 = [1, true]"), ["E0401"]);
}

#[test]
fn list_literal_argument_takes_the_parameter_element_type() {
    let src = "fn t(fs: []fn(i32) i32) i32 = 0\nfn main() {\n    let n = t([x => x])\n}\n";
    assert!(codes(src).is_empty());
}

#[test]
fn list_literal_result_takes_the_return_element_type() {
    // The lambda takes its type from the return type (no E0401). A slice
    // return without a borrow parameter is E0706 (§7.3).
    assert_eq!(codes("fn t() []fn(i32) i32 = [x => x]\n"), ["E0706"]);
}

#[test]
fn list_literal_assignment_takes_the_variable_element_type() {
    let src = "fn main() {\n    var fs: []fn(i32) i32 = []\n    fs = [x => x]\n}\n";
    assert!(codes(src).is_empty());
}

#[test]
fn nested_list_literals_take_the_inner_element_type() {
    let f = |body: &str| codes(&format!("fn main() {{\n    {body}\n}}\n"));
    assert!(f("let fs: [][]fn(i32) i32 = [[x => x]]").is_empty());
    assert_eq!(f("let fs: [][]i32 = [[true]]"), ["E0401"]);
}

#[test]
fn method_named_like_a_field_is_e0302() {
    let src = "struct S { f: fn(i32) i32 }\nimpl S {\n    fn f(self) bool = true\n}\n";
    assert_eq!(codes(src), ["E0302"]);
    let ok = "struct S { f: fn(i32) i32 }\nimpl S {\n    fn g(self) bool = true\n}\n";
    assert!(codes(ok).is_empty());
}

#[test]
fn lambda_struct_field_default_owns_its_return() {
    let src = "struct S { f: fn() i32 = () => { return 1 } }\nfn main() {\n    let s = S {}\n}\n";
    assert!(codes(src).is_empty());
}

#[test]
fn lambda_in_a_default_owns_its_return_and_try() {
    assert!(codes("fn g(a: fn() i32 = () => { return 1 }) i32 = 0\n").is_empty());
    assert!(with_load("fn g(a: fn() LoadError!i32 = () => { try load(1) }) i32 = 0\n").is_empty());
}

#[test]
fn calls_through_function_fields_are_checked() {
    let f = |body: &str| {
        codes(&format!(
            "struct S {{ f: fn(i32) bool }}\nfn main() {{\n    let s = S {{ f: (x: i32) => x > 0 }}\n    {body}\n}}\n"
        ))
    };
    assert!(f("let b: bool = s.f(1)").is_empty());
    assert_eq!(f("let b: bool = s.f(true)"), ["E0401"]);
    assert_eq!(f("let n: i32 = s.f(1)"), ["E0401"]);
}

#[test]
fn calling_a_non_function_field_is_e0401() {
    let f = |ty: &str| {
        codes(&format!(
            "struct S {{ f: {ty} }}\nfn g(s: S) {{\n    let b = s.f(1)\n}}\n"
        ))
    };
    assert_eq!(f("Option<fn(i32) bool>"), ["E0401"]);
    assert_eq!(f("i32"), ["E0401"]);
    assert!(f("fn(i32) bool").is_empty());
}

#[test]
fn trait_impl_method_named_like_a_field_is_e0302() {
    let src = "struct S { f: i32 }\ntrait T { fn f(self) i32 }\nimpl T for S {\n    fn f(self) i32 = 1\n}\nfn g(s: S) {\n    let n = s.f()\n}\n";
    assert_eq!(codes(src), ["E0302"]);
}

#[test]
fn generic_impl_method_named_like_a_field_is_e0302() {
    let src = "struct S<A> { f: i32 }\nimpl<A> S<A> {\n    fn f(self) i32 = 1\n}\n";
    assert_eq!(codes(src), ["E0302"]);
}

#[test]
fn repeated_impl_clash_is_reported_once() {
    let src = "struct S { f: i32 }\nimpl S {\n    fn f(self) i32 = 1\n}\nimpl S {\n    fn f(self) i32 = 2\n}\n";
    assert_eq!(codes(src).iter().filter(|c| **c == "E0302").count(), 1);
}

#[test]
fn trait_impl_for_a_reference_checks_the_struct() {
    let src = "struct S { f: i32 }\ntrait T { fn f(self) i32 }\nimpl T for &S {\n    fn f(self) i32 = 1\n}\nfn g(s: S) {\n    let n = s.f()\n}\n";
    assert_eq!(codes(src), ["E0302"]);
}

#[test]
fn union_success_recursive_shape_compatibility() {
    let defs = "error E { Bad }\n";
    for body in ["let xs = [a, b]", "let xs = [b, a]"] {
        let src = format!("{defs}fn f(a: E!i64, b: E!List<i64>) {{ {body} }}\n");
        assert!(codes(&src).contains(&"E0401"), "{body}");
    }
    for src in [
        "fn f(a: E!i64, b: E!i64) { let xs = [a, b] }",
        "fn f(a: E!List<i64>, b: E!List<i64>) { let xs = [a, b] }",
        "fn take(x: E!List<i64>) {}\nfn f(a: E!List<i64>) { take(a) }",
        "fn f(a: E!List<i64>) E!List<i64> = a",
    ] {
        assert!(codes(&format!("{defs}{src}\n")).is_empty(), "{src}");
    }
    for src in [
        "fn take(x: E!List<i64>) {}\nfn f(a: E!i64) { take(a) }",
        "fn take(x: E!i64) {}\nfn f(a: E!List<i64>) { take(a) }",
        "fn f(a: E!i64) E!List<i64> = a",
        "fn f(a: E!List<i64>) E!i64 = a",
    ] {
        assert!(codes(&format!("{defs}{src}\n")).contains(&"E0401"), "{src}");
    }
}

#[test]
fn f64_literals_and_match_payloads_check_return_types() {
    let definitions = "enum Reading { Value(v: f64), Missing }\n";
    for expr in [
        "1.25",
        "-1.25 + 2e0",
        "match flag { true => 1.25, false => 2e0 }",
        "match reading { Value(v) => v, Missing => 0.0 }",
        "match reading { Value(v) => v, Missing => panic(\"missing\") }",
    ] {
        let program =
            |ret| format!("{definitions}fn f(flag: bool, reading: Reading) {ret} = {expr}\n");
        assert!(codes(&program("f64")).is_empty(), "{expr}");
        let mismatch = program("bool");
        let result = check_source(&mismatch);
        assert_eq!(codes(&mismatch), ["E0401"], "{expr}");
        assert_eq!(
            result.diagnostics[0].message, "mismatched types: expected bool, found f64",
            "{expr}"
        );
    }
}

#[test]
fn f64_match_joins_its_arms_with_any_scrutinee() {
    let src = "fn f<T>(flag: bool, value: T) bool = match flag { true => 1.0, false => value.opaque() }\n";
    assert_eq!(codes(src), ["E0401"]);
    let src = "fn f(flag: bool) bool = match flag { true => 1, false => 2 }\n";
    assert_eq!(codes(src), ["E0401"]);
    let float_scrutinee = "fn f(value: f64) bool = match value { _ => 1.0 }\n";
    assert_eq!(codes(float_scrutinee), ["E0401"]);
    assert!(codes("fn f() i32 = 1 + 2\n").is_empty());
}

#[test]
fn f64_arithmetic_rejects_lists_in_either_order() {
    for op in ["+", "-", "*", "/"] {
        for (left, right) in [("1.0", "items"), ("items", "1.0")] {
            let src = format!("fn f(items: List<i64>) f64 = {left} {op} {right}\n");
            let result = check_source(&src);
            assert_eq!(codes(&src), ["E0401"], "{src}");
            assert_eq!(
                result.diagnostics[0].message, "mismatched types: expected f64, found List<i64>",
                "{src}"
            );
        }
        let floats = format!("fn f(x: f64) f64 = x {op} 1.0\n");
        assert!(codes(&floats).is_empty(), "{floats}");
        for (left, right) in [("1.0", "x.opaque()"), ("x.opaque()", "1.0")] {
            let unresolved = format!("fn f<T>(x: T) bool = {left} {op} {right}\n");
            assert!(codes(&unresolved).is_empty(), "{unresolved}");
        }
    }
}

#[test]
fn distinct_types_reject_implicit_boundaries() {
    let src = "distinct UserId = u64
distinct OrderId = u64
fn accept(id: UserId) UserId = id
fn bad_return(raw: u64) UserId = raw
fn unwrap(id: UserId) u64 = id
fn bad_assignment(raw: u64, order: OrderId) {
    var id = 0 as UserId
    id = raw
    id = order
    accept(raw)
    accept(order)
    let unused = accept(0)
}
";
    let result = check_source(src);
    let diagnostics: Vec<_> = result
        .diagnostics
        .iter()
        .map(|d| (d.code, d.message.as_str(), &src[d.span.clone()]))
        .collect();
    assert_eq!(
        diagnostics,
        [
            (
                "E0401",
                "mismatched types: expected UserId, found u64",
                "raw"
            ),
            (
                "E0401",
                "mismatched types: expected u64, found UserId",
                "id"
            ),
            (
                "E0401",
                "mismatched types: expected UserId, found u64",
                "raw"
            ),
            (
                "E0401",
                "mismatched types: expected UserId, found OrderId",
                "order"
            ),
            (
                "E0401",
                "mismatched types: expected UserId, found u64",
                "raw"
            ),
            (
                "E0401",
                "mismatched types: expected UserId, found OrderId",
                "order"
            ),
            (
                "E0401",
                "mismatched types: expected UserId, found integer",
                "0"
            ),
        ]
    );
}

#[test]
fn distinct_casts_require_the_declared_backing_type() {
    for (expression, message) in [
        ("id as u16", "cannot cast Id to u16"),
        ("raw as Id", "cannot cast u16 to Id"),
        ("id as Other", "cannot cast Id to Other"),
        ("(1 + 2) as Id", "cannot cast integer to Id"),
        ("(-(-1)) as Id", "cannot cast integer to Id"),
        ("id == id", "operator `==` is not defined for Id"),
    ] {
        let src = format!(
            "distinct Id = u8\ndistinct Other = u8\nfn f(id: Id, raw: u16) = {expression}\n"
        );
        let r = check_source(&src);
        let [d] = r.diagnostics.as_slice() else {
            panic!("{:?}", r.diagnostics)
        };
        assert_eq!((d.code, d.message.as_str()), ("E0401", message));
    }
    assert_eq!(
        codes("distinct Id = u8\nfn tooLarge() Id = 256 as Id\n"),
        ["E0101"]
    );
    assert_eq!(
        codes("distinct Id = u8\nfn negative() Id = (-1) as Id\n"),
        ["E0101"]
    );
    assert_eq!(
        codes("distinct Delta = i8\nfn tooSmall() Delta = (-129) as Delta\n"),
        ["E0101"]
    );
}

const POINTEES: &str = "struct User { age: i64 }
struct Other { k: i64 }
struct W { u: User }
struct Cell<T> { v: T }
fn g(o: &User) {}
fn get(u: &User) &User = u
fn mk() User = User { age: 1 }
";

#[test]
fn reference_argument_and_let_check_the_pointee() {
    for (params, value) in [
        ("u: &User", "u"),
        ("u: &User", "get(u)"),
        ("w: &W", "&w.u"),
        ("xs: &List<User>", "&xs[0]"),
        ("xs: &List<User>", "xs.first()!"),
    ] {
        for body in [
            format!("g({value})"),
            format!("let o: &User = {value}"),
            format!("let a = {value}\ng(a)"),
        ] {
            let src = format!("{POINTEES}fn f({params}) {{\n{body}\n}}");
            assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
            let wrong = src
                .replace("fn g(o: &User)", "fn g(o: &Other)")
                .replace("let o: &User", "let o: &Other");
            assert_eq!(codes(&wrong), ["E0401"], "{wrong}");
        }
    }
}

#[test]
fn reference_pointee_check_covers_patterns_items_and_owned_values() {
    for (params, body) in [
        ("o: Option<&User>", "if let Some(u) = o { g(u) }"),
        ("xs: &List<User>", "for u in xs.iter() { g(u) }"),
        ("", "g(mk())"),
        ("u: &User", "var o: &User = u"),
    ] {
        let src = format!("{POINTEES}fn f({params}) {{\n{body}\n}}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
        let wrong = src
            .replace("fn g(o: &User)", "fn g(o: &Other)")
            .replace("var o: &User", "var o: &Other");
        assert_eq!(codes(&wrong), ["E0401"], "{wrong}");
    }
}

#[test]
fn reference_pointee_mismatch_messages() {
    for (params, body, accepted, message) in [
        (
            "u: &User",
            "let o: &Other = u",
            "let o: &User = u",
            "expected &Other, found &User",
        ),
        (
            "u: &mut User",
            "let o: &mut Other = u",
            "let o: &mut User = u",
            "expected &mut Other, found &mut User",
        ),
        (
            "",
            "let o: &Other = mk()",
            "let o: &User = mk()",
            "expected &Other, found User",
        ),
        (
            "",
            "let o: &i64 = true",
            "let o: &bool = true",
            "expected &i64, found bool",
        ),
        (
            "",
            "let o: &String = \"a\"",
            "let o: &str = \"a\"",
            "expected &String, found &str",
        ),
        (
            "",
            "let s: &str = \"a\"\nlet o: &i64 = s",
            "let s: &str = \"a\"\nlet o: &str = s",
            "expected &i64, found &str",
        ),
        (
            "c: Cell<i64>",
            "let o: &Cell<bool> = &c",
            "let o: &Cell<i64> = &c",
            "expected &Cell<bool>, found &Cell<i64>",
        ),
    ] {
        let src = format!("{POINTEES}fn f({params}) {{\n{body}\n}}");
        let found: Vec<_> = check_source(&src)
            .diagnostics
            .into_iter()
            .map(|d| (d.code, d.message))
            .collect();
        let message = format!("mismatched types: {message}");
        assert_eq!(found, [("E0401", message)], "{src}");
        let fixed = src.replace(body, accepted);
        assert_eq!(codes(&fixed), Vec::<&str>::new(), "{fixed}");
    }
}

#[test]
fn reference_pointee_check_reports_a_named_argument_once() {
    let src = format!("{POINTEES}fn f(u: &User) {{ g(o: u) }}");
    assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
    let wrong = src.replace("fn g(o: &User)", "fn g(o: &Other)");
    assert_eq!(codes(&wrong), ["E0401"], "{wrong}");
}

#[test]
fn reference_pointee_check_accepts_what_it_cannot_compare() {
    for src in [
        "fn g(s: &str) {}
fn f(s: &String, v: &str) {
    g(s)
    g(v)
    g(\"a\")
    let a: &str = s
    let t = \"x\".toString()
    g(&t)
}",
        "fn g(n: &u8) {}\nfn f() { g(&1)\nlet a: &i64 = &2 }",
        "distinct Id = u8\nfn g(n: &Id) {}\nfn f(n: &Id) { g(n)\nlet a: &Id = n }",
        "struct B<T> { v: T }
fn g<T>(b: &B<T>, o: &Option<T>) {}
fn f(b: &B<i64>, o: Option<i64>) { g(b, &o)\nlet a: &Option<i64> = &o }",
        "struct User { age: i64 }
fn g(o: &Option<User>) {}
fn h(o: &Option<&User>) {}
fn f(xs: &List<User>) {
    let o = xs.first()
    g(&o)
    h(&o)
    let p: &Option<&User> = &o
}",
        "struct User { age: i64 }
type U = User
fn g(n: &U) {}
fn f(n: &User) { g(n)\nlet a: &U = n }",
        "struct User { age: i64 }
impl User { fn me(self: &User) { let a: &Self = self\nlet b: &User = self } }",
    ] {
        assert_eq!(codes(src), Vec::<&str>::new(), "{src}");
    }
}

const LITERALS: &str = "enum Tree<T> { Leaf(v: T), Node(a: T, b: T), Nil }
distinct Id = u8
fn val(o: &Option<u8>) {}
fn put(o: &mut Option<u8>) {}
fn walk(t: &Tree<u8>) {}
fn nest(o: &Option<Option<u8>>) {}
";

#[test]
fn reference_pointee_check_takes_literals_in_generic_cases_as_written() {
    for body in [
        "val(&Some(1))",
        "val(Some(1))",
        "val((&Some((1))))",
        "val(&Some(value: 1))",
        "val(&Option.Some(1))",
        "val(&Some(1 + 1))",
        "val(&Some(if true { 1 } else { 2 }))",
        "val(&(if true { Some(1) } else { None }))",
        "val(&match true { true => Some(1), false => Option.None })",
        "val(&{ Some(1) })",
        "put(&mut Some(1))",
        "let c: &Option<u8> = &Some(1)",
        "walk(&Leaf(1))",
        "walk(&Node(1, 2))",
        "walk(&Tree.Leaf(1))",
        "let t: &Tree<u8> = &Node(a: 1, b: 2)",
        "nest(&Some(Some(1)))",
    ] {
        let src = format!("{LITERALS}fn f() {{\n{body}\n}}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
        let wrong = src
            .replace("&Option<u8>", "&Option<bool>")
            .replace("&mut Option<u8>", "&mut Option<bool>")
            .replace("&Tree<u8>", "&Tree<bool>")
            .replace("&Option<Option<u8>>", "&Option<Option<bool>>");
        assert_eq!(codes(&wrong), ["E0401"], "{wrong}");
    }
}

#[test]
fn reference_pointee_check_still_rejects_literals_that_do_not_fit() {
    for (accepted, rejected) in [
        ("val(&Some(255))", "val(&Some(256))"),
        ("val(&Some(0))", "val(&Some(-1))"),
        ("walk(&Node(1, 2))", "walk(&Node(1, 300))"),
        (
            "let a: u8 = 1\nwalk(&Node(a, 2))",
            "let a = 1\nwalk(&Node(a, 2))",
        ),
        (
            "let o: Option<u8> = Some(1)\nval(&o)",
            "let o = Some(1)\nval(&o)",
        ),
    ] {
        let src = format!("{LITERALS}fn f() {{\n{accepted}\n}}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
        let wrong = src.replace(accepted, rejected);
        assert_eq!(codes(&wrong), ["E0401"], "{wrong}");
    }
    let src = format!("{LITERALS}fn g(o: &Option<Id>) {{}}\nfn f() {{ g(&Some(1)) }}");
    assert_eq!(codes(&src), ["E0401"], "{src}");
    let fixed = src.replace("Option<Id>", "Option<i64>");
    assert_eq!(codes(&fixed), Vec::<&str>::new(), "{fixed}");
}

#[test]
fn reference_pointee_check_ignores_branches_that_never_return() {
    let stop = "fn stop() never = panic(\"x\")\n";
    for body in [
        "val(&(if c { Some(1) } else { panic(\"x\") }))",
        "val(&(if c { panic(\"x\") } else { Some(1) }))",
        "val(&(if c { Some(1) } else { todo() }))",
        "val(&(if c { Some(1) } else { stop() }))",
        "val(&match c { true => Some(1), false => panic(\"x\") })",
        "val(&match c { true => Some(1), false => todo() })",
        "for i in 0..3 { val(&(if c { Some(1) } else { break })) }",
        "for i in 0..3 { val(&(if c { Some(1) } else { continue })) }",
        "for i in 0..3 { val(&match c { true => Some(1), false => break }) }",
        "let o: &Option<u8> = &(if c { Some(1) } else { panic(\"x\") })",
        "walk(&(if c { Leaf(1) } else { panic(\"x\") }))",
        "val(&Some(if c { 1 } else { panic(\"x\") }))",
        "nest(&Some(if c { Some(1) } else { panic(\"x\") }))",
    ] {
        let src = format!("{LITERALS}{stop}fn f(c: bool) {{\n{body}\n}}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
        let wrong = src.replace("Some(1)", "Some(300)");
        let wrong = wrong.replace("Leaf(1)", "Leaf(300)");
        let wrong = wrong.replace("if c { 1 }", "if c { 300 }");
        assert_eq!(codes(&wrong), ["E0401"], "{wrong}");
    }
    for body in [
        "val(&Some(-(1)))",
        "val(&Some(-(300)))",
        "val(&Some(if c { 1 } else { 300 }))",
        "val(&(if c { id(Some(1)) } else { panic(\"x\") }))",
        "let o = Some(1)\nval(&(if c { o } else { panic(\"x\") }))",
    ] {
        let src = format!("{LITERALS}fn id<T>(t: T) T = t\nfn f(c: bool) {{\n{body}\n}}");
        assert_eq!(codes(&src), ["E0401"], "{src}");
    }
}

const REFERENCE_PARAMETER_FNS: &str = "struct User { name: String }
struct Other { n: int }
fn show(u: &User) {}
fn shown(u: &Other) {}
";

#[test]
fn if_branches_accept_functions_with_different_reference_parameters() {
    let src = format!(
        "{REFERENCE_PARAMETER_FNS}fn f(c: bool) {{ let x = if c {{ show }} else {{ shown }} }}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn map_callback_with_a_written_reference_parameter_keeps_its_result_type() {
    let src = format!(
        "{REFERENCE_PARAMETER_FNS}fn mk() User = User {{ name: \"a\".toString() }}
fn eat(u: User) {{}}
fn f() {{
    let xs = [(u: &User) => {{}}]
    let r = xs.map((g: fn(&User)) => mk())
    for u in &r {{ eat(u) }}
}}
"
    );
    assert_eq!(codes(&src), ["E0702"]);
}

#[test]
fn function_with_a_written_reference_parameter_joins_a_lambda() {
    let src = "struct P { n: i64 }
fn pick(c: bool, f: fn(&P) i64) i64 {
    let g = (x: &P) => x.n + 1
    let h = if c { f } else { g }
    h(&P { n: 3 })
}
";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn enum_case_holding_a_reference_reports_no_pointee_instances() {
    let growing_enum = "enum E<T> { A(a: &E<Option<T>>), B }\nfn f(e: E<i64>) {}";
    let growing_struct = "struct N<T> { v: T, next: List<N<Option<T>>> }
enum E { A(x: &N<i64>) }
fn f(e: E) {}";
    assert_eq!(codes(growing_enum), ["E0703"]);
    assert_eq!(codes(growing_struct), ["E0703"]);
    for (pointee, expected) in [
        ("Option<i64, i64>", &["E0703", "E0309"][..]),
        ("Id<i64>", &["E0703", "E0309"]),
        ("List<i64!i64>", &["E0703", "E0401"]),
        ("Option<i64!i64>", &["E0703", "E0401"]),
        ("Map<i64!i64, i64>", &["E0703", "E0401"]),
    ] {
        let src = format!("distinct Id = i64\nenum E {{ A(x: &{pointee}) }}\nfn f(e: E) {{}}");
        assert_eq!(codes(&src), expected, "{src}");
    }
}

#[test]
fn borrow_field_and_element_diagnostics_stand_alone() {
    for (pointee, expected) in [
        ("Option<i64, i64>", &["E0703", "E0309"][..]),
        ("Id<i64>", &["E0703", "E0309"]),
        ("List<i64!i64>", &["E0703", "E0401"]),
    ] {
        let src = format!("distinct Id = i64\nfn f(x: List<&{pointee}>) {{}}");
        assert_eq!(codes(&src), expected, "{src}");
    }
    assert_eq!(
        codes("struct S { x: &Map<i64!i64, i64> }"),
        ["E0703", "E0401"]
    );
}

#[test]
fn messages_name_a_reference_outside_function_types() {
    for (src, code, found) in [
        ("pub fn main(caps: &Caps) {}", "E1002", "found (&Caps)"),
        (
            "fn g(a: &i64) &i64 = a\nfn f() { let n: bool = g }",
            "E0401",
            "found fn(_) _",
        ),
    ] {
        let r = check_source(src);
        assert_eq!(codes(src), [code]);
        let message = &r.diagnostics[0].message;
        assert!(message.ends_with(found), "{message}");
    }
}

const REFERENCE_VALUES: &str = "struct User { age: i64 }
struct Other { k: i64 }
";

#[test]
fn reference_is_compared_with_its_pointee() {
    for src in [
        "fn f(u: &User) { let n: i64 = u }",
        "fn f(u: &User) i64 = u",
        "fn f(u: User) { let n: bool = &u }",
        "fn f(u: User) { var n: bool = false\nn = &u }",
        "fn f(u: &User) &Other = u",
        "fn f(u: &User) &Other = &u",
        "fn f(o: &Other, u: &User) { var a: &Other = o\na = u }",
        "fn f(o: &Other, u: User) { var a: &Other = o\na = &u }",
        "fn f(b: &bool) { let n: &i64 = b }",
        "fn f(n: &i64) i32 = n",
        "fn f(u: &User) { let a = u\nlet o: Other = a }",
    ] {
        let src = format!("{REFERENCE_VALUES}{src}");
        assert_eq!(codes(&src), ["E0401"], "{src}");
    }
}

#[test]
fn reference_is_accepted_where_its_pointee_fits() {
    for src in [
        // Copy out.
        "fn f(n: &i64) i64 = n",
        "fn f(n: i64) { let m: i64 = &n }",
        "fn f(n: &mut i64) { let m: i64 = n }",
        // `&String` to `&str`.
        "fn f(s: &String) &str = s",
        "fn f(s: String) { let a: &str = &s }",
        "fn g(a: &str) {}\nfn f(s: &mut String) { g(s) }",
        // `&mut` where `&` is written, and reborrows.
        "fn f(u: &mut User) &User = u",
        "fn g(u: &User) {}\nfn f(u: &mut User) { g(u)\ng(u) }",
        "fn g(u: &mut User) {}\nfn f(u: &mut User) { let a = u\ng(a)\ng(a) }",
        // A borrow of a reference borrows the same pointee.
        "fn g(u: &User) {}\nfn f(u: &User) { g(&u)\nlet a = &u\ng(a) }",
        // Literals in a borrowed generic case take any width that holds them.
        "enum T<V> { Leaf(v: V) }\nfn walk(t: &T<u8>) {}\nfn f() { var t: &T<u8> = &Leaf(1)\nt = &Leaf(2) }",
        // A field through a reference.
        "fn f(u: &User) i64 = u.age",
        "fn f(u: User) i64 = (&u).age",
    ] {
        let src = format!("{REFERENCE_VALUES}{src}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
    }
}

#[test]
fn reference_mismatch_names_both_references_once() {
    for (src, message) in [
        (
            "fn f(u: &User) &Other = u",
            "mismatched types: expected &Other, found &User",
        ),
        (
            "fn f(u: &mut User) { let n: i64 = u }",
            "mismatched types: expected i64, found &mut User",
        ),
        (
            "fn accept(x: []i64) {}\nfn f(x: &mut i64) { accept(x) }",
            "mismatched types: expected List<i64>, found i64",
        ),
    ] {
        let src = format!("{REFERENCE_VALUES}{src}");
        let found: Vec<_> = check_source(&src)
            .diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect();
        assert_eq!(found, [message], "{src}");
    }
}

#[test]
fn reference_inside_another_type_is_not_compared() {
    for src in [
        "fn f(a: &User, b: &Other) { let xs = [a, b] }",
        "fn f(a: User, b: Other) { let xs = [&a, &b] }",
        "fn h(o: &Other) {}\nfn f(u: &User) { let k = h\nk(u) }",
        "fn k(o: Option<&Other>) {}\nfn f(u: &User) { k(Some(u)) }",
    ] {
        let src = format!("{REFERENCE_VALUES}{src}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
    }
}

fn assert_accepted(prelude: &str, sources: &[&str]) {
    for src in sources {
        let src = format!("{prelude}{src}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
    }
}

#[test]
fn borrowed_slice_is_not_typed_as_its_element() {
    assert_accepted(
        "struct User { age: i64 }\nfn acc(a: []i64) {}\n",
        &[
            "fn f(xs: []i64) { acc(&xs[0..1])\nacc(&xs[1..])\nacc(&xs[..1])\nacc(&xs[0..=1]) }",
            "fn f() { let xs = [1, 2, 3]\nacc(&xs[0..2]) }",
            "fn f(xs: []i64) []i64 = &xs[0..1]",
            "fn f(xs: []i64) { let s: []i64 = &xs[0..1]\nacc(s) }",
            "fn f(xs: []i64) { let s = &xs[0..1]\nacc(s)\nacc(&s[0..1]) }",
            "fn f(xs: []i64) { var s: []i64 = &xs[0..]\ns = &xs[1..]\nacc(s) }",
            "fn r(a: []i64) i64 = if a.len() == 0 { 0 } else { r(&a[1..]) }",
            "fn f(xs: []i64, c: bool) { acc(&(if c { xs[0..1] } else { xs[1..] })) }",
            "fn g(a: []User) {}\nfn f(xs: []User) { g(&xs[0..1]) }",
            "fn g<T>(a: []T) {}\nfn f(xs: []i64) { g(&xs[0..1]) }",
            "fn g(a: Option<[]i64>) {}\nfn f(xs: []i64) { g(Some(&xs[0..1])) }",
        ],
    );
}

#[test]
fn borrowed_list_literal_takes_its_expected_width() {
    assert_accepted(
        "fn acc(a: []u8) {}\n",
        &[
            "fn f() { acc(&[1, 2]) }",
            "fn f() { acc(&[1 + 2, -(3)]) }",
            "fn f(x: u8) { acc(&[x, 1]) }",
            "fn f(c: bool) { acc(if c { (&[1]) } else { (&[]) }) }",
            "fn f() { let k = acc\nk(&[1]) }",
            "fn g(a: []i8) {}\nfn f() { g(&[-1, 2]) }",
            "fn g(a: []Option<u8>) {}\nfn f() { g(&[Some(1), None]) }",
            "fn g(a: []List<u8>) {}\nfn f() { g(&[[1], []]) }",
            "fn g(a: &Option<List<u8>>) {}\nfn f() { g(&Some([1])) }",
            "fn g(a: &mut List<u8>) {}\nfn f() { g(&mut [1]) }",
            "fn f(x: &List<u8>) { var a = x\na = &[1, 2] }",
        ],
    );
}

#[test]
fn direct_call_does_not_compare_type_parameters_with_references() {
    assert_accepted(
        "",
        &[
            "fn g<T>(a: &T, b: T) {}\nfn f(x: &u8) { g(x, 1)\ng(b: 1, a: x) }",
            "fn g<T>(b: T, a: &T) {}\nfn f(x: &u8) { g(1, x) }",
            "fn g<T>(a: &T, b: T) &T = a\nfn f(x: &u8) { let y: u8 = g(x, 1) }",
            "fn g<T>(a: []T, b: T) {}\nfn f(bytes: List<u8>) { g(&bytes, 1) }",
            "fn g<T>(a: []T, b: T) {}\nfn f(x: u8) { g(&[1], x) }",
            "fn g<T>(a: Option<T>, b: T) {}\nfn f(x: u8) { g(&Some(x), 1) }",
        ],
    );
}

#[test]
fn borrowed_string_is_an_error_union_str_success() {
    assert_accepted(
        "error E { Bad }\n",
        &[
            "fn f(s: &String) E!&str = s",
            "fn f(s: &String) !&str { return s }",
            "fn f(s: &mut String) E!str = s",
            "fn f(s: &String, c: bool) E!&str = if c { s } else { \"x\" }",
            "fn f(s: &String, c: bool) E!&str { if c { return s }\nreturn E.Bad }",
            "fn f(s: &String) { let r: E!&str = s }",
            "fn f(s: &String) { var r: E!&str = \"a\"\nr = s }",
            "fn g(a: E!&str) {}\nfn f(s: String) { g(&s) }",
        ],
    );
    assert_eq!(
        codes("error E { Bad }\nfn f(n: &i64) E!&str = n"),
        ["E0401"]
    );
}

#[test]
fn exclusive_borrow_is_compared_with_its_pointee() {
    let src = "fn f(n: i64) { var m = n\nlet b: bool = &mut m }";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn borrowed_str_and_string_are_compared_as_one_pointee() {
    assert_accepted(
        "",
        &[
            "fn f(s: &str) &String = s",
            "fn f(s: String) { var a = &\"x\"\na = &s }",
            "fn f(s: &String) { var a: &String = s\na = &\"x\" }",
        ],
    );
}

/// Declarations shared by the `&T` for `&mut T` tests.
const MODES: &str = "struct S { n: i64 }
struct B { inner: S }
impl S {
    fn set(self: &mut Self) { self.n = 2 }
    fn view(self: &Self) &Self = self
    fn take(self: &Self, other: &mut S) {}
}
impl B { fn peek(self: &Self) &S = self.inner }
fn w(s: &mut S) {}
fn rd(s: &S) {}
fn num(x: &mut i64) {}
fn get(r: &S) &S = r
fn gen<T>(x: &mut T) {}
fn opt(x: Option<&mut S>) {}
fn pair(t: (&mut S, i64)) {}
fn hold(o: &mut Option<i64>) {}
fn holds(o: &mut Option<&S>) {}
enum E { A(n: i64), N }
fn he(e: &mut E) {}
";

#[test]
fn read_only_reference_for_a_mutable_one_is_reported() {
    for (program, code) in [
        ("fn f(r: &S) { w(r) }", "E0401"),
        ("fn f(r: &S) { w(s: r) }", "E0401"),
        ("fn f(r: &S) { gen(r) }", "E0401"),
        ("fn f(r: &S, s: S) { s.take(r) }", "E0401"),
        ("fn f() { var s = S{n: 0}\nw(&s) }", "E0401"),
        ("fn f(r: &S) { let a = r\nw(a) }", "E0401"),
        ("fn f() { var s = S{n: 0}\nlet a = &s\nw(a) }", "E0401"),
        ("fn f(r: &S) { w(get(r)) }", "E0401"),
        ("fn f(b: &B) { w(b.peek()) }", "E0401"),
        ("fn f(r: &S) { let m: &mut S = r }", "E0401"),
        (
            "fn f(r: &S, b: &mut S) { var m: &mut S = b\nm = r }",
            "E0401",
        ),
        ("fn f(r: &S) &mut S = r", "E0401"),
        ("fn f(r: &S) &mut S { return r }", "E0401"),
        ("fn f(r: &S) Option<&mut S> = Some(r)", "E0401"),
        ("fn f(r: &S) { opt(Some(r)) }", "E0401"),
        ("fn f(r: &S) (&mut S, i64) = (r, 1)", "E0401"),
        ("fn f(r: &S) { pair((r, 1)) }", "E0401"),
        (
            "fn f(r: &S) { let t = (r, 1)\nlet u: (&mut S, i64) = t }",
            "E0401",
        ),
        (
            "fn f(r: &S, b: &mut S, c: bool) { w(if c { b } else { r }) }",
            "E0401",
        ),
        (
            "fn f(r: &S, b: &mut S, c: bool) { w(match c { true => b\nfalse => r }) }",
            "E0401",
        ),
        ("fn f(r: &S) { w(loop { break r }) }", "E0401"),
        ("fn f(r: &S) { let g = () => { w(r) } }", "E0401"),
        (
            "fn f(r: &S) { let g: fn(&S) &mut S = (x: &S) => x }",
            "E0401",
        ),
        ("fn f(r: &S) { let g: fn(&S) void = w }", "E0401"),
        ("fn run(g: fn(&S) void) {}\nfn f() { run(w) }", "E0401"),
        ("fn f(r: &S) { let g: fn(&mut S) void = w\ng(r) }", "E0401"),
        ("fn f(x: &i64) { num(x) }", "E0401"),
        ("fn f(r: &S) { r.set() }", "E0301"),
        ("fn f(b: &B) { b.inner.set() }", "E0301"),
        ("fn f(r: &S) { r.view().set() }", "E0301"),
        ("fn f(xs: &List<i64>) { xs.push(1) }", "E0301"),
    ] {
        let src = format!("{MODES}{program}\n");
        assert_eq!(codes(&src), [code], "{program}");
    }
}

#[test]
fn mutable_references_and_copies_stay_accepted() {
    for program in [
        "fn f(r: &mut S) { w(r)\nrd(r)\nr.set() }",
        "fn f(r: &mut S) { let a = r\nw(a) }",
        "fn f() { var s = S{n: 0}\nw(&mut s)\nrd(&s)\ns.set() }",
        "fn f(r: &mut S) &S = r",
        "fn f(r: &mut S) Option<&mut S> = Some(r)",
        "fn f(r: &mut S) { pair((r, 1)) }",
        "fn f(a: &mut S, b: &mut S, c: bool) { w(if c { a } else { b }) }",
        "fn f(x: &i64) { var n: i64 = x\nnum(&mut n) }",
        "fn f(x: &i64) { var n = 0\nn = x\nnum(&mut n) }",
        "fn f(r: &S) { var n = r.n\nnum(&mut n) }",
        "fn f(xs: &List<i64>) { var n = xs[0]\nnum(&mut n) }",
        "fn f(r: &S) { var s = S{n: r.n}\ns.set() }",
        "fn f() { let g: fn(&mut S) void = w\nlet h: fn(&S) void = rd }",
        "fn run(g: fn(&mut S) void) {}\nfn f() { run(w) }",
        // A case holds a copy of the field or element it is given.
        "fn f(xs: &List<i64>) { var best = Some(xs[0])\nhold(&mut best) }",
        "fn f(r: &S) { var best = A(r.n)\nhe(&mut best) }",
        "impl S { fn m(self: &Self) { var best = Some(self.n)\nhold(&mut best) } }",
        "fn f(xs: &List<i64>, c: bool) { var best = if c { Some(xs[0]) } else { None }\nhold(&mut best) }",
        "fn f(r: &S, c: bool) { var best = match c { true => Some(r.n)\nfalse => None }\nhold(&mut best) }",
        "fn f(r: &S) { var best = Some(r)\nholds(&mut best) }",
        // A local hides the top-level function of its name.
        "fn f(get: fn(&mut S) &mut S, s: &mut S) { w(get(s)) }",
        "fn f(s: &mut S) { let get = (x: &mut S) => x\nw(get(s)) }",
        // A cast to a number, bool or char gives a new value.
        "fn f(x: &i64) { var n = x as i64\nnum(&mut n) }",
        "fn f(x: &i64) { var n = 0\nn = x as i64\nnum(&mut n) }",
        "type M = i64\ntype N = M\nfn f(x: &i64) { var n = x as N\nnum(&mut n) }",
        "fn b(x: &mut bool) {}\nfn f(x: &bool) { var n = x as bool\nb(&mut n) }",
        "fn c(x: &mut char) {}\nfn f(x: &char) { var n = x as char\nc(&mut n) }",
    ] {
        let src = format!("{MODES}{program}\n");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{program}");
    }
}

const CASTS: &str = "struct S { n: i64 }\nfn w(s: &mut S) {}\nfn num(x: &mut i64) {}\n\
type R = &S\ntype W = &mut i64\ntype P = S\ndistinct Id = u8\n";

#[test]
fn casts_to_and_from_other_types_are_reported() {
    for cast in [
        // To a reference.
        "fn f(r: &S) { w(r as &mut S) }",
        "fn f(r: &S) &mut S = r as &mut S",
        "fn f(r: &S) &mut S = r as R",
        "fn f(r: &mut S) &S = r as &S",
        "fn f(x: &i64) { num(x as &mut i64) }",
        "fn f(x: &i64) { num(x as W) }",
        "fn f(x: i64) { let a = x as &i64 }",
        "fn f(id: Id) { let a = id as &mut Id }",
        "fn f(x: f32) { let a = x as &mut f32 }",
        // To anything else that is not a number.
        "fn f(r: &S) { w(r as S) }",
        "fn f(r: &S) &mut S = r as S",
        "fn f(r: &S) &mut S = r as P",
        "fn f(s: S) { let a = s as S }",
        "fn f(n: i64) { let a = n as S }",
        "fn f(n: i64) { let a = n as String }",
        "fn f(n: i64) { let a = n as List<i64> }",
        "fn f(n: i64) { let a = n as (i64, i64) }",
        "fn f(n: i64) { let a = n as Option<i64> }",
        "fn f(n: i64) { let a = n as Duration }",
        // From anything else that is not a number.
        "fn f(r: &S) i64 = r as i64",
        "fn f(s: S) i64 = s as i64",
        "fn f(s: String) i64 = s as i64",
        "fn f(s: &String) i64 = s as i64",
        "fn f(o: Option<i64>) i64 = o as i64",
        "fn f(xs: &List<i64>) f64 = xs as f64",
        "fn f(b: bool) i64 = b as i64",
        "fn f(c: char) u32 = c as u32",
        "fn f(n: i64) bool = n as bool",
        "fn f(n: u32) char = n as char",
        "fn f() char = 65 as char",
        // Generic bodies.
        "fn f<T>(x: &T) { let a = x as &mut T }",
        "fn f<T>(x: &T) { let a = x as T }",
        "fn f<T>(x: T) { let a = x as T }",
        "fn f<T>(x: T) i64 = x as i64",
        "fn f<T>(x: &T) i64 = x as i64",
        "fn f<T>(n: i64) { let a = n as T }",
        "fn f<T>(r: &S, x: T) { w(r as &mut S) }",
        "struct B<T> { v: T }\nfn f<T>(b: B<T>) i64 = b.v as i64",
        // References whose pointee is not a number.
        "fn f(xs: &List<i64>) i64 { let ys = xs\n(ys) as i64 }",
        "fn f(t: &(i64, i64)) i64 = t as i64",
        "fn f(o: &Option<i64>) i64 = o as i64",
        "fn f(o: &[]i64) i64 = o as i64",
        "fn f(o: Option<&List<i64>>) i64 = o! as i64",
        "fn f(id: &Id) u64 = id as u64",
        "type B = bool\nfn f(x: &B) i64 = x as i64",
        "fn f(o: Option<&S>) { match o { Some(v) => { let a = v as i64 }\nNone => {} } }",
        "fn f(o: Option<&mut S>) { if let Some(v) = o { let a = v as i64 } }",
        "impl S { fn m(self: &Self) i64 = self as i64 }",
        "impl S { fn m(self: &mut Self) i64 = self as i64 }",
        "impl S { fn m(self) i64 = self as i64 }",
        "trait T { fn m(self: &Self) i64 { self as i64 } }",
        // A target is what it resolves to.
        "type B = bool\nfn f(n: i64) String = n as B",
        "type C = char\nfn f(x: f64) { let a = x as C }",
        "type B = bool\nfn f(x: &i64) { let a = x as B }",
        "type G<T> = T\nfn f(n: i64) { let a = n as G<String> }",
        "type G<T> = T\nfn f(n: i64) { let a = n as G<Id> }",
        // So is the implementing type of `self`.
        "impl bool { fn m(self) i64 = self as i64 }",
        "impl char { fn m(self) u32 = self as u32 }",
        "impl bool { fn m(o: &Self) i64 = o as i64 }",
        "type B = bool\ntrait Tr { fn m(self) i64 }\nimpl Tr for B { fn m(self) i64 = self as i64 }",
        "impl Id { fn m(self) i64 = self as i64 }",
        "impl Id { fn m(self) u16 = self as u16 }",
        "impl Id { fn m(o: &Self) u16 = o as u16 }",
        "impl Id { fn m(self: &Self) Id = self as Id }",
        // A pointee is what it resolves to.
        "type H<T> = (T, T)\nfn f(n: &H<u8>) i64 = n as i64",
        // References with no type of their own.
        "fn f(x: &(i64, i64)) { let y = x\nlet a = y as i64 }",
        "fn f(o: Option<&List<i64>>) { match o { Some(v) => { let a = v as i64 }\nNone => {} } }",
        "fn f(o: Option<&List<i64>>) { if let Some(v) = o { let a = v as i64 } }",
        "fn f(a: &List<i64>, b: &List<i64>, c: bool) { let x = (if c { a } else { b }) as i64 }",
        "fn f(a: &(i64, i64), b: &(i64, i64), c: bool) { let x = (if c { a } else { b }) as i64 }",
        "fn f(a: &List<i64>) { let x = { a } as i64 }",
        "fn g(t: &(i64, i64)) &(i64, i64) = t\nfn f(t: &(i64, i64)) { let a = g(t) as i64 }",
        "trait T { fn me(self: &Self) &Self\nfn m(self: &Self) i64 { self.me() as i64 } }",
        "fn f() { let s = (1, 2)\nlet a = &s as i64 }",
        "fn f(s: (i64, i64)) { let a = &s as i64 }",
        "fn f(xs: List<(i64, i64)>) { for x in xs { let a = x as i64 } }",
        "fn f(xs: &List<(i64, i64)>) { for x in xs { let a = x as i64 } }",
    ] {
        let src = format!("{CASTS}{cast}\n");
        assert_eq!(codes(&src), ["E0401"], "{cast}");
    }
}

/// A name that resolves to nothing is reported once, not as a bad cast.
#[test]
fn a_cast_naming_an_unknown_type_is_not_also_reported() {
    for program in [
        "fn f(n: i64) { let a = n as Zzz }",
        "fn f(x: &Zzz) { let a = x as i64 }",
    ] {
        assert_eq!(codes(program), ["E0308"], "{program}");
    }
}

#[test]
fn a_type_member_is_not_a_cast_target() {
    for (source, cast) in [
        (
            "enum Color { Red }\nfn f(n: i64) { let shade = n as Color.Red }",
            "n as Color.Red",
        ),
        (
            "struct Point { x: i64 }\nfn f(n: i64) { let x = n as Point.x }",
            "n as Point.x",
        ),
        (
            "impl u8 { fn f(n: i64) { let x = n as Self.max } }",
            "n as Self.max",
        ),
    ] {
        let r = check_source(source);
        assert_eq!(r.diagnostics.len(), 1, "{source}");
        let d = &r.diagnostics[0];
        assert_eq!(d.code, "E0401", "{source}");
        assert_eq!(&source[d.span.clone()], cast);
    }
}

#[test]
fn numeric_casts_are_accepted() {
    for program in [
        "fn f(n: i32) i64 = n as i64",
        "fn f(n: i64) u8 = n as u8",
        "fn f(n: i64) f64 = n as f64",
        "fn f(x: f64) i64 = x as i64",
        "fn f() u8 = 7 as u8",
        "fn f() i64 = 1.5 as i64",
        "fn f(x: f32) f64 = x as f64",
        "fn f(n: i64) { let a = n as f32 }",
        "fn f(x: &i64) u8 = x as u8",
        "fn f(x: &mut i64) f64 = x as f64",
        "type M = i64\ntype N = M\nfn f(n: u8) N = n as N",
        "fn f(n: u8) Id = n as Id\nfn g(id: Id) u8 = id as u8",
        "fn f(b: &bool) bool = b as bool",
        "fn f(c: char) char = c as char",
        "fn f<T>(x: T, n: i32) i64 = n as i64",
        "fn f(id: &Id) u8 = id as u8",
        "type M = i64\nfn f(xs: &List<M>) { for x in xs { let a = x as u8 } }",
        "type M = i64\nfn g(x: &M) &M = x\nfn f(x: &M) { let a = g(x) as u8 }",
        "type M = i64\nfn f(o: Option<&M>) u8 = o! as u8",
        "fn f(x: &M) i64 = x as i64\ntype M = i64",
        "fn f(x: &mut M) i64 { let y = x\ny as i64 }\ntype M = i64",
        "fn f(x: &N) f64 = x as f64\ntype N = M\ntype M = f32",
        "fn f(x: &f32) f64 = x as f64",
        "fn f(x: &mut f32) f64 = x as f64",
        "type B = bool\nfn f(b: bool) B = b as B",
        "type B = bool\nfn f(b: &bool) { let a = b as B }",
        "type B = bool\nfn f(n: i64) B = (n > 0) as B",
        "type C = char\nfn f() C = 'x' as C",
        "type G<T> = T\nfn f(n: i64) { let a = n as G<u8> }",
        "type G<T> = T\nfn f(x: G<i64>) G<i64> = x as G<i64>",
        "type G<T> = T\nfn f(n: u8) { let a = n as G<Id> }",
        "type Q = u16 in 1..100\nfn f(n: i64) { let a = n as Q }",
        "fn f(n: i64) { let a = n as (u8) }",
        "type G<T> = T\ntype H<U> = G<U>\nfn f(n: &H<u8>) i64 = n as i64",
        "type Q = u16 in 1..100\nfn f(n: &Q) i64 = n as i64",
        "impl u8 { fn m(o: &Self) i64 = o as i64 }",
        "impl u8 { fn m(self) i64 = self as i64\nfn n(x: i64) u8 = x as Self }",
        "impl Id { fn m(self) u8 = self as u8 }",
        "impl Id { fn m(self: &Self) u8 = self as u8 }",
        "impl Id { fn m(o: &Self) u8 = o as u8 }",
        "type A = Id\nimpl A { fn m(self) u8 = self as u8 }",
        "fn f(x: & &i64) i32 = x as i32",
        "fn f(x: &(i64)) i32 = x as i32",
        "fn f(x: &mut (i64)) i32 = x as i32",
        "fn f(x: Option<&(i64)>) i32 = x! as i32",
        "fn f(a: &i64, b: &i64, c: bool) { let x = (if c { a } else { b }) as u8 }",
        "fn g(t: &i64) &i64 = t\nfn f(t: &i64) { let a = g(t) as u8 }",
        "fn f(t: &(i64, i64)) { let a = t.0 as u8 }",
        "fn f(o: Option<&i64>) { if let Some(v) = o { let a = v as u8 } }",
    ] {
        let src = format!("{CASTS}{program}\n");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{program}");
    }
}

#[test]
fn a_cast_that_is_not_numeric_is_reported_at_the_cast() {
    for (cast, message) in [
        ("r as &mut S", "cannot cast &S to &mut S"),
        ("r as i64", "cannot cast &S to i64"),
        ("r as Duration", "cannot cast &S to Duration"),
    ] {
        let src = format!("struct S {{ n: i64 }}\nfn f(r: &S) {{ let a = {cast} }}\n");
        let r = check_source(&src);
        assert_eq!(r.diagnostics.len(), 1, "{cast}");
        assert_eq!(r.diagnostics[0].message, message);
        let at = r.diagnostics[0].span.clone();
        assert_eq!(&src[at], cast);
    }
}

/// Each constructor is read once, however deep it is nested.
#[test]
fn deeply_nested_constructors_bound_by_let_check_quickly() {
    // As deep as the parser accepts, give or take: reading each level twice
    // does a million times the work at this depth.
    let declarations: String = (0..20)
        .map(|i| format!("enum L{i} {{ Cons{i}(head: i64, tail: L{}) }}\n", i + 1))
        .collect();
    let value = (0..20)
        .rev()
        .fold("End".to_string(), |tail, i| format!("Cons{i}({i}, {tail})"));
    let src = format!("{declarations}enum L20 {{ End }}\nfn f() {{ let v = {value} }}\n");
    let start = std::time::Instant::now();
    assert_eq!(codes(&src), Vec::<&str>::new());
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
}

#[test]
fn type_names_in_messages_are_written_in_full_up_to_a_limit() {
    let message = |ty: &str| {
        let src = format!("fn f(a: {ty}) {{\n    let b: bool = a\n}}\n");
        let r = check_source(&src);
        assert_eq!(r.diagnostics.len(), 1, "{src}");
        r.diagnostics[0].message.clone()
    };
    for ty in [
        "Map<List<i64>, Option<String>>",
        "fn(i64, List<bool>) Map<i64, i64>",
    ] {
        assert!(message(ty).contains(ty), "{}", message(ty));
    }
    let long = format!("fn({}) i64", vec!["i64"; 400].join(", "));
    let shown = message(&long);
    assert!(shown.contains(&format!("{}...", &long[..1000])), "{shown}");
}

#[test]
fn type_argument_counts_are_checked_in_every_position() {
    const DECLS: &str = "struct P { n: i64 }\nstruct B<T> { v: T }\nenum E { A }\nenum G<T> { X(v: T), Y }\ntype R = i64\ndistinct D = i64\n";
    let wrong = [
        "B<i64, i64>",
        "P<i64>",
        "E<i64>",
        "R<i64>",
        "D<i64>",
        "i64<bool>",
        "f64<bool>",
        "String<bool>",
        "G<i64, i64>",
        "Option<i64, bool>",
        "List<i64, i64>",
        "Set<i64, i64>",
        "Map<i64>",
        "Map<i64, i64, i64>",
    ];
    let positions = [
        "fn f(x: {}) {}",
        "fn f() {} = todo()",
        "struct S { x: {} }",
        "struct S<T> { x: {} }",
        "enum S { C(x: {}) }",
        "enum S<T> { C(x: {}) }",
        "error S { C(x: {}) }",
        "const C: {} = todo()",
        "type S = {}",
        "trait S { fn m(self, x: {}) }",
        "impl P { fn m(self) {} = todo() }",
        "impl {} {}",
        "fn f(x: List<{}>) {}",
        "fn f(x: Set<{}>) {}",
        "fn f(x: Map<i64, {}>) {}",
        "fn f(x: (i64, {})) {}",
        "fn f(x: []{}) {}",
        "fn f(x: fn({}) i64) {}",
        "fn f(x: &{}) {}",
        "fn f(x: B<{}>) {}",
        "fn f(x: Nope<{}>) {}",
        "fn f() { let g = (x: {}) => 1 }",
        "fn f() { let x: {} = todo() }",
        "fn f(n: i64) { let x = n as {} }",
        "fn f() { let x = List<{}>.new() }",
        "test \"t\" { let x: {} = todo() }",
    ];
    for ty in wrong {
        for position in positions {
            let src = format!("{DECLS}{}\n", position.replacen("{}", ty, 1));
            let found = codes(&src);
            assert_eq!(
                found.iter().filter(|&&c| c == "E0309").count(),
                1,
                "{src}{found:?}"
            );
        }
    }
}

#[test]
fn type_argument_counts_are_checked_on_names_in_expressions() {
    const DECLS: &str = "struct P { n: i64 }\nstruct B<T> { v: T }\nenum G<T> { X(v: T), Y }\n";
    for body in [
        "let x = P<i64> { n: 1 }",
        "let x = B<i64, i64> { v: 1 }",
        "let x = G<i64, i64>.Y",
        "let x = Option<i64, i64>.None",
        "let x = List<i64, i64>.new()",
        "let x = Map<i64>.new()",
    ] {
        let src = format!("{DECLS}fn f() {{\n {body}\n}}\n");
        let found = codes(&src);
        assert!(found.contains(&"E0309"), "{src}{found:?}");
    }
}

#[test]
fn matching_type_argument_counts_and_shadowed_names_pass() {
    for src in [
        "struct B<T> { v: T }\nfn f(a: B<i64>, b: List<B<bool>>, c: Map<String, i64>, d: Set<i64>) {}\n",
        "struct List { n: i64 }\nfn f(a: List) {}\n",
        "struct Map<T> { v: T }\nfn f(a: Map<i64>) {}\n",
        "struct P { n: i64 }\nfn f<P>(a: P) {}\nfn g<Map>(a: List<Map>) {}\n",
        "struct B<T> { v: T }\nimpl<T> B<T> { fn get(self) i64 = 1 }\n",
    ] {
        assert!(!codes(src).contains(&"E0309"), "{src}{:?}", codes(src));
    }
}

#[test]
fn unknown_type_names_are_reported_in_every_position() {
    for src in [
        "const C: Zzz = 1",
        "type A = Zzz",
        "fn f() {\n    let g = (x: Zzz) => 1\n}",
        "struct S {}\nimpl S { fn m(self: Zzz) {} }",
        "impl Zzz {}",
        "struct S {}\nimpl Zzz for S {}",
        "fn f<T: Zzz>(x: T) {}",
        "fn f() {\n    let x = Option<Zzz>.None\n}",
        "fn g<T>() {}\nfn f() {\n    g<Zzz>()\n}",
        "fn f(a: List<Zzz>) {}",
        "fn f(a: Set<Zzz>) {}",
        "fn f(a: Map<i64, Zzz>) {}",
        "fn f(a: (i64, Zzz)) {}",
        "fn f(a: &Zzz) {}",
        "fn f(a: fn(i64) Zzz) {}",
        "fn f(a: []Zzz) {}",
        "fn f(a: dyn Zzz) {}",
        "fn f(a: Zzz<i64>) {}",
        "struct W<T> { a: T }\nfn f(a: W<Zzz>) {}",
        "fn f(a: Zzz.T) {}",
        "import std.fs\nfn f(a: List<fs.Zzz>) {}",
        "fn f(a: Display) {}",
    ] {
        assert_eq!(codes(src), ["E0308"], "{src}");
    }
}

#[test]
fn built_in_and_declared_type_names_are_known() {
    let src = "import std.fs
import std.json
error E { A }
struct S {}
trait Tr { fn m(self) void }
impl Display for S {}
impl Add for &S {}
impl Tr for S { fn m(self: Self) {} }
type P<T> = (T, T)
struct G<T> { a: List<T>, b: Option<List<G<T>>>, c: fn() T!i64 }
fn g<T: Ord + Clone + Tr, comptime N: usize>(x: dyn Display + Sendable, y: List<T>) {}
fn h(z: Set<E!i64>, a: fs.File, b: json.Value) {}";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn union_sets_are_checked_in_every_position() {
    for src in [
        "type A = i64!i64",
        "struct S {}\nfn f(a: List<S!i64>) {}",
        "fn f(a: Set<Option<i64>!i64>) {}",
        "fn f(a: (i64, i64!i64)) {}",
        "fn f(a: &List<List<i64>!i64>) {}",
        "fn f<E>(a: List<E!i64>) {}",
        "fn f<T: Add<i64!i64>>(a: T) {}",
        "fn f() {\n    let g = (x: Set<i64!i64>) => 1\n}",
    ] {
        assert_eq!(codes(src), ["E0401"], "{src}");
    }
}

#[test]
fn compile_time_values_are_known_as_generic_arguments() {
    const B: &str = "struct B<comptime N: usize> { d: [N]u8 }\n";
    for src in [
        "fn mk(comptime n: usize, b: &B<n>) void {}",
        "fn mk(comptime n: usize) B<n> { todo() }",
        "fn mk(comptime n: usize) void {\n    let a: List<B<n>> = []\n}",
        "fn g<comptime K: usize>() void {}\nfn f(comptime n: usize) {\n    g<n>()\n}",
        "fn g<comptime K: usize>() void {}\nfn f() {\n    const M = 4\n    g<M>()\n}",
    ] {
        let src = format!("{B}{src}");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
    }
    for src in [
        "fn mk(comptime n: usize, b: &B<zz>) void {}",
        "fn mk(comptime n: usize) B<zz> { todo() }",
        "fn mk(comptime n: usize) void {\n    let a: List<B<zz>> = []\n}",
        "fn g<comptime K: usize>() void {}\nfn f(comptime n: usize) {\n    g<zz>()\n}",
        "fn g<comptime K: usize>() void {}\nfn f() {\n    g<M>()\n    const M = 4\n}",
        // A value is not a type.
        "fn mk(comptime n: usize, x: n) void {}",
        "fn mk(n: usize, b: &B<n>) void {}",
    ] {
        let src = format!("{B}{src}");
        assert_eq!(codes(&src), ["E0308"], "{src}");
    }
}

const COMPTIME_ARGUMENT_ITEMS: &str = "struct Buffer<comptime N: usize> {}
struct Pair { size: usize, other: usize }
struct Owner {}
struct Flag<comptime B: bool> {}
struct Letter<comptime C: char> {}
struct Ratio<comptime F: f64> {}
struct Wide<comptime W: i64> {}
enum Choice<comptime N: usize> { A, B }
pure fn take<comptime N: usize>() {}
pure fn kind<T>() {}
fn plain<comptime N: usize>() {}
";

/// Checks each body with `USE` replaced by a written type, and by a call,
/// which is always refused.
fn check_comptime_arguments(bodies: &[&str], accepted: bool) {
    for body in bodies {
        let written = body.replace("USE", "let xs: List<Buffer<size>> = []");
        check_comptime_argument(&written, accepted);
        check_comptime_argument(&body.replace("USE", "take<size>()"), false);
    }
}

fn check_comptime_argument(body: &str, accepted: bool) {
    let src = format!(
        "{COMPTIME_ARGUMENT_ITEMS}fn f(runtime: usize, all: List<usize>, pair: Pair) {{\n{body}\n}}"
    );
    if accepted {
        assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
        return;
    }
    let result = check_source(&src);
    let refusals = result
        .diagnostics
        .iter()
        .filter(|d| {
            d.code == "E0315"
                && d.message
                    .ends_with("cannot be used as a generic argument here")
        })
        .count();
    assert_eq!(refusals, 1, "{src}: {:?}", result.diagnostics);
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|d| d.message.starts_with("cannot find")),
        "{src}: {:?}",
        result.diagnostics
    );
}

#[test]
fn a_literal_let_in_the_same_comptime_block_is_a_generic_argument() {
    check_comptime_arguments(
        &[
            "comptime {\n let size: usize = 4\n USE\n}",
            "comptime {\n let size: usize = (4)\n let other = runtime\n USE\n}",
            "comptime {\n let size: usize = 4\n let {size: other, ..} = pair\n USE\n}",
            "comptime {\n let size: usize = 4\n let [..] = all\n USE\n}",
            "comptime {\n let size: usize = 4\n { fn size() usize { 2 } }\n USE\n}",
            "{ fn size() usize { 2 } }\ncomptime {\n let size: usize = 4\n USE\n}",
            "for other in all {\n comptime {\n let size: usize = 4\n USE\n }\n}",
        ],
        true,
    );
    for body in [
        "comptime {\n let size: usize = 4\n let size: List<Buffer<size>> = []\n}",
        "comptime {\n let size: usize = 4\n var xs: List<Choice<size>> = []\n}",
        "comptime {\n let size: usize = 4\n { struct Buffer {} }\n let xs: List<Buffer<size>> = []\n}",
        "comptime {\n let on = true\n let xs: List<Flag<on>> = []\n}",
        "comptime {\n let c: char = 'c'\n let xs: List<Letter<c>> = []\n}",
        "comptime {\n let half = 0.5\n let xs: List<Ratio<half>> = []\n}",
        "comptime {\n let size = -4\n let xs: List<Wide<size>> = []\n}",
    ] {
        check_comptime_argument(body, true);
    }
}

#[test]
fn a_comptime_let_is_not_an_argument_of_a_call() {
    for usage in [
        "take<size>()",
        "take<size>(1, 2, 3)",
        "let x: bool = take<size>()",
        "plain<size>()",
        "kind<size>()",
        "kind<Buffer<size>>()",
        "let x = [take<size>()]",
    ] {
        let body = format!("comptime {{\n let size: usize = 4\n {usage}\n}}");
        check_comptime_argument(&body, false);
    }
}

#[test]
fn a_comptime_argument_needs_a_literal_of_the_parameter_type() {
    check_comptime_arguments(
        &[
            "comptime {\n let size: usize = runtime\n USE\n}",
            "comptime {\n let size: usize = 2 + 2\n USE\n}",
            "comptime {\n let size: i64 = 4\n USE\n}",
            "comptime {\n let size = 4\n USE\n}",
            "comptime {\n let size = true\n USE\n}",
            "comptime {\n let size: usize = -1\n USE\n}",
            "comptime {\n let size: usize = 99999999999999999999999\n USE\n}",
            "comptime {\n var size: usize = 4\n USE\n}",
            "comptime {\n let var size: usize = 4\n USE\n}",
        ],
        false,
    );
    for usage in [
        "let xs: List<Flag<size>> = []",
        "let xs: List<size> = []",
        "let xs: Option<size> = None",
    ] {
        check_comptime_argument(
            &format!("comptime {{\n let size: usize = 4\n {usage}\n}}"),
            false,
        );
    }
}

#[test]
fn a_comptime_argument_must_be_declared_in_the_same_block() {
    check_comptime_arguments(
        &[
            "let size: usize = 4\ncomptime { USE }",
            "comptime {\n let size: usize = 4\n if true { USE }\n}",
            "comptime {\n let size: usize = 4\n comptime { USE }\n}",
            "comptime {\n let size: usize = 4\n let g = () => { USE }\n}",
        ],
        false,
    );
    for body in [
        "comptime {\n let xs: List<Buffer<size>> = []\n let size: usize = 4\n}",
        "comptime {\n take<size>()\n let size: usize = 4\n}",
        "comptime { let size: usize = 4 }\nlet xs: List<Buffer<size>> = []",
    ] {
        let src = format!("{COMPTIME_ARGUMENT_ITEMS}fn f() {{\n{body}\n}}");
        let result = check_source(&src);
        assert_eq!(codes(&src), ["E0308"], "{src}");
        assert_eq!(
            result.diagnostics[0].message, "cannot find type `size` in this scope",
            "{src}"
        );
    }
}

#[test]
fn another_declaration_of_a_comptime_argument_name_refuses_it() {
    check_comptime_arguments(
        &[
            "comptime {\n let size: usize = 4\n let size = runtime\n USE\n}",
            "comptime {\n let size: usize = 4\n let size: usize = 5\n USE\n}",
            "comptime {\n let size: usize = 4\n var size = runtime\n USE\n}",
            "comptime {\n let size: usize = 4\n const size: usize = 5\n USE\n}",
            "comptime {\n let size: usize = 4\n let (size, other) = (runtime, 0)\n USE\n}",
            "comptime {\n let size: usize = 4\n let {size, ..} = pair\n USE\n}",
            "comptime {\n let size: usize = 4\n let [...size] = all\n USE\n}",
            "comptime {\n let size: usize = 4\n match all { [...size] => { USE } }\n}",
            "comptime {\n let size: usize = 4\n for [...size] in [all] { USE }\n}",
            "comptime {\n let size: usize = 4\n if let [...size] = all { USE }\n}",
            "comptime {\n let size: usize = 4\n while let [...size] = all { USE }\n}",
            "comptime {\n let size: usize = 4\n if let Some(size) = Some(runtime) { USE }\n}",
            "comptime {\n let size: usize = 4\n fn size() usize { 2 }\n USE\n}",
            "comptime {\n let size: usize = 4\n USE\n fn size() usize { 2 }\n}",
            "comptime {\n let size: usize = 4\n USE\n}\nfn size() usize { 2 }",
            "let size = runtime\ncomptime {\n let size: usize = 4\n USE\n}",
            "let [...size] = all\ncomptime {\n let size: usize = 4\n USE\n}",
            "match all { [...size] => { comptime {\n let size: usize = 4\n USE\n} } }",
            "for [...size] in [all] { comptime {\n let size: usize = 4\n USE\n} }",
            "if let [...size] = all { comptime {\n let size: usize = 4\n USE\n} }",
            "while let [...size] = all { comptime {\n let size: usize = 4\n USE\n} }",
            "let g = (size: usize) => { comptime {\n let size: usize = 4\n USE\n} }",
        ],
        false,
    );
    for item in ["const size: usize = 3", "struct size {}", "fn size() {}"] {
        for usage in ["let xs: List<Buffer<size>> = []", "take<size>()"] {
            let src = format!(
                "{COMPTIME_ARGUMENT_ITEMS}{item}\nfn f() {{ comptime {{\n let size: usize = 4\n {usage}\n}} }}"
            );
            assert_eq!(codes(&src), ["E0315"], "{src}");
        }
    }
    check_comptime_arguments(
        &[
            "const size: usize = 3\ncomptime {\n let size: usize = 4\n USE\n}",
            "const size: usize = 3\ncomptime {\n var size = runtime\n USE\n}",
            "comptime {\n let size: usize = 4\n {\n const size: usize = 5\n USE\n }\n}",
        ],
        false,
    );
    let src = format!(
        "{COMPTIME_ARGUMENT_ITEMS}fn f(comptime size: usize) {{ comptime {{\n let size: usize = 4\n let xs: List<Buffer<size>> = []\n}} }}"
    );
    assert_eq!(codes(&src), ["E0315"], "{src}");
}

#[test]
fn another_declaration_of_the_type_name_refuses_a_comptime_argument() {
    const USE: &str = "let size: usize = 4\n let xs: List<Buffer<size>> = []";
    for body in [
        format!("comptime {{\n struct Buffer<comptime B: bool> {{}}\n {USE}\n}}"),
        format!("comptime {{\n {USE}\n struct Buffer<comptime B: bool> {{}}\n}}"),
        format!("struct Buffer {{}}\ncomptime {{\n {USE}\n}}"),
        format!("comptime {{\n fn Buffer() {{}}\n {USE}\n}}"),
        format!("let [...Buffer] = all\ncomptime {{\n {USE}\n}}"),
        format!("match all {{ [...Buffer] => {{ comptime {{\n {USE}\n}} }} }}"),
    ] {
        check_comptime_argument(&body, false);
    }
    let src = format!(
        "{COMPTIME_ARGUMENT_ITEMS}fn f<comptime Buffer: usize>() {{ comptime {{\n {USE}\n}} }}"
    );
    assert!(codes(&src).contains(&"E0315"), "{src}: {:?}", codes(&src));
}

#[test]
fn methods_and_references_do_not_refuse_a_comptime_argument() {
    let src = format!(
        "{COMPTIME_ARGUMENT_ITEMS}const LIMIT: usize = 4
impl Owner {{
    fn size(self) usize {{ 1 }}
    fn Buffer(self, size: usize) {{}}
    fn g(self, xs: List<Buffer<LIMIT>>) {{
        comptime {{
            let size: usize = 4
            let ys: List<Buffer<size>> = []
        }}
    }}
}}"
    );
    assert_eq!(codes(&src), Vec::<&str>::new(), "{src}");
}

#[test]
fn a_comptime_let_does_not_hide_a_type_parameter() {
    let src = "fn f<T>() { comptime {\n let T: usize = 4\n let xs: List<T> = []\n} }";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn type_arguments_keep_enclosing_type_parameters() {
    for src in [
        "fn f<T>(v: T) {\n    const T = 4\n    let x: Option<T> = Some(v)\n}",
        "fn f<T>(v: T) {\n    const T = 4\n    let xs: List<T> = [v]\n}",
        "enum Box<T> { Item(v: T) }\nimpl<T> Box<T> {\n    fn wrap(v: T) {\n        const T = 4\n        let x: Box<T> = Box.Item(v)\n    }\n}",
    ] {
        assert!(codes(src).is_empty(), "{src}: {:?}", codes(src));
    }
    let src = "fn f<T>() {\n    const T = 4\n    let x: Option<T> = Some(1)\n}";
    assert_eq!(codes(src), ["E0401"], "{src}");
}

#[test]
fn local_types_are_known_as_generic_arguments() {
    for src in [
        "fn f() {\n    struct P {}\n    let a: List<P> = []\n}",
        "fn f() {\n    struct P {}\n    let a: List<(P, i64)> = []\n}",
    ] {
        assert_eq!(codes(src), Vec::<&str>::new(), "{src}");
    }
    for src in [
        "fn f() {\n    struct P {}\n    let a: List<Zzz> = []\n}",
        "fn f() {\n    struct P {}\n    let a: P = todo()\n}",
        "fn f() {\n    struct P {}\n}\nfn g(a: List<P>) {}",
    ] {
        assert_eq!(codes(src), ["E0308"], "{src}");
    }
}

#[test]
fn unknown_qualified_type_name_has_no_fix() {
    let r = check_source("import std.fs\nfn f(a: fz.File) {}");
    assert_eq!(r.diagnostics.len(), 1);
    assert!(r.diagnostics[0].fixes.is_empty(), "{:?}", r.diagnostics[0]);
}

const NEVER_ITEMS: &str = "error Bad { Oops }
struct S { k: i64 }
struct Held { v: never }
struct Boxed<T> { v: T }
fn stop() never = panic(\"x\")
fn run(g: fn() never) never { g() }
fn take(x: never) never { x }
fn id<T>(x: T) T = x
fn call<T>(g: fn() T) T { g() }
fn first<T>(g: fn() T, x: &T) T { g() }
fn parse() Bad!never { error.Oops }
";

fn never_diagnostics(items: &str) -> (String, Vec<mobius_diagnostics::Diagnostic>) {
    let src = format!("{NEVER_ITEMS}{items}\n");
    let found = check_source(&src).diagnostics;
    (src, found)
}

#[test]
fn never_refuses_what_can_end() {
    for items in [
        "fn f() never { for x in 0..0 { } }",
        "fn f() never = for x in 0..0 { }",
        "fn f() never { return for x in 0..0 { } }",
        "fn f() never { for x in 0..0 { stop() } }",
        "fn f(o: Option<i64>) never { if let Some(x) = o { stop() } }",
        "fn f(o: Option<i64>) never { if let Some(x) = o { stop() } else { } }",
        "fn f(b: bool) never { if b { stop() } else { for x in 0..0 { } } }",
        "fn f(n: i64) never { match n { 1 => stop(), _ => { } } }",
        "impl S { fn a(self: &Self) never { for x in 0..0 { } } }",
        "trait T { fn a(self: &Self) never { for x in 0..0 { } } }",
        "fn f() never { let z: never = for x in 0..0 { }\nz }",
        "fn f() never { take(for x in 0..0 { }) }",
        "fn f() never { let h = Held { v: for x in 0..0 { } }\nh.v }",
        "fn f() never { let xs: List<never> = [for x in 0..0 { }]\nxs[0] }",
        "fn f() never = id(for x in 0..0 { })",
        "fn f() never { let b: Boxed<never> = id(Boxed { v: for x in 0..0 { } })\nb.v }",
        "fn f() never { let g = () => stop()\nfor x in 0..0 { } }",
        "fn f(b: bool) never { let k = b && stop()\nfor x in 0..0 { } }",
        // Refused by the type of the body.
        "fn f() never { while true { } }",
        "fn f(b: bool) never { if b { stop() } }",
        "fn f(o: Option<i64>) never { match o { Some(x) => stop(), None => { } } }",
        "fn f() never { }",
        "fn f() never { return }",
        "fn f() never { loop { break } }",
    ] {
        let (src, found) = never_diagnostics(items);
        assert!(found.iter().any(|d| d.code == "E0401"), "{src}\n{found:?}");
    }
}

#[test]
fn never_refuses_functions_that_can_return() {
    for body in [
        "run(() => { for x in 0..0 { } })",
        "run(() => { return for x in 0..0 { } })",
        "let g: fn() never = () => { for x in 0..0 { } }\ng()",
        "let g = () => { for x in 0..0 { } }\nrun(g)",
        "let g = () => { return 1 }\nrun(g)",
        "call(() => { for x in 0..0 { } })",
        "call(() => 1)",
        "first(stop, &1)",
    ] {
        let (src, found) = never_diagnostics(&format!("fn f() never {{\n{body}\n}}"));
        assert!(found.iter().any(|d| d.code == "E0401"), "{src}\n{found:?}");
    }
}

#[test]
fn never_refuses_matches_that_leave_values_out() {
    let enums = "enum Two { A, B }\nenum Three { A, B, C }\nstruct Row { e: Three }\n";
    // A match that leaves a value out is reported as that.
    for items in [
        "fn f(n: i64) never { match n { 1 => stop(), 2 => stop() } }",
        "fn f(n: i64) never { match n { k if k > 3 => stop() } }",
        "fn f(b: bool) never { match b { true => stop() } }",
        "fn f(o: &Option<i64>) never { match o { Some(x) => stop() } }",
        "fn f(o: &Option<i64>) never { match o { Some(1) => stop(), None => stop() } }",
        "fn f(r: &Row) never { match &r.e { A => stop(), B => stop() } }",
        "fn f(n: i64) Bad!never { match n { 1 => error.Oops } }",
    ] {
        let (src, found) = never_diagnostics(&format!("{enums}{items}"));
        assert_eq!(
            found.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["E0501"],
            "{src}"
        );
    }
}

#[test]
fn never_refuses_an_unproven_success_or_payload() {
    for items in [
        "fn f() Bad!never { for x in 0..0 { } }",
        "fn f() Bad!never { return for x in 0..0 { } }",
        "fn f(o: Option<i64>) Bad!never { if let Some(x) = o { error.Oops } else { } }",
        "fn f() Option<never> { for x in 0..0 { } }",
    ] {
        let (src, found) = never_diagnostics(items);
        assert_eq!(
            found.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["E0401"],
            "{src}"
        );
    }
}

#[test]
fn never_says_what_can_end() {
    let (_, found) = never_diagnostics("fn f() never { for x in 0..0 { } }");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].message,
        "mismatched types: expected never, but this is not shown to diverge"
    );
    assert_eq!(
        found[0].notes,
        ["every path must diverge; end it with `panic(...)`"]
    );
}

#[test]
fn never_accepts_what_diverges() {
    for items in [
        "fn f() never { panic(\"a\") }",
        "fn f() never { todo() }",
        "fn f() never { unimplemented() }",
        "fn f() never { loop { } }",
        "fn f() never { loop { for x in 0..3 { break } } }",
        "fn f() never { stop() }",
        "fn f() never { return stop() }",
        "fn f() never { ({ stop() }) }",
        "fn f() never { for x in 0..3 { }\nstop() }",
        "fn f() never { stop()\nfor x in 0..3 { } }",
        "fn f() never { let x = stop()\nfor y in 0..3 { } }",
        "fn f(b: bool) never { if b { stop() } else if !b { todo() } else { loop { } } }",
        "fn f(o: Option<i64>) never { if let Some(x) = o { stop() } else { panic(\"a\") } }",
        "fn f(o: Option<i64>) never { return if let Some(x) = o { stop() } else { todo() } }",
        "fn f(n: i64) never { match n { 1 | 2 => stop(), k if k > 4 => stop(), k => stop() } }",
        "fn f(b: bool) never { match b { true => stop(), false => todo() } }",
        "fn f(t: (i64, i64)) never { match t { (1, x) => stop(), (a, b) => stop() } }",
        "fn f(o: Option<i64>) never { match o { Some(x) => stop(), None => stop() } }",
        "fn f(o: &Option<i64>) never { match o { Some(x) => stop(), None => stop() } }",
        "fn f() never { parse() catch stop() }",
        "fn f() never { parse() catch e => match e { Oops => stop() } }",
        "fn f() never { parse()! }",
        "fn f(o: Option<i64>) Bad!never { if let Some(x) = o { error.Oops } else { stop() } }",
        "fn f(n: i64) Bad!never { match n { 1 => error.Oops, _ => stop() } }",
        "fn f() Bad!never { try parse() }",
        "fn f() never { run(stop) }",
        "fn f() never { run(() => stop()) }",
        "fn f() never { run(() => { return stop() }) }",
        "fn f() never { let g = () => stop()\nrun(g) }",
        "fn f(n: i64) never { run(match n { 1 => stop, _ => stop }) }",
        "fn f() never { id(stop()) }",
        "fn f() never { call(stop) }",
        "fn f() never { call(() => panic(\"a\")) }",
        "fn f() never { let z: never = stop()\nz }",
        "impl S {\nfn a(self: &Self, n: i64) never { stop() }\nfn b(self: &Self) never { self.a(1) }\n}\nfn f(s: &S) never { s.a(1) }\nfn g(s: S) never { s.b() }",
    ] {
        let (src, found) = never_diagnostics(items);
        assert!(found.is_empty(), "{src}\n{found:?}");
    }
}

const NEVER_METHODS: &str = "error LE { NotFound, Bad(path: String), Code(n: i64) }
enum En { A, B(n: i64) }
struct R { k: i64 }
trait T { fn halt(self: &Self) never { stop() } }
impl T for S { }
type Alias = S
impl S {
fn new() Self = S { k: 1 }
fn fail(self: &Self) never { stop() }
fn quit() never { stop() }
fn g(a: never) never { a }
fn calls(g: fn() never) never { g() }
fn m(self: &Self, x: never) never { x }
}
impl R { fn stat() LE!i64 { 1 } }
impl En {
fn quit() never { stop() }
fn fail(self: &Self) never { stop() }
fn again(self: &Self) never { self.fail() }
}
impl LE { fn fail(self: &Self) never { stop() } }
fn any() !i64 = 1
fn boom(n: i64) never { stop() }
";

#[test]
fn never_accepts_declared_results() {
    for items in [
        "fn f(p: String) LE!never { return LE.Bad(path: p) }",
        "fn f(p: String) LE!never = LE.Bad(path: p)",
        "fn f(p: String, c: bool) LE!never { if c { LE.Bad(path: p) } else { LE.NotFound } }",
        "fn f(o: Option<i64>) LE!never { if let Some(x) = o { LE.Code(x) } else { LE.NotFound } }",
        "fn f(e: En) never { e.fail() }",
        "fn f(e: &En) never { e.fail() }",
        "fn f(e: LE) never { e.fail() }",
        "fn f() never { En.quit() }",
        "fn f() never { S.new().fail() }",
        "fn f() never { let s = S.new()\ns.fail() }",
        "fn f(c: bool) never { let s = if c { S.new() } else { S.new() }\ns.fail() }",
        "fn f() never { let s = loop { break S.new() }\ns.fail() }",
        "fn f(o: &Option<En>) never { if let Some(e) = o { e.fail() } else { stop() } }",
        "fn f(s: S) never { s.halt() }",
        "fn f(s: &S) never { s.halt() }",
        "fn f() never { Alias.quit() }",
        "fn f() never { Alias.new().fail() }",
        "fn f() never { 1 |> boom() }",
        "fn f() never { S.new() |> S.fail() }",
        "fn f(s: &str) never { match s.parse<i64>() { ok(v) => stop(), error e => stop() } }",
        "fn f() never { match R.stat() { ok(v) => stop(), error e => stop() } }",
        "fn f() !never { match any() { ok(_) => stop(), error e => e } }",
        "fn f() !never { match R.stat() { ok(_) => stop(), error e => return e } }",
        "fn f() !never { R.stat() catch e => return e\nstop() }",
        "fn f() LE!never { let n = try R.stat()\nstop() }",
        "fn f() never { R.stat() catch e => e.fail()\nstop() }",
        "fn f() never { let g = () => { return stop() }\nrun(g) }",
        "fn f(c: bool) never { let g = () => { if c { return stop() }\npanic(\"a\") }\nrun(g) }",
        "fn f(p: String) LE!never { return LE.Bad(path: p).clone() }",
        "fn f() never { S.new().clone().fail() }",
    ] {
        let (src, found) = never_diagnostics(&format!("{NEVER_METHODS}{items}"));
        assert!(found.is_empty(), "{src}\n{found:?}");
    }
}

#[test]
fn never_refuses_unproven_calls_and_exits() {
    for items in [
        // `break` in a loop header leaves the loop around it.
        "fn f() never { loop { while { break\ntrue } { } } }",
        "fn f() never { loop { for x in { break\n0..3 } { } } }",
        "fn f(o: Option<i64>) never { loop { while let Some(x) = { break\no } { } } }",
        "fn f() never { S.g(1) }",
        "fn f() never { S.g(for x in 0..0 { }) }",
        "fn f() never { S.calls(() => { for x in 0..0 { } }) }",
        "fn f(s: S) never { s.m(1) }",
        "fn f(s: &S) never { s.m(1) }",
        "fn f(s: S) never { S.m(s, 1) }",
        "fn f() never { S.g() }",
        "fn f() never { 1 |> S.g() }",
        "fn f() never { 1 |> take() }",
        "fn f() never { assert(true, stop()) }",
        "fn f() never { S.new() }",
        "fn f() never { R.stat()! }",
        "fn f() never { R.stat() catch stop() }",
        // The handler gives a `never` or diverges (spec §8.4).
        "fn g() LE!never { return LE.NotFound }\nfn f() { g() catch e => print(e) }",
        "fn f() LE!never { R.stat() }",
        "fn f() never { let g = () => { return 1 }\ng() }",
        "fn f() never { let g = () => { return }\nrun(g) }",
        "fn f() never { let g = () => { return LE.NotFound }\nrun(g) }",
        "fn f() never { var s = S.new()\ns = R { k: 1 }\ns.fail() }",
        "fn f(s: &str) never { match s.parse<i64>() { ok(1) => stop(), error e => stop() } }",
        "fn f(s: &str) never { match s.parse<i64>() { ok(v) => stop() } }",
    ] {
        let (src, found) = never_diagnostics(&format!("{NEVER_METHODS}{items}"));
        assert!(found.iter().any(|d| d.code == "E0401"), "{src}\n{found:?}");
    }
}

#[test]
fn a_lambda_that_returns_has_the_type_of_its_operands() {
    for body in [
        "let s: &str = if c { g() } else { 5 }",
        "let n: i64 = if c { g() } else { S { k: 1 } }",
        "let s: &str = loop { if c { break g() }\nbreak 5 }",
        "let v = if c { g() } else { 5 }\nlet s: &str = v",
        "text(g() + 5)",
        "text(g())",
    ] {
        let (src, found) = never_diagnostics(&format!(
            "fn text(s: &str) {{ }}\nfn f(c: bool) {{\nlet g = () => {{ return 1 }}\n{body}\n}}"
        ));
        assert_eq!(
            found.iter().map(|d| d.code).collect::<Vec<_>>(),
            ["E0401"],
            "{src}"
        );
    }
    for body in [
        "let g = () => { return 1 }\nlet n: i64 = g()",
        "let g = (x: u8) => { if c { return 1 }\nreturn x }\nlet n: u8 = g(2)",
        "let g = () => { return \"a\" }\ntext(g())",
    ] {
        let (src, found) = never_diagnostics(&format!(
            "fn text(s: &str) {{ }}\nfn f(c: bool) {{\n{body}\n}}"
        ));
        assert!(found.is_empty(), "{src}\n{found:?}");
    }
}

const NEVER_GENERICS: &str = "struct B<T> { v: T }
impl<T> B<T> {
fn die(self: &Self) never = panic(\"b\")
fn me(self: &Self) Self = todo()
fn mk(v: T) B<T> = B { v: v }
fn with(self, v: T) Self = B { v: v }
fn get(self) T { self.v }
}
enum G<T> { A(v: T), C }
impl<T> G<T> {
fn die(self: &Self) never = panic(\"g\")
fn mk(v: T) Self = G.A(v)
}
struct W<T> { b: B<T> }
type Al<X> = B<X>
struct R { n: i64 }
impl R { fn die(self: &Self) i64 = 1 }
struct T { n: i64 }
impl T { fn die(self: &Self) never = panic(\"t\") }
trait Tr<T> {
fn same(self: &Self, x: T) T { x }
fn boxed(self: &Self) B<T> = todo()
fn halt(self: &Self, x: T) never { panic(\"h\") }
}
impl Tr<R> for R { }
fn fail<U>() U { panic(\"x\") }
fn check<U>(a: &List<i64>) U { panic(\"x\") }
trait Src<X> { fn get(self: &Self) X }
fn pull<U, V: Src<U>>(s: V) U { panic(\"x\") }
fn pull_or<U, V: Src<U>>(g: fn() U, s: V) U { panic(\"x\") }
impl Src<i64> for R { fn get(self: &Self) i64 = 1 }
fn same<U>(x: U) U = x
fn call<U>(g: fn() U) U { g() }
fn first<U>(t: (U, i64)) U { t.0 }
fn pick<U>(f: fn() U, t: (U, i64)) U { t.0 }
fn stop() never { panic(\"s\") }
fn run(g: fn() never) never { g() }
fn fallible() !i64 = 1
fn text(s: &str) { }
fn two<U>(a: U, b: U) { }
";

fn never_generics(items: &str) -> Vec<&'static str> {
    codes(&format!("{NEVER_GENERICS}{items}\n"))
}

#[test]
fn never_methods_are_found_without_the_type_arguments() {
    for body in [
        "B { v: 1 }.die()",
        "let b = B { v: 1 }\nb.die()",
        "let b = B { v: 1 }\nb.me().die()",
        "let b = B { v: 1 }\nlet r = &b\nr.die()",
        "B.mk(1).die()",
        "B.mk(1).with(2).with(3).die()",
        "Al { v: 1 }.die()",
        "let w = W { b: B { v: 1 } }\nw.b.die()",
        "G.mk(1).die()",
        "R { n: 1 }.halt(R { n: 2 })",
        "same(stop())",
        "call(stop)",
    ] {
        let found = never_generics(&format!("fn f() never {{ {body} }}"));
        assert!(found.is_empty(), "{body}\n{found:?}");
    }
}

#[test]
fn a_type_parameter_that_is_not_filled_in_proves_nothing() {
    for item in [
        "fn f(b: B<i64>) never { b.get() }",
        "fn f(b: B<i64>) never { B.get(b) }",
        "fn f(b: B<i64>) never { b |> B.get() }",
        "fn f(b: B<fn() i64>) fn() never { b.get() }",
        "fn f() never { B { v: 1 }.get() }",
        "fn f() never { let v = first((1, 2))\nv }",
        "fn f() never { (1, 2) |> first() }",
        "fn f() never { let v = pick(stop, (1, 2))\nv }",
        "fn f() never { fail() }",
        "fn f() never { let v: never = fail()\npanic(\"a\") }",
        "fn f(a: &List<i64>) never { check(a) }",
        "fn f() never { pull(R { n: 1 }) }",
        "fn f() never { pull_or(stop, R { n: 1 }) }",
        // A struct named like the trait's parameter is not that parameter.
        "fn f(r: R) never { r.same(R { n: 1 }).die() }",
        "fn f(r: R) never { r.boxed().v.die() }",
        "trait Go<T> { fn go(self: &Self, x: T) never { x.die() } }",
    ] {
        assert_eq!(never_generics(item), ["E0401"], "{item}");
    }
}

#[test]
fn a_lambda_that_returns_proves_never_only_by_its_operands() {
    for body in [
        "g()",
        "let x = g()\nx",
        "run(g)",
        "loop { break g() }",
        "let xs = [g]\nxs[0]()",
        "match Some(g) { Some(h) => h(), None => stop() }",
        "if let Some(h) = Some(g) { run(h) } else { stop() }",
        "let b = B { v: g }\nb.v()",
    ] {
        for operand in ["1", "(1, 2)", "error.Bad", "0..1"] {
            let item = format!("fn f() never {{ let g = () => {{ return {operand} }}\n{body} }}");
            assert!(never_generics(&item).contains(&"E0401"), "{item}");
        }
    }
}

#[test]
fn a_lambda_with_several_returns_joins_them() {
    for body in [
        "let g = () => { if c { return 1 }\nreturn fallible() }\nlet n: i64 = g() catch e => 0",
        "let g = () => { if c { return fallible() }\nreturn 1 }\nlet n: i64 = g() catch e => 0",
        "let g = () => { return 1 }\nlet k = () => { return 2 }\nlet xs = [g, k]\ntwo(g, k)",
        "let g = () => { if c { return B.mk(1) }\nreturn B { v: 2 } }\nlet b: B<i64> = g()",
        "let g = () => { if c { return B { v: 2 } }\nreturn B.mk(1) }\nlet b: B<i64> = g()",
        "let g = () => { return Al { v: 2 } }\nlet b: B<i64> = g()",
    ] {
        let found = never_generics(&format!("fn f(c: bool) {{ {body} }}"));
        assert!(found.is_empty(), "{body}\n{found:?}");
    }
    for body in [
        "let g = () => { return 1 }\nlet n: u8 = g()",
        "let g = () => { return comptime { 1 } }\nlet s: &str = if c { g() } else { 5 }",
    ] {
        let found = never_generics(&format!("fn f(c: bool) {{ {body} }}"));
        assert_eq!(found, ["E0401"], "{body}");
    }
}

#[test]
fn the_returns_of_a_lambda_have_one_type() {
    let check = |lambda: &str| {
        let src = format!(
            "fn call<X>(f: fn() X) X {{ f() }}
fn fallible() !i64 = 1
fn f(c: bool, u: u8, s: String) {{ {lambda} }}\n"
        );
        (check_source(&src).diagnostics, src)
    };
    for (one, other) in [
        ("1", "fallible()"),
        ("1", "u"),
        ("Some(1)", "Some(u)"),
        ("[1]", "[u]"),
        ("1", "panic(\"a\")"),
        ("1", "(1, 2)"),
        ("\"a\"", "(1, 2)"),
    ] {
        for (a, b) in [(one, other), (other, one)] {
            for lambda in [
                format!("let g = () => {{ if c {{ return {a} }}\nreturn {b} }}"),
                format!("let g = () => {{ if c {{ return {a} }}\n{b} }}"),
            ] {
                let (found, src) = check(&lambda);
                assert!(found.is_empty(), "{src}\n{found:?}");
            }
        }
    }
    for lambda in [
        "let g = () => { if c { return 1 }\nreturn \"a\" }",
        "let g = () => { if c { return 1 }\n\"a\" }",
        "let g = () => { if c { return (1, 2) }\nif u == 1 { return 1 }\nreturn \"a\" }",
        "let n: i64 = 1 + call(() => { if c { return 1 }\nreturn \"a\" })",
        "let g: fn() i64 = () => { if c { return 1 }\nreturn \"a\" }",
    ] {
        let (found, src) = check(lambda);
        assert_eq!(found.len(), 1, "{src}\n{found:?}");
        assert_eq!(found[0].code, "E0401");
        assert_eq!(&src[found[0].span.clone()], "\"a\"");
        assert!(
            found[0].message.ends_with("expected i64, found &str"),
            "{found:?}"
        );
    }
    let (found, src) = check("[1].forEach(n => { if c { return }\nn })");
    assert!(found.is_empty(), "{src}\n{found:?}");
    // No conversion that the lambda would not have with an expected type.
    for (one, other) in [("1", ""), ("1", "Some(1)"), ("\"a\"", "\"b\".toString()")] {
        for (a, b) in [(one, other), (other, one)] {
            let (found, src) = check(&format!(
                "let g = () => {{ if c {{ return {a} }}\nreturn {b} }}"
            ));
            assert_eq!(found.len(), 1, "{src}\n{found:?}");
            assert_eq!(found[0].code, "E0401");
        }
    }
}

#[test]
fn a_call_with_a_list_argument_is_compared_by_its_type() {
    let check = |item: &str| {
        let src = format!(
            "error LE {{ Bad }}
enum K {{ A }}
enum W<T> {{ V(h: T) }}
fn stop() never = panic(\"a\")
fn one() i64 = 1
fn len(xs: &List<i64>) i64 = 1
fn text(xs: List<i64>) String = \"a\".toString()
fn real(xs: &List<i64>) Option<fn() i64> = Some(one)
{item}\n"
        );
        (codes(&src), src)
    };
    for (one, other) in [
        ("Some(1)", "len(&[1])"),
        ("K.A", "text([1])"),
        ("[Some(1)]", "[text([1])]"),
    ] {
        for (a, b) in [(one, other), (other, one)] {
            for last in [format!("return {b}"), b.to_string()] {
                let (found, src) = check(&format!(
                    "fn f(c: bool) {{ let g = () => {{ if c {{ return {a} }}\n{last} }} }}"
                ));
                assert_eq!(found, ["E0401"], "{src}");
            }
        }
    }
    for body in [
        "let o: LE!Option<u8> = q.look() catch len(&[1])",
        "let o: Option<i64> = if c { q.look() } else { len(&[1]) }",
        "let o: K = if c { q.look() } else { text([1]) }",
        "let o: Option<u8> = q.look() catch Some(text([1]))",
        "let o: Option<List<u8>> = q.look() catch Some([\"a\"])",
        "let o: Option<List<u8>> = q.look() catch Some([300])",
        "let o: W<List<u8>> = q.look() catch W.V([\"a\"])",
    ] {
        let (found, src) = check(&format!("fn f<T>(c: bool, q: T) {{ {body} }}"));
        assert_eq!(found, ["E0401"], "{src}");
    }
    for body in [
        "let o: W<List<u8>> = q.look() catch W.V([1])",
        "let o: Option<Option<List<u8>>> = q.look() catch Some(Some([1]))",
        "let o: LE!Option<List<Option<u8>>> = q.look() catch Some([Some(1), None])",
        "let o: Option<u8> = q.look() catch r.make([1])",
        "let g = () => { if c { return Some([u]) }\nSome([1]) }",
    ] {
        let (found, src) = check(&format!("fn f<T>(c: bool, u: u8, q: T, r: T) {{ {body} }}"));
        assert!(found.is_empty(), "{src}\n{found:?}");
    }
    // `h` may be `one`, and the type of `u.look()` is not known.
    for (a, b) in [
        ("Some(stop)", "real(&[1])"),
        ("Some(stop)", "return real(&[1])"),
        ("real(&[1])", "Some(stop)"),
        ("u.look()", "Some(stop)"),
    ] {
        let (found, src) = check(&format!(
            "fn f(c: bool, u: &K) never {{
let g = () => {{ if c {{ return {a} }}\n{b} }}
match g() {{ Some(h) => h(), None => panic(\"a\") }} }}"
        ));
        assert_eq!(found, ["E0401"], "{src}");
    }
}

#[test]
fn a_lambda_may_return_several_types_for_a_trait_object() {
    let (a, b) = ("A { n: 1 }", "B { m: 1 }");
    for body in [
        format!("{{ if c {{ return {a} }}\nreturn {b} }}"),
        format!("{{ if c {{ return {a} }}\n{b} }}"),
        format!("{{ if c {{ {a} }} else {{ return {b} }} }}"),
        format!("{{ match c {{ true => return {a}, false => return {b} }} }}"),
    ] {
        for place in [
            "run(c => BODY)",
            "let h = Holder { f: c => BODY }",
            "let g: fn(bool) dyn Show = c => BODY",
        ] {
            let place = place.replace("BODY", &body);
            let src = format!(
                "trait Show {{ fn show(self: &Self) i64 }}
struct A {{ n: i64 }}
struct B {{ m: i64 }}
impl Show for A {{ fn show(self: &Self) i64 = 1 }}
impl Show for B {{ fn show(self: &Self) i64 = 2 }}
struct Holder {{ f: fn(bool) dyn Show }}
fn run(f: fn(bool) dyn Show) {{ }}
fn runo(f: fn(bool) Option<dyn Show>) {{ }}
fn f() {{ {place} }}
fn g() {{ runo(c => {{ if c {{ return Some({a}) }}\nSome({b}) }}) }}\n"
            );
            let found = codes(&src);
            assert!(found.is_empty(), "{src}\n{found:?}");
        }
    }
}

#[test]
fn a_generic_call_without_a_source_fits_a_normal_type() {
    for item in [
        "fn f() i64 { fail() }",
        "fn f(c: bool) i64 { let n: i64 = fail()\nif c { fail() } else { n } }",
        "fn f(a: &List<i64>) i64 { check(a) }",
    ] {
        let found = never_generics(item);
        assert!(found.is_empty(), "{item}\n{found:?}");
    }
}

const UNTYPED_BRANCHES: &str = "struct S { n: i64 }
fn take(n: i64) { }
";

/// Values with a branch without a type beside one that is `other`.
fn untyped_branches(other: &str) -> Vec<String> {
    [
        "if c { (1, 2) } else { OTHER }",
        "if c { OTHER } else { (1, 2) }",
        "if c { (1, 2) } else { if d { (1, 2) } else { OTHER } }",
        "{ let x = 1\nif c { (1, 2) } else { OTHER } }",
        "(if c { (1, 2) } else { OTHER })",
        "match c { true => (1, 2), false => OTHER }",
        "match o { Some(_) => (1, 2), None => OTHER }",
        "loop { if c { break (1, 2) }\nbreak OTHER }",
        "q.look() catch OTHER",
        "q.look() catch e => OTHER",
        "p.unwrapOr(OTHER)",
    ]
    .iter()
    .map(|value| value.replace("OTHER", other))
    .collect()
}

#[test]
fn a_branch_without_a_type_does_not_hide_a_wrong_one() {
    let check = |value: &str, place: &str| {
        let place = place.replace("VALUE", value);
        let src = format!(
            "{UNTYPED_BRANCHES}fn f<T>(c: bool, d: bool, o: Option<i64>, p: Option<T>, q: T) i64 {{ {place} }}\n"
        );
        (codes(&src), src)
    };
    for place in [
        "let n: i64 = VALUE\nn",
        "var n: i64 = 1\nn = VALUE\nn",
        "return VALUE",
        "VALUE",
        "take(VALUE)\n1",
        "let s = S { n: VALUE }\n1",
        "let xs: List<i64> = [VALUE]\n1",
        "let g: fn(T, Option<T>) i64 = (q, p) => VALUE\n1",
    ] {
        for value in untyped_branches("\"a\"") {
            let (found, src) = check(&value, place);
            assert_eq!(found, ["E0401"], "{src}");
        }
        for value in untyped_branches("5") {
            let (found, src) = check(&value, place);
            assert!(found.is_empty(), "{src}\n{found:?}");
        }
    }
    for value in ["q.look() catch [\"a\"]", "p.unwrapOr([300])"] {
        let (found, src) = check(value, "let xs: List<u8> = VALUE\n1");
        assert_eq!(found, ["E0401"], "{src}");
    }
    let place = "let g = () => { return (1, 2) }\nlet v: bool = VALUE\n1";
    let (found, src) = check("if c { g() } else { 5 }", place);
    assert_eq!(found, ["E0401"], "{src}");
}

#[test]
fn branches_beside_an_untyped_one_take_the_expected_type() {
    for body in [
        "let n: u8 = if c { q.look() } else { 200 }",
        "let o: Option<u8> = if c { q.look() } else { Some(1) }",
        "let o: Option<u8> = if c { q.look() } else { None }",
        "let o: Option<u8> = loop { if c { break q.look() }\nbreak Some(1) }",
        "let o: Option<u8> = q.look() catch Some(1)",
        "let xs: List<u8> = q.look() catch [1]",
        "let xs: List<List<u8>> = p.unwrapOr([[1], []])",
        "let o: LE!Option<u8> = q.look() catch Some(1)",
        "let o: LE!Option<u8> = if c { q.look() catch Some(1) } else { None }",
        "let xs: LE!List<u8> = q.look() catch [1]",
        "let xs: List<Option<u8>> = loop { if c { break q.look() }\nbreak [Some(1), None] }",
        "let o: Option<List<u8>> = q.look() catch Some([1])",
        "let n: i64 = if c { q.look() } else { return }",
        "let n: i64 = q.look() catch panic(\"a\")",
        "if c { q.look() } else { 1 }\nprint(\"a\")",
        // A method named like the std one.
        "let n: u8 = b.unwrapOr(\"a\")",
    ] {
        let src = format!(
            "{UNTYPED_BRANCHES}error LE {{ Bad }}
trait Src {{ fn unwrapOr(self: &Self, s: &str) u8 }}
fn f<T, B: Src>(c: bool, p: Option<T>, q: T, b: B) {{ {body} }}\n"
        );
        let found = codes(&src);
        assert!(found.is_empty(), "{src}\n{found:?}");
    }
}
