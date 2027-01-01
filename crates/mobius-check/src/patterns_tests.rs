//! Every kind of pattern against every kind of value, in every place.

use mobius_syntax::{MobiusLanguage, SyntaxKind as K};
use rowan::Language;

use crate::check_source;

const ITEMS: &str = "enum C { A, B(v: i64) }
enum Other { Z, Y(v: i64) }
error Bad { E1, E2(n: i64) }
struct P { n: i64, c: char }
distinct Id = u8
";

/// The types of the values, each with what it is to a pattern.
const VALUES: &[(&str, &str)] = &[
    ("i64", "int"),
    ("u8", "int"),
    ("Id", "int"),
    ("f64", "f64"),
    ("bool", "bool"),
    ("char", "char"),
    ("&str", "str"),
    ("String", "str"),
    ("C", "C"),
    ("Option<i64>", "Option"),
    ("Bad!i64", "union"),
    ("P", "P"),
    ("(i64, char)", "pair"),
    ("List<i64>", "list"),
    ("[]i64", "list"),
    ("[2]i64", "list"),
    ("Map<char, i64>", "map"),
];

/// A pattern of each kind, the values it can match, and whether it matches
/// every one of them.
const PATTERNS: &[(K, &str, &str, bool)] = &[
    (K::WILDCARD_PAT, "_", "any", true),
    (K::IDENT_PAT, "x", "any", true),
    (K::IDENT_PAT, "A", "C", false),
    (K::IDENT_PAT, "None", "Option", false),
    (K::LITERAL_PAT, "7", "int", false),
    (K::LITERAL_PAT, "1.5", "f64", false),
    (K::LITERAL_PAT, "true", "bool", false),
    (K::LITERAL_PAT, "'c'", "char", false),
    (K::LITERAL_PAT, "\"s\"", "str", false),
    (K::RANGE_PAT, "1..=3", "int", false),
    (K::RANGE_PAT, "0.5..1.5", "f64", false),
    (K::RANGE_PAT, "'a'..='z'", "char", false),
    (K::CASE_PAT, "B(x)", "C", false),
    (K::CASE_PAT, "B(7)", "C", false),
    (K::CASE_PAT, "B('c')", "", false),
    (K::CASE_PAT, "Y(x)", "", false),
    (K::CASE_PAT, "Some(7)", "Option", false),
    (K::CASE_PAT, "Some('c')", "", false),
    (K::OK_PAT, "ok(7)", "union", false),
    (K::OK_PAT, "ok('c')", "", false),
    (K::ERROR_CASE_PAT, "error.E1", "union", false),
    (K::ERROR_CASE_PAT, "error.E2('c')", "", false),
    (K::ERROR_BIND_PAT, "error e", "union", false),
    (K::STRUCT_PAT, "{ n, c }", "P", true),
    (K::STRUCT_PAT, "{ n }", "", true),
    (K::REST_PAT, "{ n, .. }", "P", true),
    (K::FIELD_PAT, "{ n: 7, .. }", "P", false),
    (K::FIELD_PAT, "{ n: 'c', .. }", "", false),
    (K::FIELD_PAT, "{ nope, .. }", "", true),
    (K::TUPLE_PAT, "(x, y)", "pair", true),
    (K::TUPLE_PAT, "(7, 'c')", "pair", false),
    (K::TUPLE_PAT, "('c', 7)", "", false),
    (K::TUPLE_PAT, "(x, y, z)", "", true),
    (K::SLICE_PAT, "[7, ..]", "list", false),
    (K::SLICE_PAT, "['c', ..]", "", false),
    (K::OR_PAT, "7 | 8", "int", false),
    (K::OR_PAT, "7 | 'c'", "", false),
];

