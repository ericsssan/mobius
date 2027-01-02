//! An impl of a trait declared in the program matches it (spec §6.2).

use crate::{ModuleSource, check_package, check_source};

const NONE: [&str; 0] = [];

fn codes(src: &str) -> Vec<&'static str> {
    check_source(src)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

/// The codes of an impl of `decl` for a struct `A` that has `body`.
fn pair(decl: &str, body: &str) -> Vec<&'static str> {
    codes(&format!(
        "struct A {{}}\ntrait T {{ {decl} }}\nimpl T for A {{ {body} }}\n"
    ))
}

#[test]
fn a_method_without_a_default_is_required() {
    assert_eq!(pair("fn f(self)", ""), ["E0603"]);
    assert_eq!(pair("fn f(self) {}", ""), NONE);
}

#[test]
fn a_method_the_trait_lacks_is_refused() {
    let found = pair("fn f(self)", "fn f(self) {}\nfn g(self) {}");
    assert_eq!(found, ["E0604"]);
}

#[test]
fn signatures_match() {
    for (decl, body) in [
        ("fn f(self, n: i64)", "fn f(self: Self, m: int) void {}"),
        ("fn f(self: Self) void", "fn f(self) {}"),
        ("fn f(self: &Self, o: &Self)", "fn f(self: &A, o: &Self) {}"),
        (
            "fn f(s: &str) String",
            "fn f(s: str) String { \"\".toString() }",
        ),
        (
            "fn f<X, Y: Eq + Hash>(x: X, y: Y) X",
            "fn f<P, Q: Hash + Eq>(x: P, y: Q) P = x",
        ),
        (
            "fn f(f: fn(i64) void) (A, [4]u8)",
            "fn f(f: fn(int)) (Self, [0x4]u8) { f(1) }",
        ),
    ] {
        assert_eq!(pair(decl, body), NONE, "{body}");
    }
    for (decl, body) in [
        ("fn f(self, n: i64)", "fn f(self) {}"),
        ("fn f(self, n: i64)", "fn f(self, n: &str) {}"),
        ("fn f(self, n: &str)", "fn f(self, n: String) {}"),
        ("fn f(self, n: &i64)", "fn f(self, n: &mut i64) {}"),
        ("fn f(self: &Self)", "fn f(self: &mut Self) {}"),
        ("fn f(self: &Self)", "fn f(self) {}"),
        ("fn f(self)", "fn f(a: A) {}"),
        ("fn f(self) i64", "fn f(self) {}"),
        ("fn f(self)", "fn f(self) i64 = 1"),
        ("fn f(self) i64", "fn f(self) = 1"),
        ("fn f<X>(x: X)", "fn f(x: i64) {}"),
        ("fn f<X, Y>(x: X, y: Y)", "fn f<X, Y>(x: Y, y: X) {}"),
        ("fn f<X: Eq>(x: X)", "fn f<X: Hash>(x: X) {}"),
        ("fn f<X: Eq>(x: X)", "fn f<X>(x: X) {}"),
        ("fn f<X>(x: X)", "fn f<X: Eq>(x: X) {}"),
        ("fn f(x: (i64, &str))", "fn f(x: (i64, String)) {}"),
        ("fn f(x: []i64)", "fn f(x: List<i64>) {}"),
        ("fn f(x: fn(i64))", "fn f(x: fn(u64)) {}"),
    ] {
        assert_eq!(pair(decl, body), ["E0605"], "{body}");
    }
}

#[test]
fn a_length_may_be_a_comptime_value() {
    let decl = "fn z(comptime n: i64) [n]f64";
    assert_eq!(pair(decl, "fn z(comptime m: i64) [m]f64 { loop {} }"), NONE);
    assert_eq!(
        pair(decl, "fn z(comptime m: i64) [4]f64 { loop {} }"),
        ["E0605"]
    );
    let decl = "fn z<comptime N: i64>(x: [N]u8)";
    assert_eq!(pair(decl, "fn z<comptime M: i64>(x: [M]u8) {}"), NONE);
}

