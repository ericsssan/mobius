//! Shape tests: compact s-expressions of small parses.

use crate::{SyntaxKind, SyntaxNode, parse};

fn sexp(node: &SyntaxNode) -> String {
    let mut parts = vec![format!("{:?}", node.kind())];
    for c in node.children_with_tokens() {
        match c {
            rowan::NodeOrToken::Node(n) => parts.push(sexp(&n)),
            rowan::NodeOrToken::Token(t) if !t.kind().is_trivia() => {
                parts.push(t.text().to_string())
            }
            _ => {}
        }
    }
    format!("({})", parts.join(" "))
}

/// The s-expression of the first statement of `fn f() { <body> }`.
fn stmt(body: &str) -> String {
    let src = format!("fn f() {{\n{body}\n}}\n");
    let p = parse(&src);
    assert!(p.diagnostics.is_empty(), "{body}: {:?}", p.diagnostics);
    let block = p
        .syntax()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::BLOCK)
        .unwrap();
    let first = block.children().next().unwrap();
    sexp(&first)
}

fn codes(src: &str) -> Vec<&'static str> {
    parse(src).diagnostics.iter().map(|d| d.code).collect()
}

fn body_codes(body: &str) -> Vec<&'static str> {
    codes(&format!("fn f() {{\n{body}\n}}\n"))
}

#[test]
fn precedence() {
    assert_eq!(
        stmt("a + b * c"),
        "(EXPR_STMT (BIN_EXPR (PATH_EXPR a) + (BIN_EXPR (PATH_EXPR b) * (PATH_EXPR c))))"
    );
    assert_eq!(
        stmt("let v = -x as i64"),
        "(LET_STMT let (IDENT_PAT v) = (CAST_EXPR (PREFIX_EXPR - (PATH_EXPR x)) as (PATH_TYPE (PATH i64))))"
    );
    assert_eq!(
        stmt("x >> 2"),
        "(EXPR_STMT (BIN_EXPR (PATH_EXPR x) >> (LITERAL 2)))"
    );
}

#[test]
fn catch_binds_loosest() {
    assert_eq!(
        stmt("a || b catch c"),
        "(EXPR_STMT (CATCH_EXPR (BIN_EXPR (PATH_EXPR a) || (PATH_EXPR b)) catch (PATH_EXPR c)))"
    );
    assert_eq!(
        stmt("parse(s) catch 0 + 1"),
        "(EXPR_STMT (CATCH_EXPR (CALL_EXPR (PATH_EXPR parse) (ARG_LIST ( (ARG (PATH_EXPR s)) ))) catch (BIN_EXPR (LITERAL 0) + (LITERAL 1))))"
    );
    assert_eq!(
        stmt("x catch y catch z"),
        "(EXPR_STMT (CATCH_EXPR (CATCH_EXPR (PATH_EXPR x) catch (PATH_EXPR y)) catch (PATH_EXPR z)))"
    );
    assert_eq!(
        stmt("e catch x => x + 1"),
        "(EXPR_STMT (CATCH_EXPR (PATH_EXPR e) catch (CATCH_HANDLER x => (BIN_EXPR (PATH_EXPR x) + (LITERAL 1)))))"
    );
    assert_eq!(
        stmt("try a catch b"),
        "(EXPR_STMT (CATCH_EXPR (PREFIX_EXPR try (PATH_EXPR a)) catch (PATH_EXPR b)))"
    );
}

#[test]
fn pipe_is_looser_than_or() {
    assert_eq!(
        stmt("a || b |> f()"),
        "(EXPR_STMT (BIN_EXPR (BIN_EXPR (PATH_EXPR a) || (PATH_EXPR b)) |> (CALL_EXPR (PATH_EXPR f) (ARG_LIST ( )))))"
    );
}

#[test]
fn generics_disambiguation() {
    assert_eq!(
        stmt("f<T>(x)"),
        "(EXPR_STMT (CALL_EXPR (PATH_EXPR f (GENERIC_ARGS < (PATH_TYPE (PATH T)) >)) (ARG_LIST ( (ARG (PATH_EXPR x)) ))))"
    );
    assert_eq!(
        stmt("List<List<i32>>.new()"),
        "(EXPR_STMT (CALL_EXPR (FIELD_EXPR (PATH_EXPR List (GENERIC_ARGS < (PATH_TYPE (PATH List) (GENERIC_ARGS < (PATH_TYPE (PATH i32)) >)) >)) . new) (ARG_LIST ( ))))"
    );
    assert_eq!(
        stmt("a < b"),
        "(EXPR_STMT (BIN_EXPR (PATH_EXPR a) < (PATH_EXPR b)))"
    );
    assert_eq!(body_codes("a < b > (c)"), ["E0002"]);
    assert_eq!(body_codes("let t = (a < b, (c > d))"), Vec::<&str>::new());
}

