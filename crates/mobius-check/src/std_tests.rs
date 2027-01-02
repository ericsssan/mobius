//! The declarations of `std.mob`: a right and a wrong call for each, and what
//! the checker says of programs that rely on them.

use std::collections::HashSet;

use crate::check_source;
use crate::typeck::{declared_functions, matches_call, payload_is_whole, substitutes};

/// A block, a name, a receiver, a right call and a wrong one.
type Call = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const L: &str = "List<String>";
const N: &str = "List<i64>";
const I: &str = "Iter<String>";
const S: &str = "Set<String>";
const M: &str = "Map<String, i64>";
const O: &str = "Option<String>";
const T: &str = "&str";
const W: &str = "String";

#[rustfmt::skip]
const CALLS: &[Call] = &[
    ("Seq", "len", L, "fn() i64", "fn() usize"),
    ("Seq", "isEmpty", L, "fn() bool", "fn() i64"),
    ("Seq", "first", L, "fn() Option<&String>", "fn() Option<String>"),
    ("Seq", "last", L, "fn() Option<&String>", "fn() &String"),
    ("Seq", "get", L, "fn(i64) Option<&String>", "fn(usize) Option<&String>"),
    ("Seq", "iter", L, "fn() Iter<&String>", "fn() Iter<String>"),
    ("Seq", "contains", L, "fn(String) bool", "fn(i64) bool"),
    ("Seq", "indexOf", L, "fn(String) Option<i64>", "fn(String) Option<usize>"),
    ("Seq", "windows", N, "fn(i64) Iter<[]i64>", "fn() Iter<[]i64>"),
    ("Seq", "chunks", N, "fn(i64) Iter<[]i64>", "fn(usize) Iter<[]i64>"),
    ("Seq", "sum", N, "fn() i64", "fn(i64) i64"),
    ("Seq", "min", N, "fn() Option<&i64>", "fn() i64"),
    ("Seq", "max", N, "fn() Option<&i64>", "fn() Option<String>"),
    ("Seq", "count", L, "fn() i64", "fn() usize"),
    ("Seq", "join", L, "fn(&str) String", "fn(char) String"),
    ("Seq", "any", L, "fn(fn(&String) bool) bool", "fn(fn(String) bool) bool"),
    ("Seq", "all", L, "fn(fn(&String) bool) bool", "fn(fn(&String) i64) bool"),
    ("Seq", "find", L, "fn(fn(&String) bool) Option<&String>", "fn(fn(&String) bool) Option<String>"),
    ("Seq", "position", L, "fn(fn(&String) bool) Option<i64>", "fn(fn(&String) bool) Option<usize>"),
    ("Seq", "forEach", L, "fn(fn(&String))", "fn(fn(String))"),
    ("Seq", "inspect", L, "fn(fn(&String)) List<String>", "fn(fn(String)) List<String>"),
    ("Seq", "fold", L, "fn(i64, fn(i64, &String) i64) i64", "fn(i64, fn(i64, String) i64) i64"),
    ("Seq", "reduce", L, "fn(fn(&String, &String) String) Option<String>", "fn(fn(String, String) String) Option<String>"),
    ("Seq", "map", L, "fn(fn(&String) i64) List<i64>", "fn(fn(String) i64) List<i64>"),
    ("Seq", "filter", L, "fn(fn(&String) bool) List<String>", "fn(fn(String) bool) List<String>"),
    ("Seq", "takeWhile", L, "fn(fn(&String) bool) List<String>", "fn(bool) List<String>"),
    ("Seq", "skipWhile", L, "fn(fn(&String) bool) List<String>", "fn(i64) List<String>"),
    ("Seq", "flatMap", L, "fn(fn(&String) List<i64>) List<i64>", "fn(fn(&String) i64) List<i64>"),
    ("Seq", "filterMap", L, "fn(fn(&String) Option<i64>) List<i64>", "fn(fn(&String) i64) List<i64>"),
    ("Seq", "sorted", L, "fn() List<String>", "fn() List<&String>"),
    ("Seq", "sortedBy", L, "fn(fn(&String) i64) List<String>", "fn(fn(String) i64) List<String>"),
    ("Seq", "reversed", L, "fn() List<String>", "fn(i64) List<String>"),
    ("Seq", "rev", L, "fn() List<String>", "fn() String"),
    ("Seq", "dedup", L, "fn() List<String>", "fn() List<i64>"),
    ("Seq", "take", L, "fn(i64) List<String>", "fn(usize) List<String>"),
    ("Seq", "skip", L, "fn(i64) List<String>", "fn() List<String>"),
    ("Seq", "stepBy", L, "fn(i64) List<String>", "fn(bool) List<String>"),
    ("Seq", "copied", N, "fn() List<i64>", "fn() List<&i64>"),
    ("Seq", "cloned", L, "fn() List<String>", "fn() List<&str>"),
    ("Seq", "enumerate", L, "fn() Iter<(i64, &String)>", "fn() Iter<(usize, &String)>"),
    ("Seq", "chain", L, "fn(Iter<String>) List<String>", "fn(Iter<i64>) List<String>"),
    ("Seq", "zip", L, "fn(Iter<i64>) Iter<(&String, i64)>", "fn(Iter<i64>) Iter<(String, i64)>"),
    ("Seq", "concat", L, "fn(&List<String>) List<String>", "fn(&List<i64>) List<String>"),
    ("Seq", "toList", L, "fn() List<String>", "fn() Iter<String>"),
    ("Seq", "collect", L, "fn() List<String>", "fn() Set<String>"),

    ("List", "push", L, "fn(String)", "fn(&str)"),
    ("List", "insert", L, "fn(i64, String)", "fn(String, i64)"),
    ("List", "set", L, "fn(i64, String)", "fn(usize, String)"),
    ("List", "pop", L, "fn() Option<String>", "fn() String"),
    ("List", "remove", L, "fn(i64) String", "fn(String) String"),
    ("List", "getMut", L, "fn(i64) Option<&mut String>", "fn(i64) Option<&String>"),
    ("List", "firstMut", L, "fn() Option<&mut String>", "fn() Option<&String>"),
    ("List", "lastMut", L, "fn() Option<&mut String>", "fn() &mut String"),
    ("List", "iterMut", L, "fn() Iter<&mut String>", "fn() Iter<&String>"),
    ("List", "intoIter", L, "fn() Iter<String>", "fn() Iter<&String>"),
    ("List", "clear", L, "fn()", "fn() bool"),
    ("List", "sort", L, "fn()", "fn() List<String>"),
    ("List", "reverse", L, "fn()", "fn(i64)"),
    ("List", "truncate", L, "fn(i64)", "fn(usize)"),
    ("List", "swap", L, "fn(i64, i64)", "fn(i64)"),
    ("List", "retain", L, "fn(fn(&String) bool)", "fn(fn(String) bool)"),
    ("List", "append", L, "fn(List<String>)", "fn(String)"),
    ("List", "extend", L, "fn(Iter<String>)", "fn(Iter<i64>)"),
    ("List", "drain", L, "fn() Iter<String>", "fn() Iter<&String>"),

    ("Iter", "next", I, "fn() Option<String>", "fn() String"),
    ("Iter", "peek", I, "fn() Option<&String>", "fn() Option<String>"),
    ("Iter", "nth", I, "fn(i64) Option<String>", "fn(usize) Option<String>"),
    ("Iter", "peekable", I, "fn() Iter<String>", "fn() Option<String>"),
    ("Iter", "rev", I, "fn() Iter<String>", "fn() List<String>"),
    ("Iter", "skip", I, "fn(i64) Iter<String>", "fn() Iter<String>"),
    ("Iter", "take", I, "fn(i64) Iter<String>", "fn(usize) Iter<String>"),
    ("Iter", "stepBy", I, "fn(i64) Iter<String>", "fn(bool) Iter<String>"),
    ("Iter", "enumerate", I, "fn() Iter<(i64, String)>", "fn() Iter<(usize, String)>"),
    ("Iter", "chain", I, "fn(Iter<String>) Iter<String>", "fn(Iter<i64>) Iter<String>"),
    ("Iter", "zip", I, "fn(Iter<i64>) Iter<(String, i64)>", "fn(Iter<i64>) Iter<(i64, String)>"),
    ("Iter", "copied", I, "fn() Iter<String>", "fn() List<String>"),
    ("Iter", "cloned", I, "fn() Iter<String>", "fn() Iter<&String>"),
    ("Iter", "count", I, "fn() i64", "fn() usize"),
    ("Iter", "sum", "Iter<i64>", "fn() i64", "fn() Option<i64>"),
    ("Iter", "min", I, "fn() Option<String>", "fn() String"),
    ("Iter", "max", I, "fn() Option<String>", "fn() Option<&String>"),
    ("Iter", "last", I, "fn() Option<String>", "fn(i64) Option<String>"),
    ("Iter", "join", I, "fn(&str) String", "fn(String) String"),
    ("Iter", "any", I, "fn(fn(String) bool) bool", "fn(fn(i64) bool) bool"),
    ("Iter", "all", I, "fn(fn(String) bool) bool", "fn(fn(String) i64) bool"),
    ("Iter", "find", I, "fn(fn(String) bool) Option<String>", "fn(fn(String) bool) String"),
    ("Iter", "position", I, "fn(fn(String) bool) Option<i64>", "fn(fn(String) bool) Option<usize>"),
    ("Iter", "forEach", I, "fn(fn(String))", "fn(fn(i64))"),
    ("Iter", "fold", I, "fn(i64, fn(i64, String) i64) i64", "fn(i64, fn(String, i64) i64) i64"),
    ("Iter", "reduce", I, "fn(fn(String, String) String) Option<String>", "fn(fn(String, String) String) String"),
    ("Iter", "map", I, "fn(fn(String) i64) Iter<i64>", "fn(fn(String) i64) List<i64>"),
    ("Iter", "filter", I, "fn(fn(String) bool) Iter<String>", "fn(fn(String) i64) Iter<String>"),
    ("Iter", "takeWhile", I, "fn(fn(String) bool) Iter<String>", "fn(bool) Iter<String>"),
    ("Iter", "skipWhile", I, "fn(fn(String) bool) Iter<String>", "fn(i64) Iter<String>"),
    ("Iter", "inspect", I, "fn(fn(String)) Iter<String>", "fn(fn(i64)) Iter<String>"),
    ("Iter", "flatMap", I, "fn(fn(String) Iter<i64>) Iter<i64>", "fn(fn(String) i64) Iter<i64>"),
    ("Iter", "filterMap", I, "fn(fn(String) Option<i64>) Iter<i64>", "fn(fn(String) i64) Iter<i64>"),
    ("Iter", "toList", I, "fn() List<String>", "fn() Iter<String>"),
    ("Iter", "collect", I, "fn() List<String>", "fn() String"),

    ("Set", "len", S, "fn() i64", "fn() usize"),
    ("Set", "isEmpty", S, "fn() bool", "fn() i64"),
    ("Set", "contains", S, "fn(String) bool", "fn(i64) bool"),
    ("Set", "insert", S, "fn(String)", "fn(&str)"),
    ("Set", "remove", S, "fn(String) bool", "fn(String) Option<String>"),
    ("Set", "clear", S, "fn()", "fn() bool"),
    ("Set", "iter", S, "fn() Iter<&String>", "fn() Iter<String>"),
    ("Set", "first", S, "fn() Option<&String>", "fn() Option<String>"),
    ("Set", "last", S, "fn() Option<&String>", "fn() &String"),

    ("Map", "len", M, "fn() i64", "fn() usize"),
    ("Map", "isEmpty", M, "fn() bool", "fn() i64"),
    ("Map", "insert", M, "fn(String, i64)", "fn(&str, i64)"),
    ("Map", "get", M, "fn(&String) Option<&i64>", "fn(i64) Option<&i64>"),
    ("Map", "getMut", M, "fn(&String) Option<&mut i64>", "fn(&String) Option<&i64>"),
    ("Map", "containsKey", M, "fn(&String) bool", "fn(&i64) bool"),
    ("Map", "remove", M, "fn(&String) Option<i64>", "fn(&String) i64"),
    ("Map", "clear", M, "fn()", "fn(String)"),
    ("Map", "iter", M, "fn() Iter<(&String, &i64)>", "fn() Iter<(String, i64)>"),
    ("Map", "iterMut", M, "fn() Iter<(&String, &mut i64)>", "fn() Iter<(&mut String, &mut i64)>"),
    ("Map", "keys", M, "fn() List<String>", "fn() List<i64>"),
    ("Map", "values", M, "fn() List<i64>", "fn() List<String>"),

    ("Option", "isSome", O, "fn() bool", "fn() String"),
    ("Option", "isNone", O, "fn() bool", "fn(i64) bool"),
    ("Option", "asRef", O, "fn() Option<&String>", "fn() Option<String>"),
    ("Option", "unwrap", O, "fn() String", "fn() Option<String>"),
    ("Option", "expect", O, "fn(&str) String", "fn(i64) String"),
    ("Option", "unwrapOr", O, "fn(String) String", "fn(&str) String"),
    ("Option", "unwrapOrElse", O, "fn(fn() String) String", "fn(String) String"),
    ("Option", "map", O, "fn(fn(String) i64) Option<i64>", "fn(fn(i64) i64) Option<i64>"),
    ("Option", "filter", O, "fn(fn(String) bool) Option<String>", "fn(fn(String) i64) Option<String>"),
    ("Option", "andThen", O, "fn(fn(String) Option<i64>) Option<i64>", "fn(fn(String) i64) Option<i64>"),
    ("Option", "or", O, "fn(Option<String>) Option<String>", "fn(String) Option<String>"),
    ("Option", "orElse", O, "fn(fn() Option<String>) Option<String>", "fn(Option<String>) Option<String>"),
    ("Option", "okOr", O, "fn(i64) i64!String", "fn(i64) String"),

    ("Union", "isOk", "E!String", "fn() bool", "fn() String"),
    ("Union", "isErr", "E!String", "fn() bool", "fn(E) bool"),

    ("Str", "len", T, "fn() i64", "fn() usize"),
    ("Str", "isEmpty", T, "fn() bool", "fn() i64"),
    ("Str", "trim", T, "fn() &str", "fn() String"),
    ("Str", "toString", T, "fn() String", "fn() &str"),
    ("Str", "toUpper", T, "fn() String", "fn() &str"),
    ("Str", "toLower", T, "fn() String", "fn() char"),
    ("Str", "replace", T, "fn(&str, &str) String", "fn(char, char) String"),
    ("Str", "repeat", T, "fn(i64) String", "fn(usize) String"),
    ("Str", "startsWith", T, "fn(&str) bool", "fn(String) bool"),
    ("Str", "endsWith", T, "fn(&str) bool", "fn(char) bool"),
    ("Str", "contains", T, "fn(&str) bool", "fn(String) bool"),
    ("Str", "indexOf", T, "fn(&str) Option<i64>", "fn(&str) Option<usize>"),
    ("Str", "split", T, "fn(&str) Iter<&str>", "fn(String) Iter<&str>"),
    ("Str", "lines", T, "fn() Iter<&str>", "fn() Iter<String>"),
    ("Str", "splitWhitespace", T, "fn() Iter<&str>", "fn() List<&str>"),
    ("Str", "chars", T, "fn() Iter<char>", "fn() Iter<u8>"),
    ("Str", "bytes", T, "fn() Iter<u8>", "fn() Iter<char>"),
    ("Str", "parse", T, "fn() ParseError!i64", "fn() i64"),

    ("String", "asStr", W, "fn() &str", "fn() String"),
    ("String", "push", W, "fn(&str)", "fn(char)"),
    ("String", "clear", W, "fn()", "fn() String"),

    ("Number", "toString", "i64", "fn() String", "fn() &str"),
    ("Scalar", "toString", "bool", "fn() String", "fn() &str"),
    ("Number", "abs", "i64", "fn() i64", "fn() u64"),
    ("Number", "sqrt", "f64", "fn() f64", "fn() i64"),
    ("Number", "saturatingAdd", "u8", "fn(u8) u8", "fn(i64) u8"),
    ("Number", "checkedAdd", "u8", "fn(u8) Option<u8>", "fn(u8) u8"),
    ("Number", "from", "i64", "fn(i64) i64", "fn() i64"),
    ("Number", "tryFrom", "u8", "fn(i64) Option<u8>", "fn(i64) u8"),

    ("Clone", "clone", L, "fn() List<String>", "fn() &List<String>"),

    ("Fs", "open", "Fs", "fn(&str) FsError!File", "fn(&str) File"),
    ("Fs", "create", "Fs", "fn(&str) FsError!File", "fn() FsError!File"),
    ("Fs", "readToString", "Fs", "fn(&str) FsError!String", "fn(String) FsError!String"),
    ("Fs", "writeString", "Fs", "fn(&str, &str) FsError!void", "fn(&str) FsError!void"),
    ("Fs", "listDir", "Fs", "fn(&str) FsError!List<String>", "fn(&str) List<String>"),
    ("Fs", "remove", "Fs", "fn(&str) FsError!void", "fn(i64) FsError!void"),
    ("Fs", "subdir", "Fs", "fn(&str) Fs", "fn(&str) File"),
    ("Fs", "readOnly", "Fs", "fn() Fs", "fn(&str) Fs"),
    ("Env", "get", "Env", "fn(&str) Option<String>", "fn(&str) String"),
    ("Env", "args", "Env", "fn() List<String>", "fn() String"),
    ("Clock", "now", "Clock", "fn() Instant", "fn() i64"),
    ("Stdio", "stdout", "Stdio", "fn() Writer", "fn() Reader"),
    ("Stdio", "stderr", "Stdio", "fn() Writer", "fn() File"),
    ("Stdio", "stdin", "Stdio", "fn() Reader", "fn() Writer"),
    ("File", "read", "File", "fn() FsError!String", "fn() String"),
    ("File", "write", "File", "fn(&str) FsError!void", "fn(i64) FsError!void"),
    ("File", "close", "File", "fn() FsError!void", "fn(File) FsError!void"),

    ("Builtin", "panic", W, "fn(&str) never", "fn(&str)"),
    ("Builtin", "todo", W, "fn() never", "fn(&str) never"),
    ("Builtin", "unimplemented", W, "fn() never", "fn()"),
    ("Builtin", "assert", W, "fn(bool)", "fn(i64)"),
    ("Builtin", "assertEq", W, "fn(i64, i64)", "fn(i64)"),
    ("Builtin", "skip", W, "fn(&str) never", "fn() never"),
    ("Ambient", "print", W, "fn(i64)", "fn()"),
    ("Ambient", "eprint", W, "fn(i64)", "fn(i64, i64)"),
];

