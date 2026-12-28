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

/// The codes for a function with return type `ty` that returns `value`, with
/// an `i64` local `n` in scope.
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
    ] {
        assert_eq!(
            returns_local(aliases, ty, value),
            ["E0706", "E0707"],
            "{aliases}: {ty}"
        );
    }
    assert_eq!(
        returns_local("type R = []i64", "R", "&n"),
        returns_local("", "[]i64", "&n")
    );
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
    assert_eq!(codes(&program(nest("&i64"))), ["E0706", "E0312"]);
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

/// `aliases` with `body`, and `body` with the types written out, give `want`.
fn both(aliases: &str, body: &str, written: &str, want: &[&str]) {
    assert_eq!(codes(&format!("{aliases}{body}")), want, "{aliases}{body}");
    assert_eq!(codes(written), want, "{written}");
}

#[test]
fn a_reference_to_an_alias_of_a_reference() {
    for (aliases, ty) in [("type S = &i64\n", "&S"), ("type R<T> = &T\n", "&R<&i64>")] {
        both(
            aliases,
            &format!(
                "fn run(f: fn({ty})) escaping fn() {{\n    return () => {{ let g = f }}\n}}\n"
            ),
            "fn run(f: fn(& &i64)) escaping fn() {\n    return () => { let g = f }\n}\n",
            &["E0705"],
        );
        both(
            aliases,
            &format!("fn f(p: ({ty}, i64)) i64 {{\n    let (a, n) = p\n    n\n}}\n"),
            "fn f(p: (& &i64, i64)) i64 {\n    let (a, n) = p\n    n\n}\n",
            &NONE,
        );
    }
}

#[test]
fn aliases_that_repeat_their_argument() {
    let user = "struct U { name: String }\n";
    let pair = "type Q<T> = (T, T, T, T)\n";
    let main = "fn main() {\n    var u = U { name: \"a\".toString() }\n    f((&u, 1))\n}\n";
    let q = "Q<Q<Q<Q<Q<i64>>>>>";
    let program = format!("{user}{pair}fn f(p: (&mut U, {q})) {{}}\n{main}");
    assert_eq!(codes(&program), ["E0401"]);

    let eight = "type K<T> = (T, T, T, T, T, T, T, T)\n";
    let run = |ty: &str| {
        codes(&format!(
            "{eight}fn run(f: fn({ty})) escaping fn() {{\n    return () => {{ let g = f }}\n}}\n"
        ))
    };
    assert_eq!(run("K<K<K<&i64>>>"), ["E0705"]);
    assert_eq!(run("K<K<K<i64>>>"), ["E0705"]);
    // One more level is past the limit, which has its own diagnostic.
    assert!(run("K<K<K<K<&i64>>>>").contains(&"E0312"));
}

#[test]
fn long_chains_of_generic_aliases() {
    let chain = |n: usize, end: &str| {
        let mut out: String = (0..n)
            .map(|i| format!("type A{i}<T> = A{}<T>\n", i + 1))
            .collect();
        out += &format!("type A{n}<T> = {end}\n");
        out
    };
    let short = chain(40, "&mut T");
    assert_eq!(
        codes(&format!(
            "{short}fn f(x: A0<i64>) {{}}\nfn main() {{\n    let n = 5\n    f(&mut n)\n}}\n"
        )),
        ["E0301"]
    );
    let short = chain(40, "&T");
    assert_eq!(
        codes(&format!("{short}fn f(x: A0<String>) String = x\n")),
        ["E0702"]
    );
    let short = chain(40, "(T, i64)");
    assert_eq!(
        codes(&format!(
            "{short}fn f(p: A0<&i64>) i64 {{\n    let (a, n) = p\n    n\n}}\n"
        )),
        NONE
    );
    let long = chain(200, "&T");
    assert_eq!(
        codes(&format!("{long}fn f(x: A0<String>) {{}}\n")),
        ["E0312"]
    );
}

#[test]
fn options_holding_a_reference_through_an_alias() {
    let items = "struct U { name: String }
fn own(s: String) { print(s) }
";
    for (aliases, ty) in [
        ("type R = Option<&U>\n", "R"),
        ("type S = &U\n", "Option<S>"),
        ("type R<T> = Option<&T>\n", "R<U>"),
    ] {
        for body in [
            "fn f(p: TY) { match p { Some(r) => own(r.name), None => {}, } }\n",
            "fn f(p: TY) { if let Some(r) = p { own(r.name) } }\n",
            "fn f(p: TY) {\n    let u = p!\n    own(u.name)\n}\n",
            "fn f(p: TY) {\n    let u = p.unwrap()\n    own(u.name)\n}\n",
            "fn get(p: TY) TY = p\nfn f(p: TY) { match get(p) { Some(r) => own(r.name), None => {}, } }\n",
        ] {
            both(
                &format!("{items}{aliases}"),
                &body.replace("TY", ty),
                &format!("{items}{}", body.replace("TY", "Option<&U>")),
                &["E0702"],
            );
            let valid = body.replace(".name)", ".name.clone())");
            both(
                &format!("{items}{aliases}"),
                &valid.replace("TY", ty),
                &format!("{items}{}", valid.replace("TY", "Option<&U>")),
                &NONE,
            );
        }
        let bump = "impl U {
    fn bump(self: &mut Self) {}
    fn show(self: &Self) {}
}
fn f(p: TY) { match p { Some(r) => r.bump(), None => {}, } }
";
        both(
            &format!("{items}{aliases}"),
            &bump.replace("TY", ty),
            &format!("{items}{}", bump.replace("TY", "Option<&U>")),
            &["E0301"],
        );
        let show = bump.replace("r.bump()", "r.show()");
        both(
            &format!("{items}{aliases}"),
            &show.replace("TY", ty),
            &format!("{items}{}", show.replace("TY", "Option<&U>")),
            &NONE,
        );
    }
}

