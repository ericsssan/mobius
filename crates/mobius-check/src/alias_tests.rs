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
    for source in [
        "type A = B\ntype B = A\nfn f(x: A) A = x\n",
        "type C<T> = C<T>\nfn f(x: C<i64>) i64 = 1\n",
        "type Unused = Unused\n",
        "type Loop = List<Loop>\nstruct S { x: Loop }\n",
        "type Rec<T> = List<Rec<(T, T)>>\nfn f(x: Rec<i64>) {}\n",
        "type A<T> = B<A<T>>\ntype B<T> = Option<T>\n",
        "type P<T> = i64\ntype Q = P<Q>\nfn f(x: Q) i64 = x\n",
        "fn f() {\n    type L = List<L>\n}\n",
    ] {
        assert_eq!(codes(source), ["E0314"], "{source}");
    }
    assert_eq!(
        codes("type A = &B\ntype B = A\nfn f() A = todo()\n"),
        ["E0314", "E0706"]
    );
    assert_eq!(
        codes("type A = (A, &i64)\nfn f() A = todo()\n"),
        ["E0314", "E0706"]
    );
}

#[test]
fn large_expansions_end() {
    let nest = |inner: &str| format!("{}{inner}{}", "D<".repeat(40), ">".repeat(40));
    let program = |ty: String| format!("type D<T> = (T, T)\nfn f() {ty} = todo()\n");
    assert_eq!(codes(&program(nest("i64"))), ["E0312"]);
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
    // With the slots of its parts it has more than a tuple may have.
    assert_eq!(codes(&program), ["E0311", "E0401"]);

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
    let many = vec!["A"; 1000].join(", ");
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

// ---- §4.7: a type that names an alias is checked as its target ----

const TARGETS: &str = "enum Colour { Red, Green }
struct Point { x: i64 }
struct Wrap<T> { value: T }
error Boom { Bad }
distinct UserId = u64
type Id<T> = T
type Int = i64
type Chain = Int
type Text = String
type Shade = Colour
type Hue<T> = Colour
type Spot<T> = Point
type Maybe = Option<i64>
type Opt<T> = Option<T>
type Many<T> = List<T>
type Held = Wrap<i64>
type Holder<T> = Wrap<T>
type Fallible<T> = Boom!T
type Small = i64 in 0..10
";

#[track_caller]
fn assert_each(code: &str, sources: &[&str]) {
    for source in sources {
        assert_eq!(codes(&format!("{TARGETS}{source}\n")), [code], "{source}");
    }
}

#[test]
fn aliases_are_checked_in_every_position() {
    assert_each(
        "E0401",
        &[
            "fn f(a: bool) Int = a",
            "fn f(a: bool) Id<i64> = a",
            "fn f(a: bool) Chain = a",
            "fn f(a: bool) Id<Id<Int>> = a",
            "fn f(a: bool) Small = a",
            "fn f() Text = 1",
            "fn f() Shade = true",
            "fn f() Hue<i64> = true",
            "fn f() Spot<i64> = true",
            "fn f() Maybe = true",
            "fn f() Opt<i64> = true",
            "fn f() Many<i64> = true",
            "fn f() Held = true",
            "fn f() Holder<i64> = true",
            "fn f(a: Id<bool>) i64 = a",
            "fn g(a: Id<i64>) {}\nfn f() { g(true) }",
            "fn f() { let x: Int = true }",
            "fn f() { var x: Id<i64> = 1\n    x = true }",
            "struct S { x: Id<i64> }\nfn f() S = S { x: true }",
            "fn f() { let x: List<Id<i64>> = [true] }",
            "fn f() Option<Id<i64>> = Some(true)",
            "fn f() Wrap<Id<i64>> = Wrap { value: true }",
            "fn g(a: bool) {}\nfn f() { let h: fn(Id<i64>) = g }",
            "fn f(p: Spot<i64>) bool = p.x",
            "fn f(w: Holder<i64>) bool = w.value",
            "fn g(x: i64) Id<UserId> = x",
        ],
    );
}

#[test]
fn aliased_values_keep_the_checks_of_their_type() {
    assert_each(
        "E0702",
        &[
            "struct S { x: Text }\nfn f(a: &String) S = S { x: a }",
            "struct S { x: Id<String> }\nfn f(a: &String) S = S { x: a }",
            "fn f(a: &String) Text = a",
            "fn f(a: &String) String { let x: Id<String> = a\n    x }",
            "fn f(a: &String) { var xs: List<Text> = []\n    xs.push(a) }",
        ],
    );
    assert_each(
        "E0301",
        &[
            "fn f(s: Text) { s.push(\"x\") }",
            "fn f(l: Many<i64>) { l.push(1) }",
        ],
    );
    assert_each(
        "E0501",
        &[
            "fn f(c: Shade) i64 = match c { Colour.Red => 1 }",
            "fn f(c: Id<Colour>) i64 = match c { Colour.Red => 1 }",
        ],
    );
    assert_each("E0807", &["fn g() Fallible<i64> = 1\nfn f() { g() }"]);
}

#[test]
fn values_of_the_target_type_are_accepted() {
    for source in [
        "fn f(a: Int) i64 = a",
        "fn f(a: Id<Chain>) Id<Int> = a",
        "fn f() Shade = Colour.Red",
        "fn f() Held = Wrap { value: 1 }\nfn g(h: Held) i64 = h.value",
        "fn f(o: Opt<i64>) i64 = match o { Some(v) => v, None => 0 }",
        "fn g() Fallible<i64> = 1\nfn f() Boom!i64 { let x = try g()\n    x }",
        "fn f<T>(x: Id<T>) Id<T> = x\nfn g() i64 = f(1)",
        "impl Point { fn me(self) Id<Self> = self }",
        "struct Node { kids: Many<Node> }",
    ] {
        assert_eq!(codes(&format!("{TARGETS}{source}\n")), NONE, "{source}");
    }
}

#[test]
fn an_alias_takes_the_arguments_it_declares() {
    assert_each(
        "E0309",
        &[
            "fn f(x: Id<i64, i64>) {}",
            "fn f(x: Id) {}",
            "struct S { x: Id }",
            "fn f(x: List<Id>) {}",
            "type A = Id",
            "fn f(x: Int<i64>) {}",
            "type P = Point\nfn f(x: P<i64>) {}",
        ],
    );
}

#[test]
fn what_an_alias_argument_makes_invalid_is_reported_where_it_is_used() {
    assert_each(
        "E0401",
        &[
            "type R<E> = E!i64\nfn g() R<i64> = 1",
            "type R<E> = E!i64\nfn g() Option<R<i64>> = None",
            "type R<T> = Boom!T\nfn g() R<Boom> = todo()",
        ],
    );
    assert_each(
        "E0801",
        &["error Other { Bad }\ntype R<A, B> = A | B!i64\nfn g() R<Boom, Other> = 1"],
    );
    let grows = "enum E<T> { A(v: E<List<T>>) }\ntype G<T> = E<T>\nfn f(x: G<i64>) {}\n";
    assert!(codes(grows).contains(&"E0311"), "{:?}", codes(grows));
}

#[test]
fn an_alias_before_bang_is_reported_whatever_it_stands_for() {
    assert_each(
        "E0401",
        &[
            "type S = Boom\nfn g() S!i64 = 1",
            "type S = Boom\ntype R = S!i64\nfn g() R = 1",
            "type S<T> = Boom\nfn g() S<i64>!i64 = 1",
        ],
    );
}

#[test]
fn private_members_named_beside_an_alias_are_reported() {
    let types = "struct Hidden {}\n";
    let main = "import app.types
type Id<T> = T
type Int = i64
fn f(x: Option<types.Hidden>) {}
fn g(x: Id<types.Hidden>) {}
fn h(x: List<(Int, types.Hidden)>) {}
";
    let sources = [("types", types), ("main", main)].map(|(name, src)| ModuleSource {
        path: format!("{name}.mob"),
        package: "app".into(),
        name: name.to_string(),
        src: src.to_string(),
    });
    let found: Vec<_> = check_package(&sources)
        .iter()
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
        .collect();
    assert_eq!(found, ["E1505", "E1505", "E1505"]);
}

#[test]
fn imported_aliases_are_checked() {
    let types = "pub type Int = i64\npub type Id<T> = T\npub type Maybe = Option<i64>\n";
    let main = "import app.types
fn f(x: bool) types.Int = x
fn g(x: bool) types.Id<i64> = x
fn h(x: bool) types.Maybe = x
fn i(x: types.Id) {}
";
    let sources = [("types", types), ("main", main)].map(|(name, src)| ModuleSource {
        path: format!("{name}.mob"),
        package: "app".into(),
        name: name.to_string(),
        src: src.to_string(),
    });
    let found: Vec<_> = check_package(&sources)
        .iter()
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
        .collect();
    assert_eq!(found, ["E0401", "E0401", "E0401", "E0309"]);
}

#[test]
fn each_use_of_an_invalid_expansion_is_reported_at_that_use() {
    let source = "type R<E> = E!i64\nfn f() R<i64> = 1\nfn g() R<bool> = 1\n";
    let spans: Vec<_> = check_source(source)
        .diagnostics
        .into_iter()
        .map(|d| &source[d.span])
        .collect();
    assert_eq!(spans, ["R<i64>", "R<bool>"]);
}

// ---- An imported alias means what it means in its own module ----

const LIB: &str = "pub distinct Id = i64
pub struct Point { pub x: i64 }
pub enum Colour { Red, Green }
pub type A = Id
pub type B = A
pub type P = Point
pub type Shade = Colour
pub type Hue<T> = Colour
pub type Ints = List<i64>
pub type Text = String
pub type Table = Map<String, i64>
pub type Maybe = Option<i64>
";

/// `main`'s codes, with `LIB` imported as `lib` and `other` as `app`.
fn imported(main: &str) -> Vec<&'static str> {
    let other = "pub struct Point { pub y: bool }\n";
    let main = format!("import app.lib\nimport app.other as app\n{main}\n");
    let sources =
        [("lib", LIB), ("other", other), ("main", main.as_str())].map(|(name, src)| ModuleSource {
            path: format!("{name}.mob"),
            package: "app".into(),
            name: name.to_string(),
            src: src.to_string(),
        });
    check_package(&sources)
        .iter()
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
        .collect()
}