#[test]
fn every_declaration_has_a_right_and_a_wrong_call() {
    for &(block, name, receiver, right, wrong) in CALLS {
        assert!(
            matches_call(block, name, receiver, right),
            "{block}.{name}: {right}"
        );
        assert!(
            !matches_call(block, name, receiver, wrong),
            "{block}.{name}: {wrong}"
        );
    }
    let tested: HashSet<(&str, &str)> = CALLS.iter().map(|c| (c.0, c.1)).collect();
    let declared = declared_functions();
    assert_eq!(declared.len(), tested.len());
    for (block, name) in &declared {
        assert!(
            tested.contains(&(block.as_str(), name.as_str())),
            "{block}.{name}"
        );
    }
}

#[test]
fn std_declarations_are_valid_mobius() {
    let parse = mobius_syntax::parse(include_str!("std.mob"));
    assert_eq!(parse.diagnostics.len(), 0);
}

fn codes(source: &str) -> Vec<&'static str> {
    check_source(source)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

/// A body, and the codes it gets with `names: List<String>`,
/// `nums: List<i64>`, `m: &mut Map<String, i64>` and `s: &str`.
fn bodies(cases: &[(&str, &[&str])]) {
    for (body, expected) in cases {
        let source = format!(
            "fn owned(x: String) bool = true\nfn lent(x: &String) bool = true\n\
             fn number(x: i64) bool = true\nfn take(x: String) {{}}\n\
             fn f(names: List<String>, nums: List<i64>, m: &mut Map<String, i64>, s: &str) {{\n{body}\n}}\n"
        );
        assert_eq!(codes(&source), *expected, "{body}");
    }
}

