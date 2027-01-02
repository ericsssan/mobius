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

/// A type with patterns that cover it, none of which covers what another does.
#[derive(Clone)]
struct Covered {
    ty: String,
    items: String,
    patterns: Vec<String>,
}

impl Covered {
    fn new(ty: &str, patterns: &[&str]) -> Self {
        Self {
            ty: ty.to_string(),
            items: String::new(),
            patterns: patterns.iter().map(ToString::to_string).collect(),
        }
    }

    /// A type of kind `kind` around this one. None where its parts have no type
    /// of their own: a tuple right inside a case.
    fn inside(&self, kind: &str) -> Option<Self> {
        let name = format!("N{}", self.items.matches('\n').count());
        let Self { ty, patterns, .. } = self;
        let each = |f: &dyn Fn(&String) -> String| patterns.iter().map(f).collect::<Vec<_>>();
        let (new, item, patterns) = match kind {
            "struct" => {
                let mut all = each(&|p| format!("{{ t: {p}, .. }}"));
                all[0] = format!("{{ n: _, t: {} }}", patterns[0]);
                let item = format!("struct {name} {{ t: {ty}, n: i64 }}\n");
                (name, item, all)
            }
            "tuple" => {
                let mut all = each(&|p| format!("({p}, true)"));
                all.extend(each(&|p| format!("({p}, false)")));
                (format!("({ty}, bool)"), String::new(), all)
            }
            "slices" => {
                let all = each(&|p| format!("([..], {p}, [..])"));
                (format!("(List<i64>, {ty}, [2]i64)"), String::new(), all)
            }
            _ if ty.starts_with('(') => return None,
            "Option" => {
                let mut all = each(&|p| format!("Some({p})"));
                all.push("None".to_string());
                (format!("Option<{ty}>"), String::new(), all)
            }
            "union" if ty.contains('!') => return None,
            "union" => {
                let mut all = each(&|p| format!("ok({p})"));
                all.extend(["error.E1".to_string(), "error.E2(_)".to_string()]);
                (format!("Bad!{ty}"), String::new(), all)
            }
            _ => {
                let mut all = each(&|p| format!("One({p})"));
                all.extend(each(&|p| format!("Two(_, {p})")));
                let item = format!("enum {name} {{ One(a: {ty}), Two(a: i64, b: {ty}) }}\n");
                (name, item, all)
            }
        };
        Some(Self {
            ty: new,
            items: format!("{}{item}", self.items),
            patterns,
        })
    }
}

#[test]
fn a_match_covers_its_value_when_the_parts_do_together() {
    let bases = [
        Covered::new("C", &["A", "B(_)"]),
        Covered::new("bool", &["true", "false"]),
    ];
    let mut level = bases.to_vec();
    let mut checked = 0;
    for _ in 0..3 {
        let kinds = ["struct", "tuple", "slices", "Option", "union", "case"];
        level = level
            .iter()
            .flat_map(|t| kinds.iter().filter_map(|k| t.inside(k)))
            .collect();
        for Covered {
            ty,
            items,
            patterns,
        } in &level
        {
            let mut src = format!("{ITEMS}{items}");
            let first = src.lines().count();
            // All of them, then all but one.
            for left_out in std::iter::once(None).chain((0..patterns.len()).map(Some)) {
                let arms = (patterns.iter().enumerate())
                    .filter(|(i, _)| Some(*i) != left_out)
                    .map(|(_, p)| format!("{p} => 1"));
                let arms = arms.collect::<Vec<_>>().join(", ");
                // `&E!T` is `(&E)!T`. A case in a struct in a borrowed tuple
                // is taken for a name that moves.
                let owned = ty.contains('!') || (ty.starts_with('(') && items.contains("struct"));
                let borrowed = if owned { ty } else { &format!("&{ty}") };
                for of in [ty, borrowed] {
                    src += &format!("fn f{checked}(v: {of}) i64 = match v {{ {arms} }}\n");
                    checked += 1;
                }
            }
            let found = check_source(&src);
            let mut refused = Vec::new();
            for d in &found.diagnostics {
                assert_eq!(d.code, "E0501", "{}: {src}", d.message);
                refused.push(src[..d.span.start].matches('\n').count() - first);
            }
            let wanted: Vec<usize> = (2..2 + 2 * patterns.len()).collect();
            assert_eq!(refused, wanted, "{ty}: {src}");
        }
    }
    assert!(checked > 3_000, "{checked}");
}