#[test]
fn std_names_and_receivers() {
    let src = "import std.time\nstruct A {}\ntrait T { fn f(d: time.Duration) }\n\
        impl T for A { fn f(d: Duration) {} }\n";
    assert_eq!(codes(src), NONE);
    let src = "trait T { fn f(self: &Self) }\nimpl T for str { fn f(self) {} }\n";
    assert_eq!(codes(src), ["E0605"]);
    let src = "trait T { fn f(self: &Self) }\nimpl T for str { fn f(self: &Self) {} }\n";
    assert_eq!(codes(src), NONE);
}

#[test]
fn self_and_the_type_arguments_are_replaced() {
    let src = "struct A {}\nstruct B<U> { v: U }\n\
        trait T<X> { fn f(self: &Self, x: X) (X, Self) }\n\
        impl T<i64> for &A { fn f(self: & &A, x: i64) (i64, &A) { (x, self) } }\n\
        impl<W> T<W> for B<W> { fn f(self: &B<W>, x: W) (W, B<W>) { loop {} } }\n";
    assert_eq!(codes(src), NONE);
    let wrong = src.replace("self: & &A", "self: &A");
    assert_eq!(codes(&wrong), ["E0605"]);
    let wrong = src.replace("x: W)", "x: i64)");
    assert_eq!(codes(&wrong), ["E0605"]);
}

#[test]
fn the_display_example_of_the_spec_passes() {
    let src = "struct Formatter {}\nstruct User { name: String }\n\
        trait Display { fn fmt(self, out: &mut Formatter) void }\n\
        impl Display for User { fn fmt(self, out: &mut Formatter) {} }\n";
    assert_eq!(codes(src), NONE);
}

#[test]
fn a_trait_takes_its_number_of_type_arguments() {
    let src = "struct A {}\ntrait T<X> {}\nimpl T for A {}\n";
    assert_eq!(codes(src), ["E0309"]);
}

#[test]
fn an_impl_names_a_trait() {
    let src = "struct A {}\nstruct B {}\nimpl B for A {}\n";
    assert_eq!(codes(src), ["E0308"]);
    let src = "struct A {}\nimpl Nope for A {}\n";
    assert_eq!(codes(src), ["E0308"]);
}

#[test]
fn a_type_that_does_not_resolve_does_not_match() {
    let found = pair("fn f(x: Nope)", "fn f(x: Nope) {}");
    assert_eq!(found, ["E0308", "E0605", "E0308"]);
}

#[test]
fn a_pure_method_stays_pure() {
    assert_eq!(pair("pure fn f()", "fn f() {}"), ["E0307"]);
    let more = "pure fn f() effects(panic) {}";
    assert_eq!(pair("pure fn f()", more), ["E0307"]);
    assert_eq!(pair("fn f()", "pure fn f() {}"), NONE);
}

#[test]
fn a_trait_and_a_struct_of_a_body_are_compared() {
    let src = "fn main() {\n struct L {}\n trait T { fn f(self) }\n impl T for L {}\n}\n";
    assert_eq!(codes(src), ["E0603"]);
}

#[test]
fn impls_of_built_in_traits_are_not_compared() {
    let src = "struct A {}\nimpl Display for A { fn other(self, n: i64) {} }\n\
        impl Eq for A {}\n";
    assert_eq!(codes(src), NONE);
}

#[test]
fn an_imported_trait_is_compared_in_both_scopes() {
    let shapes = "pub struct Item {}\npub type Id = Item\n\
        pub trait Store<K> { fn get(self, k: K, i: Item) Id }\n";
    let check = |main: &str| -> Vec<&'static str> {
        let sources = [("shapes", shapes), ("main", main)].map(|(name, src)| ModuleSource {
            path: format!("{name}.mob"),
            package: "app".into(),
            name: name.into(),
            src: src.into(),
        });
        check_package(&sources)
            .iter()
            .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
            .collect()
    };
    let main = "import app.shapes as s\ntype Key = s.Item\nstruct A {}\n\
        impl s.Store<Key> for A { fn get(self, k: s.Item, i: s.Item) s.Id { i } }\n";
    assert_eq!(check(main), NONE);
    // A struct of the same name in the impl's module is another type.
    let main = "import app.shapes as s\nstruct Item {}\nstruct A {}\n\
        impl s.Store<i64> for A { fn get(self, k: i64, i: Item) s.Id { loop {} } }\n";
    assert_eq!(check(main), ["E0605"]);
}