/// A program for each node that holds a pattern: `@` is the pattern, `#` the type
/// of its value and `$` where its names are in scope. With `true`, the pattern
/// has to match every value.
const PLACES: &[(K, bool, &str)] = &[
    (
        K::MATCH_ARM,
        false,
        "fn f(v: #) { match v { @ => { $ }, _ => { } } }",
    ),
    (
        K::MATCH_ARM,
        false,
        "fn f(v: &#) { match v { @ => { $ }, _ => { } } }",
    ),
    (
        K::MATCH_ARM,
        false,
        "fn f(v: #) { match &v { @ => { $ }, _ => { } } }",
    ),
    (K::LET_COND, false, "fn f(v: #) { if let @ = v { $ } }"),
    (K::LET_COND, false, "fn f(v: &#) { if let @ = v { $ } }"),
    (
        K::LET_COND,
        false,
        "fn f(v: #) { while let @ = v { $\n return } }",
    ),
    (
        K::LET_COND,
        false,
        "fn f(v: &#) { while let @ = v { $\n return } }",
    ),
    (K::LET_STMT, true, "fn f(v: #) { let @ = v\n $ }"),
    (K::VAR_STMT, true, "fn f(v: #) { var @ = v\n $ }"),
    (K::FOR_EXPR, true, "fn f(vs: List<#>) { for @ in vs { $ } }"),
    (K::PARAM, true, "fn f(@: #) { $ }"),
    (
        K::LAMBDA_PARAM,
        true,
        "fn f() { let g = (@: #) => { $\n 1 } }",
    ),
];

/// The codes of the program for `place`. None when the type cannot be written
/// there: `&&str` is none, and `&E!T` is `(&E)!T`.
fn codes_in(place: &str, pattern: &str, ty: &str, body: &str) -> Option<Vec<&'static str>> {
    if place.contains("&#") && (ty.starts_with('&') || ty.contains('!')) {
        return None;
    }
    let program = place.replace('@', pattern).replace('#', ty);
    Some(codes(&format!("{ITEMS}{}\n", program.replace('$', body))))
}

fn codes(src: &str) -> Vec<&'static str> {
    let found = check_source(src).diagnostics;
    let errors = found
        .iter()
        .filter(|d| d.severity == mobius_diagnostics::Severity::Error);
    errors.map(|d| d.code).collect()
}

fn holders() -> impl Iterator<Item = K> {
    (K::SOURCE_FILE as u16..K::__LAST as u16)
        .map(|raw| MobiusLanguage::kind_from_raw(rowan::SyntaxKind(raw)))
}