/// A slice pattern covers its value only when it takes every length. The length
/// of an array is not checked where a value is given, so it does not count.
#[test]
fn a_slice_pattern_covers_what_has_any_length() {
    for (ty, pattern, covers) in [
        ("List<i64>", "[..]", true),
        ("List<i64>", "[...rest]", true),
        ("List<i64>", "[x, ..]", false),
        ("List<i64>", "[x, y]", false),
        ("List<i64>", "[]", false),
        ("[]i64", "[..]", true),
        ("[]i64", "[_, _]", false),
        ("[2]i64", "[..]", true),
        ("&[2]i64", "[..]", true),
        ("[2]i64", "[p, q]", false),
        ("[2]i64", "[p, ..]", false),
    ] {
        let arms = format!("({pattern}, true) => 1, ({pattern}, false) => 2");
        let src = format!("fn f(v: {ty}, b: bool) i64 = match (v, b) {{ {arms} }}\n");
        let expected: &[&str] = if covers { &[] } else { &["E0501"] };
        assert_eq!(codes(&src), expected, "{ty}: {pattern}");
    }
    let field = |arms: &str| match_codes("struct L { l: List<i64>, b: bool }", "L", arms);
    let one = "{ l: [..], b: true } => 1";
    assert_eq!(field(&format!("{one}, {{ l: [..], .. }} => 2")), [""; 0]);
    assert_eq!(field(one), ["E0501"]);
    let case = |arms: &str| match_codes("enum E { X(l: List<i64>, b: bool) }", "E", arms);
    let all = "X([..], true) => 1, X([..], false) => 2";
    assert_eq!(case(all), [""; 0]);
    assert_eq!(case(&format!("{all}, X([], _) => 3")), ["W0502"]);
    assert_eq!(case("X([..], true) => 1, X([_, ..], _) => 2"), ["E0501"]);
}

#[test]
fn a_literal_in_a_part_covers_nothing() {
    for (ty, arms) in [
        ("P", "{ n: 1, .. } => 1, { n: 2..=9, c: _ } => 2"),
        ("(i64, C)", "(7, A) => 1, (_, B(_)) => 2"),
        ("Option<P>", "Some({ c: 'c', .. }) => 1, None => 2"),
        ("(i64, i64)", "(1, x) => return 1"),
    ] {
        let src = |rest: &str| format!("{ITEMS}fn f(v: {ty}) i64 = match v {{ {arms}{rest} }}\n");
        assert_eq!(codes(&src("")), ["E0501"], "{ty}");
        assert_eq!(codes(&src(", _ => 3")), [""; 0], "{ty}");
    }
    // A guard may fail.
    let arms = "{ c: A, .. } if true => 1, { c: B(_), .. } => 2";
    let src =
        format!("{ITEMS}struct S {{ c: C, n: i64 }}\nfn f(v: S) i64 = match v {{ {arms} }}\n");
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn a_field_is_named_once_in_a_pattern() {
    for pattern in [
        "{ n: 1, n: _, .. }",
        "{ n: _, n: 1, .. }",
        "{ n, n: m, c }",
        "{ n, c, n }",
    ] {
        for body in [
            format!("match v {{ {pattern} => {{}}, _ => {{}} }}"),
            format!("if let {pattern} = v {{}}"),
        ] {
            let src = format!("{ITEMS}fn f(v: P) {{ {body} }}\n");
            assert_eq!(codes(&src), ["E0310"], "{body}");
        }
    }
    for body in [
        "fn f(v: P) { let { n, n: m, .. } = v }",
        "fn f({ n, n: m, .. }: P) {}",
    ] {
        assert_eq!(codes(&format!("{ITEMS}{body}\n")), ["E0310"], "{body}");
    }
}

/// All codes, warnings too, of a match with `arms` on a value of type `ty`.
fn match_codes(items: &str, ty: &str, arms: &str) -> Vec<&'static str> {
    let src = format!("{ITEMS}{items}\nfn f(v: {ty}) i64 = match v {{ {arms} }}\n");
    let found = check_source(&src).diagnostics;
    found.iter().map(|d| d.code).collect()
}