#[test]
fn imported_aliases_keep_their_module_wherever_they_appear() {
    for main in [
        "fn f() { let a: Option<lib.A> = Some(true) }",
        "fn f() { let a: Option<lib.B> = Some(true) }",
        "fn f() { let a: List<lib.A> = [true] }",
        "fn f() { let a: []lib.A = [true] }",
        "fn f() { let a: (lib.A, i64) = todo()\n    let (b, c) = a\n    let d: bool = b }",
        "fn g(a: fn() lib.A) { let b: bool = g }\nfn f(a: fn() lib.A) { let b: bool = a() }",
        "fn f(a: &lib.A) { let b: bool = a.clone() }",
        "type C = lib.B\nfn f() { let a: Option<C> = Some(true) }",
        "fn f(p: lib.P) bool = p.x",
        "fn f(p: List<lib.P>) { let b: bool = p[0].x }",
    ] {
        assert!(
            imported(main).contains(&"E0401"),
            "{main}: {:?}",
            imported(main)
        );
    }
    for main in [
        "fn f(a: List<lib.A>) { for x in a { let y = x\n    let z = x } }",
        "fn f(p: List<lib.P>) i64 = p[0].x",
    ] {
        assert_eq!(imported(main), NONE, "{main}");
    }
}

#[test]
fn an_imported_alias_of_a_built_in_ignores_this_modules_names() {
    let shadows = "struct List { n: i64 }
struct String { n: i64 }
struct Map { n: i64 }
";
    for main in [
        "fn f(a: lib.Ints) { for x in a { let y: i64 = x } }",
        "fn f(a: lib.Text) lib.Text = a",
        "fn f(a: lib.Table) lib.Table = a",
        "fn f(a: Option<lib.Ints>) Option<lib.Ints> = a",
    ] {
        assert_eq!(imported(&format!("{shadows}{main}")), NONE, "{main}");
    }
    for main in [
        "fn f(a: lib.Ints) bool = a",
        "fn f(a: lib.Text) bool = a",
        "fn f(a: lib.Table) bool = a",
    ] {
        assert_eq!(imported(&format!("{shadows}{main}")), ["E0401"], "{main}");
    }
}