#[test]
fn lengths_and_positions_are_i64() {
    bodies(&[
        ("let n: i64 = names.len()", &[]),
        ("let n: usize = names.len()", &["E0401"]),
        ("let n: i64 = m.len()", &[]),
        ("let n: usize = m.len()", &["E0401"]),
        ("let r = &names\nlet n: usize = r.len()", &["E0401"]),
        ("let r = &names\nlet n: i64 = r.count()", &[]),
        ("let n: i64 = nums.count()", &[]),
        ("let n: usize = nums.count()", &["E0401"]),
        ("let n: i64 = s.len()", &[]),
        ("let n: usize = s.len()", &["E0401"]),
        ("let n: Option<i64> = nums.position(x => x > 0)", &[]),
        (
            "let n: Option<usize> = nums.position(x => x > 0)",
            &["E0401"],
        ),
        ("let n: Option<i64> = nums.indexOf(1)", &[]),
        ("let n: Option<usize> = nums.indexOf(1)", &["E0401"]),
        // A length indexes without a cast.
        ("let a = names[names.len() - 1].len()", &[]),
        // A length copies.
        ("let n = names.len()\nlet a = n\nlet b = n", &[]),
    ]);
}

#[test]
fn a_list_callback_gets_a_borrow_of_each_item() {
    bodies(&[
        ("let a = names.any(lent)", &[]),
        ("let a = names.any(owned)", &["E0401"]),
        ("let a = nums.any(number)", &[]),
        ("let a: List<i64> = names.map(x => x.len())", &[]),
        ("let a: List<String> = names.map(x => x.clone())", &[]),
        ("let a: List<String> = names.map(x => x)", &["E0401"]),
        ("let a: List<i64> = nums.map(x => x)", &[]),
        ("let a: List<i64> = names.map((x: &String) => x.len())", &[]),
        ("let a = names.map((x: String) => 1)", &["E0401"]),
        ("names.forEach(x => take(x.clone()))", &[]),
        ("names.forEach(x => take(x))", &["E0702"]),
        (
            "let a = names.filter(x => x.len() > 0)\nlet b = names.len()",
            &[],
        ),
    ]);
}