/// A tuple or a set inside a case has no type of its own. Beside one, a match is
/// complete only when it is so without a look into structs and `bool`s.
#[test]
fn a_part_of_unknown_type_does_not_make_a_match_complete() {
    let items = "enum D { L(x: i64), M(x: i64) }
struct S { c: C, b: bool }
struct G { d: D }
enum E { X(a: Option<(i64, bool)>, b: bool, s: S, g: G), Y }
struct H { a: Option<(i64, bool)>, b: bool }";
    for (ty, arms, want) in [
        // `X(Some(_), ..)` is missing.
        (
            "E",
            "Y => 1, X(None, true, _, _) => 2, X(None, false, _, _) => 3",
            "E0501",
        ),
        (
            "E",
            "Y => 1, X(None, _, { b: true, .. }, _) => 2, X(None, _, { b: false, .. }, _) => 3",
            "E0501",
        ),
        (
            "E",
            "Y => 1, X(None, _, _, { d: L(_) }) => 2, X(None, _, _, { d: M(_) }) => 3",
            "E0501",
        ),
        (
            "E",
            "Y => 1, X(Zed, true, _, _) => 2, X(Zed, false, _, _) => 3",
            "E0501",
        ),
        (
            "E",
            "Y => 1, X(None, true, _, _) => 2, X(None, false, _, _) => 3, X(Some(_), false, _, _) => 4",
            "E0501",
        ),
        // Right ones, also when a part that is known is covered by names.
        ("E", "Y => 1, X(None, ..) => 2, X(Some(_), ..) => 3", ""),
        (
            "E",
            "Y => 1, X(None, _, { c: A, .. }, _) => 2, X(None, _, { c: B(_), .. }, _) => 3, X(_, ..) => 4",
            "",
        ),
        (
            "E",
            "Y => 1, X(_, _, { c: A, .. }, _) => 2, X(Some(_), ..) => 3, X(None, ..) => 4",
            "",
        ),
        (
            "E",
            "Y => 1, X(None, true, _, _) => 2, X(None, false, _, _) => 3, X(..) => 4",
            "",
        ),
        ("Option<(bool, i64)>", "Some((x, y)) => 1, None => 2", ""),
        ("Option<P>", "Some({ n, c }) => 1, None => 2", ""),
        (
            "Option<(P, i64)>",
            "Some(({ n, .. }, _)) => 1, None => 2",
            "",
        ),
        (
            "Option<(C, i64)>",
            "Some((A, _)) => 1, Some((B, _)) => 2, None => 3",
            "",
        ),
        // A match on a struct is refused when a value is missing for sure.
        (
            "H",
            "{ a: Some(_), b: true } => 1, { a: None, b: true } => 2",
            "E0501",
        ),
        (
            "H",
            "{ a: Some(_), .. } => 1, { a: None, b: true } => 2, { a: None, b: false } => 3",
            "",
        ),
        (
            "H",
            "{ a: Some((1, _)), .. } => 1, { a: Some((_, _)), .. } => 2, { a: None, .. } => 3",
            "",
        ),
    ] {
        let found = match_codes(items, ty, arms);
        assert_eq!(found.join(" "), want, "{arms}");
    }
}

#[test]
fn a_part_without_values_needs_no_arm() {
    let items = "enum Z {}
enum Y { One(z: Z), Two(n: never), Three }
struct S { z: Z, b: bool }
struct T { y: Y, b: bool }
struct R { r: List<R>, b: bool }";
    for (ty, arms, want) in [
        ("S", "", ""),
        ("&S", "", ""),
        ("(never, bool)", "", ""),
        ("(never, bool)", "(_, true) => 1", ""),
        ("S", "{ b: true, .. } => 1", ""),
        ("T", "{ y: Three, .. } => 1", ""),
        ("T", "{ y: Three, b: true } => 1", "E0501"),
        ("Y", "Three => 1", ""),
        ("Y", "One(_) => 1", "E0501"),
        ("Option<S>", "None => 1", ""),
        ("Option<S>", "Some(_) => 1", "E0501"),
        ("R", "{ b: true, .. } => 1", "E0501"),
    ] {
        assert_eq!(match_codes(items, ty, arms).join(" "), want, "{ty}: {arms}");
    }
}

