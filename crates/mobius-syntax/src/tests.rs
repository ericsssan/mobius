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
        stmt("a ?? b ?? c"),
        "(EXPR_STMT (BIN_EXPR (PATH_EXPR a) ?? (BIN_EXPR (PATH_EXPR b) ?? (PATH_EXPR c))))"
    );
    assert_eq!(
        stmt("x >> 2"),
        "(EXPR_STMT (BIN_EXPR (PATH_EXPR x) >> (LITERAL 2)))"
    );
}

#[test]
fn catch_binds_loosest() {
    assert_eq!(
        stmt("a ?? b catch c"),
        "(EXPR_STMT (CATCH_EXPR (BIN_EXPR (PATH_EXPR a) ?? (PATH_EXPR b)) catch (PATH_EXPR c)))"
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
fn pipe_is_looser_than_coalesce() {
    assert_eq!(
        stmt("a ?? b |> f()"),
        "(EXPR_STMT (BIN_EXPR (BIN_EXPR (PATH_EXPR a) ?? (PATH_EXPR b)) |> (CALL_EXPR (PATH_EXPR f) (ARG_LIST ( )))))"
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
    assert_eq!(body_codes("let x = a\n  ?? b"), ["E0003"]);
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
        "pub fn f(x: &Map<K, V>?, g: escaping fn(i32) E!i32) LoadError | FsError!(i32, []u8) effects(panic) = 1\n",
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
