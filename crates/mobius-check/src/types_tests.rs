//! Types as they are written: read, printed, compared and nested.

use crate::moves::Storage;
use crate::typeck::{STEPS, same_parameters};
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

/// `n` slots of `1`.
fn ones(n: usize) -> String {
    vec!["1"; n].join(", ")
}

#[test]
fn a_tuple_with_too_many_slots_is_an_error() {
    let codes = |src: &str| -> Vec<&str> {
        let found = check_source(src).diagnostics;
        found.into_iter().map(|d| d.code).collect()
    };
    let types = |n: usize| vec!["i64"; n].join(", ");
    let body = |body: &str| format!("fn f(u: String, v: String, c: bool) {{\n{body}\n}}\n");
    for (at_limit, over) in [
        // A literal, flat and with nested slots that add up.
        (
            body(&format!("let t = ({})", ones(1024))),
            body(&format!("let t = ({})", ones(1025))),
        ),
        (
            body(&format!("let t = (1, ({}), ({}))", ones(500), ones(521))),
            body(&format!("let t = (1, ({}), ({}))", ones(500), ones(522))),
        ),
        (
            body(&format!("let a = ({})\nlet t = (1, a)", ones(1022))),
            body(&format!("let a = ({})\nlet t = (1, a)", ones(1023))),
        ),
        // A written type: of a parameter, a result, a binding, through an alias.
        (
            format!("fn f(x: ({})) {{}}\n", types(1024)),
            format!("fn f(x: ({})) {{}}\n", types(1025)),
        ),
        (
            format!("fn f() ({}) = todo()\n", types(1024)),
            format!("fn f() ({}) = todo()\n", types(1025)),
        ),
        (
            format!("type A = ({})\nfn f(x: List<A>) {{}}\n", types(1024)),
            format!("type A = ({})\nfn f(x: List<A>) {{}}\n", types(1025)),
        ),
        // Items that an adapter pairs.
        (
            body(&format!(
                "for x in [({})].iter().enumerate() {{}}",
                ones(1022)
            )),
            body(&format!(
                "for x in [({})].intoIter().enumerate() {{}}",
                ones(1023)
            )),
        ),
        (
            body(&format!(
                "for x in [({0})].intoIter().zip([({0})].intoIter()) {{}}",
                ones(511)
            )),
            body(&format!(
                "for x in [({0})].intoIter().zip([({0})].intoIter()) {{}}",
                ones(512)
            )),
        ),
        // Types that no value has, or that are behind a reference.
        (
            format!("struct S {{ x: ({}) }}\n", types(1024)),
            format!("struct S {{ x: ({}) }}\n", types(1025)),
        ),
        (
            format!("enum E {{ A(x: Map<i64, ({})>) }}\n", types(1024)),
            format!("enum E {{ A(x: Map<i64, ({})>) }}\n", types(1025)),
        ),
        (
            format!("fn f(x: fn(&({})) void) {{}}\n", types(1024)),
            format!("fn f(x: fn(&({})) void) {{}}\n", types(1025)),
        ),
        (
            format!("fn f(x: (i64, Option<({})>)) {{}}\n", types(1022)),
            format!("fn f(x: (i64, Option<({})>)) {{}}\n", types(1023)),
        ),
        (
            format!("fn f(x: (i64, List<({})>)) {{}}\n", types(1022)),
            format!("fn f(x: (i64, List<({})>)) {{}}\n", types(1023)),
        ),
        (
            format!("fn f(x: (i64, Iter<({})>)) {{}}\n", types(1022)),
            format!("fn f(x: (i64, Iter<({})>)) {{}}\n", types(1023)),
        ),
        // References take one slot, and an alias is no type of its own.
        (
            format!("type A = ({})\nfn f(x: i64) {{}}\n", types(1025)),
            format!("type A = ({})\nfn f(x: A) {{}}\n", types(1025)),
        ),
        (
            format!("fn f(x: (i64, &({0}), &({0}))) {{}}\n", types(1000)),
            format!("fn f(x: (i64, ({0}), ({0}))) {{}}\n", types(1000)),
        ),
    ] {
        assert_eq!(codes(&at_limit), [""; 0], "{}", &at_limit[..60]);
        assert_eq!(codes(&over), ["E0311"], "{}", &over[..60]);
    }
}