/// A last arm for everything is enough however large the match is. Without one,
/// a match over the limit is refused, never accepted, also when it is complete.
#[test]
fn a_match_too_large_to_check_needs_an_arm_for_the_rest() {
    for (flags, fits) in [(8, true), (30, false)] {
        let fields: Vec<String> = (0..=flags).map(|i| format!("f{i}: bool")).collect();
        let fields = fields.join(", ");
        let items = format!("struct S {{ {fields} }}\nenum E {{ X({fields}), Y }}");
        // Each flag is the same as the last one, or all of them differ from it.
        let mut rows = Vec::new();
        for (value, other) in [("true", "false"), ("false", "true")] {
            rows.extend((0..flags).map(|i| vec![(i, value), (flags, value)]));
            let differ = (0..flags).map(|i| (i, value));
            rows.push(differ.chain([(flags, other)]).collect());
        }
        let in_struct = rows.iter().map(|row| {
            let parts: Vec<_> = row.iter().map(|(i, v)| format!("f{i}: {v}")).collect();
            format!("{{ {}, .. }} => 1", parts.join(", "))
        });
        let in_case = rows.iter().map(|row| {
            let mut parts = vec!["_"; flags + 1];
            row.iter().for_each(|&(i, v)| parts[i] = v);
            format!("X({}) => 1", parts.join(", "))
        });
        let in_case = in_case.chain(["Y => 1".to_string()]);
        for (ty, mut arms) in [
            ("S", in_struct.collect::<Vec<_>>()),
            ("E", in_case.collect()),
        ] {
            let check = |arms: &[String]| {
                let arms = arms.join(", ");
                let src = format!("{items}\nfn f(v: {ty}) i64 = match v {{ {arms} }}\n");
                check_source(&src).diagnostics
            };
            let found = check(&arms);
            if fits {
                assert!(found.is_empty(), "{ty}: {found:?}");
                arms.remove(3);
                let found = check(&arms);
                assert!(found[0].message.contains("not exhaustive"), "{found:?}");
                continue;
            }
            let [d] = found.as_slice() else {
                panic!("{ty}: {found:?}");
            };
            assert_eq!(d.code, "E0501");
            assert!(d.message.contains("too large to check"), "{}", d.message);
            for at in [0, 3, arms.len()] {
                let mut arms = arms.clone();
                arms.insert(at, "_ => 2".to_string());
                let found = check(&arms);
                assert!(found.iter().all(|d| d.code == "W0502"), "{ty}: {found:?}");
            }
        }
    }
}

/// Each case is checked against its own rows, so the work does not grow with
/// the square of the cases.
#[test]
fn the_rows_of_the_other_cases_do_not_count() {
    let names = |of: &dyn Fn(usize) -> String| (0..900).map(of).collect::<Vec<_>>();
    let fields = (0..15).map(|i| format!("f{i}: bool")).collect::<Vec<_>>();
    let cases = names(&|i| format!("C{i}({})", fields.join(", ")));
    let rest = ", _".repeat(14);
    let arms = [true, false].map(|b| {
        let each = names(&|i| format!("C{}({b}{rest}) | C{}({b}{rest}) => 1", 2 * i, 2 * i + 1));
        each[..450].join(", ")
    });
    let items = format!("enum E {{ {} }}\n", cases.join(", "));
    assert_eq!(match_codes(&items, "E", &arms.join(", ")), [""; 0]);
}

/// The rows that alternatives make are counted before they are built, and what
/// was found before the limit is still said.
#[test]
fn alternatives_count_as_the_rows_they_make() {
    let many = vec!["One"; 120].join(" | ");
    let columns = vec![format!("({many})"); 4].join(", ");
    let arms = format!("Y => 1, Y => 2, X({columns}, true) => 3, X({columns}, false) => 4");
    let items = "enum K { One }\nenum E { X(a: K, b: K, c: K, d: K, e: bool), Y }\n";
    assert_eq!(match_codes(items, "E", &arms), ["E0501", "W0502"]);
}