#[test]
fn receivers_written_as_an_alias() {
    let program = |alias: &str, body: &str| {
        format!(
            "struct U {{ name: String }}
fn own(s: String) {{ print(s) }}
type R = {alias}
impl U {{
    fn show(self: R) {{ {body} }}
}}
"
        )
    };
    assert_eq!(codes(&program("&U", "own(self.name)")), ["E0702"]);
    assert_eq!(codes(&program("&mut U", "own(self.name)")), ["E0702"]);
    assert_eq!(codes(&program("&U", "own(self.name.clone())")), NONE);
    assert_eq!(
        codes(&program("&mut U", "self.name = \"a\".toString()")),
        NONE
    );
    let bump = |ty: &str| {
        codes(&format!(
            "struct U {{ name: String }}
type R = &U
impl U {{
    fn bump(self: &mut Self) {{}}
    fn show(self: {ty}) {{ self.bump() }}
}}
"
        ))
    };
    assert_eq!(bump("R"), ["E0301"]);
    assert_eq!(bump("&U"), ["E0301"]);
}

#[test]
fn aliases_of_an_escaping_function_type() {
    let aliases = "type S = &i64\ntype G = escaping fn() S\n";
    let body = "fn make() G {\n    let n = 5\n    return () => &n\n}\n";
    let written = "fn make() escaping fn() &i64 {\n    let n = 5\n    return () => &n\n}\n";
    assert_eq!(codes(&format!("{aliases}{body}")), codes(written));
    assert_ne!(codes(written), NONE);
    let valid = "fn make(x: S) G {\n    return () => todo()\n}\n";
    assert_eq!(codes(&format!("{aliases}{valid}")), NONE);
}

#[test]
fn an_alias_named_many_times() {
    let many = vec!["A"; 2000].join(", ");
    let program = format!("type A = &i64\ntype T = ({many})\nfn f(x: T) {{}}\n");
    assert_eq!(codes(&program), NONE);
}

/// `n` `open`s around `inner`, each closed by `close`.
fn nested(n: usize, open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(n), close.repeat(n))
}

#[test]
fn nested_alias_targets_end() {
    for (open, close) in [("Option<", ">"), ("(", ", i64)")] {
        let mut src: String = (0..50)
            .map(|i| {
                let next = format!("A{}", i + 1);
                format!("type A{i} = {}\n", nested(120, open, &next, close))
            })
            .collect();
        src += "type A50 = &i64\nfn f(x: A0) {}\n";
        assert!(codes(&src).contains(&"E0312"), "{open}");
    }
}

#[test]
fn levels_are_counted_in_types() {
    let options = |inner: &str| nested(70, "Option<", inner, ">");
    both(
        "type R = &i64\n",
        &format!("fn f(x: {}) {{}}\n", options("R")),
        &format!("fn f(x: {}) {{}}\n", options("&i64")),
        &NONE,
    );
}

#[test]
fn expansions_with_small_results_end() {
    let program = |n: usize| {
        let mut src = String::from("type D0<T> = T\n");
        for i in 1..=n {
            src += &format!("type D{i}<T> = D{0}<D{0}<T>>\n", i - 1);
        }
        src + &format!("fn f(x: D{n}<&i64>) i64 = 1\n")
    };
    assert_eq!(codes(&program(8)), NONE);
    assert_eq!(codes(&program(20)), ["E0312"]);
}

#[test]
fn the_nesting_limit_does_not_depend_on_order() {
    // `A{i}` nests one alias more than `A{i + 1}`.
    let chain: String = (0..150)
        .map(|i| format!("type A{i} = (A{}, i64)\n", i + 1))
        .chain(["type A150 = &i64\n".to_string()])
        .collect();
    let deep = "fn deep(x: A0) {}\n";
    for start in [20, 30, 60, 100] {
        let shallow = format!("fn shallow(x: A{start}) {{}}\n");
        assert_eq!(
            codes(&format!("{chain}{shallow}{deep}")),
            codes(&format!("{chain}{deep}{shallow}")),
            "A{start}"
        );
    }
}

#[test]
fn a_type_parameter_does_not_name_what_an_alias_names() {
    for target in ["&T", "&(T, i64)", "Option<&T>"] {
        let program = |g: &str| {
            format!(
                "struct T {{ n: i64 }}\ntype P = {target}\n\
                 fn f<{g}>(y: {g}, p: P) P {{\n    let z: P = p\n    z\n}}\n"
            )
        };
        assert_eq!(codes(&program("T")), codes(&program("U")), "{target}");
    }
    assert_eq!(
        codes(
            "struct T { n: i64 }\ntype P = &T\n\
             fn f<T>(y: T) i64 {\n    let t = T { n: 1 }\n    let z: P = &t\n    z.n\n}\n"
        ),
        NONE
    );
}

#[test]
fn a_struct_named_string_does_not_change_an_imported_alias() {
    let m = "pub type R = &String\n";
    let main = "import app.m\nstruct String { n: i64 }\n\
                fn f(x: m.R) {}\nfn main() {\n    let s = \"a\".toString()\n    f(&s)\n}\n";
    let sources = [("m", m), ("main", main)].map(|(name, src)| ModuleSource {
        path: format!("{name}.mob"),
        package: "app".into(),
        name: name.to_string(),
        src: src.to_string(),
    });
    let codes: Vec<_> = check_package(&sources)
        .iter()
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
        .collect();
    assert_eq!(codes, NONE);
}