#[test]
fn every_pattern_is_compared_with_every_value() {
    for kind in holders().filter(|k| format!("{k:?}").ends_with("_PAT")) {
        assert!(PATTERNS.iter().any(|p| p.0 == kind), "{kind:?}");
    }
    let mut wrong = Vec::new();
    for &(_, whole, place) in PLACES {
        for &(_, pattern, fits, matches_all) in PATTERNS {
            for &(ty, value) in VALUES.iter().filter(|_| matches_all || !whole) {
                let Some(found) = codes_in(place, pattern, ty, "") else {
                    continue;
                };
                // E0703 and E0807 are about the value, not the pattern.
                let compared = ["E0101", "E0401", "E0501", "E0503", "E0308"];
                let refused = found.iter().any(|c| compared.contains(c));
                if refused == (fits == "any" || fits == value) {
                    wrong.push(format!("{place} {pattern} {ty}: {found:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// A new place for patterns needs a program in `PLACES`, and a call of
/// `lower_pattern` or `check_binding_pattern`.
#[test]
fn every_place_for_a_pattern_has_a_program() {
    let grammar = include_str!("../../mobius-syntax/src/grammar.rs");
    // The last one is a field of a struct pattern.
    assert_eq!(grammar.matches(" pattern(p);").count(), 6 + 1);
    let mut found = Vec::new();
    for (holder, _, place) in PLACES {
        let program = place
            .replace('@', "(x, y)")
            .replace('#', "i64")
            .replace('$', "");
        let root = mobius_syntax::parse(&program).syntax();
        let pattern = root.descendants().find(|n| n.kind() == K::TUPLE_PAT);
        assert_eq!(pattern.unwrap().parent().unwrap().kind(), *holder);
        if !found.contains(holder) {
            found.push(*holder);
        }
    }
    // `let` and `var` are parsed in one place.
    assert_eq!(found.len(), 6 + 1);
}

#[test]
fn names_bound_by_a_pattern_have_their_type() {
    for (ty, pattern, matches_all) in [
        ("P", "{ n: k, .. }", true),
        ("(char, i64)", "(_, k)", true),
        ("((char, i64), bool)", "((_, k), _)", true),
        ("(P, bool)", "({ n: k, .. }, _)", true),
        ("List<i64>", "[k, ..]", false),
        ("List<P>", "[{ n: k, .. }, ..]", false),
        ("Option<i64>", "Some(k)", false),
        ("C", "B(k)", false),
        ("Bad!i64", "ok(k)", false),
        ("Bad!i64", "error.E2(k)", false),
        ("(i64, C)", "(k, A) | (k, B(_))", false),
    ] {
        for &(_, _, place) in PLACES.iter().filter(|p| matches_all || !p.1) {
            for (want, expected) in [("i64", &[][..]), ("char", &["E0401"])] {
                let found = codes_in(place, pattern, ty, &format!("let w: {want} = k"));
                let found = found.unwrap_or(expected.to_vec());
                assert_eq!(found, expected, "{place} {pattern} {ty} {want}");
            }
        }
    }
    // A field by its own name.
    for &(_, _, place) in PLACES {
        let found = codes_in(place, "{ n, .. }", "P", "let w: char = n");
        assert_eq!(found.unwrap(), ["E0401"], "{place}");
    }
}

#[test]
fn a_literal_on_a_distinct_type_is_in_the_range_of_its_base() {
    for (pattern, expected) in [
        ("0", &[][..]),
        ("255", &[]),
        ("256", &["E0101"]),
        ("-1", &["E0101"]),
        ("1..=255", &[]),
        ("1..=256", &["E0101"]),
        ("1.5", &["E0401"]),
    ] {
        for ty in ["Id", "u8", "&Id"] {
            let src = format!("{ITEMS}fn f(v: {ty}) i64 = match v {{ {pattern} => 1, _ => 2 }}\n");
            assert_eq!(codes(&src), expected, "{src}");
        }
    }
}

#[test]
fn a_name_is_a_case_only_where_a_pattern_may_fail() {
    for (body, expected) in [
        ("if let A = n { }", &["E0501"][..]),
        ("while let A = n { }", &["E0501"]),
        ("match n { A => { } }", &["E0501"]),
        ("match (n, n) { (A, _) => { } }", &["E0501"]),
        ("let A = n\n let w: i64 = A", &[]),
        ("let (A, B) = (n, 'c')\n let w: i64 = A", &[]),
        ("for A in [n] { let w: i64 = A }", &[]),
        // The case of its own enum cannot match every value.
        ("let A = c", &["E0501"]),
        ("let (A, k) = (c, n)", &["E0501"]),
        ("for A in [c] { }", &["E0501"]),
        ("let B = c", &[]),
    ] {
        let src = format!("{ITEMS}fn f(n: i64, c: C) {{\n {body}\n}}\n");
        assert_eq!(codes(&src), expected, "{src}");
    }
    let found = check_source(&format!("{ITEMS}fn f(n: i64) {{ if let A = n {{ }} }}\n"));
    assert!(found.diagnostics[0].notes[0].contains("use another name"));
}

#[test]
fn a_pattern_that_cannot_match_is_an_error() {
    for (src, expected) in [
        (
            "fn f(n: i64) &str = match n { 'a'..='z' => \"letter\", _ => \"other\" }",
            "E0401",
        ),
        ("fn f(n: i64) { if let A = n { } }", "E0501"),
        (
            "fn f(p: P) i64 = match p { { f: x, .. } => 1, _ => 2 }",
            "E0308",
        ),
        ("fn f(m: Map<char, i64>) { for (k, 'c') in m { } }", "E0401"),
        (
            "fn f(xs: List<i64>) { for (i, 'c') in xs.enumerate() { } }",
            "E0401",
        ),
        (
            "fn f(xs: List<P>) { let g = xs.map(({ n: 'c', .. }) => 1) }",
            "E0401",
        ),
    ] {
        assert_eq!(codes(&format!("{ITEMS}{src}\n")), [expected], "{src}");
    }
}

/// A lowercase case of an enum in another module is no case here.
#[test]
fn a_case_of_another_module_does_not_take_a_name() {
    let module = |name: &str, src: &str| crate::ModuleSource {
        path: format!("{name}.mob"),
        package: "app".to_string(),
        name: name.to_string(),
        src: src.to_string(),
    };
    for (name, expected) in [("red", &[][..]), ("Blue", &["E0501"])] {
        let main =
            format!("import app.m\nfn f(o: Option<i64>) {{ if let Some({name}) = o {{ }} }}\n");
        let found = crate::check_package(&[
            module("main", &main),
            module("m", "enum Color { red, Blue }\n"),
        ]);
        let found: Vec<_> = found
            .iter()
            .flat_map(|r| &r.diagnostics)
            .map(|d| d.code)
            .collect();
        assert_eq!(found, expected, "{name}");
    }
}