#[test]
fn a_missing_part_is_named_and_the_fix_adds_it() {
    let src = format!(
        "{ITEMS}struct S {{ c: C, t: (bool, i64) }}\nfn f(v: &S) i64 = match v {{\n    {{ c: A, .. }} => 1\n    {{ t: (true, _), .. }} => 2\n}}\n"
    );
    let found = check_source(&src);
    let d = &found.diagnostics[0];
    let missing = "{ c: B(..), t: (false, _) }";
    assert_eq!(
        d.message,
        format!("match on struct `S` is not exhaustive: missing `{missing}`")
    );
    let edit = &d.fixes[0].edits[0];
    assert!(edit.replacement.contains(missing), "{}", edit.replacement);
    let mut fixed = src.clone();
    fixed.replace_range(edit.span.clone(), &edit.replacement.replace("todo()", "3"));
    assert_eq!(codes(&fixed), [""; 0], "{fixed}");
}

#[test]
fn only_the_last_value_of_a_range_has_to_fit() {
    for (ty, bits, signed) in [
        ("i8", 7, true),
        ("i16", 15, true),
        ("i32", 31, true),
        ("i64", 63, true),
        ("isize", 63, true),
        ("i128", 127, true),
        ("u8", 8, false),
        ("u16", 16, false),
        ("u32", 32, false),
        ("u64", 64, false),
        ("usize", 64, false),
    ] {
        let above = 1u128 << bits;
        let (max, over) = (above - 1, above + 1);
        let (min, under) = match signed {
            true => (format!("-{above}"), format!("-{over}")),
            false => ("0".to_string(), "-1".to_string()),
        };
        for (range, fits) in [
            (format!("{min}..{above}"), true),
            (format!("{max}..{above}"), true),
            (format!("{min}..={max}"), true),
            (format!("{min}..{min}"), true),
            (format!("{min}..{over}"), false),
            (format!("{min}..={above}"), false),
            (format!("{above}..{above}"), false),
            (format!("{under}..{max}"), false),
            (format!("0..{under}"), false),
        ] {
            let want: &[&str] = if fits { &[] } else { &["E0101"] };
            let src = format!("fn f(n: {ty}) i64 = match n {{ {range} => 1, _ => 2 }}\n");
            assert_eq!(codes(&src), want, "{range} on {ty}");
            // A distinct type has at most 64 bits.
            if bits > 64 {
                continue;
            }
            let src =
                format!("distinct D = {ty}\nfn f(n: D) i64 = match n {{ {range} => 1, _ => 2 }}\n");
            assert_eq!(codes(&src), want, "{range} on a distinct {ty}");
        }
    }
    // One above the largest `u128` is no literal at all.
    let max = u128::MAX;
    let src = |range| format!("fn f(n: u128) i64 = match n {{ {range} => 1, _ => 2 }}\n");
    assert_eq!(codes(&src(format!("0..={max}"))), [""; 0]);
    let above = "340282366920938463463374607431768211456";
    assert_eq!(codes(&src(format!("0..{above}"))), ["E0101"]);
}

#[test]
fn parentheses_around_a_pattern_are_that_pattern() {
    let same = |place: &str, pattern: &str, ty: &str| {
        let plain = codes_in(place, pattern, ty, "");
        let inside = codes_in(place, &format!("(({pattern}))"), ty, "");
        assert_eq!(plain, inside, "{pattern} on {ty} in {place}");
    };
    for &(_, pattern, _, _) in PATTERNS {
        for (ty, _) in VALUES {
            same(PLACES[0].2, pattern, ty);
        }
        for (_, _, place) in PLACES {
            same(place, pattern, "P");
        }
    }
    for (ty, body) in [
        (
            "Option<i64>",
            "match v { ((Some((u)))) => { let n: i64 = u }, (None) => {} }",
        ),
        (
            "i64",
            "match v { ((1 | 2) | (3)) => {}, (4..5) => {}, (_) => {} }",
        ),
        ("(i64, (i64, i64))", "let ((a), ((b, c))) = v"),
        ("(i64,)", "match v { (n,) => { let m: i64 = n } }"),
        ("()", "match v { () => {} }"),
    ] {
        let src = format!("fn f(v: {ty}) {{\n    {body}\n}}\n");
        assert_eq!(codes(&src), [""; 0], "{body}");
    }
    assert_eq!(codes("fn f(v: i64) {\n    let (n,) = v\n}\n"), ["E0401"]);
}