// ---- Patterns and literals headed by an alias ----

#[test]
fn case_patterns_may_name_the_enum_through_an_alias() {
    for source in [
        "fn f(c: Shade) i64 = match c { Shade.Red => 1, Shade.Green => 2 }",
        "fn f(c: Shade) i64 = match c { Colour.Red => 1, Shade.Green => 2 }",
        "fn f(c: Hue<i64>) i64 = match c { Hue.Red | Hue.Green => 1 }",
        "type Again = Shade\nfn f(c: Colour) i64 = match c { Again.Red => 1, _ => 2 }",
        "fn f(o: Maybe) i64 = match o { Maybe.Some(v) => v, Maybe.None => 0 }",
    ] {
        assert_eq!(codes(&format!("{TARGETS}{source}\n")), NONE, "{source}");
    }
    assert_each(
        "E0501",
        &["fn f(c: Shade) i64 = match c { Point.Red => 1, _ => 2 }"],
    );
    for main in [
        "fn f(c: lib.Shade) i64 = match c { lib.Shade.Red => 1, lib.Colour.Green => 2 }",
        "fn f(c: lib.Hue<i64>) i64 = match c { lib.Hue.Red => 1, _ => 2 }",
        "type C = lib.Shade\nfn f(c: lib.Colour) i64 = match c { C.Red => 1, _ => 2 }",
    ] {
        assert_eq!(imported(main), NONE, "{main}");
    }
}

