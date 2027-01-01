//! Small programs for some rules of `docs/spec.md`, in the order of its
//! sections. A row with no codes is a valid program.

use crate::{ModuleSource, check_package};

/// In front of every program.
const PRELUDE: &str = "struct User { name: String, age: i64 }
struct Two { a: User, b: User }
struct Holder { u: User }
error Er { Bad }
impl User { fn same(u: &User) &User = u }
fn mk() User = User { name: \"a\".toString(), age: 1 }
fn own(u: User) {}
fn show(u: &User) {}
fn bump(u: &mut User) {}
fn inc(n: &mut i64) {}
fn eat(u: User) bool = true
fn parse(u: User) Er!i64 = 1
fn read(u: &User) Er!&User = u
fn load() Er!i64 = 1
fn run(g: fn() void) { g() }
";

/// Module `app.lib`, for the programs that import it.
const LIB: &str = "pub struct P { x: i64 }
impl P { fn secret() {}
pub fn open() {} }
";

/// (section and rule, codes, program). Codes that end in `..` name the first
/// one; errors that follow from it may come after.
#[rustfmt::skip]
const ROWS: &[(&str, &str, &str)] = &[
    ("1.5 escape at the end of a line", "E0102 ..", "const A = \"a\\\n\""),
    ("1.5 raw string without an end", "E0102", "const A = \"\"\"abc"),
    ("1.5 character without an end", "E0102", "const A = 'a"),

    ("3 value at the end of a void body", "E0401", "fn f() { 1 }"),
    ("3 value of an `if` in a void body", "E0401", "fn f(c: bool) { if c { 1 } else { 2 } }"),
    ("3 call at the end of a void body", "", "fn f(c: bool) { if c { own(mk()) } else { own(mk()) } }"),

    ("4.2 compound assignment to a bool", "E0401", "fn f() { var b = true\nb += 1 }"),
    ("4.2 compound assignment to an integer", "", "fn f() { var n = 1\nn += 1 }"),

    ("4.7 distinct type of a non-integer", "E0401", "distinct X = f64"),
    ("4.7 distinct type of an integer", "", "distinct X = u32"),

    ("5.2 unknown name in a guard", "E0308", "fn f(n: i64) i64 = match n { 1 if nope => 1, _ => 2 }"),
    ("5.2 parameter in a guard", "", "fn f(n: i64, c: bool) i64 = match n { 1 if c => 1, _ => 2 }"),

    ("7.1 copy of a tuple of scalars", "", "fn f(n: (i64, bool)) { let a = n\nlet b = n }"),
    ("7.1 tuple taken apart twice", "E0701", "fn f(t: (User, User)) { let (a, b) = t\nlet (c, d) = t }"),
    ("7.1 struct taken apart after a field moved", "E0701 ..", "fn f(t: Two) { own(t.a)\nlet { a, b } = t }"),
    ("7.1 struct taken apart after it moved", "E0701 ..", "fn f(t: Two) { let s = t\nlet { a, b } = t }"),
    ("7.1 struct taken apart once", "", "fn f(t: Two) { let { a, b } = t\nown(a)\nown(b) }"),
    ("7.1 second field moved twice", "E0701", "fn f(t: Two) { let x = t.a\nlet y = t.b\nown(t.b) }"),
    ("7.1 each field moved once", "", "fn f(t: Two) { let x = t.a\nlet y = t.b }"),
    ("7.1 write to a field of a moved value", "E0701", "fn f() { var u = mk()\nown(u)\nu.age = 2 }"),
    ("7.1 write to an element of a moved list", "E0701", "fn f() { var xs: List<i64> = [1]\nlet ys = xs\nxs[0] = 2 }"),
    ("7.1 moved value in the index of a write", "E0701", "fn f() { var xs: List<i64> = [1]\nlet u = mk()\nown(u)\nxs[u.age] = 2 }"),
    ("7.1 moved value in an index", "E0701", "fn f() { let xs: List<i64> = [1]\nlet u = mk()\nown(u)\nlet a = xs[u.age] }"),
    ("7.1 index read before the move", "", "fn f() { var xs: List<i64> = [1]\nlet u = mk()\nxs[u.age] = xs[u.age]\nown(u) }"),
    ("7.1 moved value in a template", "E0701", "fn f() { let u = mk()\nown(u)\nprint(\"${u.age}\") }"),
    ("7.1 template before the move", "", "fn f() { let u = mk()\nprint(\"${u.age}\")\nown(u) }"),
    ("7.1 field shorthand moves", "E0701", "fn f() { let u = mk()\nlet h = Holder { u }\nown(u) }"),
    ("7.1 field shorthand of a moved value", "E0701", "fn f() { let u = mk()\nown(u)\nlet h = Holder { u } }"),
    ("7.1 field shorthand", "", "fn f() { let u = mk()\nlet h = Holder { u }\nshow(&h.u) }"),
    ("7.1 pipe moves", "E0701", "fn f() { let u = mk()\nu |> own()\nown(u) }"),
    ("7.1 pipe of a borrow", "", "fn f() { let u = mk()\n(&u) |> show()\nown(u) }"),
    ("7.1 moved value after a minus", "E0701", "fn f() { let u = mk()\nown(u)\nlet n = -u.age }"),
    ("7.1 moved value on the right of an operator", "E0701", "fn f() { let u = mk()\nown(u)\nlet n = 1 + u.age }"),
    ("7.1 move on the right of `&&`", "E0701", "fn f(c: bool) { let u = mk()\nlet n = c && eat(u)\nown(u) }"),
    ("7.1 move on the right of `||`", "E0701", "fn f(c: bool) { let u = mk()\nlet n = c || eat(u)\nown(u) }"),
    ("7.1 move in the condition of `if`", "E0701", "fn f() { let u = mk()\nif eat(u) { }\nown(u) }"),
    ("7.1 move in the condition of `while`", "E0701", "fn f() { let u = mk()\nwhile eat(u) { } }"),
    ("7.1 new value in the condition of `while`", "", "fn f() { while eat(mk()) { } }"),
    ("7.1 moved value in a guard", "E0701", "fn f(n: i64) i64 { let u = mk()\nown(u)\nmatch n { 1 if u.age > 1 => 1, _ => 2 } }"),
    ("7.1 move before `catch`", "E0701", "fn f() { let u = mk()\nlet n = parse(u) catch 0\nown(u) }"),
    ("7.1 moved value before `catch`", "E0701", "fn f() { let u = mk()\nown(u)\nlet n = parse(u) catch 0 }"),
    ("7.1 move in the handler of `catch`", "E0701", "fn f() { let u = mk()\nlet n = load() catch e => { own(u)\n0 }\nown(u) }"),
    ("7.1 error named like a moved value", "", "fn t(e: Er) i64 = 1\nfn f() { let e = mk()\nown(e)\nlet n = load() catch e => { t(e) } }"),

    ("7.2 shared borrow through a function value", "E0401", "fn f(u: &User) { let g = bump\ng(u) }"),
    ("7.2 mutable borrow through a function value", "", "fn f(u: &mut User) { let g = bump\ng(u) }"),
    ("7.2 iterator of a temporary", "E0713", "fn ys() List<i64> = [1]\nfn f() { let it = ys().iter()\nfor y in it { print(y) } }"),
    ("7.2 iterator of a temporary in `for`", "", "fn ys() List<i64> = [1]\nfn f() { for y in ys().iter() { print(y) } }"),

    ("7.3 `&mut` of a shared field returned", "E0301 ..", "fn f(t: &Two) &mut User = &mut t.a"),
    ("7.3 `&mut` of a shared element returned", "E0301 ..", "fn f(t: &List<User>) &mut User { return &mut t[0] }"),
    ("7.3 `&mut` of a mutable field returned", "", "fn f(t: &mut Two) &mut User = &mut t.a"),
    ("7.3 local returned through an associated function", "E0707", "fn f(x: &User) &User { let u = mk()\nUser.same(&u) }"),
    ("7.3 local returned from the left of `catch`", "E0707", "fn f(x: &User) &User { let u = mk()\nread(&u) catch x }"),
    ("7.3 local returned from the right of `catch`", "E0707", "fn f(x: &User) &User { let u = mk()\nread(x) catch &u }"),
    ("7.3 parameter returned on both sides of `catch`", "", "fn f(x: &User) &User { read(x) catch x }"),

    ("7.4 write while an associated function's result is used", "E0709", "fn f(var u: User) { let r = User.same(&u)\nu.age = 1\nshow(r) }"),
    ("7.4 write after that result is used", "", "fn f(var u: User) { let r = User.same(&u)\nshow(r)\nu.age = 1 }"),
    ("7.4 write while the result of `catch` is used", "E0709", "fn f(var u: User, w: &User) { let r = read(&u) catch w\nu.age = 1\nshow(r) }"),
    ("7.4 move while a named argument is borrowed", "E0709", "fn id<T>(a: T) T = a\nfn f() { let u = mk()\nlet r = id(a: &u)\nown(u)\nshow(r) }"),
    ("7.4 template while mutably borrowed", "E0708", "fn f() { var n = 1\nlet r = &mut n\nprint(\"${n}\")\ninc(r) }"),
    ("7.4 write to an element while borrowed", "E0709", "fn f() { var xs = [mk()]\nlet r = &xs[0]\nxs[0] = mk()\nshow(r) }"),
    ("7.4 `drain` while an element is borrowed", "E0709", "fn f() { var xs = [2, 1]\nlet r = &xs[0]\nlet ys = xs.drain()\nprint(r) }"),
    ("7.4 `drain` after the borrow", "", "fn f() { var xs = [2, 1]\nlet r = &xs[0]\nprint(r)\nlet ys = xs.drain() }"),

    ("7.6 moved value used in a lambda", "E0701", "fn f() { let u = mk()\nown(u)\nrun(() => { show(&u) }) }"),
    ("7.6 captured value moved by field shorthand", "E0702", "fn f() { let u = mk()\nrun(() => { let h = Holder { u } }) }"),
    ("7.6 captured value read", "", "fn f() { let u = mk()\nrun(() => { show(&u) })\nown(u) }"),
    ("7.6 lambda parameter named like a moved value", "", "fn f() { let u = mk()\nlet g = (u: i64) => u + 1\nown(u)\nlet n = g(1) + 1 }"),

    ("8.2 `ok` with two values", "E0309", "fn f() !i64 = ok(1, 2)"),
    ("8.4 `ok` pattern with two names", "E0501", "fn f() i64 = match load() { ok(a, b) => 1, error e => 2 }"),
    ("8.4 `ok` pattern with one name", "", "fn f() i64 = match load() { ok(a) => a, error e => 2 }"),
    ("8.4 error only named in its handler", "E0806", "fn g() !void {}\nfn f() { g() catch e => { e } }"),
    ("8.4 error printed in its handler", "", "fn g() !void {}\nfn f() { g() catch e => { print(\"${e:?}\") } }"),
    ("8.4 error union dropped in parentheses", "E0807", "fn f() { (load()) }"),
    ("8.4 error union dropped in match arms", "E0807 E0807", "fn f(b: bool) { match b { true => load(), false => load() } }"),

    ("8.5 value moved by two defers", "E0701", "fn f() { let u = mk()\ndefer own(u)\ndefer own(u) }"),
    ("8.5 value moved by a defer in a loop", "E0701", "fn f() { let u = mk()\nfor i in 0..2 { defer own(u) } }"),
    ("8.5 defer after a move, at `return`", "E0701", "fn f() i64 { let u = mk()\ndefer show(&u)\nown(u)\nreturn 1 }"),
    ("8.5 defer after a move, at `break`", "E0701", "fn f() { loop { let u = mk()\ndefer show(&u)\nown(u)\nbreak } }"),
    ("8.5 defer before `break` and `return`", "", "fn f() i64 { loop { let u = mk()\ndefer own(u)\nshow(&u)\nbreak }\nreturn 1 }"),
    ("8.5 defer of an inner value with the same name", "", "fn f() { let u = mk()\n{ let u = mk()\ndefer own(u) }\nown(u) }"),

    ("15 private associated function", "E1505", "import app.lib\nfn f() { lib.P.secret() }"),
    ("15 public associated function", "", "import app.lib\nfn f() { lib.P.open() }"),
    ("15 private type in a public method", "E1508", "struct H { a: i64 }\npub struct S { n: i64 }\nimpl S { pub fn h(self: &S) H = H { a: 1 } }"),
    ("15 private type in a `pub(pkg)` method", "E1508", "struct H { a: i64 }\npub struct S { n: i64 }\nimpl S { pub(pkg) fn h(self: &S) H = H { a: 1 } }"),
    ("15 private type in a private method", "", "struct H { a: i64 }\npub struct S { n: i64 }\nimpl S { fn h(self: &S) H = H { a: 1 } }"),
];

#[test]
fn programs_get_the_codes_of_the_spec() {
    let mut wrong = vec![];
    for (rule, expected, program) in ROWS {
        // An import has to come first.
        let main = match program.split_once('\n') {
            Some((import, rest)) if import.starts_with("import ") => {
                format!("{import}\n{PRELUDE}{rest}")
            }
            _ => format!("{PRELUDE}{program}"),
        };
        let module = |name: &str, src: &str| ModuleSource {
            path: format!("{name}.mob"),
            package: "app".into(),
            name: name.into(),
            src: src.into(),
        };
        let found: Vec<_> = check_package(&[module("lib", LIB), module("main", &main)])
            .iter()
            .flat_map(|r| &r.diagnostics)
            .map(|d| d.code)
            .collect();
        let as_expected = match expected.strip_suffix(" ..") {
            Some(first) => found.first() == Some(&first),
            None => found.join(" ") == *expected,
        };
        if !as_expected {
            wrong.push(format!("{rule}: expected [{expected}], found {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