/// What a parameter's pattern binds can be used as a field of the parameter can,
/// except that no part of a borrow that moves can be bound (as in a lambda).
#[test]
fn a_parameter_pattern_takes_nothing_out_of_a_borrow() {
    let items = "struct S { s: String, l: List<i64>, n: i64 }
type R = &S
type M = &mut S
type O = S
fn eat(s: String) {}
fn eats(l: List<i64>) {}
fn take(n: i64) {}
";
    for ty in ["S", "O", "&S", "R", "&mut S", "M"] {
        for (field, ret, body) in [
            ("s", "String", "@"),
            ("s", "", "eat(@)"),
            ("s", "", "@ = \"x\".to_string()"),
            ("s", "i64", "@.len()"),
            ("l", "List<i64>", "@"),
            ("l", "", "eats(@)"),
            ("l", "", "@.push(1)"),
            ("n", "i64", "@"),
            ("n", "", "take(@)"),
            ("n", "", "@ = 2"),
        ] {
            let program = |param: &str, value: &str, place: usize| {
                let body = body.replace('@', value);
                let f = match place {
                    0 => format!("fn f({param}: {ty}) {ret} {{\n    {body}\n}}\n"),
                    1 => format!(
                        "impl S {{\n    fn f({param}: {ty}) {ret} {{\n        {body}\n    }}\n}}\n"
                    ),
                    _ => format!(
                        "fn g(h: fn({ty}) {ret}) {{}}\nfn f() {{\n    g(({param}: {ty}) => {{\n        {body}\n    }})\n}}\n"
                    ),
                };
                codes(&format!("{items}{f}"))
            };
            for place in [0, 1] {
                let pattern = program(&format!("{{ {field}, .. }}"), field, place);
                let whole = program("p", &format!("p.{field}"), place);
                let lambda = program(&format!("{{ {field}, .. }}"), field, 2);
                let at = format!("{body} of {field} in {ty}, {place}");
                assert_eq!(
                    pattern.is_empty(),
                    lambda.is_empty(),
                    "{at}: {pattern:?} {lambda:?}"
                );
                let moves = !matches!(ty, "S" | "O") && field != "n";
                if moves {
                    assert!(pattern.contains(&"E0702"), "{at}: {pattern:?}");
                } else if !body.starts_with("@ =") {
                    assert_eq!(
                        pattern.is_empty(),
                        whole.is_empty(),
                        "{at}: {pattern:?} {whole:?}"
                    );
                }
                assert!(whole.is_empty() || !pattern.is_empty(), "{at}: {whole:?}");
            }
        }
    }
}

#[test]
fn a_cast_reads_an_integer_through_a_borrow() {
    let items = "distinct D = u8\nstruct S { d: D, n: u8, c: char }\n";
    for (cast, want) in [
        ("d as u8", 0),
        ("n as D", 0),
        ("n as i64", 0),
        ("d as i64", 1),
        ("c as u32", 1),
    ] {
        let (field, _) = cast.split_once(' ').unwrap_or_default();
        for ty in ["S", "&S", "&mut S"] {
            let src = format!(
                "{items}fn f(p: {ty}) {{\n    match p {{ {{ {field}, .. }} => {{ let x = {cast} }} }}\n}}\n"
            );
            assert_eq!(codes(&src), vec!["E0401"; want], "{cast} on {ty}");
        }
    }
}