#[test]
fn joined_storage_is_shared() {
    let pair = Storage::tuple([Storage::Owned, Storage::OwnedCopy]).unwrap();
    let (Storage::Tuple(a), Storage::Tuple(b)) = (&pair, &pair.common(&pair)) else {
        panic!("a pair has storage");
    };
    assert!(a.is(b));
    let copies = Storage::tuple([Storage::OwnedCopy, Storage::OwnedCopy]).unwrap();
    assert_eq!(pair.common(&copies), pair);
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

#[test]
fn whole_types_with_an_unknown_part_are_not_known_to_be_the_same() {
    let same_or_field = |field: bool, a: &str, b: &str| {
        let src = format!(
            "{DECLS}struct W<T> {{ f: List<T> }}\nstruct V<T> {{ f: T }}\nfn f<T>(a: {a}, b: {b}) {{}}\n"
        );
        let module = ModuleSource {
            path: String::new(),
            package: String::new(),
            name: String::new(),
            src: String::new(),
        };
        let root = mobius_syntax::parse(&src).syntax();
        let (pkg, _) = crate::modules::resolve(&[module], &[root]);
        same_parameters(&pkg, field)
    };
    let same = |a: &str, b: &str| same_or_field(false, a, b);
    // The field of an instance and the same type written out.
    for (a, b, want) in [
        ("W<i64>", "List<i64>", Some(true)),
        ("W<i64>", "List<bool>", Some(false)),
        ("W<Option<i64>>", "List<Option<i64>>", Some(true)),
        ("W<Option<i64>>", "List<Option<bool>>", Some(false)),
        ("W<Pair<P, E<P>>>", "List<Pair<P, E<P>>>", Some(true)),
        ("V<Map<i64, E<P>>>", "Map<i64, E<P>>", Some(true)),
        ("V<Bad!E<P>>", "Bad!E<P>", Some(true)),
        (
            "V<escaping fn(E<P>) E<P>>",
            "escaping fn(E<P>) E<P>",
            Some(true),
        ),
        (
            "V<escaping fn(i64) &str>",
            "escaping fn(i64) str",
            Some(true),
        ),
        (
            "V<Map<i64, (i64, E<P>)>>",
            "Map<i64, (i64, E<P>)>",
            Some(true),
        ),
        ("V<fn(str)>", "fn(str)", Some(true)),
        ("V<fn(&str)>", "fn(str)", Some(true)),
        ("V<fn(str)>", "fn(String)", Some(false)),
        ("V<fn(fn(str))>", "fn(fn(str))", Some(true)),
        ("V<Map<i64, fn(str)>>", "Map<i64, fn(str)>", Some(true)),
        ("V<fn(&P)>", "fn(&P)", Some(true)),
        ("V<fn(&P)>", "fn(&mut P)", Some(false)),
        ("V<fn(&P)>", "fn(P)", Some(false)),
        ("V<fn((i64, P))>", "fn((i64, P))", Some(true)),
        // A slice and an array are compared as a list.
        ("V<Map<i64, (i64, []i64)>>", "Map<i64, (i64, []i64)>", None),
        ("V<[3]i64>", "[3]i64", None),
        ("V<[3]i64>", "List<i64>", None),
        ("V<E<List<i64>>>", "E<List<i64>>", None),
        ("V<(i64, P)>", "(i64, P)", None),
    ] {
        assert_eq!(same_or_field(true, a, b), want, "{a} and {b}");
    }
    for (a, b, want) in [
        ("(i64, P)", "(i64, P)", Some(true)),
        ("(i64, P)", "(P, i64)", Some(false)),
        ("[3]i64", "[3]i64", Some(true)),
        ("[3]i64", "[4]i64", Some(false)),
        ("[]i64", "List<i64>", Some(false)),
        ("&P", "&mut P", Some(false)),
        ("&str", "& &str", Some(true)),
        ("&str", "&mut &str", Some(false)),
        ("&str", "str", Some(true)),
        ("&mut str", "&mut &str", Some(true)),
        ("fn(&P) str", "fn(&P) &str", Some(true)),
        ("fn() str", "fn() &mut str", Some(false)),
        ("Two<P>", "(P, P)", Some(true)),
        ("Pair<P, T>", "Pair<P, T>", Some(true)),
        ("(i64, dyn Show)", "(i64, dyn Show)", None),
        ("[N]i64", "[N]i64", None),
        ("List<Option<[N]i64>>", "List<Option<[M]i64>>", None),
        ("Bad!i64", "Bad!i64", Some(true)),
        ("!i64", "!i64", None),
        ("List<Nope!i64>", "List<Gone!i64>", None),
        ("fn(dyn Show) P", "fn(dyn Show) P", None),
        ("Pair<P, dyn Show>", "Pair<P, dyn Show>", None),
    ] {
        assert_eq!(same(a, b), want, "{a} and {b}");
    }
}

#[test]
fn a_str_is_a_borrow_however_it_is_read() {
    let run = |items: &str, body: &str| {
        messages(&format!(
            "struct S {{ n: i64 }}\nfn take(s: &str) {{}}\nfn f() {{\n let xs = [\"a\", \"b\"]\n for p in {items} {{ {body} }}\n}}\n"
        ))
    };
    for items in ["xs.iter()", "xs.iter().copied()", "xs.intoIter()"] {
        let slots = format!("{items}.enumerate()");
        for (items, p) in [(items, "p"), (&slots, "p.1")] {
            for wrong in [
                "if @ {}",
                "let n = @ + 1",
                "let b = @ == 1",
                "let l = [@, 1]",
                "let s = S { n: @ }",
            ] {
                let found = run(items, &wrong.replace('@', p));
                assert_eq!(found.len(), 1, "{items} {wrong} {found:?}");
                assert!(found[0].contains("&str"), "{items} {wrong} {found:?}");
            }
            for right in [
                "let n: i64 = @.len()",
                "let b = @ == \"a\"",
                "let l = [@, \"c\"]",
            ] {
                assert_eq!(
                    run(items, &right.replace('@', p)),
                    [""; 0],
                    "{items} {right}"
                );
            }
        }
        assert_eq!(run(items, "take(p)\ntake(p)"), [""; 0], "{items}");
    }
}

#[test]
fn a_function_type_with_a_tuple_parameter_is_the_same_type_each_time() {
    let src = "struct Box<V> { v: V }
fn f(p: Box<fn((i64, i64)) i64>) {}
fn g(p: Box<fn((i64, i64)) i64>) { f(p) }
";
    assert_eq!(messages(src), [""; 0]);
}

#[test]
fn what_is_wrong_in_a_part_of_a_written_type_is_reported_once_at_its_place() {
    let decls = "error Bad { Io }\nerror Two { Io }\ntype R<X> = Option<X>\ntype Drop<X> = i64\n";
    for part in [
        "$",
        "($, i64)",
        "((i64, $), i64)",
        "&(i64, $)",
        "Option<$>",
        "Set<$>",
        "Iter<($, i64)>",
        "fn($) void",
        "R<$>",
        "R<($, i64)>",
        "(R<$>, i64)",
        "R<R<$>>",
        "Drop<$>",
    ] {
        for (wrong, code, place) in [
            ("Bad!Bad", "E0401", "Bad"),
            ("Bad | Two!i64", "E0801", "Bad | Two!i64"),
        ] {
            for at in [
                "struct H { f: @ }",
                "struct H<Z> { f: @, z: Z }",
                "enum H<Z> { C(v: @), N(z: Z) }",
                "fn g(k: @) {}",
                "fn g() @ { todo() }",
                "fn g() { let k: @ = todo() }",
                "fn g<Q>(q: Q) { let k: @ = todo() }",
                "fn g() { let h = (k: @) => {} }",
                "trait T { fn m(self, k: @) void }",
                "struct P { n: i64 }\nimpl P { fn m(self, k: @) {} }",
            ] {
                let src = format!("{decls}{}\n", at.replace('@', &part.replace('$', wrong)));
                let found = check_source(&src)
                    .diagnostics
                    .into_iter()
                    .filter(|d| !matches!(d.code, "E0703" | "E0706"));
                let found: Vec<_> = found.map(|d| (d.code, &src[d.span])).collect();
                assert_eq!(found, [(code, place)], "{src}");
            }
        }
    }
}

#[test]
fn a_type_parameter_hides_an_item_of_its_name() {
    // `@` is the name of the item: that of the parameter, or another one.
    let items = [
        "struct @ { x: i64 }",
        "struct @<X> { x: X }",
        "enum @ { A, B }",
        "error @ { Gone }",
        "type @ = (i64, i64)",
        "type @ = Bad",
        "type @<X> = (X, i64)",
        "distinct @ = i64",
        "trait @ { fn t(self) void }",
    ];
    let accepted = [
        "struct H<T> { f: $ }",
        "struct H<T> { f: $ }\nfn u(h: H<i64>) { let y = h.f }",
        "enum H<T> { C(f: $), N }",
        "error H<T> { C(f: $), N }",
        "type H<T> = $",
        "type H<T> = $\nstruct K<T> { f: (H<T>, i64) }",
        "trait H<T> { fn m(self, k: $) void }",
        "trait H<T> { fn m(self) $ }",
    ];
    // A function or an impl refuses its own parameter before `!`.
    let refused = [
        "fn g<T>(k: $) {}",
        "fn g<T>() $ { todo() }",
        "fn g<T>(x: T) { let y: $ = todo() }",
        "fn g<T>(x: T) { let y = (k: $) => {} }",
        "struct G<A> { a: A }\nimpl<T> G<T> { fn m(self, k: $) {} }",
        "struct G<A> { a: A }\nimpl G<i64> { fn m<T>(self, k: $) {} }",
    ];
    for shape in [
        "T!i64",
        "(T!i64, i64)",
        "List<T!i64>",
        "Id<T!i64>",
        "(Id<T!i64>, i64)",
        "Set<(T | Bad!i64, i64)>",
        "(Bad!T, i64)",
    ] {
        for place in accepted.iter().chain(&refused) {
            let run = |item: &str, name: &str| {
                let item = item.replace('@', name);
                let place = place.replace('$', shape);
                let src = format!("error Bad {{ Io }}\ntype Id<X> = X\n{item}\n{place}\n");
                let found = check_source(&src).diagnostics.into_iter();
                found
                    .map(|d| (d.code, d.span, d.message))
                    .collect::<Vec<_>>()
            };
            for item in items {
                let found = run(item, "T");
                assert_eq!(found, run(item, "Q"), "{item} {place} {shape}");
                if accepted.contains(place) {
                    assert_eq!(found, [], "{item} {place} {shape}");
                }
            }
        }
    }
}

#[test]
fn a_warning_does_not_stand_for_an_error() {
    for repeated in [
        "(Bad | Bad!i64, i64)",
        "&(Bad | Bad!i64, i64)",
        "Set<(Bad | Bad!i64, i64)>",
        "Option<Bad | Bad!i64>",
        "Gone<Bad | Bad!i64>",
    ] {
        for wrong in [
            "fn g(x: i64) { take(x as $) }",
            "fn g(x: i64) { let s: String = Some(1).filter((y) => { let k: $ = todo()\n true }).unwrap() }",
            "fn g() { let h = (y: i64) => { let k: $ = todo()\n y }\n let s: String = h(1) }",
            "fn g(xs: List<i64>) { let s: String = xs.iter().map((y) => { let k: $ = todo()\n y }).next().unwrap() }",
            "fn g(x: i64) { let y = { let k: $ = todo()\n (x, x) } as i64 }",
        ] {
            let src = format!(
                "error Bad {{ Io }}\ntype Gone<X> = i64\nfn take(s: String) {{}}\n{}\n",
                wrong.replace('$', repeated)
            );
            let found = check_source(&src).diagnostics.into_iter();
            let mut found: Vec<_> = found.map(|d| d.code).collect();
            found.sort_unstable();
            assert_eq!(found, ["E0401", "W0801"], "{src}");
        }
    }
}

#[test]
fn what_is_wrong_in_a_written_type_that_no_value_has_is_reported() {
    for at in [
        "const C: @ = todo()",
        "fn g<T>(x: i64) {}\nfn f() { g<@>(1) }",
        "fn f() { let x = List<@>.new() }",
        "struct S<T> { f: T }\nimpl S<@> { fn m(self) {} }",
    ] {
        let src = format!(
            "error Bad {{ Io }}\n{}\n",
            at.replace('@', "(Bad!Bad, i64)")
        );
        let found = check_source(&src).diagnostics.into_iter();
        let found: Vec<_> = found.map(|d| (d.code, &src[d.span])).collect();
        assert!(found.contains(&("E0401", "Bad")), "{src}: {found:?}");
    }
}

#[test]
fn a_large_alias_is_read_once() {
    let steps = |source: &str| {
        STEPS.set(0);
        check_source(source);
        STEPS.get()
    };
    for alias in ["([]$, []$)", "($, $)", "Two<$, $>"] {
        let levels: String = (1..=9)
            .map(|i| {
                format!(
                    "type A{i} = {}\n",
                    alias.replace('$', &format!("A{}", i - 1))
                )
            })
            .collect();
        let decls = format!("struct Two<A, B> {{ a: A, b: B }}\ntype A0 = i64\n{levels}");
        for use_ in [
            "(a: A9) {}",
            "(a: &A9) {}",
            "(a: (A9, i64)) { let b = a.0 }",
            "(a: List<&A9>) {}",
            "(a: Option<&A9>) {}",
            "(a: Iter<A9>) { for b in a { let c = b } }",
            "(a: fn(A9) void) {}",
            "() A9 { let a: A9 = todo() }",
        ] {
            let program = |uses: usize| -> String {
                let uses = (0..uses).map(|i| format!("fn f{i}{use_}\n"));
                decls.clone() + &uses.collect::<String>()
            };
            let (one, more) = (steps(&program(1)), steps(&program(11)));
            // Written out, the type has over 1000 parts.
            assert!(one < 2100, "{alias}, {use_}: {one}");
            assert!(more - one < 100, "{alias}, {use_}: {one}, then {more}");
        }
    }
    for grows in [
        "struct S<T> { n: List<S<fn(T, T) T>> }",
        "enum S<T> { A(a: S<Map<T, T>>), B }",
    ] {
        let grows = steps(&format!("{grows}\nfn f(a: S<i64>) {{}}\n"));
        assert!(grows < 2000, "{grows}");
    }
    let nested = "Option<".repeat(14) + "A" + &">".repeat(14);
    let nested = steps(&format!("type A = i64\nfn f(a: {nested}) {{}}\n"));
    assert!(nested < 1000, "{nested}");
}

#[test]
fn a_type_over_a_limit_is_reported_where_it_is_written() {
    let found = |src: &str| -> Vec<(&str, String)> {
        let found = check_source(src).diagnostics.into_iter();
        found.map(|d| (d.code, src[d.span].to_string())).collect()
    };
    let growing = "struct S<T> { next: List<S<List<T>>> }\n";
    let one = ("E0311", "S<i64>".to_string());
    assert_eq!(
        found(&format!(
            "{growing}fn f(x: fn(S<i64>, bool, S<i64>) void) {{}}\n"
        )),
        [one.clone(), one.clone()]
    );
    assert_eq!(
        found(&format!("{growing}fn f(x: (i64, S<i64>)) i64 = 1\n")),
        [one]
    );
    let wide = vec!["i64"; 1024].join(", ");
    assert_eq!(
        found(&format!("type W<T> = (T, {wide})\nfn f(x: W<i64>) {{}}\n")),
        [("E0311", "W<i64>".to_string())]
    );
    // Those inside it are no less known for that.
    let chain: String = (0..40)
        .map(|i| format!("struct S{i}<T> {{ a: S{}<T> }}\n", i + 1))
        .collect();
    let inside: String = (32..40)
        .map(|i| format!("fn g{i}(x: S{i}<i64>) bool = x.a\n"))
        .collect();
    let all = found(&format!(
        "{chain}struct S40<T> {{ a: T }}\nfn f(x: S0<i64>) {{}}\n{inside}"
    ));
    assert_eq!(all[0], ("E0311", "S0<i64>".to_string()));
    assert_eq!(all[1..], vec![("E0401", "x.a".to_string()); 8]);
    // Nor is a tuple with one of them.
    let chain = chain.replace("<T> }", "<T>, t: (i64, S0<T>) }");
    let chain = (0..40).fold(chain, |all, i| {
        all.replacen("(i64, S0<T>)", &format!("(i64, S{}<T>)", i + 1), 1)
    });
    let found = found(&format!(
        "{chain}struct S40<T> {{ a: T }}\nfn f(x: S0<i64>) {{}}\nfn g(x: (i64, S32<i64>)) bool = x.1\n"
    ));
    assert_eq!(found[1..], [("E0401", "x.1".to_string())]);
}

#[test]
fn a_tuple_that_is_too_large_is_reported_in_its_module() {
    let wide = vec!["i64"; 1025].join(", ");
    let sources = [
        ("lib", format!("pub fn wide() ({wide}) = todo()\n")),
        (
            "main",
            "import app.lib\nfn f() { let x = lib.wide() }\n".to_string(),
        ),
    ]
    .map(|(name, src)| ModuleSource {
        path: format!("{name}.mob"),
        package: "app".into(),
        name: name.to_string(),
        src,
    });
    let found = crate::check_package(&sources);
    let codes = found
        .iter()
        .map(|m| m.diagnostics.iter().map(|d| d.code).collect());
    assert_eq!(codes.collect::<Vec<Vec<_>>>(), [vec!["E0311"], vec![]]);
}

#[test]
fn an_alias_is_not_read_before_the_types_it_names() {
    let src =
        "struct G<T> { x: T }\ntype A = G<i64>\nstruct S<T> { a: A, t: T }\nfn f(a: A) bool = a\n";
    let want = "mismatched types: expected bool, found G<i64>";
    assert_eq!(messages(src), [want]);
    let src = "type R<E> = E!i64\nstruct S<T> { a: R<i64>, t: T }\n";
    let want = "mismatched types: expected an error set before `!`, found i64";
    assert_eq!(messages(src), [want]);
}

#[test]
fn a_slice_in_a_tuple_parameter_is_a_borrow() {
    let twice = |ty: &str| {
        messages(&format!(
            "fn take(v: {ty}) {{}}
fn call(k: fn({ty}) void) {{}}
fn f() {{
    call((x) => {{
        take(x)
        take(x)
    }})
}}
"
        ))
    };
    assert_eq!(twice("(i64, []P)"), [""; 0]);
    assert_eq!(twice("(i64, List<P>)").len(), 1);
}

#[test]
fn a_type_over_a_limit_is_reported_beside_types_that_are_not() {
    let decls = "struct R<T> { next: List<R<List<T>>> }
enum G<T> { A(next: List<G<Option<T>>>), B }
struct S<T> { x: Option<T> }
struct H<T> { g: G<T> }
struct K<T> { t: (i64, G<T>) }
type L = List<R<i64>>
";
    for (over, place) in [
        ("R<i64>", "R<i64>"),
        ("H<i64>", "H<i64>"),
        ("K<i64>", "K<i64>"),
        ("G<i64>", "Option<T>"),
    ] {
        for written in [
            "$",
            "Map<$, S<i64>>",
            "Map<S<i64>, $>",
            "List<($, S<i64>)>",
            "fn($, S<i64>) void",
            "fn(S<i64>) $",
            "S<$>",
            "Option<$>",
        ] {
            let src = format!("{decls}fn f(k: {}) {{}}\n", written.replace('$', over));
            let found = check_source(&src).diagnostics;
            let found: Vec<(&str, &str)> = (found.iter())
                .map(|d| (d.code, &src[d.span.clone()]))
                .collect();
            assert_eq!(found, [("E0311", place)], "{over} in {written}");
        }
    }
    // One that only the alias names has no place of its own.
    let src = format!("{decls}fn f(k: Option<L>) {{}}\n");
    let found = check_source(&src).diagnostics;
    assert_eq!(found.len(), 1);
    assert_eq!(&src[found[0].span.clone()], "Option<L>");
}

#[test]
fn a_generic_type_reached_through_an_alias_only_is_built() {
    let decls = "struct Wrap<T> { v: T }
enum Both<A, B> { Both(a: A, b: B) }
enum En<A> { One(a: A) }
type W = Wrap<i64>
type V<B> = Both<Wrap<i64>, B>
type O<B> = Both<Option<i64>, B>
type E = En<Wrap<i64>>
type P = Option<Wrap<i64>>
";
    for (body, want) in [
        ("let x = W { v: 1 }", vec![]),
        ("let x = W { v: true }", vec!["E0401"]),
        ("let x = W {}", vec!["E0404"]),
        ("let x = W { v: 1 }\n let y: bool = x.v", vec!["E0401"]),
        ("let x = O.Both(Some(1), 3)", vec![]),
        ("let x = O.Both(Some(true), 3)", vec!["E0401"]),
        ("let x = V.Both(Wrap { v: 1 }, 3)", vec![]),
        ("let x = V.Both(1, 3)", vec!["E0401"]),
        ("let x = E.One(Wrap { v: 1 })", vec![]),
        ("let x = E.One(W { v: 1 })", vec![]),
        ("let x = E.One(1)", vec!["E0401"]),
        (
            "let x = P.Some(Wrap { v: 1 })\n let y: bool = x!.v",
            vec!["E0401"],
        ),
        ("let x = [W { v: 1 }]", vec![]),
    ] {
        let found = check_source(&format!("{decls}fn f() {{\n {body}\n}}\n")).diagnostics;
        let codes: Vec<&str> = found.iter().map(|d| d.code).collect();
        assert_eq!(codes, want, "{body}");
    }
}

#[test]
fn a_shared_reference_to_a_view_is_the_view() {
    let codes = |src: &str| -> Vec<&str> {
        let found = check_source(src).diagnostics.into_iter();
        found.map(|d| d.code).collect()
    };
    let decls = "type S = str
type V = &str
type R<X> = &X
type F<X> = fn(&X) void
type M<X> = &mut X
fn eat(s: String) {}
fn view(s: &str) {}
fn int(n: i64) {}
fn text() String = \"a\".toString()
";
    // Each use of `F` in one file, in both orders.
    for (first, second) in [("str", "&str"), ("&str", "str")] {
        for (given, want) in [("view", vec![]), ("int", vec!["E0401"])] {
            let src = format!(
                "{decls}fn a(k: F<{first}>) {{}}\nfn b(k: F<{second}>) {{}}\nfn g() {{\n b({given})\n}}\n"
            );
            assert_eq!(codes(&src), want, "{first} then {second}, {given}");
        }
    }
    for t in ["&str", "&S", "&V", "R<str>", "R<&str>"] {
        for (body, want) in [
            (format!("fn f(x: {t}) i64 = x"), vec!["E0401"]),
            (format!("fn f(x: {t}) &str = x"), vec![]),
            (
                format!(
                    "fn f(x: Option<{t}>) i64 {{\n match x {{\n  Some(s) => s\n  None => 0\n }}\n}}"
                ),
                vec!["E0401"],
            ),
            // The loan is that of what `s` views.
            (
                format!(
                    "fn f() {{\n let n = text()\n let s: &str = &n\n let r: {t} = &s\n eat(n)\n let z = r.len()\n}}"
                ),
                vec!["E0709"],
            ),
            (
                format!(
                    "fn f() {{\n let n = text()\n let s: &str = &n\n let r: Option<{t}> = Some(&s)\n eat(n)\n let z = r.isSome()\n}}"
                ),
                vec!["E0709"],
            ),
            (
                format!("fn f(s: &str) &str {{\n let r: {t} = &s\n r\n}}"),
                vec![],
            ),
        ] {
            assert_eq!(codes(&format!("{decls}{body}\n")), want, "{body}");
        }
    }
    for a in ["str", "&str"] {
        let call = format!("fn f<T>(x: &T) {{}}\nfn g(s: &str) {{ f<{a}>(&s) }}\n");
        assert_eq!(codes(&call), Vec::<&str>::new(), "{a}");
    }
    for t in ["&mut str", "&mut S", "&mut V", "M<str>", "M<&str>"] {
        let give =
            |v: &str| format!("{decls}fn f(x: {t}) {{}}\nfn g() {{\n var s = \"a\"\n f({v})\n}}\n");
        assert_eq!(codes(&give("&mut s")), Vec::<&str>::new(), "{t}");
        assert_eq!(codes(&give("s")), ["E0712"], "{t}");
        let callback =
            format!("{decls}fn f(k: fn(&str) void) {{}}\nfn g(k: fn({t}) void) {{ f(k) }}\n");
        assert_eq!(codes(&callback), ["E0401"], "{t}");
    }
}

#[test]
fn a_field_keeps_what_is_known_of_a_type_argument() {
    let decls = "struct P { n: i64 }
struct W<T> { f: List<T>, o: Option<T> }
";
    for (body, want) in [
        (
            "fn f(x: W<List<(i64, P)>>) i64 = x.f[0]",
            "expected i64, found List<(i64, P)>",
        ),
        (
            "fn f(x: W<Option<&P>>) i64 = x.o",
            "expected i64, found Option<Option<_>>",
        ),
    ] {
        let found = check_source(&format!("{decls}{body}\n")).diagnostics;
        let found = found.iter().find(|d| d.code == "E0401");
        let message = found.map_or("", |d| d.message.as_str());
        assert_eq!(message, format!("mismatched types: {want}"), "{body}");
    }
}

#[test]
fn a_result_refers_as_its_type_says() {
    let codes = |src: &str| -> Vec<&str> {
        let found = check_source(src).diagnostics.into_iter();
        found.map(|d| d.code).collect()
    };
    let decls = "struct W<T> { v: T }
type V = &str
type F<X> = fn(&String) X
type G<X> = fn(&String) &X
type M<X> = fn(&String) &mut X
";
    let view = ["str", "&str", "V"];
    let texts = ["fn(&String) str", "fn(&String) &str", "fn(&String) V"];
    let aliases = ["F<str>", "F<&str>", "F<V>", "G<str>", "G<&str>"];
    let exclusive = ["fn(&String) &mut str", "M<str>", "M<&str>", "M<V>"];
    let all = || texts.iter().chain(&aliases);
    for given in all() {
        for taken in all() {
            for seen in view {
                // An unrelated use of the alias, before and after.
                let seen = format!("fn seen(a: F<{seen}>, b: G<{seen}>, c: M<{seen}>) {{}}\n");
                let pass =
                    format!("fn take(k: W<{taken}>) {{}}\nfn pass(k: W<{given}>) {{ take(k) }}\n");
                for src in [
                    format!("{decls}{seen}{pass}"),
                    format!("{decls}{pass}{seen}"),
                ] {
                    assert_eq!(codes(&src), [""; 0], "{src}");
                }
            }
        }
        for taken in exclusive {
            let src =
                format!("{decls}fn take(k: {taken}) {{}}\nfn pass(k: {given}) {{ take(k) }}\n");
            assert_eq!(codes(&src), ["E0401"], "{src}");
            let src =
                format!("{decls}fn take(k: {given}) {{}}\nfn pass(k: {taken}) {{ take(k) }}\n");
            assert_eq!(codes(&src), [""; 0], "{src}");
        }
    }
    for t in ["&mut str", "&mut &str", "&mut V"] {
        let src = format!("{decls}fn f(x: {t}) i64 = x\n");
        assert_eq!(codes(&src), ["E0401"], "{t}");
    }
    // A view assigned from a call borrows what the call was given.
    for t in view {
        let decls =
            format!("type V = &str\nfn first(s: &String) {t} = s\nfn eat(s: String) {{}}\n");
        let body = |eaten: &str| {
            format!(
                "fn f(a: String, b: String) {{\n var r: &str = &a\n r = first(&b)\n eat({eaten})\n let n = r.len()\n}}\n"
            )
        };
        assert_eq!(codes(&format!("{decls}{}", body("a"))), [""; 0], "{t}");
        assert_eq!(codes(&format!("{decls}{}", body("b"))), ["E0709"], "{t}");
    }
    // A call gives a shared view either way.
    for t in view {
        let decls = format!(
            "type V = &str\nfn first(s: &String) {t} = s\nfn take(x: &mut str) {{}}\nfn run(f: fn(&String) &mut str) {{}}\n"
        );
        for body in [
            "fn f(s: String) { take(first(&s)) }",
            "fn f(s: String) { let x: &mut str = first(&s) }",
            "fn f(s: &String) &mut str = first(s)",
            "fn f() { run(first) }",
            "fn f() { run(s => first(s)) }",
        ] {
            assert_eq!(codes(&format!("{decls}{body}\n")), ["E0401"], "{t}: {body}");
        }
    }
    for t in view {
        let src = format!(
            "fn first(s: &String) {t} = s\nfn eat(s: String) {{}}\nfn f(s: String) {{\n let a = first(&s)\n eat(s)\n let n = a.len()\n}}\n"
        );
        assert_eq!(codes(&format!("type V = &str\n{src}")), ["E0709"], "{t}");
    }
}

#[test]
fn a_type_over_a_limit_beside_an_alias_is_reported_where_it_is_written() {
    let decls = "pub struct S<T> { next: List<S<List<T>>> }\npub type A = (i64, i64)\n";
    let lib = format!("{decls}pub fn f(x: &(A, S<i64>)) {{ let y: (A, S<i64>) = x }}\n");
    let main = "import app.lib\nfn g(x: &(lib.A, lib.S<i64>)) { let y: (lib.A, lib.S<i64>) = x }\n";
    let sources = [("lib", lib.as_str()), ("main", main)].map(|(name, src)| ModuleSource {
        path: format!("{name}.mob"),
        package: "app".into(),
        name: name.to_string(),
        src: src.to_string(),
    });
    let found = crate::check_package(&sources);
    for ((m, source), want) in found.iter().zip(&sources).zip(["S<i64>", "lib.S<i64>"]) {
        let found: Vec<_> = (m.diagnostics.iter())
            .map(|d| (d.code, &source.src[d.span.clone()]))
            .collect();
        assert_eq!(found, [("E0311", want)]);
    }
}

#[test]
fn many_types_over_a_limit_are_found_in_one_reading() {
    let steps = |n: usize| {
        let (mut decls, mut types) = (String::new(), Vec::new());
        for i in 0..n {
            decls += &format!("struct P{i} {{ a: i64 }}\n");
            types.push(format!("S<P{i}>"));
        }
        let src = format!(
            "struct S<T> {{ next: List<S<List<T>>> }}\n{decls}fn f(x: fn({}) void) {{}}\n",
            types.join(", ")
        );
        STEPS.set(0);
        assert_eq!(check_source(&src).diagnostics.len(), n);
        STEPS.get()
    };
    let (few, many) = (steps(20), steps(80));
    assert!(many <= few * 5, "{few} steps for 20 types, {many} for 80");
}

#[test]
fn an_alias_says_the_same_at_each_use() {
    let found = |src: &str| -> Vec<&str> {
        let found = check_source(src).diagnostics;
        found.into_iter().map(|d| d.code).collect()
    };
    let twice = "error X { A }\ntype R<T> = X | X!T\nfn f() R<i64> { 1 }\nfn g() R<i64> { 2 }\n";
    assert_eq!(found(twice), ["W0801", "W0801"]);
    // What is wrong in an argument is said there only.
    let argument = "error X { A }\ntype R<T> = Option<T>\nfn f(a: R<X | X!i64>) {}\nfn g(a: R<X | X!i64>) {}\n";
    assert_eq!(found(argument), ["W0801", "W0801"]);
    // What it makes wrong in the alias is said too.
    let both = "error X { A }\ntype R<T> = X!T\nfn f(a: R<X | X!i64>) {}\n";
    assert_eq!(found(both), ["E0401", "W0801"]);
    // `Self` in an alias is an error, and stands for no type at a use.
    let own = "struct A { x: i64 }
struct B { y: i64 }
type Me = List<Self>
impl A { fn a(self: &Self, v: Me) i64 { v[0].x } }
impl B { fn b(self: &Self, v: Me) i64 { v[0].y } }
";
    assert_eq!(found(own), ["E0308"]);
}
