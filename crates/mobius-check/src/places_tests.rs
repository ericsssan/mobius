//! Every kind of value in every place that compares it with a type.

use mobius_syntax::{MobiusLanguage, SyntaxKind as K};
use rowan::Language;

use crate::check_source;
use crate::typeck::is_expr;
use crate::typeck::places::{Place, place};

const ITEMS: &str = r#"error Bad { A }
struct P { n: i64 }
struct Box<T> { v: T }
struct W { p: P, xs: List<char>, map: Map<char, char>, set: Set<char>, t: (List<char>, P) }
enum E { A, B(n: i64) }
trait Area { fn area(self: &Self, k: i64) i64 }
impl Area for P { fn area(self: &Self, k: i64) i64 = k }
distinct Id = u8
impl P {
    fn take(self: &Self, x: char) {}
    fn give(x: char, n: i64 = 1) {}
    fn letter(self: &Self, k: i64) char = 'c'
    fn text(self: &Self, k: i64) &str = "s"
    fn even(self: &Self, k: i64) bool = true
    fn option(self: &Self, k: i64) Option<i64> = Some(k)
    fn own(self: &Self, k: i64) P = P { n: k }
}
impl<T> Box<T> {
    fn take(self: &Self, x: char) {}
    fn get(self: &Self, k: i64) &T = &self.v
}
impl E {
    fn take(self: &Self, x: char) {}
}
impl Id {
    fn take(self: &Self, x: char) {}
}
fn mk() P = P { n: 1 }
fn int() i64 = 1
fn yes() bool = true
fn maybe() Option<i64> = Some(1)
fn maybe2() Option<P> = None
fn fails() Bad!i64 = 1
fn plain(x: char) {}
fn case(x: E) {}
fn boxed(x: Box<i64>) {}
"#;