#[test]
fn struct_literals_not_in_heads() {
    assert_eq!(
        stmt("if p { }"),
        "(EXPR_STMT (IF_EXPR if (PATH_EXPR p) (BLOCK { })))"
    );
    assert_eq!(
        stmt("let p = Point { x: 0 }"),
        "(LET_STMT let (IDENT_PAT p) = (STRUCT_LIT (PATH_EXPR Point) { (FIELD_INIT x : (LITERAL 0)) }))"
    );
    assert!(body_codes("match x { A => 1 }\nfor a in b { }\nwhile c { }").is_empty());
}

#[test]
fn newline_rules() {
    assert_eq!(
        stmt("let n = users\n  .filter(u => u.on)"),
        "(LET_STMT let (IDENT_PAT n) = (CALL_EXPR (FIELD_EXPR (PATH_EXPR users) . filter) (ARG_LIST ( (ARG (LAMBDA (LAMBDA_PARAM (IDENT_PAT u)) => (FIELD_EXPR (PATH_EXPR u) . on))) ))))"
    );
    // A call on the next line is a new statement.
    assert!(body_codes("log(x)\n(-x).max(x)").is_empty());
    assert_eq!(body_codes("let x = a\n  + b"), ["E0003"]);
    assert_eq!(body_codes("let x = a\n  || b"), ["E0003"]);
    assert_eq!(body_codes("let x = a\n  |> f()"), ["E0003"]);
    assert_eq!(body_codes("-x"), ["E0003"]);
    assert!(body_codes("let x = f(a,\n b)\nlet y = [1,\n 2]").is_empty());
}

#[test]
fn applying_fixes_clears_errors() {
    use mobius_diagnostics::apply_fix;
    let cases = [
        "fn f() {\n    let y = a\n        - b\n}\n",
        "fn f() -> i64 { 1 }\n",
        "fn f() {\n    let mut x = 1;\n}\n",
        "fn f() {\n    a(); b()\n}\n",
        "fn f() {\n    x |> g\n}\n",
        "fn f() {\n    xs.forEach(x => total += x)\n}\n",
        "import std::json\n",
        "fn f() {\n    var mut x = 1\n}\n",
        "fn f(mut self) {}\n",
        "fn f() !i32 {\n    let n = parse(s)?\n    n\n}\n",
    ];
    for src in cases {
        let mut text = src.to_string();
        for _ in 0..5 {
            let p = parse(&text);
            let Some(fix) = p.diagnostics.iter().flat_map(|d| &d.fixes).next() else {
                break;
            };
            text = apply_fix(&text, fix);
        }
        assert!(
            parse(&text).diagnostics.is_empty(),
            "{src:?} -> {text:?}: {:?}",
            parse(&text).diagnostics
        );
    }
}

#[test]
fn items_and_types() {
    let p = parse(
        "pub fn f(x: &Map<K, V>, g: escaping fn(i32) E!i32) LoadError | FsError!(i32, []u8) effects(panic) = 1\n",
    );
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    assert!(codes("fn f() {}\nfn g() {}\n").is_empty());
    assert_eq!(codes("fn f() {} fn g() {}\n"), ["E0001"]);
    assert_eq!(codes("let x = 1\n"), ["E0001"]);
}