#[test]
fn every_match_covers_its_value() {
    // A type, arms that leave a value out, what they leave out and the arms
    // that cover the rest.
    let cases = [
        ("bool", "true => 1", "false", "false => 2"),
        ("bool", "false => 1", "true", "true => 2"),
        ("bool", "", "_", "_ => 2"),
        ("bool", "true => 1, false if v => 2", "false", "false => 3"),
        ("&bool", "true => 1", "false", "false => 2"),
        ("i64", "1 => 1", "_", "_ => 2"),
        ("&i64", "1 => 1", "_", "x => 2"),
        ("u8", "0..=255 => 1", "_", "_ => 2"),
        ("f64", "1.0 => 1", "_", "_ => 2"),
        ("char", "'a' => 1", "_", "_ => 2"),
        ("&str", "\"a\" => 1", "_", "_ => 2"),
        ("String", "\"a\" => 1", "_", "_ => 2"),
        ("Id", "1 => 1", "_", "_ => 2"),
        ("List<i64>", "", "_", "_ => 2"),
        ("&C", "A => 1", "B(..)", "B(_) => 2"),
        ("&mut C", "B(x) => 1", "A", "A => 2"),
        (
            "&Option<bool>",
            "Some(true) => 1, None => 2",
            "Some(false)",
            "Some(false) => 3",
        ),
        ("Bad!i64", "ok(x) => 1", "error.E1", "error e => 2"),
    ];
    for (ty, arms, missing, rest) in cases {
        let src = |arms: &str| format!("{ITEMS}fn f(v: {ty}) i64 = match v {{ {arms} }}\n");
        let found = check_source(&src(arms)).diagnostics;
        let messages: Vec<_> = found.iter().map(|d| (d.code, &d.message)).collect();
        assert!(
            matches!(&messages[..], [("E0501", m)] if m.contains(&format!("missing `{missing}`"))),
            "{ty} {arms}: {messages:?}"
        );
        let covered = match arms {
            "" => rest.to_string(),
            _ => format!("{arms}, {rest}"),
        };
        assert_eq!(codes(&src(&covered)), Vec::<&str>::new(), "{ty} {covered}");
    }
}

#[test]
fn a_slice_arm_may_cover_the_rest() {
    let items = format!("{ITEMS}enum L {{ W(v: List<bool>, n: bool), Z }}\n");
    for (ty, arms) in [
        ("List<bool>", "[] => 1, [true, ..] => 2, [false, ..] => 3"),
        ("[2]i64", "[a, b] => 1"),
        ("&[]i64", "[..] => 1"),
        ("&L", "W([..], true) => 1, W([..], false) => 2, Z => 3"),
    ] {
        let src = format!("{items}fn f(v: {ty}) i64 = match v {{ {arms} }}\n");
        assert_eq!(codes(&src), Vec::<&str>::new(), "{ty} {arms}");
    }
    // What the slice patterns do not decide is still checked.
    for (ty, arms) in [
        ("&L", "W([a], true) => 1, Z => 3"),
        ("&L", "W([..], _) => 1"),
        ("P", "{ n: 1, .. } => 1"),
    ] {
        let src = format!("{items}fn f(v: {ty}) i64 = match v {{ {arms} }}\n");
        assert_eq!(codes(&src), ["E0501"], "{ty} {arms}");
    }
}

#[test]
fn a_slice_arm_counts_in_a_borrowed_struct_and_after_another_match() {
    for src in [
        "struct S { a: [2]i64, b: bool }\n\
         fn f(v: &S) i64 = match v { { a: [x, y], b: true } => 1, { a: [..], b: false } => 2 }\n",
        "enum W { O(a: [2]i64), Z }\n\
         fn g(n: i64) i64 = match n { _ => 1 }\n\
         fn f(v: W) i64 = match v { O([x, y]) => 1, Z => 2 }\n",
    ] {
        assert_eq!(codes(src), ["E0501"], "{src}");
    }
}

#[test]
fn a_literal_arm_does_not_cover_a_value_of_unknown_type() {
    // The values of a set in a case have no type in the arm that binds them.
    for (arms, missing) in [
        ("true => 1", Some("false")),
        ("false => 1", Some("true")),
        ("1 => 1", Some("_")),
        ("\"a\" => 1", Some("_")),
        ("1..=3 => 1", Some("_")),
        ("x if false => 1", Some("_")),
        ("true => 1, false => 2", None),
        ("1 => 1, _ => 2", None),
        ("A => 1", None),
        ("{ n, .. } => 1", None),
    ] {
        let src = format!(
            "{ITEMS}enum H {{ H(s: Set<C>) }}\nfn f(h: H) {{ match h {{ H(s) => for x in s {{ let y = match x {{ {arms} }} }} }} }}\n"
        );
        let found = check_source(&src).diagnostics;
        let messages: Vec<_> = found.iter().map(|d| d.message.clone()).collect();
        let wanted: Vec<_> = missing
            .map(|m| format!("match is not exhaustive: missing `{m}`"))
            .into_iter()
            .collect();
        assert_eq!(messages, wanted, "{arms}");
    }
}
