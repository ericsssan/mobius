//! Types as they are written: read, printed, compared and nested.

use std::rc::Rc;

use crate::moves::Storage;
use crate::{ModuleSource, check_source, type_at};

const DECLS: &str = "struct P { n: i64 }
struct Pair<A, B> { a: A, b: B }
enum E<T> { One(value: T), None }
error Bad { Io }
type Ints = []i64
type Ps = [](P, P)
type Two<T> = (T, T)
";

/// The type `query type-at` gives for the use of the parameter `x: written`.
fn read(written: &str) -> String {
    let src = format!("{DECLS}fn f<T>(x: {written}) {{\n    x\n}}\n");
    let at = src.rfind("    x\n").unwrap() + 4;
    shown(&src, at)
}

fn shown(src: &str, at: usize) -> String {
    let module = ModuleSource {
        path: String::new(),
        package: String::new(),
        name: String::new(),
        src: src.into(),
    };
    let found = type_at(&[module], 0, at).found;
    found.map_or_else(|| "nothing".into(), |(_, ty)| ty)
}

fn messages(src: &str) -> Vec<String> {
    let diagnostics = check_source(&format!("{DECLS}{src}")).diagnostics;
    diagnostics.into_iter().map(|d| d.message).collect()
}

#[test]
fn a_written_type_is_read_whole() {
    for (written, want) in [
        ("(i64, String)", "(i64, String)"),
        ("(i64,)", "(i64,)"),
        ("(i64)", "i64"),
        ("()", "void"),
        ("[]u8", "[]u8"),
        ("[3]u8", "[3]u8"),
        ("[0x10]u8", "[16]u8"),
        ("Iter<char>", "Iter<char>"),
        ("Iter<&str>", "Iter<&str>"),
        ("Set<i64>", "Set<i64>"),
        ("&P", "&P"),
        ("&mut P", "&mut P"),
        ("&List<P>", "&List<P>"),
        ("&mut (i64, P)", "&mut (i64, P)"),
        ("&[]i64", "&[]i64"),
        ("&str", "&str"),
        ("Ints", "[]i64"),
        ("Two<Ints>", "([]i64, []i64)"),
    ] {
        assert_eq!(read(written), want, "{written}");
    }
}

#[test]
fn a_type_is_read_whole_inside_another() {
    for (written, want) in [
        ("Option<&P>", "Option<&P>"),
        ("Option<(i64, &mut P)>", "Option<(i64, &mut P)>"),
        ("List<[]u8>", "List<[]u8>"),
        ("List<Set<[2](i64, &str)>>", "List<Set<[2](i64, &str)>>"),
        ("Map<(i64, i64), &P>", "Map<(i64, i64), &P>"),
        ("Pair<&P, E<Iter<&P>>>", "Pair<&P, E<Iter<&P>>>"),
        ("Bad!(i64, []T)", "Bad!(i64, []T)"),
        ("fn((i64, P), &mut P) &P", "fn((i64, P), &mut P) &P"),
        ("((i64, T), Option<(T,)>)", "((i64, T), Option<(T,)>)"),
        // Only the part that has no type is left out.
        ("(i64, dyn Show)", "(i64, _)"),
        ("&dyn Show", "&_"),
    ] {
        assert_eq!(read(written), want, "{written}");
    }
}

#[test]
fn locals_lambda_parameters_and_fields_keep_their_written_type() {
    for (src, at) in [
        ("fn f(y: [](P, P)) { let x: [](P, P) = y\nx }", "x }"),
        ("fn f() { let g = (x: [](P, P)) => { x }\n}", "x }"),
        ("struct S { x: [2](P, P) }\nfn f(s: S) { s.x }", ".x }"),
        ("struct S { x: Ps }\nfn f(s: S) { s.x }", ".x }"),
    ] {
        let src = format!("{DECLS}{src}\n");
        let found = shown(&src, src.find(at).unwrap());
        assert!(found.ends_with("](P, P)"), "{src}\n{found}");
    }
    // The inner `x` has no written type.
    let src = "fn f(x: (i64, i64), y: bool) { if y { let x = 1\nx }\n}\n";
    assert_eq!(shown(src, src.find("x }").unwrap()), "i64");
}

#[test]
fn a_shadowed_std_name_is_no_std_type() {
    let src = "struct Set<T> { t: T }\nfn f(x: Set<(i64, i64)>, y: &Set<i64>) { x\ny }\n";
    assert_eq!(shown(src, src.find("x\n").unwrap()), "Set<(i64, i64)>");
    let src = "struct Set { n: i64 }\nfn f(x: Set<i64>) { x }\n";
    assert_eq!(shown(src, src.find("x }").unwrap()), "nothing");
    let src = "struct Iter { n: i64 }\nfn f(x: (i64, Iter)) { x }\n";
    assert_eq!(shown(src, src.find("x }").unwrap()), "(i64, Iter)");
}