/// A value of each kind, and its type.
const VALUES: &[(K, &str, &str)] = &[
    (K::LITERAL, "7", "int"),
    (K::LITERAL, "'c'", "char"),
    (K::LITERAL, "true", "bool"),
    (K::LITERAL, "1.5", "f64"),
    (K::LITERAL, r#""s""#, "str"),
    (K::TEMPLATE, r#""${1}""#, "String"),
    (K::PATH_EXPR, "v", "char"),
    (K::PAREN_EXPR, "(yes())", "bool"),
    (K::LIST_EXPR, "[7]", "list"),
    (K::STRUCT_LIT, "P { n: 1 }", "P"),
    (K::IF_EXPR, "if yes() { 7 } else { 8 }", "int"),
    (
        K::MATCH_EXPR,
        "match yes() { true => 7, false => 8 }",
        "int",
    ),
    (K::WHILE_EXPR, "while false { }", "void"),
    (K::LOOP_EXPR, "loop { break 7 }", "int"),
    (K::LAMBDA, "(x: i64) => x", "fn"),
    (K::BIN_EXPR, "1 + 2", "int"),
    (K::BIN_EXPR, "1 == 2", "bool"),
    (K::PREFIX_EXPR, "!yes()", "bool"),
    (K::CAST_EXPR, "7 as i64", "int"),
    (K::FIELD_EXPR, "mk().n", "int"),
    (K::CALL_EXPR, "mk()", "P"),
    (K::CALL_EXPR, "maybe()", "Option"),
    (K::FIELD_EXPR, "E.A", "E"),
    (K::CALL_EXPR, "E.B(1)", "E"),
    (K::STRUCT_LIT, "Box { v: int() }", "Box"),
    (K::STRUCT_LIT, "Box<i64> { v: 7 }", "Box"),
    (K::FIELD_EXPR, "Box { v: 'c' }.v", "char"),
    (K::FIELD_EXPR, "Box<i64> { v: 7 }.v", "int"),
    (K::CALL_EXPR, "mk().letter(1)", "char"),
    (K::CALL_EXPR, "mk().text(1)", "str"),
    (K::CALL_EXPR, "mk().even(1)", "bool"),
    (K::CALL_EXPR, "mk().option(1)", "Option"),
    (K::CALL_EXPR, "mk().own(1)", "P"),
    (K::CALL_EXPR, "mk().area(1)", "int"),
    (K::INDEX_EXPR, "[7][0]", "int"),
    (K::UNWRAP_EXPR, "maybe()!", "int"),
    (K::CATCH_EXPR, "fails() catch 7", "int"),
    (K::BLOCK, "{ 7 }", "int"),
];

/// Kinds whose value is no type to compare: it diverges, or takes its type
/// from the place or from its parts.
const NO_TYPE: &[K] = &[
    K::RETURN_EXPR,
    K::BREAK_EXPR,
    K::CONTINUE_EXPR,
    K::TUPLE_EXPR,
    K::FOR_EXPR,
    K::COMPTIME_EXPR,
    K::ERROR_EXPR,
    K::OK_EXPR,
    K::BUILTIN_EXPR,
    K::RANGE_EXPR,
];

/// Programs with `@` where the value goes, and the type wanted there. The name
/// of an item has a `#`; the rest are statements.
fn programs(place: Place) -> &'static [(&'static str, &'static str)] {
    match place {
        Place::Condition => &[
            ("if @ { }", "bool"),
            ("while @ { }", "bool"),
            ("match 1 { 1 if @ => { }, _ => { } }", "bool"),
            ("let w = match mk().n { n if @ => n, _ => 1 }", "bool"),
        ],
        Place::Index => &[
            ("let w = xs[@]", "int"),
            ("let w = list[@]", "int"),
            ("let w = array[@]", "int"),
            ("let w = &map[@]", "char"),
            ("let w = [1][@]", "int"),
        ],
        Place::Iterable => &[("for w in @ { }", "list")],
        Place::Bound => &[
            ("for i in 0..@ { }", "int"),
            ("for i in @..3 { }", "int"),
            ("let w = &list[0..@]", "int"),
        ],
        Place::Argument => &[
            ("plain(@)", "char"),
            ("@ |> plain()", "char"),
            ("let g = plain\n    g(@)", "char"),
            ("case(@)", "E"),
            ("boxed(@)", "Box"),
            ("mk().take(@)", "char"),
            ("mk().take(x: @)", "char"),
            ("(&mk()).take(@)", "char"),
            ("@ |> mk().take()", "char"),
            ("w.p.take(@)", "char"),
            ("w.t.1.take(@)", "char"),
            ("people[0].take(@)", "char"),
            ("maybe2()!.take(@)", "char"),
            ("b.take(@)", "char"),
            ("E.A.take(@)", "char"),
            ("id.take(@)", "char"),
            ("P.give(@)", "char"),
            ("P.give(n: 2, x: @)", "char"),
            ("@ |> P.give()", "char"),
            ("xs.push(@)", "char"),
            ("(xs).push(@)", "char"),
            ("(&mut xs).push(@)", "char"),
            ("@ |> xs.push()", "char"),
            ("let r = &mut xs\n    r.push(@)", "char"),
            ("w.xs.push(@)", "char"),
            ("@ |> w.xs.push()", "char"),
            ("w.t.0.push(@)", "char"),
            ("lists[0].push(@)", "char"),
            ("@ |> lists[0].push()", "char"),
            ("xs.insert(0, @)", "char"),
            ("map.insert(@, 1)", "char"),
            ("names.insert('c', @)", "String"),
            ("w.map.insert('c', @)", "char"),
            ("set.insert(@)", "char"),
            ("w.set.insert(@)", "char"),
        ],
        Place::Arm => &[
            ("let w = match 1 { 1 => 'c', _ => @ }", "char"),
            ("let w = match yes() { true => 'c', false => @ }", "char"),
            ("let w = match mk() { _ if yes() => 'c', _ => @ }", "char"),
            ("let w: char = match 1 { 1 => 'c', _ => @ }", "char"),
        ],
        Place::Typed => &[
            ("let w: char = @", "char"),
            ("var w: char = @", "char"),
            ("let w: E = @", "E"),
            ("let w: Box<i64> = @", "Box"),
            ("let w = [E.A, @]", "E"),
            ("xs = [@]", "char"),
            ("var w = 'c'\n    w = @", "char"),
            ("xs[0] = @", "char"),
            ("lists[0][0] = @", "char"),
            ("names['c'] = @", "String"),
            ("w.map['c'] = @", "char"),
            ("map['c'] += @", "int"),
            ("let g = () => { if yes() { return @ }\n 'c' }", "char"),
            ("let w = loop { if yes() { break 'c' }\n break @ }", "char"),
            ("let g: fn() char = () => @", "char"),
            ("let w = ['c', @]", "char"),
            ("let w = P { n: @ }", "int"),
            ("let w = @ && true", "bool"),
            ("let w = !@", "bool"),
            ("let w = @ as bool", "bool"),
            ("let w = @!", "Option"),
            ("let w = fails() catch @", "int"),
            ("let w = fails() catch e => { @ }", "int"),
            ("const C#: char = @", "char"),
            ("const C#: P = @", "P"),
            ("fn g#() char = @", "char"),
            ("fn g#() char { @ }", "char"),
            ("fn g#(x: char = @) {}", "char"),
            ("struct D# { x: char = @ }", "char"),
        ],
        Place::Spread | Place::Any => &[],
    }
}

fn node_kinds() -> impl Iterator<Item = K> {
    (K::SOURCE_FILE as u16..K::__LAST as u16)
        .map(|raw| MobiusLanguage::kind_from_raw(rowan::SyntaxKind(raw)))
}

/// `program` with the `n`th value in its place, as an item of its own.
fn item(program: &str, value: &str, n: usize) -> String {
    let text = program.replace('@', &format!("({value})"));
    if program.contains('#') {
        return text.replace('#', &n.to_string()) + "\n";
    }
    format!(
        "fn f{n}(v: char, list: &List<char>, array: [2]char, chars: List<char>, counts: Map<char, i64>, texts: Map<char, String>, w: &mut W, lists: &mut List<List<char>>, people: List<P>, b: Box<i64>, id: Id, set: &mut Set<char>) {{
    var xs = chars
    var map = counts
    var names = texts
    {text}
}}
"
    )
}