#[test]
fn a_map_lookup_takes_a_key_or_a_borrow_of_one() {
    bodies(&[
        ("let a: i64 = m.get(\"k\")!", &[]),
        ("let a: i64 = m[\"k\"]", &[]),
        ("let a: bool = m.containsKey(\"k\")", &[]),
        ("let a: i64 = m.containsKey(\"k\")", &["E0401"]),
        ("let a = m.remove(\"k\")", &[]),
        (
            "let k = \"k\".toString()\nlet a: bool = m.containsKey(&k)",
            &[],
        ),
        ("m.insert(\"k\".toString(), 1)", &[]),
        ("m.insert(\"k\", 1)", &["E0401"]),
    ]);
}

#[test]
fn a_string_boundary_is_a_str() {
    bodies(&[
        ("let a = s.startsWith(\"a\")", &[]),
        ("let p = \"a\".toString()\nlet a = s.startsWith(&p)", &[]),
        ("let p = \"a\".toString()\nlet a = s.startsWith(p)", &[]),
        ("let a = s.endsWith('a')", &["E0401"]),
    ]);
}

#[test]
fn substitution_goes_into_every_part() {
    for (generic, expected) in [
        ("(T, T)", "(i64, i64)"),
        ("[]T", "[]i64"),
        ("[3]T", "[3]i64"),
        ("Iter<T>", "Iter<i64>"),
        ("Set<T>", "Set<i64>"),
        ("Iter<(&T, []T)>", "Iter<(&i64, []i64)>"),
    ] {
        assert!(substitutes(generic, expected), "{generic}");
    }
}