#[test]
fn messages_name_the_whole_type() {
    for written in [
        "List<(i64, &str)>",
        "[]u8",
        "[3]u8",
        "List<Set<i64>>",
        "List<Iter<char>>",
        "List<&P>",
    ] {
        let found = messages(&format!(
            "fn f() {{ let g: fn(bool) void = (x: {written}) => {{}} }}\n"
        ));
        let want = format!("mismatched types: parameter expected bool, found {written}");
        assert_eq!(found[0], want);
    }
    assert_eq!(
        messages("fn f() { let x: bool = [(1, \"a\"), (2, \"b\")] }\n"),
        ["mismatched types: expected bool, found List<(i64, &str)>"]
    );
}

#[test]
fn tuples_are_the_same_type_when_their_slots_are() {
    let list = |items: &str| {
        let src = format!("fn f(p: &P, q: &mut P) {{ let x: bool = [{items}] }}\n");
        messages(&src)
    };
    for (items, ty) in [
        ("(1, true), (2, false)", "(i64, bool)"),
        ("((1, 'a'), p), ((2, 'b'), p)", "((i64, char), &P)"),
    ] {
        let want = format!("mismatched types: expected bool, found List<{ty}>");
        assert_eq!(list(items), [want], "{items}");
    }
    // Items of different types give the list no type.
    for items in [
        "(1, true), (true, 1)",
        "(1, true), (1, true, 2)",
        "((1, 'a'), 1), ((1, 1), 1)",
        "(1, p), (1, q)",
    ] {
        assert_eq!(list(items), [""; 0], "{items}");
    }
}

#[test]
fn a_generic_type_named_in_a_reference_is_built_when_it_is_used() {
    let found = messages(
        "fn f(r: &Pair<i64, bool>, e: &E<u8>, p: Pair<i64, bool>, o: E<u8>) i64 {
    let y: bool = p.b
    match o { One(v) => { let n: u8 = v }, None => {} }
    p.c
}\n",
    );
    assert_eq!(found, ["no field `c` on type `Pair`"]);
}

#[test]
fn naming_a_generic_type_does_not_build_it() {
    // Each instance names a larger one, so building them has no end.
    for decl in [
        "struct S<T> { t: T, next: List<Option<(S<List<T>>, i64)>> }\nfn f(s: S<i64>, r: &S<i64>) {}",
        "enum G<T> { A(t: T, next: List<Option<(G<List<T>>, i64)>>), B }\nfn f(r: &G<i64>, g: G<i64>) {}",
    ] {
        assert_eq!(messages(&format!("{decl}\n")), [""; 0], "{decl}");
    }
}

#[test]
fn types_that_are_only_named_do_not_count_as_instances() {
    // More than `MAX_INSTANCES` pairs of types in a list, and one value.
    const N: usize = 101;
    let structs: String = (0..N)
        .map(|i| format!("struct S{i} {{ n: i64 }}\n"))
        .collect();
    let named = (0..N * N).map(|i| format!("r{i}: List<&Pair<S{}, S{}>>, ", i / N, i % N));
    let src = format!(
        "{structs}fn f({}) {{}}\nfn g(p: Pair<i64, bool>) {{ p.c }}\n",
        named.collect::<String>()
    );
    // The type of `p` still has its fields.
    assert!(messages(&src).contains(&"no field `c` on type `Pair`".into()));
}

#[test]
fn storage_of_tuples_is_shared_and_bounded() {
    let pair = Storage::tuple([Storage::Owned, Storage::OwnedCopy]);
    let (Storage::Tuple(a), Storage::Tuple(b)) = (&pair, &pair.common(&pair)) else {
        panic!("a pair has storage");
    };
    assert!(Rc::ptr_eq(a, b));
    let mut larger =
        std::iter::successors(Some(pair), |t| Some(Storage::tuple([t.clone(), t.clone()])));
    assert!(
        larger
            .nth(5)
            .is_some_and(|t| matches!(t, Storage::Tuple(_)))
    );
    assert!(larger.take(12).any(|t| matches!(t, Storage::Unknown)));
}

/// `n` tuples, each holding the one before twice.
fn doubled(name: &str, n: usize) -> String {
    let first = format!("    let {name}0 = (1, 1)\n");
    let next = (1..n).map(|i| format!("    let {name}{i} = ({name}{0}, {name}{0})\n", i - 1));
    first + &next.collect::<String>()
}

#[test]
fn tuples_of_tuples_do_not_grow() {
    const N: usize = 40;
    let last = N - 1;
    let (a, b) = (doubled("a", N), doubled("b", N));
    for body in [
        a.clone(),
        format!("{a}    for i in 0..3 {{ let z = a{last} }}\n"),
        format!("{a}{b}    let z = if c {{ a{last} }} else {{ b{last} }}\n    let (p, q) = z\n"),
        format!("{a}{b}    for (p, q) in [a{last}, b{last}] {{}}\n"),
        a.replace("(1, 1)", "(t, t)"),
        format!("{a}    let z: bool = [a{last}]\n"),
        a.replace("(1, 1)", "(t, t)") + &format!("    let z = id([a{last}])\n"),
    ] {
        check_source(&format!(
            "fn id<T>(x: T) T {{ x }}\nfn f<T>(c: bool, t: T) {{\n{body}}}\n"
        ));
    }
}