/// The codes in each of `items`, which are checked together after `shared`.
fn codes_by_item(shared: &str, items: &[String]) -> Vec<Vec<&'static str>> {
    let found = check_source(&(shared.to_string() + &items.concat())).diagnostics;
    let mut start = shared.len();
    let mut total = 0;
    let codes: Vec<Vec<_>> = (items.iter())
        .map(|item| {
            let here = start..start + item.len();
            start = here.end;
            let found = found.iter().filter(|d| here.contains(&d.span.start));
            found.map(|d| d.code).collect()
        })
        .inspect(|codes: &Vec<_>| total += codes.len())
        .collect();
    assert_eq!(total, found.len(), "an error outside the items");
    codes
}

fn codes(src: &str) -> Vec<&'static str> {
    let found = check_source(src).diagnostics;
    found.iter().map(|d| d.code).collect()
}

#[test]
fn every_value_is_compared_in_every_place() {
    let kinds: Vec<K> = node_kinds().filter(|&k| is_expr(k)).collect();
    for kind in &kinds {
        let has_value = VALUES.iter().any(|v| v.0 == *kind);
        assert_ne!(has_value, NO_TYPE.contains(kind), "{kind:?}");
    }
    let mut places: Vec<Place> = Vec::new();
    for place in node_kinds().filter_map(place) {
        if !places.contains(&place) {
            places.push(place);
        }
    }
    let programs: Vec<_> = places.into_iter().flat_map(programs).collect();
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let parts: Vec<_> = (programs.chunks(programs.len().div_ceil(4)))
            .map(|part| scope.spawn(|| wrongly_compared(part)))
            .collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// The values that are compared wrongly in `programs`, with their codes.
fn wrongly_compared(programs: &[&(&str, &str)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for (program, want) in programs {
        // A parameter is not in scope in an item.
        let in_scope = |kind| !program.contains('#') || kind != K::PATH_EXPR;
        let values: Vec<_> = VALUES.iter().filter(|v| in_scope(v.0)).collect();
        let items: Vec<_> = (values.iter().enumerate())
            .map(|(n, v)| item(program, v.1, n))
            .collect();
        for ((_, value, ty), codes) in values.into_iter().zip(codes_by_item(ITEMS, &items)) {
            let expected: &[&str] = if ty == want { &[] } else { &["E0401"] };
            if codes != expected {
                wrong.push(format!("{program} {value}: {codes:?}"));
            }
        }
    }
    wrong
}

/// Each kind of node whose place compares has a program above.
#[test]
fn every_place_that_compares_has_a_program() {
    let mut holders = Vec::new();
    for (program, _) in node_kinds().filter_map(place).flat_map(programs) {
        let src = item(program, "marker", 0);
        let root = mobius_syntax::parse(&src).syntax();
        let value = (root.descendants())
            .find(|n| n.kind() == K::PAREN_EXPR && n.text() == "(marker)")
            .unwrap();
        // The value of a block is that of what holds the block.
        let holder = (value.ancestors().skip(1))
            .find(|n| !matches!(n.kind(), K::BLOCK | K::EXPR_STMT))
            .unwrap();
        holders.push(holder.kind());
    }
    for kind in node_kinds() {
        let compares = !matches!(place(kind), None | Some(Place::Any | Place::Spread));
        assert_eq!(holders.contains(&kind), compares, "{kind:?}");
    }
}

/// The wanted type reaches the literals of an argument in every call.
#[test]
fn arguments_take_the_wanted_type_in_every_call() {
    let calls = [
        "free(@)",
        "@ |> free()",
        "s.m(@)",
        "s.m(x: @)",
        "@ |> s.m()",
        "S.a(@)",
        "@ |> S.a()",
        "d.m(@)",
        "xs.push(@)",
        "@ |> xs.push()",
        "r.push(@)",
        "xs.insert(0, @)",
        "map.insert(1, @)",
        "set.insert(@)",
        "let w: WANT = @",
        "xs[0] = @",
        "map[1] = @",
    ];
    let wanted = [
        ("u8", ["known", "1"], "'c'"),
        ("Option<u8>", ["known", "Some(1)"], "Some('c')"),
        ("Option<u8>", ["None", "Some(1)"], "Some('c')"),
        ("List<u8>", ["known", "[1]"], "['c']"),
        ("Bad!u8", ["Bad.A", "1"], "'c'"),
    ];
    let forms = [
        "#1",
        "match n { 0 => #0, _ => #1 }",
        "match n { 0 => #1, _ => #0 }",
        "match yes { true => #0, false => #1 }",
        "if yes { #0 } else { #1 }",
        "{ #1 }",
    ];
    for (want, known, other) in wanted {
        let shared = "error Bad { A }
struct S {}
distinct D = u32
impl S { fn m(self: &Self, x: WANT) {}
 fn a(x: WANT) {} }
impl D { fn m(self: &Self, x: WANT) {} }
fn free(x: WANT) {}
";
        let mut bodies = Vec::new();
        for (form, call) in forms.iter().flat_map(|f| calls.map(|c| (f, c))) {
            for last in [known[1], other] {
                let value = form.replace("#0", known[0]).replace("#1", last);
                bodies.push(call.replace('@', &value));
            }
        }
        let items: Vec<_> = (bodies.iter().enumerate())
            .map(|(n, body)| {
                format!("fn f{n}(s: S, d: D, n: i64, yes: bool, known: WANT, l: List<WANT>, r: &mut List<WANT>, k: Map<i64, WANT>, set: &mut Set<WANT>) {{
    var xs = l
    var map = k
    {body}
}}
")
                .replace("WANT", want)
            })
            .collect();
        let found = codes_by_item(&shared.replace("WANT", want), &items);
        for (i, (body, codes)) in bodies.iter().zip(found).enumerate() {
            assert_eq!(codes.is_empty(), i % 2 == 0, "{want}: {body}: {codes:?}");
        }
    }
}

#[test]
fn a_distinct_type_can_be_an_iterator() {
    let next = "fn next(self: &mut Self) Option<i64> = None";
    let iterator = format!("impl Iterator for Id {{ {next} }}\n");
    let src = "distinct Id = u32\nfn f(r: Id) { for x in r { } }\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(codes(&format!("{iterator}{src}")), [""; 0]);
}

#[test]
fn a_const_is_outside_the_function_before_it() {
    for (value, expected) in [("1", &[][..]), ("'c'", &["E0401"])] {
        let src = format!("fn id<T>(x: T) T = x\nfn g<T>() {{}}\nconst K: i64 = id({value})\n");
        assert_eq!(codes(&src), expected, "{src}");
    }
    let id = "impl P {\nfn id<T>(x: T) T = x\nconst K: i64 = P.id(1)\n}\n";
    assert_eq!(codes(&format!("struct P {{ n: i64 }}\n{id}")), [""; 0]);
}

#[test]
fn a_const_list_reports_each_item() {
    assert_eq!(
        codes("const K: List<u8> = [1, 300, 2, 300]\n"),
        ["E0101"; 2]
    );
}

/// A new kind of node must be in `place`, or here.
#[test]
fn every_node_that_holds_a_value_has_a_place() {
    let no_value = "SOURCE_FILE IMPORT PATH ATTRIBUTE VISIBILITY PARAM_LIST SELF_PARAM RET_TYPE \
        EFFECTS STRUCT_DECL FIELD_LIST ENUM_DECL ERROR_DECL CASE_LIST CASE TRAIT_DECL IMPL_DECL \
        ITEM_LIST DISTINCT_DECL GENERIC_PARAMS GENERIC_PARAM BOUND GENERIC_ARGS PATH_TYPE \
        REF_TYPE SLICE_TYPE TUPLE_TYPE FN_TYPE DYN_TYPE ERROR_UNION_TYPE LITERAL TEMPLATE \
        PATH_EXPR CONTINUE_EXPR ERROR_EXPR OK_EXPR BUILTIN_EXPR LAMBDA_PARAM ARG_LIST \
        WILDCARD_PAT LITERAL_PAT RANGE_PAT IDENT_PAT CASE_PAT STRUCT_PAT FIELD_PAT OK_PAT \
        ERROR_CASE_PAT ERROR_BIND_PAT TUPLE_PAT SLICE_PAT REST_PAT OR_PAT";
    let no_value: Vec<&str> = no_value.split_whitespace().collect();
    for kind in node_kinds() {
        let listed = no_value.contains(&format!("{kind:?}").as_str());
        assert_ne!(place(kind).is_some(), listed, "{kind:?}");
    }
}

#[test]
fn a_value_of_a_wrong_type_is_an_error() {
    let method =
        "struct P { n: i64 }\nimpl P {\n    fn add(self: &Self, k: i64) i64 = self.n + k\n}\n";
    for (src, code) in [
        ("const K: String = 7\n", "E0401"),
        (
            "const K: bool = 7\nfn f() i64 = if K { 1 } else { 2 }\n",
            "E0401",
        ),
        ("struct P { n: i64 }\nconst K: P = 7\n", "E0401"),
        ("const K: u8 = 300\n", "E0101"),
        ("fn f() {\n    while 7 { }\n}\n", "E0401"),
        ("fn f() {\n    for x in { 7 } { }\n}\n", "E0401"),
        (
            "fn f() {\n    let w = match 1 { 1 if \"s\" => 2, _ => 3 }\n}\n",
            "E0401",
        ),
        (
            "fn f() {\n    let w = match 1 { 1 => 5, _ => \"s\" }\n}\n",
            "E0401",
        ),
        (
            &format!("{method}fn f(p: &P) i64 = p.add(\"s\")\n"),
            "E0401",
        ),
    ] {
        let found = check_source(src).diagnostics;
        let codes: Vec<_> = found.iter().map(|d| d.code).collect();
        assert_eq!(codes, [code], "{src}");
    }
}

#[test]
fn a_match_on_a_number_can_give_values_of_two_error_sets() {
    for (arms, codes) in [
        ("0 => A.X, _ => B.Y", &[][..]),
        ("0 => A.X, 1 => B.Y, _ => return 0", &[]),
        ("0 => A.X, 1 => B.Y, _ => 3", &["E0401"]),
    ] {
        let src = format!(
            "error A {{ X }}\nerror B {{ Y }}\nfn code(v: A | B!i64) i64 = v catch 8\nfn f(n: i64) i64 {{\n    let e = match n {{ {arms} }}\n    code(e)\n}}\n"
        );
        let found = check_source(&src).diagnostics;
        let found: Vec<_> = found.iter().map(|d| d.code).collect();
        assert_eq!(found, codes, "{arms}");
    }
}
