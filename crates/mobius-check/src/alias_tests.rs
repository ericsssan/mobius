//! Borrow checks on types written through `type` aliases: each reports what
//! it reports for the type written out.

use crate::{ModuleSource, check_package, check_source};

fn codes(src: &str) -> Vec<&'static str> {
    check_source(src)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

const NONE: [&str; 0] = [];

/// A function returning a borrow of its own local, through `ty`.
fn returns_local(aliases: &str, ty: &str, value: &str) -> Vec<&'static str> {
    codes(&format!(
        "{aliases}\nfn make() {ty} {{\n    let n = 5\n    return {value}\n}}\n"
    ))
}

#[test]
fn return_type_through_aliases() {
    for (aliases, ty, value) in [
        ("type S = &i64", "S", "&n"),
        ("type A = B\ntype B = C\ntype C = &i64", "A", "&n"),
        ("type C = &i64\ntype B = C\ntype A = B", "A", "&n"),
        ("type R<T> = &T", "R<i64>", "&n"),
        ("type A<T> = B<T>\ntype B<U> = U", "A<&i64>", "&n"),
        ("type R = Option<&i64>", "R", "Some(&n)"),
        ("type S = &i64", "Option<S>", "Some(&n)"),
        ("type R<T> = Option<T>\ntype S = &i64", "R<S>", "Some(&n)"),
        ("type R = (&i64, i64)", "R", "(&n, 1)"),
        ("type S = &i64", "(S, i64)", "(&n, 1)"),
        ("type S = &i64", "!S", "&n"),
        ("type R = []i64", "R", "&n"),
    ] {
        assert_eq!(
            returns_local(aliases, ty, value),
            ["E0706", "E0707"],
            "{aliases}: {ty}"
        );
    }
}

#[test]
fn str_through_aliases() {
    assert_eq!(
        codes("type R = str\nfn make() &R {\n    let n = \"a\".toString()\n    return &n\n}\n"),
        ["E0706", "E0707"]
    );
}

#[test]
fn cyclic_aliases_end() {
    assert_eq!(codes("type A = B\ntype B = A\nfn f(x: A) A = x\n"), NONE);
    assert_eq!(codes("type C<T> = C<T>\nfn f(x: C<i64>) i64 = 1\n"), NONE);
    assert_eq!(
        codes("type A = &B\ntype B = A\nfn f() A = todo()\n"),
        ["E0706"]
    );
    assert_eq!(codes("type A = (A, &i64)\nfn f() A = todo()\n"), ["E0706"]);
}

#[test]
fn large_expansions_end() {
    let nest = |inner: &str| format!("{}{inner}{}", "D<".repeat(40), ">".repeat(40));
    let program = |ty: String| format!("type D<T> = (T, T)\nfn f() {ty} = todo()\n");
    assert_eq!(codes(&program(nest("i64"))), NONE);
    assert_eq!(codes(&program(nest("&i64"))), ["E0706"]);
    // Arguments the alias drops count too.
    let args = |i: usize| vec![format!("A{i}"); 8].join(", ");
    let mut dropped = String::from("type K<A, B, C, D, E, F, G, H> = &i64\n");
    for i in 0..14 {
        dropped += &format!("type A{i} = K<{}>\n", args(i + 1));
    }
    dropped += "type A14 = &i64\nfn f() A0 = todo()\n";
    assert_eq!(codes(&dropped), ["E0706"]);
}

#[test]
fn parameters_through_aliases() {
    let two = "type S = &i64\nfn pick(a: S, b: S) &i64 = a\n";
    let diagnostics = check_source(two).diagnostics;
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.contains("2 borrow-carrying"));
    assert_eq!(
        codes("type S = &i64\nfn f(a: S) S {\n    let n = 5\n    return &n\n}\n"),
        ["E0707"]
    );
    assert_eq!(
        codes("type S = &i64\nfn f(x: S) {}\nfn main() {\n    let n = 5\n    f(n)\n}\n"),
        ["E0712"]
    );
    assert_eq!(
        codes("type S = &mut i64\nfn f(x: S) {}\nfn main() {\n    let n = 5\n    f(&mut n)\n}\n"),
        ["E0301"]
    );
    assert_eq!(
        codes("type S = &String\nfn f(x: S) String = x\n"),
        ["E0702"]
    );
}