#[test]
fn deep_nesting_is_bounded() {
    // Runs on a test thread (2 MiB stack) in debug builds: the worst case.
    let n = 20_000;
    let cases = [
        format!("fn f() {{ let x = {}1{} }}\n", "(".repeat(n), ")".repeat(n)),
        format!("fn f() {{ let x = {}1 }}\n", "-".repeat(n)),
        format!("fn f() {{ let x = {}\n", "[".repeat(n)),
        format!("fn f() {}\n", "{".repeat(n)),
        format!("fn f(x: {}T) {{}}\n", "&".repeat(n)),
        format!("fn f() {{ let {}x = 1 }}\n", "(".repeat(n)),
        format!("fn f() {{ let x = {} }}\n", "\"${".repeat(n)),
        format!("fn f() {{ let x = a{} }}\n", ".b()".repeat(n)),
        format!("fn f() {{ let x = a{} }}\n", " + a".repeat(n)),
        format!("fn f() {{ let x = a{} }}\n", " ?? a".repeat(n)),
        format!("fn f() {{ let x = a{} }}\n", " catch a".repeat(n)),
        format!("fn f() {{ let x = a{} }}\n", " as T".repeat(n)),
        format!("fn f(x: T{}) {{}}\n", "?".repeat(n)),
        format!("fn f() {{ match x {{ a{} => 1 }} }}\n", " | a".repeat(n)),
        format!("fn f() {{ let x = {}a }}\n", "y => ".repeat(n)),
        format!("fn f() {{ let x = {}a }}\n", "if a {} else ".repeat(n)),
        format!("{}\n", "fn f() {\n".repeat(n)),
        format!("{}\n", "impl X {\n".repeat(n)),
        format!("fn f() {{ {} }}\n", "defer {".repeat(n)),
    ];
    for src in &cases {
        let p = parse(src);
        assert_eq!(p.syntax().to_string(), *src);
        assert!(!p.diagnostics.is_empty());
    }
    let p = parse(&cases[0]);
    assert_eq!(
        p.diagnostics.iter().filter(|d| d.code == "E0013").count(),
        1
    );
    // Ordinary long chains are fine.
    let ok = format!("fn f() {{\n    let x = a{}\n}}\n", ".b()".repeat(60));
    assert!(parse(&ok).diagnostics.is_empty());
}

#[test]
fn assignment_chains_are_iterative() {
    // Runs on a 2 MiB debug test thread: a recursive parse would overflow.
    let src = format!("fn main() {{ {}1 }}\n", "a = ".repeat(100_000));
    let p = parse(&src);
    assert_eq!(p.syntax().to_string(), src);
    let e0004 = p.diagnostics.iter().filter(|d| d.code == "E0004").count();
    assert_eq!(e0004, 1, "one E0004 per chain");
    assert_eq!(body_codes("let x = a = b = c"), ["E0004"]);
}

#[test]
fn unterminated_interpolations_are_linear() {
    let src = format!("fn f() {{ let x = {}\n}}\n", "\"${".repeat(200_000));
    let start = std::time::Instant::now();
    let p = parse(&src);
    assert_eq!(p.syntax().to_string(), src);
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}

#[test]
fn stored_diagnostics_are_capped() {
    let src = format!("fn f() {{\n{}\n}}\n", ";".repeat(5000));
    let p = parse(&src);
    assert_eq!(p.diagnostics.len(), mobius_diagnostics::MAX_STORED);
    assert_eq!(p.diagnostics.len() + p.dropped, 5000);
}

#[test]
fn lone_carriage_return_is_a_newline() {
    assert!(codes("fn f() {\r    let x = 1\r    x\r}\r").is_empty());
    assert!(codes("fn f() {\r\n    let x = 1\r\n    x\r\n}\r\n").is_empty());
}

#[test]
fn pipe_fix_only_for_bare_callee() {
    let p = parse("fn f() {\n    x |> g || y\n}\n");
    let d = p.diagnostics.iter().find(|d| d.code == "E0005").unwrap();
    assert!(d.fixes.is_empty(), "{:?}", d.fixes);
    let p = parse("fn f() {\n    x |> a.g\n}\n");
    let d = p.diagnostics.iter().find(|d| d.code == "E0005").unwrap();
    assert_eq!(d.fixes.len(), 1);
}

#[test]
fn field_attributes() {
    let src = "@derive(Json)\nstruct Event {\n    @json(\"type\") kind: String\n    @json(\"id\")\n    pub id: i64\n}\n";
    let p = parse(src);
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    let fields: Vec<String> = p
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::FIELD)
        .map(|n| sexp(&n))
        .collect();
    assert_eq!(fields.len(), 2);
    assert!(
        fields[0].starts_with("(FIELD (ATTRIBUTE @ json"),
        "{}",
        fields[0]
    );
    assert!(fields[1].contains("(VISIBILITY pub)"), "{}", fields[1]);
    // An attribute with no field after it is an error, not a hang.
    assert_eq!(codes("struct S {\n    @json(\"x\")\n}\n"), ["E0001"]);
}

#[test]
fn settled_parser_questions() {
    // A line starting with `+` is E0003, like any binary operator.
    assert_eq!(body_codes("let x = a\n    + b"), ["E0003"]);
    // Prefix binds tighter than `as`.
    let s = stmt("let y = -x as i64");
    assert!(s.contains("(CAST_EXPR (PREFIX_EXPR -"), "{s}");
    // Keywords stay reserved after a dot.
    assert!(!body_codes("u.ok").is_empty());
}

#[test]
fn generic_call_needs_adjacent_paren() {
    let s = stmt("let t = (a < b, c > (d))");
    assert!(!s.contains("GENERIC_ARGS"), "{s}");
    let s = stmt("let t = (a < b, c>(d))");
    assert!(s.contains("GENERIC_ARGS"), "{s}");
}