#[test]
fn an_enum_payload_keeps_its_whole_type() {
    let source = "enum E { Only(x: (i64, []bool)) }\nfn f(x: (i64, []bool)) {}\n";
    assert!(payload_is_whole(source));
}

#[test]
fn a_list_of_tuples_lends_its_items_too() {
    let source = "fn take(x: String) bool = true\n\
                  fn f(xs: List<(String, i64)>) {\nlet _ = xs.map(p => take(p.0))\n}\n";
    assert_eq!(codes(source), ["E0702"]);
}
/// The standard type is named in many ways here.
#[test]
fn a_std_name_declared_on_a_std_type_is_refused() {
    for (source, expected) in [
        (
            r#"trait Tally { fn count(self: &Self) String }
impl Tally for List<i64> { fn count(self: &Self) String = "n".toString() }
fn f(xs: List<i64>) {
    let n = xs.count()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait Tally { fn len(self: &Self) String }
impl Tally for Map<i64, i64> { fn len(self: &Self) String = "n".toString() }
fn f(m: Map<i64, i64>) {
    let n = m.len()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait Each { fn any(self: &Self, f: fn(String) bool) bool }
impl Each for List<String> { fn any(self: &Self, f: fn(String) bool) bool = true }
fn take(s: String) bool = true
fn f(xs: List<String>) bool = xs.any(take)
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tally { fn count(self: &Self) String }
impl Tally for List<i64> { fn count(self: &Self) String = "n".toString() }
fn f(xs: List<i64>) {
    let s: String = xs.count()
}
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Put { fn insert(self: &mut Self, k: &str) }
impl Put for Map<String, i64> { fn insert(self: &mut Self, k: &str) {} }
fn f(m: &mut Map<String, i64>) { m.insert("a") }
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tally { fn len(self: &Self) u32 }
impl Tally for Map<i64, i64> { fn len(self: &Self) u32 = 1 }
fn f(m: Map<i64, i64>) {
    let n: u32 = m.len()
}
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Pre { fn startsWith(self: &Self, c: char) bool }
impl Pre for String { fn startsWith(self: &Self, c: char) bool = true }
fn f(s: String) bool = s.startsWith('a')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T {
    fn count(self: &Self) bool
}
impl T for List<i64> {
    fn count(self: &Self) bool = true
}
fn f(xs: List<i64>) bool = xs.count()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T { fn forEach(self: &Self, f: fn(String)) }
impl T for List<String> {
    fn forEach(self: &Self, f: fn(String)) { f("mine".toString()) }
}
fn consume(s: String) {}
fn g(names: List<String>) { names.forEach(consume) }
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T { fn indexOf(self, v: i64) i64 }
impl T for List<i64> {
    fn indexOf(self, v: i64) i64 = 1
}
fn take(x: List<i64>) {}
fn f() {
    var xs: List<i64> = [1]
    let n = xs.indexOf(1)
    take(xs)
}
"#,
            &["E0316", "E0701"] as &[&str],
        ),
        (
            r#"struct S { n: i64 }
impl S { fn eat(self) {} }
trait T { fn len(self: &Self) S }
impl T for List<i64> {
    fn len(self: &Self) S = S { n: 1 }
}
fn f(xs: List<i64>) {
    let s = xs.len()
    s.eat()
    s.eat()
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait T {
    fn len(self: &Self) String
}
impl T for List<i64> {
    fn len(self: &Self) String = "x".toString()
}
fn take<A>(a: A) {}
fn f(xs: List<i64>) {
    let a = xs.len()
    take(a)
    take(a)
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait T {
    fn len(self: &Self) bool
}
impl T for Map<i64, i64> {
    fn len(self: &Self) bool = true
}
fn f(m: Map<i64, i64>) bool = m.len()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T {
    fn startsWith(self: &Self, c: char) bool
}
impl T for String {
    fn startsWith(self: &Self, c: char) bool = true
}
fn f(s: String) bool = s.startsWith('c')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"type L = List<i64>
trait Tally { fn count(self: &Self) String }
impl Tally for L { fn count(self: &Self) String = "n".toString() }
fn f(xs: List<i64>) {
    let n = xs.count()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"type Many<T> = List<T>
trait Tally { fn count(self: &Self) String }
impl<T> Tally for Many<T> { fn count(self: &Self) String = "n".toString() }
fn f(xs: List<i64>) {
    let n = xs.count()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait Tally { fn count(self: &Self) String }
impl Tally for []i64 { fn count(self: &Self) String = "n".toString() }
fn f(xs: []i64) {
    let n = xs.count()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait Tally { fn count(self: &Self) String }
impl Tally for [2]i64 { fn count(self: &Self) String = "n".toString() }
fn f(xs: [2]i64) {
    let n = xs.count()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"type M = Map<i64, i64>
trait Tally { fn len(self: &Self) String }
impl Tally for M { fn len(self: &Self) String = "n".toString() }
fn f(m: Map<i64, i64>) {
    let n = m.len()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"type L = List<i64>
trait Tally { fn count(self: &Self) String }
impl Tally for L { fn count(self: &Self) String = "n".toString() }
fn f(xs: List<i64>) {
    let s: String = xs.count()
}
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"type Many<T> = List<T>
trait Pre { fn count(self: &Self) String }
impl<T> Pre for Many<T> { fn count(self: &Self) String = "n".toString() }
fn f(s: List<i64>) { let c: String = s.count() }
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"type M = Map<i64, i64>
trait Pre { fn len(self: &Self) String }
impl Pre for M { fn len(self: &Self) String = "n".toString() }
fn f(s: M) { let c: String = s.len() }
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"type Name = String
trait Pre { fn startsWith(self: &Self, c: char) bool }
impl Pre for Name { fn startsWith(self: &Self, c: char) bool = true }
fn f(s: String) bool = s.startsWith('a')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tally { fn count(self: &Self) String }
impl Tally for []i64 { fn count(self: &Self) String = "n".toString() }
fn f(xs: []i64) {
    let s: String = xs.count()
}
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Pre { fn count(self: &Self) String }
impl Pre for [2]i64 { fn count(self: &Self) String = "n".toString() }
fn f(s: [2]i64) { let c: String = s.count() }
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T { fn len(self: &Self) bool }
impl T for [2]i64 { fn len(self: &Self) bool = true }
fn f(xs: [2]i64) bool = xs.len()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T { fn len(self: &Self) bool }
impl T for []i64 { fn len(self: &Self) bool = true }
fn f(xs: []i64) bool = xs.len()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn len(self: &Self) bool }
impl<T> Tr for T { fn len(self: &Self) bool = true }
fn f(s: List<i64>) bool = s.len()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Pre { fn startsWith(self: &Self, c: char) bool }
impl Pre for str { fn startsWith(self: &Self, c: char) bool = true }
fn f(s: &str) bool = s.startsWith('a')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Pre { fn endsWith(self: &Self, c: char) bool }
impl Pre for str { fn endsWith(self: &Self, c: char) bool = true }
fn f() bool = "abc".endsWith('c')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Pre { fn startsWith(self: &Self, c: char) bool }
impl Pre for &str { fn startsWith(self: &Self, c: char) bool = true }
fn f(s: &str) bool = s.startsWith('a')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait T { fn startsWith(self: &Self, c: char) bool }
impl T for str { fn startsWith(self: &Self, c: char) bool = true }
fn f(s: &str) bool = s.startsWith('a')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn endsWith(self: &str, c: char) bool }
impl Tr for str { fn endsWith(self: &str, c: char) bool = true }
fn f(s: &str) bool = s.endsWith('a')
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn len(self: &Self) char }
impl Tr for []String { fn len(self: &Self) char = 'a' }
fn f(s: String) {
    let n: usize = s.len()
}
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn len(self: &Self) char }
impl Tr for []String { fn len(self: &Self) char = 'a' }
fn f(s: String) {
    let n: bool = s.len()
}
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn clone(self: &Self) i64 }
impl Tr for List<i64> { fn clone(self: &Self) i64 = 1 }
fn f(s: List<String>) i64 = s.clone()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn contains(self: &Self, v: i64) i64 }
impl Tr for List<i64> { fn contains(self: &Self, v: i64) i64 = 1 }
fn f(s: List<String>) i64 = s.contains("a".toString())
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn get(self: &Self, k: i64) i64 }
impl Tr for Map<i64, i64> { fn get(self: &Self, k: i64) i64 = 1 }
fn f(m: Map<String, i64>, k: String) i64 = m.get(k)
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn isSome(self: &Self) i64 }
impl Tr for Option<i64> { fn isSome(self: &Self) i64 = 1 }
fn f(s: Option<String>) i64 = s.isSome()
"#,
            &["E0316", "E0401"] as &[&str],
        ),
        (
            r#"trait Tally { fn len(self: &Self) String }
impl Tally for List<String> { fn len(self: &Self) String = "n".toString() }
fn g(x: i64) {}
fn f(xs: List<i64>) {
    let n = xs.len()
    g(n)
    g(n)
}
"#,
            &["E0316"] as &[&str],
        ),
        (
            r#"trait Tally { fn count(self: &Self) String }
impl Tally for List<i64> { fn count(self: &Self) String = "n".toString() }
fn f(xs: List<String>) {
    let n = xs.count()
    let a = n
    let b = n
}
"#,
            &["E0316"] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn another_name_or_the_users_own_type_is_not_refused() {
    for (source, expected) in [
        (
            r#"trait Tr { fn trim(self: &Self) char }
impl Tr for []String { fn trim(self: &Self) char = 'a' }
fn take(s: String) {}
fn f(s: String) {
    let n: bool = s.trim()
}
"#,
            &["E0401"] as &[&str],
        ),
        (
            r#"trait Tr { fn toString(self) i64 }
impl Tr for (i64, i64) { fn toString(self) i64 = 1 }
fn f(n: i64) {
    let s: bool = n.toString()
}
"#,
            &["E0401"] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn a_borrowed_string_is_a_string_boundary() {
    for (source, expected) in [
        (
            r#"fn f(s: &str, ps: List<String>) bool {
    for p in &ps {
        if s.startsWith(p) { return true }
    }
    false
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) bool = ps.any(p => s.startsWith(p))
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) bool {
    if let Some(p) = ps.first() { s.startsWith(p) } else { false }
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) bool = s.startsWith(ps.first()!)
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) bool {
    for p in ps.iter() {
        if s.startsWith(p) { return true }
    }
    false
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: &List<String>) bool {
    for p in ps {
        if s.startsWith(p) { return true }
    }
    false
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) bool = ps.iter().any(p => s.startsWith(p))
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) List<String> = ps.filter(p => s.endsWith(p))
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, p: Option<String>) Option<bool> = p.map(x => s.startsWith(x))
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: &str, ps: List<String>) bool {
    for p in &ps {
        if s.endsWith(p) { return true }
    }
    false
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(s: String, a: String) bool {
    s.startsWith(a)
}
"#,
            &[] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn lists_of_borrows_fit_each_other() {
    for (source, expected) in [
        (
            r#"fn f(names: List<String>) {
    var ys = names.map(x => x)
    ys = names.map(x => x)
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(names: List<String>) {
    var ys = names.map(x => x)
    ys = ys
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(names: List<String>) {
    var ys = names.map(x => x)
    ys = ys.filter(y => y.len() > 0)
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(names: List<String>) {
    let ys = [names.map(x => x), names.map(x => x)]
}
"#,
            &[] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn a_list_callback_gets_a_copy_of_an_item_that_copies() {
    for (source, expected) in [
        (
            r#"fn f(xs: List<Fs>) List<Fs> = xs.map(c => c)
"#,
            &[] as &[&str],
        ),
        (
            r#"fn use(c: Clock) {}
fn f(xs: List<Clock>) { xs.forEach(use) }
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(xs: List<[2]i64>) List<[2]i64> = xs.map(x => x)
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(xs: List<(i64, i64)>) List<(i64, i64)> = xs.map(c => c)
"#,
            &[] as &[&str],
        ),
        (
            r#"fn ok(c: (i64, i64)) bool = true
fn f(xs: List<(i64, i64)>) bool = xs.any(ok)
"#,
            &["E0001", "E0001"] as &[&str],
        ),
        (
            r#"struct U { pos: (i64, i64) }
fn f(us: List<U>) {
    let a = us.map(u => u.pos)
}
"#,
            &[] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn a_position_borrows_nothing() {
    for (source, expected) in [
        (
            r#"fn drop_item(names: &mut List<String>, name: String) {
    match names.indexOf(name) {
        Some(i) => { let gone = names.remove(i) },
        None => {},
    }
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(xs: &mut List<i64>) {
    let at = xs.indexOf(2).unwrapOr(0)
    xs.push(1)
    print(at)
}
"#,
            &[] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn a_lookup_result_and_a_generic_callback_stay_accepted() {
    for (source, expected) in [
        (
            r#"fn f(m: &Map<String, i64>) Option<&i64> {
    m.get("a")
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(m: &Map<String, String>) &str {
    match m.get("a") { Some(v) => v, None => "" }
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f<T>(xs: List<T>, p: fn(T) bool) List<T> {
    xs.filter(p)
}
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(text: String) u16 = text.parse<u16>() catch 8080
"#,
            &[] as &[&str],
        ),
        (
            r#"fn f(text: &str) {
    let port = text.parse<u16>() catch 8080
}
"#,
            &[] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn a_std_result_of_unknown_type_is_still_a_std_value() {
    // None of these reaches the fields of `m.Q`, which are private.
    for body in [
        "fn f(xs: Set<i64>) {\n for y in xs.filter(x => true) { let a = y.secret }\n}",
        "fn f(xs: Set<i64>) {\n let a = xs.count().secret\n}",
        "fn f(xs: Set<String>) {\n for t in xs { for y in t.chars() { let a = y.secret } }\n}",
        "fn f(xs: Set<String>) {\n for t in xs { for y in t.trim().chars() { let a = y.secret } }\n}",
    ] {
        let module = |name: &str, src: String| crate::ModuleSource {
            path: format!("{name}.mob"),
            package: "app".to_string(),
            name: name.to_string(),
            src,
        };
        let files = [
            module("main", format!("import app.m\n{body}\n")),
            module("m", "pub struct Q { secret: i64 }\n".to_string()),
        ];
        let found: Vec<_> = (crate::check_package(&files).iter())
            .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
            .collect();
        assert_eq!(found, [""; 0], "{body}");
    }
}

#[test]
fn a_tuple_field_of_a_lent_item_copies_when_its_parts_do() {
    let source = "struct U { pos: (i64, i64) }\n\
                  fn f(us: List<U>) {\nlet _ = us.map(u => { let p = u.pos\n p })\n}\n";
    assert_eq!(codes(source), [""; 0]);
}

#[test]
fn the_chained_example_of_the_spec_checks() {
    let source = "struct User { name: String, active: bool }\n\
                  fn f(users: List<User>) {\nlet names = users\n\
                  .filter(u => u.active)\n.map(u => u.name.clone())\n}\n";
    assert_eq!(codes(source), [""; 0]);
}

#[test]
fn parse_has_no_result_type() {
    for (source, expected) in [
        (
            r#"fn f(s: String) ParseError!i64 = try s.parse<i64>()
"#,
            &["E0308"] as &[&str],
        ),
        (
            r#"error ParseError { Bad }
fn g() ParseError!i64 = error.Bad
fn f(s: String) ParseError!i64 = try s.parse<i64>()
"#,
            &[] as &[&str],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn every_way_of_naming_a_std_type_is_covered() {
    for (head, name) in [
        ("impl T for List<i64>", "count"),
        ("impl T for &List<i64>", "count"),
        ("type Many<X> = List<X>\nimpl<X> T for Many<X>", "count"),
        ("type Text = String\nimpl T for Text", "trim"),
        ("impl T for String", "len"),
        ("impl T for str", "len"),
        ("impl T for []i64", "len"),
        ("impl T for [2]i64", "len"),
        ("impl T for Iter<i64>", "count"),
        ("impl T for []fn()", "len"),
        ("impl T for [](i64, i64)", "len"),
        ("impl T for Set<i64>", "insert"),
        ("impl T for Map<i64, i64>", "keys"),
        ("impl T for Option<i64>", "isSome"),
        ("impl<X> T for Option<X>", "unwrap"),
        ("impl T for i64", "abs"),
        ("impl T for List", "count"),
        ("impl T for Set", "insert"),
        ("impl T for Map", "keys"),
        ("impl T for Option", "isSome"),
        ("impl T for Iter", "count"),
        ("impl T for bool", "toString"),
        ("impl T for Fs", "open"),
        ("impl T for (i64, i64)", "clone"),
        ("impl<X> T for X", "len"),
        ("impl<X: Clone> T for &X", "push"),
        ("impl T for &List", "count"),
        ("impl T for &mut List", "count"),
        ("impl T for & &List<i64>", "count"),
        ("impl T for (List)", "count"),
        ("type L = List\nimpl T for L", "count"),
        ("type Same<X> = X\nimpl T for Same<List>", "count"),
        ("type R = &List\nimpl T for R", "count"),
        ("type R<X> = &X\nimpl<X> T for R<X>", "count"),
        ("impl T for &Map", "len"),
        ("impl T for &Set", "insert"),
        ("impl T for &Option", "isSome"),
        ("impl T for &Iter", "count"),
        ("impl T for Iter<i64>", "len"),
        ("impl T for Iter<i64>", "indexOf"),
        ("impl T for f32", "abs"),
        ("impl T for f32", "toString"),
        ("impl T for Instant", "clone"),
        ("impl T for Duration", "clone"),
        ("impl T for Id<i64>", "clone"),
        ("impl T for Pid", "clone"),
        ("impl T for Arena", "clone"),
        ("impl T for Secret", "clone"),
        ("impl T for Inbox", "clone"),
        ("impl T for Caps", "clone"),
        ("impl T for never", "clone"),
        ("import std.time\nimpl T for &time.Instant", "clone"),
        ("import std.fs\nimpl T for fs.Fs", "open"),
    ] {
        let source = |name: &str| {
            let method = format!("fn {name}(self: &Self) bool");
            let (imports, head) = match head.split_once('\n') {
                Some((first, rest)) if first.starts_with("import") => (first, rest),
                _ => ("", head),
            };
            format!("{imports}\ntrait T {{ {method} }}\n{head} {{ {method} = true }}\n")
        };
        assert_eq!(codes(&source(name)), ["E0316"], "{head} {name}");
        assert_eq!(codes(&source("own")), [""; 0], "{head}");
    }
}

#[test]
fn a_default_method_and_the_users_own_types() {
    let default = "trait T { fn len(self: &Self) bool = true }\nimpl T for List<i64> {}\n";
    assert_eq!(codes(default), ["E0316"]);
    for target in ["S", "E", "Id", "Wrap<i64>"] {
        let source = format!(
            "struct S {{ n: i64 }}\nstruct Wrap<X> {{ x: X }}\nenum E {{ A }}\ndistinct Id = u64\n\
             trait T {{ fn len(self: &Self) bool }}\n\
             impl T for {target} {{ fn len(self: &Self) bool = true }}\n"
        );
        assert_eq!(codes(&source), [""; 0], "{target}");
    }
}

#[test]
fn a_type_of_another_module_is_followed() {
    let module = |name: &str, src: &str| crate::ModuleSource {
        path: format!("{name}.mob"),
        package: "app".to_string(),
        name: name.to_string(),
        src: src.to_string(),
    };
    let files = [
        module(
            "main",
            "import app.m\nimpl m.Tally for m.Numbers { fn count(self: &Self) bool = true }\n",
        ),
        module(
            "m",
            "pub trait Tally { fn count(self: &Self) bool }\npub type Numbers = List<i64>\n",
        ),
    ];
    let found: Vec<_> = (crate::check_package(&files).iter())
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code))
        .collect();
    assert_eq!(found, ["E0316"]);
}

#[test]
fn a_name_the_checker_types_on_an_iterator_is_not_declared_on_one() {
    for call in [
        "len()",
        "isEmpty()",
        "first()",
        "get(0)",
        "getMut(0)",
        "indexOf(1)",
        "contains(1)",
        "iter()",
        "iterMut()",
        "intoIter()",
        "dedup()",
        "reversed()",
        "sorted()",
        "sortedBy(x => 1)",
        "push(\"q\")",
        "insert(0, \"q\")",
    ] {
        let name = call.split('(').next().unwrap();
        let typed =
            format!("struct B {{}}\nfn f(xs: List<i64>) {{\n    let b: B = xs.iter().{call}\n}}\n");
        assert_eq!(codes(&typed), ["E0401"], "{call}");
        let declared = format!(
            "trait T {{ fn {name}(self: &Self) String }}\n\
             impl T for Iter<i64> {{ fn {name}(self: &Self) String = \"n\".toString() }}\n"
        );
        assert_eq!(codes(&declared), ["E0316"], "{call}");
    }
}

#[test]
fn a_call_does_not_silently_get_the_std_method_instead_of_a_declared_one() {
    for (target, receiver, name, call) in [
        ("&List", "List<i64>", "count", "xs.count()"),
        ("&mut Map", "Map<i64, i64>", "len", "xs.len()"),
        ("& &List<i64>", "List<i64>", "count", "xs.count()"),
        ("Iter<i64>", "List<i64>", "len", "xs.iter().len()"),
        ("Iter<i64>", "List<i64>", "indexOf", "xs.iter().indexOf()"),
    ] {
        let source = format!(
            "trait T {{ fn {name}(self: &Self) String }}\n\
             impl T for {target} {{ fn {name}(self: &Self) String = \"n\".toString() }}\n\
             fn f(xs: {receiver}) {{\n    let n = {call}\n    let a = n\n    let b = n\n}}\n"
        );
        assert!(codes(&source).contains(&"E0316"), "{target} {call}");
    }
}