/// Whether the checker's own reading of written types takes `a` and `b` for
/// one type, where it reads all of both.
fn lowered_alike(decls: &str, a: &str, b: &str) -> Option<bool> {
    let module = ModuleSource {
        path: String::new(),
        package: String::new(),
        name: String::new(),
        src: String::new(),
    };
    let src = format!("{decls}fn f(a: {a}, b: {b}) {{}}\n");
    let root = mobius_syntax::parse(&src).syntax();
    let (pkg, _) = crate::modules::resolve(&[module], &[root]);
    crate::typeck::same_parameters(&pkg, false)
}

/// Impls are compared by their own reading of types, which has to agree with
/// the lowering of the checker wherever that one reads a type whole.
#[test]
fn the_comparison_agrees_with_the_lowering_of_types() {
    let decls = "struct P {}\nstruct Q {}\nstruct G<T> { v: T }\nerror X { A }\n\
        error Y { B }\ntype N = i64\ntype Two<T> = (T, T)\n";
    #[rustfmt::skip]
    let forms = [
        "i64", "int", "N", "u64", "usize", "isize", "f64", "bool", "char",
        "String", "str", "&str", "&String", "&mut str",
        "P", "Q", "&P", "&mut P", "(P)",
        "G<i64>", "G<N>", "G<u64>",
        "List<i64>", "List<N>", "[]i64", "[4]i64", "[0x4]i64", "[5]i64",
        "Map<String, i64>", "Map<&str, i64>", "Set<i64>", "Iter<i64>",
        "Option<P>", "Option<&P>", "Option<&mut P>",
        "(i64, P)", "(P, i64)", "Two<N>", "(i64, i64)",
        "fn(i64)", "fn(N) void", "fn(u64)", "fn(i64) P", "escaping fn(i64)",
        "X!i64", "Y!i64", "X | Y!i64", "Y | X!N", "()", "void", "X!()", "X!void",
    ];
    let mut compared = 0;
    for a in forms {
        for b in forms {
            let Some(alike) = lowered_alike(decls, a, b) else {
                continue;
            };
            compared += 1;
            let found = codes(&format!(
                "{decls}struct S {{}}\ntrait T {{ fn f(x: {a}) }}\n\
                 impl T for S {{ fn f(x: {b}) {{}} }}\n"
            ));
            let matched = !found.contains(&"E0605");
            assert_eq!(matched, alike, "`{a}` and `{b}`: {found:?}");
        }
    }
    assert!(compared > 1000, "{compared}");
}

#[test]
fn a_constant_length_behind_an_imported_alias() {
    let sources = |other: &str| {
        let b = "pub const N: usize = 4\npub type Row = [N]i64\n";
        let a = "import app.b\npub trait T { fn f(x: b.Row) }\n";
        let main = format!(
            "import app.a\nimport app.b\n{other}struct S {{}}\nimpl a.T for S {{ fn f(x: b.Row) {{}} }}\n"
        );
        let sources = [("b", b.to_string()), ("a", a.to_string()), ("main", main)];
        let sources = sources.map(|(name, src)| ModuleSource {
            path: format!("{name}.mob"),
            package: "app".into(),
            name: name.into(),
            src,
        });
        check_package(&sources)
            .iter()
            .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
            .collect::<Vec<_>>()
    };
    assert_eq!(sources(""), NONE);
    // Two constants of the name: which one is meant is not known here.
    assert_eq!(sources("const N: usize = 5\n"), ["E0605"]);
}
