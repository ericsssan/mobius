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
    ("Str", "parse", T, "fn() Option<i64>", "fn() i64"),

    ("String", "asStr", W, "fn() &str", "fn() String"),
    ("String", "push", W, "fn(&str)", "fn(char)"),
    ("String", "clear", W, "fn()", "fn() String"),

    ("Number", "toString", "i64", "fn() String", "fn() &str"),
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
        (
            "let k = \"k\".toString()\nlet a: String = m.get(&k)!",
            &["E0401"],
        ),
        ("let a: String = m.get(\"k\")!", &["E0401"]),
        ("m.insert(\"k\".toString(), 1)", &[]),
        ("m.insert(\"k\", 1)", &["E0401"]),
    ]);
}

#[test]
fn a_string_boundary_is_a_str() {
    bodies(&[
        ("let a = s.startsWith(\"a\")", &[]),
        ("let p = \"a\".toString()\nlet a = s.startsWith(&p)", &[]),
        (
            "let p = \"a\".toString()\nlet a = s.startsWith(p)",
            &["E0401"],
        ),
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