#[test]
fn bindings_through_aliases() {
    assert_eq!(
        codes(
            "type S = &i64\nfn f() {\n    var n = 5\n    let r: S = &n\n    n = 6\n    print(r)\n}\n"
        ),
        ["E0709"]
    );
    assert_eq!(
        codes(
            "type S = &i64\nfn f() {\n    var r: S = &1\n    {\n        let n = 5\n        r = &n\n    }\n    print(r)\n}\n"
        ),
        ["E0707"]
    );
    assert_eq!(
        codes("type S = &String\nfn f(x: S) {\n    let y: S = x\n    let z: String = y\n}\n"),
        ["E0702"]
    );
}

#[test]
fn methods_and_function_types_through_aliases() {
    assert_eq!(
        codes(
            "type S = &str
struct P { n: String }
impl P {
    fn get(self: &Self) S = &self.n
}
fn f() {
    var p = P { n: \"a\".toString() }
    let r = p.get()
    p.n = \"b\".toString()
    print(r)
}
"
        ),
        ["E0709"]
    );
    assert_eq!(
        codes("type F = fn() i64\nfn g() F {\n    let n = 5\n    return () => n\n}\n"),
        ["E0706"]
    );
}

#[test]
fn receivers_items_and_lambda_parameters_through_aliases() {
    assert_eq!(
        codes(
            "struct U { a: i64 }
impl U {
    fn bump(self: &mut Self) {}
}
type S = &U
fn f(x: S) { x.bump() }
"
        ),
        ["E0301"]
    );
    assert_eq!(
        codes("type R = &List<i64>\nfn f(xs: R) { xs.push(1) }\n"),
        ["E0301"]
    );
    assert_eq!(
        codes(
            "type R = &List<String>\nfn f(xs: R) {\n    for s in xs.iter() {\n        let y: String = s\n    }\n}\n"
        ),
        ["E0702"]
    );
    assert_eq!(
        codes("type S = &String\nfn f() {\n    let g = (s: S) => { let y: String = s }\n}\n"),
        ["E0702"]
    );
}

#[test]
fn fields_and_payloads_through_aliases() {
    assert_eq!(
        codes("type S = &i64\nstruct P { n: S }\nenum E { A(x: Option<S>) }\n"),
        ["E0703", "E0703"]
    );
}

#[test]
fn aliases_of_another_module() {
    let library =
        "pub type S = &i64\npub type R<T> = &T\npub struct U { pub a: i64 }\npub type H = &U\n";
    let check = |main: &str| {
        let sources: Vec<ModuleSource> = [("m", library), ("main", main)]
            .iter()
            .map(|(name, src)| ModuleSource {
                path: format!("{name}.mob"),
                package: "app".into(),
                name: name.to_string(),
                src: src.to_string(),
            })
            .collect();
        check_package(&sources)
            .iter()
            .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
            .collect::<Vec<_>>()
    };
    for ty in ["m.S", "m.R<i64>", "L"] {
        let main = format!(
            "import app.m\ntype L = m.S\nfn f() {ty} {{\n    let n = 5\n    return &n\n}}\n"
        );
        assert_eq!(check(&main), ["E0706", "E0707"], "{ty}");
    }
    assert_eq!(check("import app.m\nfn f(x: m.H) i64 = x.a\n"), NONE);
    assert_eq!(check("import app.m\nfn f(x: m.H) m.H = x\n"), NONE);
}

#[test]
fn valid_programs_through_aliases() {
    for program in [
        "type S = &i64\nfn id(a: S) S = a\n",
        "type S = &str\nfn name() S = \"a\"\n",
        "type N = i64\nfn n() N = 1\n",
        "type P<T> = i64\nfn p() P<&i64> = 1\n",
        "type R<T> = Option<T>\nfn some() R<i64> = Some(1)\n",
        "type R<T> = &T\nfn id<T>(a: R<T>) R<T> = a\n",
        "type S = &i64\nfn f(x: S) {}\nfn main() {\n    let n = 5\n    f(&n)\n}\n",
        "type S = &i64\nfn f() {\n    var n = 5\n    let r: S = &n\n    print(r)\n    n = 6\n}\n",
        "type S = &String\nfn f(x: S) String = x.clone()\n",
        "struct U { a: i64 }\ntype H = &U\nfn get(u: H) i64 = u.a\nfn main() {\n    let u = U { a: 1 }\n    print(get(&u))\n}\n",
    ] {
        assert_eq!(codes(program), NONE, "{program}");
    }
}