#[test]
fn space_before_generic_lt_is_ignored() {
    let s = stmt("let y = f <T>(x)");
    assert!(s.contains("GENERIC_ARGS"), "{s}");
}

#[test]
fn attributes_only_on_items_and_fields() {
    // Not on an enum case or its payload fields.
    assert_eq!(
        codes("enum E {\n    @json(\"a\") A\n}\n").first(),
        Some(&"E0001")
    );
    assert_eq!(
        codes("enum E {\n    A(@json(\"a\") x: i64)\n}\n").first(),
        Some(&"E0001")
    );
    // Before a statement `@json(...)` is a builtin call, not an attribute.
    let s = stmt("@json(\"a\")");
    assert!(!s.contains("ATTRIBUTE"), "{s}");
    assert!(s.contains("CALL_EXPR") || s.contains("BUILTIN"), "{s}");
}

#[test]
fn no_optional_syntax() {
    // Mobius has no null and no `T?`; a missing value is `Option<T>` (§9).
    assert_eq!(codes("fn f(x: i32?) i32 = 0\n"), ["E0014"]);
    assert_eq!(body_codes("let y = x ?? 0"), ["E0014"]);
    assert_eq!(body_codes("let y = u?.name"), ["E0014"]);
    let src = "fn f(x: Id<Node>?) i32 = 0\n";
    let d = &parse(src).diagnostics[0];
    assert_eq!(
        mobius_diagnostics::apply_fix(src, &d.fixes[0]),
        "fn f(x: Option<Id<Node>>) i32 = 0\n"
    );
    // `null` is an ordinary name; the checker reports it as unknown.
    assert!(body_codes("let y = null").is_empty());
}

#[test]
fn nested_optional_types_get_one_fix() {
    for (src, want) in [
        (
            "fn f(x: i64??) i32 = 0\n",
            "fn f(x: Option<Option<i64>>) i32 = 0\n",
        ),
        (
            "fn f(x: i64? ?) i32 = 0\n",
            "fn f(x: Option<Option<i64>>) i32 = 0\n",
        ),
        (
            "fn f(x: i64???) i32 = 0\n",
            "fn f(x: Option<Option<Option<i64>>>) i32 = 0\n",
        ),
    ] {
        let p = parse(src);
        assert_eq!(codes(src), ["E0014"], "{src}");
        let d = &p.diagnostics[0];
        assert_eq!(d.fixes.len(), 1);
        assert_eq!(mobius_diagnostics::apply_fix(src, &d.fixes[0]), want);
    }
}

#[test]
fn lambda_forms() {
    for src in [
        "let f = x => x",
        "let f = () => 1",
        "let f = (a, b) => a + b",
        "let f = (x: i32, _) => { x }",
        "let f = x => y => x + y",
        "let a = ap(f: x => x + 1, x: 2)",
        "let a = ap((x: i64) => {\n        let y = x\n        y\n    }, 3)",
        "let f = ({ a, b }) => a",
    ] {
        assert!(body_codes(src).is_empty(), "{src}");
    }
    // `|x| body` is not lambda syntax; the note shows the Mobius form.
    let p = parse("fn main() {\n    let f = |x| x\n}\n");
    assert_eq!(p.diagnostics[0].code, "E0001");
    assert!(p.diagnostics[0].notes[0].contains("x => body"));
    assert_eq!(body_codes("let f = || 1")[0], "E0001");
}

/// A block or `if` before the block of `if`, `while` or `for` is the head,
/// never one of the construct's own blocks.
#[test]
fn a_block_or_if_as_a_head_is_not_a_body() {
    let block = "(PAREN_EXPR (BLOCK { (EXPR_STMT (PATH_EXPR a)) }))";
    for (src, head) in [
        ("if { a } { }", "(IF_EXPR if "),
        ("while { a } { }", "(WHILE_EXPR while "),
        ("for x in { a } { }", "(FOR_EXPR for (IDENT_PAT x) in "),
    ] {
        let s = stmt(src);
        assert!(s.contains(&format!("{head}{block} (BLOCK {{ }}))")), "{s}");
    }
    let s = stmt("if if a { b } { }");
    assert!(
        s.starts_with("(EXPR_STMT (IF_EXPR if (PAREN_EXPR (IF_EXPR if "),
        "{s}"
    );
    // Only a head that is itself a block or `if` is wrapped.
    let s = stmt("if { a } == b { }");
    assert!(s.contains("(IF_EXPR if (BIN_EXPR (BLOCK "), "{s}");
}