#[test]
fn a_literal_through_an_alias_is_checked_as_the_struct() {
    for source in [
        "type Q = Point\nfn f() Point = Q { x: 1 }",
        "type Q = Point\nfn f(p: Q) Q = Q { ...p }",
        "fn f() Held = Held { value: 1 }",
        "fn f() Holder<i64> = Holder { value: 1 }",
        "fn f() Spot<i64> = Spot { x: 1 }",
    ] {
        assert_eq!(codes(&format!("{TARGETS}{source}\n")), NONE, "{source}");
    }
    assert_each(
        "E0401",
        &[
            "type Q = Point\nfn f() Point = Q { x: true }",
            "fn f() Held = Held { value: true }",
            "fn f() Holder<i64> = Holder { value: true }",
            "fn f() Spot<i64> = Spot { x: true }",
            "type Q = Point\nfn f() i64 = Q { x: 1 }",
        ],
    );
    assert_each(
        "E0308",
        &["type Q = Point\nfn f() Point = Q { x: 1, nope: 2 }"],
    );
    assert_each(
        "E0702",
        &["type N = Wrap<String>\nfn f(a: &String) N = N { value: a }"],
    );
    assert_eq!(imported("fn f() lib.P = lib.P { x: 1 }"), NONE);
    assert_eq!(imported("fn f() lib.P = lib.P { x: true }"), ["E0401"]);
    assert_eq!(
        imported("type Q = lib.P\nfn f() Q = Q { x: true }"),
        ["E0401"]
    );
}

#[test]
fn an_error_case_through_an_alias_is_a_value_of_the_set() {
    assert_each("E0401", &["type E = Boom\nfn f() i64 = E.Bad"]);
    let ok = "type E = Boom\nfn f() Boom!i64 = E.Bad\n";
    assert_eq!(codes(&format!("{TARGETS}{ok}")), NONE);
}

