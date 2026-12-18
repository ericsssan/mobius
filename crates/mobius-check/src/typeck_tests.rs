//! One test per M1 slice-2 diagnostic, plus cases that must stay clean.

use crate::check_source;
use mobius_diagnostics::{Applicability, apply_fix};

fn codes(src: &str) -> Vec<&'static str> {
    check_source(src)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

fn fixed(src: &str) -> String {
    let r = check_source(src);
    let d = &r.diagnostics[0];
    apply_fix(src, &d.fixes[0])
}

#[test]
fn clean_program() {
    let src = r#"fn add(a: i32, b: i32) i32 = a + b
fn double(x: i64) i64 {
    var total = x
    total += x
    let good: bool = total > 0 && !false
    if good { return total }
    0
}
fn greet(name: &str) String = "hi ${name}"
fn log(s: &str) {
    let n: u8 = 255
    let m = -128
    let k: i8 = -128
    let r = add(1, 2)
    let shadow = r
    let shadow = shadow < 3
}
"#;
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn e0301_assign_to_let_fix_var() {
    let src = "fn f() {\n    let x = 1\n    x = 2\n}\n";
    assert_eq!(codes(src), ["E0301"]);
    let r = check_source(src);
    assert_eq!(
        r.diagnostics[0].fixes[0].applicability,
        Applicability::MachineApplicable
    );
    assert_eq!(fixed(src), "fn f() {\n    var x = 1\n    x = 2\n}\n");
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn e0301_compound_and_param() {
    assert_eq!(codes("fn f() {\n    let x = 1\n    x += 2\n}\n"), ["E0301"]);
    assert_eq!(codes("fn f(a: i32) {\n    a = 2\n}\n"), ["E0301"]);
    assert_eq!(
        codes("fn f() {\n    let x = 5\n    (x) = 6\n}\n"),
        ["E0301"]
    );
    assert!(codes("fn f(var a: i32) {\n    a = 2\n}\n").is_empty());
}

#[test]
fn e0302_duplicate_item() {
    let r = check_source("fn f() {}\nfn f() {}\n");
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0302");
    assert_eq!(r.diagnostics[0].labels.len(), 1);
}

#[test]
fn e0308_unknown_name_with_suggestion() {
    let src = "fn f(count: i32) i32 = cuont + 1\n";
    assert_eq!(codes(src), ["E0308"]);
    assert_eq!(fixed(src), "fn f(count: i32) i32 = count + 1\n");
    assert_eq!(codes("fn f() {\n    zzz()\n}\n"), ["E0308"]);
    // A name is not in scope before its `let` or outside its block.
    assert_eq!(
        codes("fn f() {\n    { let a = 1 }\n    let b = a\n}\n"),
        ["E0308"]
    );
}

#[test]
fn names_resolve_in_other_constructs() {
    let src = r#"import std.io
struct User { name: String }
fn f(xs: i32) {
    let g = x => x
    for i in xs { log(i) }
    match xs { n => n }
    io.print("a")
    let s = xs |> trim() |> pad(xs)
    todo()
}
fn log(a: i32) {}
"#;
    assert!(codes(src).is_empty(), "{:?}", codes(src));
}

#[test]
fn e0401_let_annotation_fix_cast() {
    let src = "fn f(a: i32) {\n    let b: i64 = a\n}\n";
    assert_eq!(codes(src), ["E0401"]);
    let d = &check_source(src).diagnostics[0];
    assert_eq!(d.message, "mismatched types: expected i64, found i32");
    assert_eq!(fixed(src), "fn f(a: i32) {\n    let b: i64 = a as i64\n}\n");
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn e0401_operators_and_conditions() {
    assert_eq!(codes("fn f(a: i32, b: i64) bool = a < b\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: i32, b: u8) i32 = a + b\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: i32) bool = !a\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: i32) {\n    if a { }\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() bool = true && 1\n"), ["E0401"]);
    assert_eq!(codes("fn f(a: u8) u8 = -a\n"), ["E0401"]);
}

#[test]
fn e0401_strings() {
    let r = check_source("fn f(a: &str, b: &str) {\n    let c = a + b\n}\n");
    assert_eq!(r.diagnostics[0].code, "E0401");
    assert!(r.diagnostics[0].notes[0].contains("template"));
    let src = "fn f() String = \"x\"\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(fixed(src), "fn f() String = \"x\".toString()\n");
}

#[test]
fn e0401_returns_and_calls() {
    assert_eq!(codes("fn f() i32 {\n    return true\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() i32 {\n    true\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() bool {\n    return\n}\n"), ["E0401"]);
    assert_eq!(
        codes("fn g(x: bool) {}\nfn f() {\n    g(1)\n}\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn g() i32 = 1\nfn f() bool = g()\n"), ["E0401"]);
    assert_eq!(
        codes("fn f() {\n    var s = \"a\"\n    s = 1\n}\n"),
        ["E0401"]
    );
}

#[test]
fn e0101_literal_out_of_range() {
    assert_eq!(codes("fn f() {\n    let a: u8 = 256\n}\n"), ["E0101"]);
    assert_eq!(codes("fn f() {\n    let a: i8 = -129\n}\n"), ["E0101"]);
    assert_eq!(codes("fn f() {\n    let a: u8 = -1\n}\n"), ["E0101"]);
    // An untyped literal defaults to `int` (i64).
    assert_eq!(
        codes("fn f() {\n    let a = 9223372036854775808\n}\n"),
        ["E0101"]
    );
    assert!(codes("fn f() {\n    let a = -9223372036854775808\n}\n").is_empty());
    // Above u128's maximum is out of range in every context.
    assert_eq!(
        codes("fn g(x: i32) {}\nfn f() {\n    g(340282366920938463463374607431768211456)\n}\n"),
        ["E0101"]
    );
}

#[test]
fn syntax_errors_skip_type_checking() {
    assert_eq!(codes("fn f() {\n    let x = 1;\n    x = y\n}\n"), ["E0006"]);
}

#[test]
fn e0401_body_without_value() {
    assert_eq!(codes("fn f() i32 {\n    let x = 1\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() i32 {\n}\n"), ["E0401"]);
    assert_eq!(
        codes("fn f(a: bool) i32 {\n    while a { }\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn f(a: bool) i32 {\n    if a { return 1 }\n}\n"),
        ["E0401"]
    );
    assert!(codes("fn g() i32 {\n    return 1\n}\n").is_empty());
    assert!(codes("fn g() {\n    let x = 1\n}\n").is_empty());
    assert!(codes("fn g() i32 {\n    panic(\"no\")\n}\n").is_empty());
}

#[test]
fn e0308_unknown_type_name() {
    assert_eq!(codes("fn f() {\n    let x: Foo = \"s\"\n}\n"), ["E0308"]);
    let src = "fn g(x: Strng) {}\n";
    assert_eq!(codes(src), ["E0308"]);
    assert_eq!(fixed(src), "fn g(x: String) {}\n");
    assert_eq!(codes("fn g() Foo? = null\n"), ["E0308"]);
    let ok = "struct User { age: i32 }\nfn g<T>(u: &User, t: T, fs: Fs, xs: List<i32>) User = u\n";
    assert!(codes(ok).is_empty(), "{:?}", codes(ok));
}

#[test]
fn e0309_argument_count() {
    let defs = "fn f(a: i32, b: i32) {}\nfn h(a: i32, b: i32 = 2) {}\n";
    let call = |c: &str| codes(&format!("{defs}fn m() {{\n    {c}\n}}\n"));
    assert_eq!(call("f(1, 2, 3)"), ["E0309"]);
    assert_eq!(call("f()"), ["E0309"]);
    assert_eq!(call("f(\"s\", 2, 3)"), ["E0309", "E0401"]);
    assert_eq!(call("f(\"s\")"), ["E0309", "E0401"]);
    assert!(call("h(1)").is_empty());
    assert_eq!(call("h()"), ["E0309"]);
    assert!(call("h(1, b: 3)").is_empty());
    assert_eq!(call("h(true, b: 3)"), ["E0401"]);
    let r = check_source(&format!("{defs}fn m() {{\n    h(1, 2, 3)\n}}\n"));
    assert_eq!(
        r.diagnostics[0].message,
        "`h` takes 1 to 2 arguments, found 3"
    );
}

#[test]
fn fn_value_is_not_a_primitive() {
    assert_eq!(codes("fn g() i32 = 1\nfn f() bool = g\n"), ["E0401"]);
    assert_eq!(codes("fn g() i32 = 1\nfn f() i32 = g + 1\n"), ["E0401"]);
    assert!(codes("fn g() i32 = 1\nfn f() {\n    let h = g\n}\n").is_empty());
}

const USER: &str = "struct User {\n    name: String\n    age: i32 = 0\n}\n";

#[test]
fn structs_clean() {
    let src = format!(
        "{USER}struct Pair {{\n    a: User\n    b: User\n}}\nfn age(u: User) i32 = u.age
fn f(name: String) i32 {{
    var u = User {{ name, age: 3 }}
    u.age = 4
    u.age += 1
    let v = User {{ age: 5, ...u }}
    let p = Pair {{ a: v, b: User {{ name: \"x\".toString() }} }}
    let n: String = p.a.name
    let m = User.new(name: \"y\".toString())
    age(p.b) + v.age
}}
"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn e0308_unknown_field_in_literal_and_access() {
    let src = format!(
        "{USER}fn f() i32 {{\n    let u = User {{ name: \"a\".toString(), agee: 1 }}\n    u.aeg\n}}\n"
    );
    assert_eq!(codes(&src), ["E0308", "E0308"]);
    let r = check_source(&src);
    assert_eq!(
        r.diagnostics[0].message,
        "struct `User` has no field named `agee`"
    );
    assert_eq!(r.diagnostics[1].message, "no field `aeg` on type `User`");
    let once = fixed(&src);
    assert!(once.contains("age: 1"), "{once}");
}

#[test]
fn e0308_unknown_shorthand_field_value() {
    let src = format!("{USER}fn f() {{\n    let u = User {{ name }}\n}}\n");
    assert_eq!(codes(&src), ["E0308"]);
}

#[test]
fn e0310_field_twice() {
    let src =
        format!("{USER}fn f(n: String) {{\n    let u = User {{ name: n, age: 1, age: 2 }}\n}}\n");
    assert_eq!(codes(&src), ["E0310"]);
}

#[test]
fn e0404_missing_field() {
    let src = format!("{USER}fn f() {{\n    let u = User {{ age: 1 }}\n}}\n");
    assert_eq!(codes(&src), ["E0404"]);
    let r = check_source(&src);
    assert_eq!(
        r.diagnostics[0].message,
        "missing field `name` in `User` literal"
    );
}

#[test]
fn e0401_field_types() {
    let src = format!(
        "{USER}fn f(n: String) bool {{\n    let u = User {{ name: n, age: true }}\n    let w = User {{ ...5 }}\n    u.age\n}}\n"
    );
    assert_eq!(codes(&src), ["E0401", "E0401", "E0401"]);
    let lit = format!("{USER}fn f() {{\n    let u = User {{ name: \"a\" }}\n}}\n");
    assert_eq!(codes(&lit), ["E0401"]);
    assert!(codes(&fixed(&lit)).is_empty());
    assert_eq!(codes("struct S {\n    a: i32 = true\n}\n"), ["E0401"]);
    assert_eq!(codes("struct S {\n    a: u8 = 256\n}\n"), ["E0101"]);
}

#[test]
fn e0301_field_assign_on_let() {
    let src =
        format!("{USER}fn f(n: String) {{\n    let u = User {{ name: n }}\n    u.age = 2\n}}\n");
    assert_eq!(codes(&src), ["E0301"]);
    assert!(codes(&fixed(&src)).is_empty());
    let paren =
        format!("{USER}fn f(n: String) {{\n    let u = User {{ name: n }}\n    (u).age = 41\n}}\n");
    assert_eq!(codes(&paren), ["E0301"]);
    let param = format!("{USER}fn f(u: User) {{\n    u.age = 2\n}}\n");
    assert_eq!(codes(&param), ["E0301"]);
    let var_param = format!("{USER}fn f(var u: User) {{\n    u.age = 2\n}}\n");
    assert!(codes(&var_param).is_empty());
}

#[test]
fn e0302_duplicate_field_decl() {
    assert_eq!(codes("struct S {\n    a: i32\n    a: bool\n}\n"), ["E0302"]);
}

#[test]
fn e0703_borrow_field() {
    assert_eq!(
        codes("struct S {\n    name: &str\n    xs: []i32\n}\n"),
        ["E0703", "E0703"]
    );
    assert_eq!(codes("struct S {\n    name: str\n}\n"), ["E0703"]);
}

const GREET: &str =
    "fn greet(name: &str, greeting: &str = \"Hello\") String = \"${greeting}, ${name}\"\n";

#[test]
fn named_args_clean() {
    let src = format!(
        "{GREET}fn f() {{\n    let a = greet(\"Ada\")\n    let b = greet(\"Ada\", greeting: \"Hi\")\n    let c = greet(greeting: \"Hi\", name: \"Ada\")\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn e0303_positional_after_named() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(greeting: \"Hi\", \"Ada\")\n}}\n");
    assert_eq!(codes(&src), ["E0303"]);
}

#[test]
fn e0308_unknown_parameter_name() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(\"Ada\", greting: \"Hi\")\n}}\n");
    assert_eq!(codes(&src), ["E0308"]);
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn e0310_parameter_twice() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(\"Ada\", name: \"Bo\")\n}}\n");
    assert_eq!(codes(&src), ["E0310"]);
    let twice = format!("{GREET}fn f() {{\n    let a = greet(name: \"Ada\", name: \"Bo\")\n}}\n");
    assert_eq!(codes(&twice), ["E0310"]);
}

#[test]
fn e0309_missing_named_and_types() {
    let src = format!("{GREET}fn f() {{\n    let a = greet(greeting: \"Hi\")\n}}\n");
    assert_eq!(codes(&src), ["E0309"]);
    let r = check_source(&src);
    assert_eq!(
        r.diagnostics[0].message,
        "`greet` is missing an argument for `name`"
    );
    let ty = format!("{GREET}fn f() {{\n    let a = greet(\"Ada\", greeting: 1)\n}}\n");
    assert_eq!(codes(&ty), ["E0401"]);
}

// ── Enum and match tests (slice 4) ──────────────────────────────────────

const SHAPE: &str = "enum Shape { Circle(r: f64), Rect(w: f64, h: f64), Empty }\n";

#[test]
fn enum_cases_clean() {
    // Enum declaration with cases is clean.
    assert!(codes(SHAPE).is_empty());
}

#[test]
fn enum_duplicate_case() {
    let src = "enum Color {\n    Red\n    Blue\n    Red\n}\n";
    assert_eq!(codes(src), ["E0302"]);
}

#[test]
fn match_on_enum_clean() {
    // Match on an enum-typed value with all cases covered is clean.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n        Empty => 0.0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_on_enum_missing_arm() {
    // Missing one case → E0501.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_on_enum_all_missing() {
    // No cases at all → E0501.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_case_not_in_enum() {
    // Case name doesn't exist in this enum.
    let src =
        format!("{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Triangle => 0\n    }}\n}}\n");
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_wrong_payload_count() {
    // Case expects 2 fields but pattern gives 1.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Rect(w) => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_wildcard_matches_all() {
    // Wildcard pattern matches every case → clean (but not exhaustive for
    // payload extraction; the arm body type is checked).
    let src =
        format!("{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 42\n    }}\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_identifier_matches_all() {
    // Identifier pattern matches every case (binds the value).
    let src =
        format!("{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        x => 42\n    }}\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_name_mismatch() {
    // Case name doesn't exist in this enum.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Triangle => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_on_non_enum() {
    // Match on a non-enum type is silently typed as unknown (no false errors).
    let src = "fn f(x: i32) {\n    match x { n => n }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_struct_pattern_on_enum() {
    // Struct/tuple/slice patterns are not valid on enums.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        {{ r }} => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_tuple_pattern_on_enum() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        (r, w) => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_slice_pattern_on_enum() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        [a, b] => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn enum_type_annotation_resolves() {
    // A type annotation referencing an enum resolves to Ty::Enum, not Unknown.
    let src = format!("{SHAPE}fn f(s: Shape) {{\n    let x: Shape = Empty\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn enum_param_type_resolves() {
    // Function parameter typed as an enum resolves correctly.
    let src = format!("{SHAPE}fn f(s: Shape) {{\n    let e = s\n}}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_exhaustive_with_wildcard() {
    // A single wildcard arm covers all cases → clean.
    let src = format!(
        "{SHAPE}fn describe(s: Shape) &str {{\n    match s {{\n        _ => \"unknown\"\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_payload_mismatch() {
    // Case expects 2 fields but pattern gives 0.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Rect => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn error_enum_cases_clean() {
    // Error declarations with cases are clean.
    let src = "enum FileError {\n    NotFound\n    PermissionDenied\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_error_enum() {
    // Match on an error enum.
    let src = "enum FileError {\n    NotFound\n    PermissionDenied\n}\nfn handle(e: FileError) {\n    match e {\n        NotFound => print(\"missing\")\n        PermissionDenied => print(\"denied\")\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_error_enum_missing() {
    // Missing arm on error enum → E0501.
    let src = "enum FileError {\n    NotFound\n    PermissionDenied\n}\nfn handle(e: FileError) {\n    match e {\n        NotFound => print(\"missing\")\n    }\n}\n".to_string();
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_multiple_cases_clean() {
    // Multiple enum declarations, each matched exhaustively.
    let src = format!(
        "{SHAPE}enum Color {{\n    Red\n    Blue\n    Green\n}}\nfn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n        Empty => 0.0\n    }}\n}}\nfn color_name(c: Color) &str {{\n    match c {{\n        Red => \"red\"\n        Blue => \"blue\"\n        Green => \"green\"\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_or_pattern_on_enum() {
    // Or-pattern (e.g., `Circle(_) | Empty`) matches multiple cases.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) | Empty => 0\n        Rect(_, _) => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_literal_pattern_on_enum() {
    // Literal/null patterns on enums (unit cases).
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_null_pattern_on_enum() {
    // `null` only matches an optional (§5.4), never an enum value.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        null => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_range_pattern_on_enum() {
    // A range pattern cannot match an enum value.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        -10..=-1 => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_rest_pattern_on_enum() {
    // Rest pattern in case payload.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Rect(..) => 0\n        Circle(_) => 1\n        Empty => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_ok_error_patterns() {
    // OK and error patterns on enums.
    let src = "enum Result<T, E> {\n    Ok(val: T)\n    Err(err: E)\n}\nfn f(r: Result<i32, String>) i32 {\n    match r {\n        Ok(v) => v\n        Err(_) => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_error_bind_pattern() {
    // Error bind pattern (|e|).
    let src = "enum Result<T, E> {\n    Ok(val: T)\n    Err(err: E)\n}\nfn f(r: Result<i32, String>) i32 {\n    match r {\n        Ok(v) => v\n        error e => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_exhaustive_fix_inserts_placeholder() {
    // When E0501 fires, the fix should insert placeholder arms for missing cases.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0501");
    // The fix should contain placeholder for the missing `Empty` case.
    assert!(
        !r.diagnostics[0].fixes.is_empty(),
        "E0501 should have a fix"
    );
}

#[test]
fn match_exhaustive_fix_inserts_multiple_placeholders() {
    // When only one case is matched, fix should insert placeholders for all missing.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "E0501");
    assert!(
        !r.diagnostics[0].fixes.is_empty(),
        "E0501 should have a fix"
    );
}

#[test]
fn match_exhaustive_fix_is_machine_applicable() {
    // The exhaustiveness fix should be machine applicable.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics[0].code, "E0501");
    assert_eq!(
        r.diagnostics[0].fixes[0].applicability,
        Applicability::MachineApplicable
    );
}

#[test]
fn match_exhaustive_fix_applies_cleanly() {
    // Applying the fix should produce a clean program.
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(w, h) => w * h\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics[0].code, "E0501");
    let fixed = apply_fix(&src, &r.diagnostics[0].fixes[0]);
    assert!(
        codes(&fixed).is_empty(),
        "Fixed program should be clean: {:?}",
        codes(&fixed)
    );
}

#[test]
fn match_case_list_includes_all_cases() {
    // The error message should list all valid cases.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Triangle => 0\n        Empty => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert!(r.diagnostics[0].message.contains("Circle"));
    assert!(r.diagnostics[0].message.contains("Rect"));
}

#[test]
fn match_case_payload_count_message() {
    // The error message should mention the expected payload count.
    let src = format!(
        "{SHAPE}fn f(s: Shape) {{\n    match s {{\n        Rect(w) => 0\n        Empty => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert!(r.diagnostics[0].message.contains("1"));
}

#[test]
fn match_unreachable_arm_warning() {
    // A wildcard arm followed by specific cases → W0502.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 0\n        Circle(_) => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_unreachable_arm_after_specific() {
    // Specific cases after a wildcard → unreachable.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) => 1\n        _ => 0\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_unreachable_fix_removes_arm() {
    // The W0502 fix should remove the unreachable arm.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 0\n        Circle(_) => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics[0].code, "W0502");
    let fixed = apply_fix(&src, &r.diagnostics[0].fixes[0]);
    // After removing the unreachable Circle arm, only _ remains → clean.
    assert!(
        codes(&fixed).is_empty(),
        "Fixed program should be clean: {:?}",
        codes(&fixed)
    );
}

#[test]
fn match_unit_case_no_payload() {
    // Unit cases (no payload) should work fine.
    let src = "enum Status {\n    Active\n    Inactive\n}\nfn f(s: Status) i32 {\n    match s {\n        Active => 1\n        Inactive => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_unit_case_with_payload_enum() {
    // Matching a unit case on an enum that has payload cases is allowed.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        Circle(_) => 1\n        Rect(_, _) => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_no_payload_fields() {
    // Case pattern without payload fields on a case that has none.
    let src = "enum Status {\n    Active\n    Inactive\n}\nfn f(s: Status) i32 {\n    match s {\n        Active => 1\n        Inactive => 0\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_payload_fields() {
    // Case pattern with payload fields matching the case definition.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) => 1\n        Rect(w, h) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_rest_fields() {
    // Rest pattern in case payload.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(..) => 1\n        Rect(..) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_field_names_rejected() {
    // Case payload patterns are positional (spec §2 grammar); `r: r` is a
    // parse error, not a named field.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r: r) => 1\n        Rect(w, h) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert!(codes(&src).contains(&"E0001"));
}

#[test]
fn match_case_with_guard() {
    // Match arm with guard condition.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) if r > 10.0 => 1\n        Circle(_) => 0\n        Rect(_, _) => 2\n        Empty => -1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_guard_missing() {
    // Missing case with guard → E0501.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) if r > 10.0 => 1\n        Circle(_) => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_case_with_guard_exhaustive() {
    // Guards don't affect exhaustiveness — all cases covered.
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) if r > 10.0 => 1\n        Circle(_) => 0\n        Rect(_, _) => 2\n        Empty => -1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_tuple_payload() {
    // Case with tuple-like payload (multiple fields).
    let src = "enum Point {\n    Origin\n    Named(x: i32, y: i32)\n}\nfn f(p: Point) i32 {\n    match p {\n        Origin => 0\n        Named(x, y) => x + y\n    }\n}\n".to_string();
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_case_with_nested_enum() {
    // Nested enum types.
    let src = format!(
        "{SHAPE}enum Option<T> {{\n    Some(val: T)\n    None\n}}\nfn f(s: Shape) i32 {{\n    match s {{\n        Circle(r) => 1\n        Rect(w, h) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

// ── Exhaustiveness, wildcards, optional and error-union patterns ────────

#[test]
fn match_missing_case_message_and_fix() {
    let src = format!(
        "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    let d = &r.diagnostics[0];
    assert_eq!(d.code, "E0501");
    assert_eq!(
        d.message,
        "match on enum `Shape` is not exhaustive: missing `Rect`, `Empty`"
    );
    assert_eq!(&src[d.span.clone()], "match");
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn area(s: Shape) f64 {{\n    match s {{\n        Circle(r) => 3.14 * r * r\n        Rect(..) => todo()\n        Empty => todo()\n    }}\n}}\n"
        )
    );
}

#[test]
fn match_bare_case_is_not_a_binding() {
    // `Empty` names the case, so it covers only `Empty`.
    let src =
        format!("{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n    }}\n}}\n");
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert!(
        r.diagnostics[0]
            .message
            .ends_with("missing `Circle`, `Rect`")
    );
}

#[test]
fn match_binding_covers_all_and_is_in_scope() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) Shape {{\n    match s {{\n        Empty => Empty\n        other => other\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_guarded_wildcard_does_not_cover() {
    let src = format!(
        "{SHAPE}fn f(s: Shape, b: bool) i32 {{\n    match s {{\n        _ if b => 0\n        Empty => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_arm_after_wildcard_is_warning() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        _ => 0\n        Empty => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, "W0502");
    assert_eq!(
        r.diagnostics[0].severity,
        mobius_diagnostics::Severity::Warning
    );
    assert_eq!(&src[r.diagnostics[0].span.clone()], "Empty => 1");
}

#[test]
fn match_repeated_case_is_unreachable() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        Circle(_) => 1\n        Rect(..) => 2\n        Empty => 3\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_arm_types_are_joined() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => 0\n        _ => true\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0401"]);
}

#[test]
fn match_arm_body_checked_once() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Empty => nope\n        _ => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0308"]);
}

#[test]
fn match_qualified_case_path() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Shape.Circle(_) => 1\n        Shape.Rect(..) => 2\n        Empty => 0\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_optional_patterns() {
    // `null` matches the absent case; a plain binding binds the value (§5.4).
    let src = "fn f(x: i32?) i32 {\n    match x {\n        null => 0\n        v => v\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_error_union_patterns() {
    // `ok(p)`, `error.Case` and `error e` on `E!T` (§8.4) bind their names.
    let src = "enum FileError {\n    NotFound\n    Denied\n}\nfn f(r: FileError!i32) i32 {\n    match r {\n        ok(v) => v\n        error.NotFound => 0\n        error e => 1\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_error_bind_in_scope() {
    let src = "enum FileError {\n    NotFound\n}\nfn f(r: FileError!i32) {\n    match r {\n        ok(v) => print(\"${v}\")\n        error e => eprint(\"${e:?}\")\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_refutable_payload_does_not_cover_case() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(0.0) => 0\n        Rect(w, h) => 1\n        Empty => 2\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert!(r.diagnostics[0].message.ends_with("missing `Circle`"));
}

#[test]
fn match_binding_after_refutable_payload_is_reachable() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(0.0) => 0\n        Circle(r) => 1\n        Rect(..) => 2\n        Empty => 3\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

const WRAP: &str = "enum Color { Red, Blue }\nenum W { Wrap(c: Color), None2 }\n";

#[test]
fn match_nested_case_partial() {
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        None2 => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert!(r.diagnostics[0].message.ends_with("missing `Wrap(Blue)`"));
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn match_nested_cases_exhaustive_and_unreachable() {
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        Wrap(Blue) => 1\n        None2 => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
    let src = format!(
        "{WRAP}fn f(w: W) i32 {{\n    match w {{\n        Wrap(Red) => 0\n        Wrap(Blue) => 1\n        Wrap(_) => 2\n        None2 => 3\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
}

#[test]
fn match_literal_pattern_on_enum_rejected() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        0 => 0\n        _ => 1\n    }}\n}}\n"
    );
    let r = check_source(&src);
    assert_eq!(codes(&src), ["E0501"]);
    assert_eq!(
        r.diagnostics[0].message,
        "a literal pattern cannot match a value of enum `Shape`"
    );
}

#[test]
fn match_payload_binding_is_typed() {
    let src = "enum Boxed { Val(n: i32), Nothing }\nfn f(b: Boxed) bool {\n    match b {\n        Val(n) => n && true\n        Nothing => false\n    }\n}\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn match_result_checked_against_return_type() {
    let src = "enum Boxed { Val(n: i32), Nothing }\nfn f(b: Boxed) bool {\n    match b {\n        Val(n) => n\n        Nothing => 0\n    }\n}\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn match_fix_on_one_line() {
    let src = format!("{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0 }}\n");
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0, Rect(..) => todo(), Empty => todo() }}\n"
        )
    );
    let src = format!("{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0, }}\n");
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn f(s: Shape) i32 = match s {{ Circle(_) => 0, Rect(..) => todo(), Empty => todo(), }}\n"
        )
    );
}

#[test]
fn match_fix_with_trailing_commas() {
    let src = format!(
        "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) => 0,\n    }}\n}}\n"
    );
    assert_eq!(
        fixed(&src),
        format!(
            "{SHAPE}fn f(s: Shape) i32 {{\n    match s {{\n        Circle(_) => 0,\n        Rect(..) => todo(),\n        Empty => todo(),\n    }}\n}}\n"
        )
    );
}

#[test]
fn match_qualified_case_wrong_enum() {
    let src = format!(
        "{SHAPE}enum Other {{ Circle(r: f64) }}\nfn f(s: Shape) i32 {{\n    match s {{\n        Other.Circle(r) => 0\n        _ => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

// Optionals (§9).

const COLOR: &str = "enum Color { Red, Green, Blue }\n";

fn messages(src: &str) -> Vec<String> {
    check_source(src)
        .diagnostics
        .iter()
        .map(|d| d.message.clone())
        .collect()
}

#[test]
fn optional_accepts_value_and_null() {
    let src = "fn f() {\n    let a: i32? = 1\n    let b: i32? = null\n    let c: String? = null\n    var d: i64? = null\n    d = 5\n    d = null\n}\nfn g(x: i32?) i32? = x\nfn h() i32? = 3\nfn k() i32? = null\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn optional_does_not_fit_plain_type() {
    let src = "fn f(x: i32?) {\n    let y: i32 = x\n}\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        messages(src),
        ["mismatched types: expected i32, found i32?"]
    );
    assert_eq!(codes("fn f(x: i32?) i32 = x\n"), ["E0401"]);
    assert_eq!(codes("fn f() i32 = null\n"), ["E0401"]);
    assert_eq!(
        codes("fn f(x: i32?) {\n    let y: i64? = x\n}\n"),
        ["E0401"]
    );
}

#[test]
fn optional_wrong_inner_type() {
    assert_eq!(codes("fn f() {\n    let a: i32? = true\n}\n"), ["E0401"]);
}

#[test]
fn coalesce_unwraps_to_inner_type() {
    let src = "fn f(x: i32?) i32 = x ?? 0\nfn g(x: String?, d: String) String = x ?? d\nfn h(x: i32?) i32 {\n    let v = x ?? return 0\n    v\n}\nfn k(a: i32?, b: i32?) i32? = a ?? b\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    // The result is `T`, not `T?`.
    assert_eq!(codes("fn f(x: i32?) bool = x ?? 0\n"), ["E0401"]);
}

#[test]
fn coalesce_default_must_match() {
    let src = "fn f(x: i32?) i32 = x ?? true\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        messages(src),
        ["mismatched types: expected i32, found bool"]
    );
}

#[test]
fn coalesce_needs_optional_left() {
    let src = "fn f(x: i32) i32 = x ?? 0\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        messages(src),
        ["mismatched types: `??` needs an optional on the left, found i32"]
    );
}

#[test]
fn optional_field_access_is_optional() {
    let src = "struct User { name: String, email: String? }\nfn f(u: User?) String? = u?.name\nfn g(u: User?) String? = u?.email\nfn h(u: User?) String = u?.name ?? \"anon\".toString()\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = "struct User { name: String }\nfn f(u: User?) String = u?.name\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        messages(src),
        ["mismatched types: expected String, found String?"]
    );
    let src = "struct User { name: String }\nfn f(u: User?) String? = u?.nmae\n";
    assert_eq!(codes(src), ["E0308"]);
}

#[test]
fn unwrap_gives_inner_type() {
    assert_eq!(codes("fn f(x: i32?) i32 = x!\n"), Vec::<&str>::new());
    assert_eq!(codes("fn f(x: i32?) bool = x!\n"), ["E0401"]);
}

#[test]
fn null_comparison() {
    let src = "fn f(x: i32?) bool = x == null || x != 3\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_optional_exhaustive() {
    let src = "fn f(x: i32?) i32 {\n    match x {\n        null => 0\n        v => 1\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = format!(
        "{COLOR}fn f(c: Color?) i32 {{\n    match c {{\n        Red => 0\n        Green | Blue => 1\n        null => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
    let src = "fn f(x: i32?) i32 {\n    match x {\n        _ => 0\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn match_optional_missing_null() {
    let src = format!(
        "{COLOR}fn f(c: Color?) i32 {{\n    match c {{\n        Red => 0\n        Green => 1\n        Blue => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
    assert_eq!(
        messages(&src),
        ["match on `Color?` is not exhaustive: missing `null`"]
    );
    assert_eq!(
        fixed(&src),
        format!(
            "{COLOR}fn f(c: Color?) i32 {{\n    match c {{\n        Red => 0\n        Green => 1\n        Blue => 2\n        null => todo()\n    }}\n}}\n"
        )
    );
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn match_optional_missing_present() {
    let src = "fn f(x: i32?) i32 {\n    match x {\n        null => 0\n        1 => 1\n    }\n}\n";
    assert_eq!(codes(src), ["E0501"]);
    assert_eq!(
        messages(src),
        ["match on `i32?` is not exhaustive: missing a present value"]
    );
    assert!(codes(&fixed(src)).is_empty());
    let src = format!(
        "{COLOR}fn f(c: Color?) i32 {{\n    match c {{\n        null => 0\n        Red => 1\n    }}\n}}\n"
    );
    assert_eq!(
        messages(&src),
        ["match on `Color?` is not exhaustive: missing `Green`, `Blue`"]
    );
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn match_optional_unreachable() {
    let src = "fn f(x: i32?) i32 {\n    match x {\n        _ => 0\n        null => 1\n    }\n}\n";
    assert_eq!(codes(src), ["W0502"]);
    let src = "fn f(x: i32?) i32 {\n    match x {\n        v => 0\n        3 => 1\n        null => 2\n    }\n}\n";
    assert_eq!(codes(src), ["W0502"]);
    let src = format!(
        "{COLOR}fn f(c: Color?) i32 {{\n    match c {{\n        null => 0\n        Red | Green | Blue => 1\n        _ => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["W0502"]);
    let src = "fn f(x: i32?) i32 {\n    match x {\n        null => 0\n        null => 1\n        _ => 2\n    }\n}\n";
    assert_eq!(codes(src), ["W0502"]);
}

#[test]
fn match_optional_payload_in_enum() {
    let src = format!(
        "{COLOR}enum Slot {{ Has(c: Color?), Empty }}\nfn f(s: Slot) i32 {{\n    match s {{\n        Has(null) => 0\n        Has(Red) => 1\n        Empty => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
    assert_eq!(
        messages(&src),
        ["match on enum `Slot` is not exhaustive: missing `Has(Green)`"]
    );
    let src = format!(
        "{COLOR}enum Slot {{ Has(c: Color?), Empty }}\nfn f(s: Slot) i32 {{\n    match s {{\n        Has(null) => 0\n        Has(c) => 1\n        Empty => 2\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
}

#[test]
fn match_optional_binding_is_present_value() {
    // A plain binding binds the present value, so it does not cover `null`.
    let src =
        "fn f(x: i32?) bool {\n    match x {\n        null => false\n        v => v\n    }\n}\n";
    assert_eq!(codes(src), ["E0401"]);
    let src = "fn f(x: i32?) i32 {\n    match x {\n        v => v\n    }\n}\n";
    assert_eq!(
        messages(src),
        ["match on `i32?` is not exhaustive: missing `null`"]
    );
    let src = "enum Boxed { Val(n: i32), Nothing }\nfn f(b: Boxed?) i32 {\n    match b {\n        Val(n) => n\n        Nothing => 0\n        null => 1\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn null_pattern_on_enum_rejected() {
    let src = format!(
        "{COLOR}fn f(c: Color) i32 {{\n    match c {{\n        null => 0\n        _ => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), ["E0501"]);
}

#[test]
fn match_optional_missing_both() {
    let src = "fn f(x: i32?) i32 {\n    match x {\n        1 => 0\n    }\n}\n";
    assert_eq!(
        messages(src),
        ["match on `i32?` is not exhaustive: missing `null`, a present value"]
    );
    assert_eq!(
        fixed(src),
        "fn f(x: i32?) i32 {\n    match x {\n        1 => 0\n        null => todo()\n        _ => todo()\n    }\n}\n"
    );
    assert!(codes(&fixed(src)).is_empty());
}

#[test]
fn integer_literal_joined_with_null() {
    let src = "fn f(c: bool) i32? = if c { 1 } else { null }\nfn g(c: bool) u8? = if c { null } else { 2 }\nfn h(c: bool) i64? {\n    let x = if c { 1 } else { null }\n    x\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src = format!("{COLOR}fn f(c: Color) i32? = match c {{ Red => 1, _ => null }}\n");
    assert_eq!(codes(&src), Vec::<&str>::new());
    assert_eq!(
        codes("fn f(c: bool) bool? = if c { 1 } else { null }\n"),
        ["E0401"]
    );
}

#[test]
fn null_check_narrows_local() {
    let src = "fn g(x: i64?) i64 {\n    if x != null { return x }\n    0\n}\nfn h(x: i64?) i64 {\n    if x == null { return 0 }\n    x\n}\nfn k(x: i64?) i64 {\n    if null == x { 0 } else { x }\n}\nfn m(x: i64?) i64 {\n    let y = x\n    if y != null { y } else { 0 }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    // Outside the guarded region the local is still optional.
    let src = "fn g(x: i64?) i64 {\n    if x != null { return x }\n    x\n}\n";
    assert_eq!(codes(src), ["E0401"]);
    let src = "fn h(x: i64?) i64 {\n    if x == null { 0 }\n    x\n}\n";
    assert_eq!(codes(src), ["E0401"]);
}

#[test]
fn match_optional_bool() {
    let src = "fn f(b: bool?) i32 {\n    match b {\n        true => 1\n        false => 0\n        null => 2\n    }\n}\n";
    assert_eq!(codes(src), Vec::<&str>::new());
    let src =
        "fn f(b: bool?) i32 {\n    match b {\n        true => 1\n        null => 2\n    }\n}\n";
    assert_eq!(codes(src), ["E0501"]);
    let src = "fn f(b: bool?) i32 {\n    match b {\n        true => 1\n        false => 0\n        null => 2\n        _ => 3\n    }\n}\n";
    assert_eq!(codes(src), ["W0502"]);
}

#[test]
fn unwrap_needs_optional() {
    let src = "fn f(x: i32) i32 = x!\n";
    assert_eq!(codes(src), ["E0401"]);
    assert_eq!(
        messages(src),
        ["mismatched types: `!` needs an optional, found i32"]
    );
}

#[test]
fn optional_field_on_plain_receiver() {
    let src = "struct User { name: String }\nfn f(u: User) String = u?.name\n";
    assert_eq!(codes(src), Vec::<&str>::new());
}

#[test]
fn coalesce_on_null() {
    assert_eq!(codes("fn f() i32 = null ?? 3\n"), Vec::<&str>::new());
    assert_eq!(codes("fn f() bool = null ?? 3\n"), ["E0401"]);
}

const OPT_PAYLOAD: &str = "enum E { A(x: i64?), B }\n";

#[test]
fn match_names_missing_null_payload() {
    let src = format!(
        "{OPT_PAYLOAD}fn f(e: E) i32 {{\n    match e {{\n        A(v) => 0\n        B => 1\n    }}\n}}\n"
    );
    assert_eq!(
        messages(&src),
        ["match on enum `E` is not exhaustive: missing `A(null)`"]
    );
    assert_eq!(
        fixed(&src),
        format!(
            "{OPT_PAYLOAD}fn f(e: E) i32 {{\n    match e {{\n        A(v) => 0\n        B => 1\n        A(null) => todo()\n    }}\n}}\n"
        )
    );
    assert!(codes(&fixed(&src)).is_empty());
}

#[test]
fn match_payload_wildcard_covers_null() {
    let src = format!(
        "{OPT_PAYLOAD}fn f(e: E) i32 {{\n    match e {{\n        A(_) => 0\n        B => 1\n    }}\n}}\n"
    );
    assert_eq!(codes(&src), Vec::<&str>::new());
    // A whole case still missing keeps the `A(..)` arm.
    let src =
        format!("{OPT_PAYLOAD}fn f(e: E) i32 {{\n    match e {{\n        B => 1\n    }}\n}}\n");
    assert_eq!(
        messages(&src),
        ["match on enum `E` is not exhaustive: missing `A`"]
    );
    assert!(fixed(&src).contains("A(..) => todo()"));
}

#[test]
fn match_names_missing_present_payload() {
    let src = format!(
        "{COLOR}enum S {{ Has(c: Color?), No }}\nfn f(s: S) i32 {{\n    match s {{\n        Has(null) => 0\n        Has(Red) => 1\n        No => 2\n    }}\n}}\n"
    );
    assert_eq!(
        messages(&src),
        ["match on enum `S` is not exhaustive: missing `Has(Green)`"]
    );
}