#[test]
fn checking_time_grows_in_line_with_the_width_of_a_type() {
    // The fastest of three, so that other tests running now matter less.
    let time = |width: usize| {
        let wide = vec!["i64"; width].join(", ");
        let source: String = (0..8)
            .map(|i| format!("fn f{i}(x: ({wide})) {{}}\nstruct S{i} {{ x: ({wide}) }}\n"))
            .collect();
        let run = || {
            let start = std::time::Instant::now();
            assert_eq!(codes(&source), NONE);
            start.elapsed()
        };
        run().min(run()).min(run())
    };
    let (narrow, wide) = (time(125), time(1000));
    // Eight times the width: about 8 times as long if linear, 64 if quadratic.
    assert!(wide < narrow * 24, "{narrow:?} then {wide:?}");
}

// ---- A `dyn` type is an alias target like any other ----

#[test]
fn dyn_aliases_take_no_arguments() {
    let decls = "trait Tr { fn f(self: &Self) i64 }\ntype X = dyn Tr\n";
    for use_ in [
        "fn g(x: &X<i64>) {}",
        "fn g(x: X<i64, i64>) {}",
        "struct H { x: X<i64> }",
    ] {
        assert_eq!(codes(&format!("{decls}{use_}\n")), ["E0309"], "{use_}");
    }
    let found = two_modules(
        "pub trait Tr { fn f(self: &Self) i64 }\npub type X = dyn Tr\n",
        "fn g(x: &lib.X<i64>) {}",
    );
    assert_eq!(found, ["E0309"]);
}

// ---- A generic alias of a parameter heads a literal of the expected struct ----

#[test]
fn parameter_target_heads_take_the_expected_type() {
    for source in [
        "struct T { z: i64 }\nstruct P { a: i64 }\ntype Id<T> = T\nfn g() P = Id { a: 1 }",
        "struct T { z: i64 }\nstruct P { a: i64 }\ntype Id<T> = T\nfn g() { let p: P = Id { a: 1 } }",
        "struct P { a: i64 }\nstruct Q { n: i64 }\ntype Id<P> = P\nfn g() Q = Id { n: 1 }",
        "struct T { z: i64 }\nstruct P { a: i64 }\ntype Id<T> = T\ntype Two<U> = Id<U>\nfn g() P = Two { a: 1 }",
    ] {
        assert_eq!(codes(source), NONE, "{source}");
    }
    let source = "struct P { a: i64 }\ntype Id<P> = P\nfn g() P = Id { a: true }";
    assert_eq!(codes(source), ["E0401"]);
}

// ---- An alias reports what its written-out type reports ----

const DECLS: &str = "trait Tr { fn f(self: &Self) i64 }
struct S { n: i64 }
enum E { X }
";

const WRITTEN: &[&str] = &[
    "i64",
    "&i64",
    "str",
    "[]i64",
    "[2]i64",
    "(i64, bool)",
    "fn(i64) i64",
    "List<i64>",
    "Option<i64>",
    "dyn Tr",
    "&dyn Tr",
    "List<dyn Tr>",
    "S",
    "E",
    "Nope",
];

const USES: &[&str] = &[
    "fn f(x: {T}) { let n: bool = x }",
    "fn f() { let a: {T} = true }",
    "fn f() {T} = true",
    "struct H { a: {T} }",
    "fn f() { let a = true as {T} }",
];

/// The codes of `main`, with `lib` imported.
fn two_modules(lib: &str, main: &str) -> Vec<&'static str> {
    let main = format!("import app.lib\n{main}\n");
    let sources = [("lib", lib), ("main", main.as_str())].map(|(name, src)| ModuleSource {
        path: format!("{name}.mob"),
        package: "app".into(),
        name: name.to_string(),
        src: src.to_string(),
    });
    check_package(&sources)
        .iter()
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
        .collect()
}

#[test]
fn alias_rewrites_report_what_the_written_type_reports() {
    let mut differ = Vec::new();
    for ty in WRITTEN {
        for use_ in USES {
            let written = codes(&format!("{DECLS}{}\n", use_.replace("{T}", ty)));
            for (alias, name) in [
                (format!("type A = {ty}"), "A".to_string()),
                ("type I<T> = T".to_string(), format!("I<{ty}>")),
            ] {
                let got = codes(&format!("{DECLS}{alias}\n{}\n", use_.replace("{T}", &name)));
                if got != written {
                    differ.push(format!("{ty} | {use_} | {alias}: {written:?} {got:?}"));
                }
            }
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

#[test]
fn imported_alias_rewrites_report_what_the_written_type_reports() {
    let decls = "pub trait Tr { fn f(self: &Self) i64 }
pub struct S { pub n: i64 }
pub enum E { X }
";
    let mut differ = Vec::new();
    for (ty, imported) in [
        ("i64", "i64"),
        ("&i64", "&i64"),
        ("(i64, S)", "(i64, lib.S)"),
        ("List<S>", "List<lib.S>"),
        ("dyn Tr", "dyn lib.Tr"),
        ("List<dyn Tr>", "List<dyn lib.Tr>"),
        ("S", "lib.S"),
        ("E", "lib.E"),
    ] {
        let lib = format!("{decls}pub type A = {ty}\n");
        for use_ in USES {
            let written = two_modules(&lib, &use_.replace("{T}", imported));
            let got = two_modules(&lib, &use_.replace("{T}", "lib.A"));
            if got != written {
                differ.push(format!("{ty} | {use_}: {written:?} {got:?}"));
            }
        }
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

#[test]
fn an_alias_parameter_names_no_error_set() {
    for param in ["T", "Er"] {
        let decls =
            format!("error Er {{ A, B }}\nerror Other {{ A, B }}\ntype Same<{param}> = {param}\n");
        for use_ in [
            "fn f() { let x: Other = Same.A }",
            "fn f() Other!i64 { return Same.A }",
            "fn g(x: i64) {}\nfn f() {\n    let x = Same.A\n    g(x)\n}",
        ] {
            let source = format!("{decls}{use_}\n");
            assert_eq!(codes(&source), NONE, "{source}");
        }
    }
}

// ---- §4.6: constructing a case, by its enum or an alias of it ----

const ENUMS: &str = "enum E { X, Y(v: i64), P(a: i64, b: bool) }
type A = E
type B = A
enum G<T> { One(v: T), Nil }
type GI = G<i64>
type GA<T> = G<T>
type O = Option<i64>
";

/// The codes for `body` declared after the enums and their aliases.
fn built(body: &str) -> Vec<&'static str> {
    codes(&format!("{ENUMS}{body}\n"))
}

#[test]
fn a_case_payload_has_its_declared_type() {
    for body in [
        "fn f() E = E.Y(true)",
        "fn f() E = E.Y(\"s\")",
        "fn f() E = E.P(a: 1, b: 2)",
        "fn f() A = A.Y(true)",
        "fn f() B = B.Y(true)",
        "fn f() E = Y(true)",
        "fn f() A = Y(true)",
        "fn f() !E = E.Y(true)",
        "fn f() {\n    let x = E.Y(true)\n}",
        "fn f() {\n    let x = A.Y(true)\n}",
        "fn f() GI = GI.One(true)",
        "fn f() GA<i64> = GA.One(true)",
        "fn f() {\n    let x = GI.One(true)\n}",
        "fn f() O = O.Some(true)",
    ] {
        assert_eq!(built(body), ["E0401"], "{body}");
    }
}

#[test]
fn a_case_the_enum_does_not_declare_is_unknown() {
    for body in [
        "fn f() E = E.Zz",
        "fn f() E = E.Zz(1)",
        "fn f() A = A.Zz",
        "fn f() A = A.Zz(1)",
        "fn f() {\n    let x = B.Zz\n}",
        "fn f() G<i64> = G.Zz",
        "fn f() GI = GI.Zz(1)",
        "fn f() GA<i64> = GA.Zz",
        "fn f() O = O.Zz",
    ] {
        assert_eq!(built(body), ["E0308"], "{body}");
    }
}

#[test]
fn a_case_takes_each_payload_field_once() {
    for body in [
        "fn f() E = E.Y()",
        "fn f() E = E.Y(1, 2)",
        "fn f() E = E.X(1)",
        "fn f() E = E.P(a: 1, c: true)",
        "fn f() E = E.P(a: 1, a: 2)",
        "fn f() A = A.Y(1, 2)",
        "fn f() A = Y(1, 2)",
        "fn f() {\n    let x = A.Y(1, 2)\n}",
        "fn f() GI = GI.One(1, 2)",
        "fn f() GA<i64> = GA.One()",
    ] {
        assert_eq!(built(body), ["E0309"], "{body}");
    }
}

#[test]
fn well_formed_cases_are_accepted() {
    for body in [
        "fn f() E = E.Y(v: 1)",
        "fn f() E = E.X()",
        "fn f() E = E.P(b: true, a: 1)",
        "fn f() A = A.P(1, b: true)",
        "fn f() !A = A.Y(1)",
        "fn f() !E = Y(1)",
        "fn f() List<E> = [Y(1), A.Y(2), B.X]",
        "fn f(c: bool) E = if c { Y(1) } else { A.X }",
        "fn take(e: E) {}\nfn f() {\n    take(Y(1))\n    take(e: A.Y(2))\n}",
        "fn Y(v: bool) E = E.X\nfn f() E = Y(true)",
        "fn f(E: String) i64 = E.len()",
        "impl E {\n    fn make(n: i64) E = E.Y(n)\n}\nfn f() A = A.make(1)",
        "fn f() G<i64> = GI.One(1)",
        "fn f() G<i64> = GA.One(1)",
        "fn f() GA<bool> = GA.One(true)",
        "fn f() {\n    let x = GA.One(1)\n    let y = GI.Nil\n}",
        "fn f() O = O.Some(1)",
        "fn f() O = O.None",
        "enum U { W(v: u8), F(f: fn(i64) i64) }\ntype AU = U\nfn f() U = AU.W(200)\n\
         fn g() U = AU.F((x) => x)",
    ] {
        assert_eq!(built(body), NONE, "{body}");
    }
}

#[test]
fn a_bare_case_is_checked_where_its_enum_is_declared() {
    let prelude = "struct S { e: E }\nimpl S {\n    fn put(self: &Self, e: E) {}\n}\n";
    for body in [
        "fn f(s: S) {\n    s.put(Y(true))\n}",
        "fn f() {\n    var x: E = E.X\n    x = Y(true)\n}",
        "fn f(s: S) {\n    var t = s\n    t.e = Y(true)\n}",
        "fn f() {\n    var x: List<E> = []\n    x.push(Y(true))\n}",
        "fn f(x: List<E>) {\n    var y = x\n    y.insert(0, Y(true))\n}",
        "fn f(m: Map<i64, E>) {\n    var y = m\n    y.insert(0, Y(true))\n}",
        "fn f(e: E) bool = e == Y(true)",
        "fn f(e: E) bool = Y(true) != e",
        "const C: E = Y(true)",
        "fn f() E = (Y)(true)",
        "fn f() E = (E.Y)(true)",
        "fn f() E = (A.Y)(true)",
        "fn f() E = true |> E.Y()",
        "fn f() E = true |> A.Y()",
        "fn f() E = 1 |> E.P(2)",
    ] {
        assert_eq!(built(&format!("{prelude}{body}")), ["E0401"], "{body}");
    }
    assert_eq!(built("fn f() E = 1 |> E.Y(2)"), ["E0309"]);
    assert_eq!(built("fn f() E = 1 |> E.Zz()"), ["E0308"]);
    for body in [
        "fn f(e: E) bool = e == Y(1)",
        "const C: E = Y(1)",
        "fn f() E = 1 |> E.Y()",
        "fn f() E = 1 |> E.P(true)",
        "fn f() E = (E.Y)(1)",
        "fn f(x: List<E>) {\n    var y = x\n    y.insert(0, Y(1))\n}",
    ] {
        assert_eq!(built(body), NONE, "{body}");
    }
}

#[test]
fn a_unit_case_through_an_alias_takes_its_siblings_type() {
    for body in [
        "fn f(c: bool) {\n    let x = if c { GA.One(1) } else { GA.Nil }\n}",
        "fn f(c: bool) {\n    let x = if c { GA.Nil } else { GA.One(1) }\n}",
        "fn f(c: bool) {\n    let x = match c { true => GA.One(1), false => GA.Nil }\n}",
        "fn f(o: G<i64>) bool = o == GA.Nil",
        "fn f() {\n    let x = [GA.Nil, GA.One(1)]\n}",
        "type P<T> = Option<T>\nfn f(o: Option<i64>) bool = o == P.None",
        "fn f() {\n    let x = GA.Nil\n}",
    ] {
        assert_eq!(built(body), NONE, "{body}");
    }
}

#[test]
fn an_alias_keeps_the_arguments_it_gives() {
    let prelude = "enum P<A, B> { L(a: A), R(b: B), N }
type R<T> = P<i64, T>
type S = R<bool>
type K<T> = R<T>
";
    for body in [
        "fn f() {\n    let x = R.R(true)\n}",
        "fn f() {\n    let x = S.L(1)\n}",
        "fn f() {\n    let x = K.R(true)\n}",
        "fn f() P<i64, bool> = R.R(true)",
        "fn f(c: bool) {\n    let x = if c { R.N } else { R.R(true) }\n}",
    ] {
        assert_eq!(built(&format!("{prelude}{body}")), NONE, "{body}");
    }
    for body in [
        "fn f() {\n    let x = R.L(true)\n}",
        "fn f() {\n    let x = K.L(true)\n}",
        "fn f() {\n    let x = S.R(1)\n}",
        "fn f() P<bool, bool> = R.L(true)",
    ] {
        assert_eq!(built(&format!("{prelude}{body}")), ["E0401"], "{body}");
    }
}

#[test]
fn imported_cases_are_checked() {
    let lib = "pub enum E { X, Y(v: i64) }\npub type A = E\n\
               pub enum G<T> { One(v: T), Nil }\n";
    let check = |main: &str| {
        let sources = [("lib", lib), ("main", main)].map(|(name, src)| ModuleSource {
            path: format!("{name}.mob"),
            package: "app".into(),
            name: name.to_string(),
            src: src.to_string(),
        });
        check_package(&sources)
            .iter()
            .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
            .collect::<Vec<_>>()
    };
    for (body, code) in [
        ("fn f() lib.E = lib.E.Y(true)", "E0401"),
        ("fn f() lib.E = lib.A.Y(true)", "E0401"),
        ("type B = lib.E\nfn f() B = B.Y(true)", "E0401"),
        ("fn f() lib.E = lib.E.Zz", "E0308"),
        ("fn f() lib.E = lib.A.Zz(1)", "E0308"),
        ("fn f() lib.E = lib.E.Y(1, 2)", "E0309"),
    ] {
        assert_eq!(
            check(&format!("import app.lib\n{body}\n")),
            [code],
            "{body}"
        );
    }
    for body in [
        "fn f() lib.E = lib.E.Y(1)\nfn g() lib.E = lib.A.X",
        "fn f(c: bool) {\n    let x = if c { lib.G.One(1) } else { lib.G.Nil }\n}",
        "fn f(o: lib.G<i64>) bool = o == lib.G.Nil",
    ] {
        assert_eq!(check(&format!("import app.lib\n{body}\n")), NONE, "{body}");
    }
}
