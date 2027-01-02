//! `mobius build` and `mobius run`: small packages are compiled to native
//! executables and run, and their output and exit codes are checked.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Write a package named `name` with the given `src/` files.
fn package(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("build")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("mobius.toml"),
        format!("[package]\nname = \"{name}\"\n"),
    )
    .unwrap();
    for (path, src) in files {
        let p = dir.join("src").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, src).unwrap();
    }
    dir
}

fn mobius(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(dir)
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run mobius")
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// `mobius run` a one-module package.
fn run(name: &str, src: &str) -> Run {
    run_files(name, &[("main.mob", src)])
}

/// Like `run`, but a program that does not end fails the test.
fn run_in_time(name: &str, src: &str) -> Run {
    let dir = package(name, &[("main.mob", src)]);
    let out = mobius(&dir, &["build"]);
    assert!(out.status.success(), "{:?}", out);
    let mut child = Command::new(dir.join("target").join(name))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the program");
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("`{name}` does not end");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = child.wait_with_output().unwrap();
    Run {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn run_files(name: &str, files: &[(&str, &str)]) -> Run {
    let dir = package(name, files);
    let out = mobius(&dir, &["run"]);
    Run {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

#[track_caller]
fn assert_ok(r: &Run, stdout: &str) {
    assert_eq!(r.code, Some(0), "stderr:\n{}", r.stderr);
    assert_eq!(r.stdout, stdout);
}

#[test]
fn hello() {
    let r = run("hello", "pub fn main() {\n    print(\"hello\")\n}\n");
    assert_ok(&r, "hello\n");
    assert!(r.stderr.is_empty(), "{}", r.stderr);
}

#[test]
fn build_writes_an_executable_into_target() {
    let dir = package(
        "built",
        &[(
            "main.mob",
            "pub fn main() {\n    print(\"from the binary\")\n}\n",
        )],
    );
    let out = mobius(&dir, &["build"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let exe = dir.join("target/built");
    let ran = Command::new(&exe).output().expect("run the built program");
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(String::from_utf8(ran.stdout).unwrap(), "from the binary\n");
    assert!(!dir.join("target/built.o").exists());
}

#[test]
fn integers_and_control_flow() {
    let r = run(
        "control",
        r#"
fn fact(n: i64) i64 = if n <= 1 { 1 } else { n * fact(n - 1) }

fn total(n: i64) i64 {
    var sum = 0
    for i in 0..n {
        if i == 3 { continue }
        sum += i
    }
    sum
}

fn collatz(start: i64) i64 {
    var n = start
    var steps = 0
    while n != 1 {
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
        steps += 1
    }
    steps
}

pub fn main() {
    print("${fact(10)} ${total(6)} ${collatz(27)}")
    for k in 1..=3 { print("k ${k}") }
    let first = loop {
        break 42
    }
    let small: u8 = 250
    let wrapped: u8 = small +% 10
    let neg: i32 = -7
    print("${first} ${wrapped} ${neg / 2} ${neg % 2} ${1 << 4} ${255 & 15} ${-(3 - 10)}")
    print("${true && !false} ${3 > 4 || 2 >= 2} ${(300 as u16) as i64}")
}
"#,
    );
    assert_ok(
        &r,
        "3628800 12 111\nk 1\nk 2\nk 3\n42 4 -3 -1 16 15 7\ntrue true 300\n",
    );
}

#[test]
fn structs_methods_and_defaults() {
    let r = run(
        "structs",
        r#"
pub struct Point {
    x: i64
    y: i64 = 10
}

struct Line { from: Point, to: Point }

impl Point {
    pub fn origin() Point = Point { x: 0, y: 0 }
    pub fn len2(self: &Self) i64 = self.x * self.x + self.y * self.y
}

fn greet(name: &str, greeting: &str = "Hello", mark: &str = "!") String = "${greeting}, ${name}${mark}"

pub fn main() {
    var p = Point { x: 3 }
    p.y = 4
    let q = Point { x: 9, ...Point.origin() }
    let l = Line { from: Point.origin(), to: Point { x: 1, y: 2 } }
    print("${p.len2()} ${q.x} ${q.y} ${l.to.y}")
    print("${p:?}")
    print(greet("Ada"))
    print(greet("Bo", mark: "?", greeting: "Hi"))
}
"#,
    );
    assert_ok(&r, "25 9 0 2\nPoint { x: 3, y: 4 }\nHello, Ada!\nHi, Bo?\n");
}

/// A name in `let`, `var`, `for` and a parameter is a new one, also when an
/// enum has a case of that name.
#[test]
fn a_name_that_is_also_a_case_binds_the_value() {
    let src = r#"
enum T { A, B }
struct Q { t: T, n: i64 }
fn name(t: &T) i64 = match t { A => 1, B => 2 }
fn sameEnum(A: T) i64 = name(&A)
fn number(A: i64) i64 = A
fn field(q: Q) i64 {
    let { t, n: A } = q
    name(&t) * 10 + A
}
pub fn main() {
    let A = 7
    var B = 8
    B = B + 1
    print("${A} ${B} ${number(5)} ${sameEnum(T.B)}")
    print("${field(Q { t: T.B, n: 4 })}")
    for A in 3..5 { print("${A}") }
}
"#;
    assert_ok(&run("case_names", src), "7 9 5 2\n24\n3\n4\n");
    // Where the value has the enum's type, the name is the case.
    for body in ["let A = t", "var A = t", "let { t: A, .. } = Q { t, n: 1 }"] {
        let src = format!(
            "enum T {{ A, B }}\nstruct Q {{ t: T, n: i64 }}\npub fn main() {{\n    let t = T.B\n    {body}\n}}\n"
        );
        let r = run("case_of_value", &src);
        assert!(r.stderr.contains("E0501"), "{body}: {}", r.stderr);
    }
}

/// The arms cover each value only together, in a part of it.
#[test]
fn a_match_on_the_parts_of_a_value_runs() {
    let src = r#"
enum T { A, B }
error E { Bad }
struct P { t: T, b: bool }
struct Q { p: P, n: i64 }
enum W { One(q: Q), Two(a: i64, p: P) }
fn part(p: &P) i64 = match p { { t: A, .. } => 1, { b: true, t: B } => 2, { t: B, b: false } => 3 }
fn option(o: Option<P>) i64 = match o { Some({ t: A, .. }) => 1, Some({ t: B, .. }) => 2, None => 3 }
fn get(fail: bool) E!P {
    if fail { return error.Bad }
    P { t: T.B, b: true }
}
fn case(w: W) i64 = match w {
    One({ p: { t: A, b: _ }, .. }) => 1
    One({ n: _, p: { t: B, .. } }) => 2
    Two(_, ({ b: true, .. })) => 3
    (Two(n, { b: (false), .. })) => n
}
fn small(n: u8) i64 = match n { 0..128 => 1, 128..256 => 2, _ => 3 }
fn big(n: u64) i64 = match n { (1 | 2) => 1, 3..18446744073709551616 => 2, _ => 3 }
pub fn main() {
    print("${part(&P { t: T.A, b: true })}${part(&P { t: T.B, b: true })}${part(&P { t: T.B, b: false })}")
    print("${option(Some(P { t: T.A, b: true }))}${option(Some(P { t: T.B, b: true }))}${option(None)}")
    let (one) = match get(false) { ok({ t: A, .. }) => 1, ok({ t: B, .. }) => 2, error.Bad => 3 }
    print("${one}")
    print("${case(W.One(Q { p: P { t: T.A, b: true }, n: 0 }))}${case(W.One(Q { p: P { t: T.B, b: true }, n: 0 }))}")
    print("${case(W.Two(7, P { t: T.A, b: true }))}${case(W.Two(7, P { t: T.A, b: false }))}")
    print("${small(127)}${small(128)}${small(255)} ${big(2)}${big(18446744073709551615)}${big(0)}")
}
"#;
    assert_ok(&run("match_parts", src), "123\n123\n2\n12\n37\n122 123\n");
}

#[test]
fn enums_match_and_option() {
    let r = run(
        "enums",
        r#"
enum Shape { Circle(r: i64), Rect(w: i64, h: i64), Empty }

fn area(s: &Shape) i64 = match s {
    Circle(r) => 3 * r * r,
    Rect(w, h) if w == h => w * w,
    Rect(w, h) => w * h,
    Empty => 0,
}

fn half(n: i64) Option<i64> {
    if n % 2 == 0 { return Some(n / 2) }
    None
}

fn kind(n: i64) &str = match n {
    0 => "zero",
    1 | 2 | 3 => "small",
    4..=9 => "medium",
    _ => "large",
}

pub fn main() {
    print("${area(&Shape.Circle(r: 2))} ${area(&Shape.Rect(w: 3, h: 3))} ${area(&Shape.Rect(w: 2, h: 5))} ${area(&Shape.Empty)}")
    let h = half(8)
    if let Some(h) = h { print("half ${h}") }
    match h {
        Some(h) => print("matched ${h}"),
        None => print("odd"),
    }
    print("${h:?}")
    match half(7) {
        Some(h) => print("half ${h}"),
        None => print("odd"),
    }
    var n = 40
    while let Some(h) = half(n) {
        n = h
    }
    print("${n} ${kind(0)} ${kind(2)} ${kind(7)} ${kind(70)}")
    let s: Shape = Rect(w: 1, h: 2)
    print("${s:?} ${half(4):?}")
}
"#,
    );
    assert_ok(
        &r,
        "12 9 10 0\nhalf 4\nmatched 4\nSome(value: 4)\nodd\n5 zero small medium large\nRect(w: 1, h: 2) Some(value: 2)\n",
    );
}

#[test]
fn error_unions_try_catch_and_defer() {
    let r = run(
        "errors",
        r#"
error MathError { DivByZero, TooBig(n: i64) }

fn div(a: i64, b: i64) MathError!i64 {
    if b == 0 { return error.DivByZero }
    if a > 1000 { return MathError.TooBig(n: a) }
    a / b
}

fn step(a: i64, b: i64) MathError!i64 {
    defer print("defer 1")
    errdefer |e| print("errdefer ${e:?}")
    defer print("defer 2")
    let q = try div(a, b)
    q + 1
}

pub fn main() !void {
    print("${div(10, 0) catch 7}")
    let good = step(20, 2) catch 0
    print("ok ${good}")
    let bad = step(5000, 1) catch e => {
        print("caught ${e:?}")
        0 - 1
    }
    print("bad ${bad}")
    match div(1, 0) {
        ok(v) => print("ok ${v}"),
        error.DivByZero => print("div by zero"),
        error e => print("other ${e:?}"),
    }
    {
        defer print("block exit")
        print("in block")
    }
    try div(2000, 1)
    print("not reached")
}
"#,
    );
    assert_eq!(r.code, Some(1), "stderr:\n{}", r.stderr);
    assert_eq!(
        r.stdout,
        "7\ndefer 2\ndefer 1\nok 11\ndefer 2\nerrdefer TooBig(n: 5000)\ndefer 1\ncaught TooBig(n: 5000)\nbad -1\ndiv by zero\nin block\nblock exit\n"
    );
    assert_eq!(r.stderr, "error: TooBig(n: 2000)\n");
}

#[test]
fn error_union_success_values_use_the_payload_type() {
    let r = run(
        "union_success_context",
        r#"
error Problem { Missing }
error Other { Invalid }

fn literal() Problem!i32 = 1
fn explicit() Problem!i32 { return 2 }
fn arithmetic() Problem!i32 = 3 + 4
fn branch(b: bool) Problem!i32 = if b { (-5) } else { error.Missing }
fn option(b: bool) Problem!Option<i32> {
    if b { return Some(6) }
    None
}
fn widen(b: bool) Problem | Other!i32 = branch(b)

pub fn main() {
    print("${literal()!} ${explicit()!} ${arithmetic()!} ${widen(true)!}")
    print("${widen(false) catch 8}")
    match option(true)! { Some(x) => print("${x}"), None => print("none") }
    match option(false)! { Some(x) => print("${x}"), None => print("none") }
}
"#,
    );
    assert_ok(
        &r,
        "1 2 7 -5
8
6
none
",
    );
}

#[test]
fn error_values_keep_set_identity_across_contexts() {
    let r = run(
        "error_value_contexts",
        r#"
error Problem { Missing, Bad(n: i32) }
error Other { Invalid }

const FALLBACK: Problem!i32 = 11
const PRESET = ok(12)

fn preset() Problem!i32 = PRESET
fn inferred() = error.Missing
fn direct() Problem!i32 = Problem.Bad(n: 4)
fn consume(value: Problem!i32) i32 = value catch 3
fn consumeEither(value: Problem | Other!i32) i32 = value catch 8

fn joins(b: bool) i32 {
    let first = if b { error.Missing } else { error.Invalid }
    let second = match b { true => Problem.Missing, false => Other.Invalid }
    consumeEither(first) + consumeEither(second)
}

pub fn main() {
    let local = error.Bad(n: 2)
    print("${consume(value: local)} ${consume(value: inferred())} ${consume(value: direct())}")
    print("${joins(true)} ${joins(false)} ${FALLBACK!} ${preset()!}")
}
"#,
    );
    assert_ok(
        &r,
        "3 3 3
16 16 11 12
",
    );
}

#[test]
fn value_loops_and_distinct_patterns_keep_declared_types() {
    let r = run(
        "loop_and_distinct_contexts",
        r#"
error Problem { Missing }
distinct Code = i32

fn code(n: Code) i32 = match n { 7 => 4, _ => 0 }
fn number() i32 = loop { break 7 }
fn result(b: bool) Problem!i32 = loop {
    if b { break ok(9) }
    break error.Missing
}
fn choice(b: bool) Problem!Option<i32> = loop {
    let some: Option<i32> = Some(6)
    let none: Option<i32> = None
    if b { break some }
    break none
}

pub fn main() {
    print("${number()} ${code(7 as Code)} ${result(true)!} ${result(false) catch 0}")
    match choice(true)! { Some(x) => print("${x}"), None => print("none") }
    match choice(false)! { Some(x) => print("${x}"), None => print("none") }
}
"#,
    );
    assert_ok(
        &r,
        "7 4 9 0
6
none
",
    );
}

#[test]
fn sibling_error_union_context_survives_nested_values() {
    let r = run(
        "sibling_union_context",
        r#"
error E { A, Shared }
error Other { Shared }
error Extra { B }

fn f(n: i64) E!i64 = if n > 0 { n } else { error.A }
fn g(n: i64) Extra!i64 = if n > 0 { n } else { error.B }
fn plain(b: bool) E!i64 {
    let r = if b { f(4) } else { ok(5) }
    return r
}
fn nested(b: bool, n: i64) E!i64 {
    let r = if b { f(4) } else if n == 0 { f(7) } else {
        match n {
            1 => loop { break f(8) },
            2 => if let Some(x) = Some(3) { f(x) } else { ok(4) },
            3 => if let Some(x) = empty() { f(x) } else { ok(9) },
            _ => ok(10),
        }
    }
    return r
}
fn calls(n: i64) E!i64 {
    let r = if n == 0 { f(14) } else if n == 1 { f(15) } else { f(16) }
    return r
}
fn matchFirst(b: bool) E!i64 {
    let r = if b { f(4) } else { match b { true => ok(17), false => ok(18) } }
    return r
}
fn empty() Option<i64> = None
fn optional(o: Option<i64>) E!i64 {
    let r = if let Some(x) = o { f(x) } else { ok(6) }
    return r
}
fn sharedIf(b: bool) E!i64 {
    let r = if b { f(4) } else { error.Shared }
    return r
}
fn sharedMatch(b: bool) E!i64 {
    let r = match b { true => f(4), false => error.Shared }
    return r
}
fn sharedValue(b: bool) E!i64 {
    let r = if b { E.A } else { error.Shared }
    return r
}
fn explicit(b: bool) E!i64 = if b { ok(11) } else { error.Shared }
fn branches(b: bool) E | Extra!i64 {
    let r = if b { f(4) } else if !b { error.B } else { f(7) }
    return r
}
fn loopErrors(b: bool) E | Extra!i64 {
    let r = loop {
        if b { break error.B }
        break E.Shared
    }
    return r
}
fn loopUnions(b: bool, n: i64) E | Extra!i64 = loop {
    if b { break f(n) }
    break g(n)
}
pub fn main() {
    print("${plain(true)!} ${plain(false)!} ${optional(Some(2))!} ${optional(empty())!}")
    print("${nested(true, 1)!} ${nested(false, 0)!} ${nested(false, 1)!} ${nested(false, 2)!} ${nested(false, 3)!} ${nested(false, 4)!}")
    print("${sharedIf(true)!} ${sharedMatch(true)!} ${explicit(true)!}")
    print("${sharedIf(false) catch 20} ${sharedMatch(false) catch 21} ${sharedValue(false) catch 22} ${explicit(false) catch 23}")
    print("${branches(true)!} ${branches(false) catch 24} ${loopErrors(true) catch 25} ${loopErrors(false) catch 26}")
    print("${calls(0)!} ${calls(1)!} ${calls(2)!} ${matchFirst(false)!}")
    print("${loopUnions(true, 12)!} ${loopUnions(false, 13)!} ${loopUnions(true, 0) catch 27} ${loopUnions(false, 0) catch 28}")
}
"#,
    );
    assert_ok(
        &r,
        "4 5 2 6\n4 7 8 3 9 10\n4 4 11\n20 21 22 23\n4 24 25 26\n14 15 16 18\n12 13 27 28\n",
    );
}

#[test]
fn nested_statement_branches_keep_void_context() {
    let r = run(
        "nested_statement_context",
        r#"
error E { Failed }

fn value() i64 {
    print("value")
    3
}

fn result() E!i64 {
    print("result")
    4
}

fn chain(n: i64) {
    if n == 0 { print("first") } else if n == 1 { value() } else { print("last") }
    print("chain")
}

fn nestedIf(n: i64) {
    if n == 0 { print("first") } else { if n == 1 { value() } else { print("last") } }
    print("if")
}

fn nestedMatch(n: i64) {
    if n == 0 { print("first") } else { match n { 1 => value(), _ => print("last") } }
    print("match")
}

fn matchIf(n: i64) {
    match n {
        0 => print("first"),
        _ => if n == 1 { value() } else { print("last") },
    }
    print("match-if")
}

fn caught(n: i64) {
    if n == 0 { print("first") } else if n == 1 { result() catch 1 } else { print("last") }
    print("catch")
}

pub fn main() {
    for n in 0..=2 {
        chain(n)
        nestedIf(n)
        nestedMatch(n)
        matchIf(n)
        caught(n)
        if n == 0 { print("tail-first") } else if n == 1 { value() } else { print("tail-last") }
    }
}
"#,
    );
    assert_ok(
        &r,
        concat!(
            "first\nchain\nfirst\nif\nfirst\nmatch\nfirst\nmatch-if\nfirst\ncatch\ntail-first\n",
            "value\nchain\nvalue\nif\nvalue\nmatch\nvalue\nmatch-if\nresult\ncatch\nvalue\n",
            "last\nchain\nlast\nif\nlast\nmatch\nlast\nmatch-if\nlast\ncatch\ntail-last\n",
        ),
    );
}

#[test]
fn panics_exit_101_with_a_location() {
    let cases = [
        (
            "overflow",
            "fn add(a: i32, b: i32) i32 = a + b\npub fn main() {\n    print(\"${add(2147483647, 1)}\")\n}\n",
            "integer overflow",
            "main.mob:1:30",
        ),
        (
            "divzero",
            "fn d(a: i64, b: i64) i64 = a / b\npub fn main() {\n    print(\"${d(1, 0)}\")\n}\n",
            "division by zero",
            "main.mob:1:28",
        ),
        (
            "explicit",
            "pub fn main() {\n    panic(\"boom\")\n}\n",
            "boom",
            "main.mob:2:5",
        ),
        (
            "cast",
            "fn c(a: i64) u8 = a as u8\npub fn main() {\n    print(\"${c(300)}\")\n}\n",
            "integer conversion out of range",
            "main.mob:1:19",
        ),
        (
            "unwrap",
            "error E { Nope }\nfn f() E!i64 = error.Nope\npub fn main() {\n    print(\"${f()!}\")\n}\n",
            "unwrapped an error: Nope",
            "main.mob:4:14",
        ),
        (
            "todo",
            "fn later() i64 = todo()\npub fn main() {\n    print(\"${later()}\")\n}\n",
            "not yet implemented",
            "main.mob:1:18",
        ),
    ];
    for (name, src, msg, at) in cases {
        let r = run(&format!("panic-{name}"), src);
        assert_eq!(r.code, Some(101), "{name}: {}", r.stderr);
        assert!(
            r.stderr.starts_with(&format!("panic: {msg}\n  at ")),
            "{name}: {}",
            r.stderr
        );
        assert!(r.stderr.trim_end().ends_with(at), "{name}: {}", r.stderr);
    }
}

#[test]
fn strings_and_templates() {
    let r = run(
        "strings",
        r#"
fn shout(s: &str) String = "${s}!"

pub fn main() {
    let name: &str = "Ada"
    let s = shout(name)
    let byteCount: i64 = "é".len()
    assertEq(byteCount, 2)
    let flagText: String = true.toString()
    assertEq(flagText, "true")
    print("${s}")
    print("len ${s.len()} empty ${"".isEmpty()} eq ${s == "Ada!".toString()} ne ${name != "Bo"}")
    print("tab[\t] quote[\"] dollar[\${x}] unicode[\u{e9}]")
    print("${name:?} ${42.toString()} ${-5}")
    let label = match name {
        "Ada" => "found",
        _ => "missing",
    }
    print(label)
}
"#,
    );
    assert_ok(
        &r,
        "Ada!\nlen 4 empty true eq true ne true\ntab[\t] quote[\"] dollar[${x}] unicode[\u{e9}]\n\"Ada\" 42 -5\nfound\n",
    );
}

#[test]
fn capabilities_stdio_and_env() {
    let src = r#"
pub fn main(caps: Caps) {
    let out = caps.stdio.stdout()
    out.write("no newline, ")
    out.print("then one")
    caps.stdio.stderr().print("to stderr")
    match caps.env.get("MOBIUS_E2E_VAR") {
        Some(v) => print("env ${v}"),
        None => print("no env"),
    }
    match caps.env.get("MOBIUS_E2E_UNSET") {
        Some(v) => print("env ${v}"),
        None => print("no env"),
    }
}
"#;
    let pkg = package("caps", &[("main.mob", src)]);
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&pkg)
        .args(["run"])
        .env("MOBIUS_E2E_VAR", "set")
        .env_remove("MOBIUS_E2E_UNSET")
        .output()
        .unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "no newline, then one\nenv set\nno env\n"
    );
    assert_eq!(stderr, "to stderr\n");
}

/// The checker gives a name bound through a reference no type. The code
/// generator still tells the capabilities apart.
#[test]
fn one_capability_never_stands_in_for_another() {
    for (i, (body, error)) in [
        ("(&clock).get(\"HOME\")", "no method `get` on type `Clock`"),
        (
            "let o = Some(clock)\n    let e = match &o { Some(x) => x, None => &clock }\n    read(e)",
            "wrong capability: expected Env, found Clock",
        ),
        (
            "let o = Some(clock)\n    let e = match &o { Some(x) => x, None => &clock }\n    e.get(\"HOME\")",
            "wrong capability: expected Env, found Clock",
        ),
        (
            "let o = Some(clock)\n    let e = match &o { Some(x) => x, None => &clock }\n    e.env.get(\"HOME\")",
            "wrong capability: expected Caps, found Clock",
        ),
        (
            "let o = Some(clock)\n    let e = loop {\n        break {\n            if let Some(x) = &o { break x }\n            env()\n        }\n    }\n    e.get(\"HOME\")",
            "wrong capability: expected Clock, found Env",
        ),
        (
            "let o = Some(Hold.new(4096))\n    let s = loop {\n        break {\n            if let Some(x) = &o { break x }\n            text()\n        }\n    }\n    print(s)\n    None",
            "implicit conversion from string to Hold",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let src = format!(
            "struct Hold {{ n: i64 }}
impl Hold {{
    fn new(n: i64) Hold = Hold {{ n }}
}}
fn env() Env = todo()
fn text() String = todo()
fn read(e: &Env) Option<String> = e.get(\"HOME\")
fn home(clock: Clock) Option<String> {{
    {body}
}}
pub fn main(caps: Caps) {{
    if let Some(s) = home(caps.clock) {{ print(s) }}
}}
"
        );
        let r = run(&format!("one_capability_{i}"), &src);
        assert_eq!(r.code, Some(1), "{body}: {}", r.stdout);
        assert!(r.stdout.is_empty(), "{body}: {}", r.stdout);
        assert!(r.stderr.contains(error), "{body}: {}", r.stderr);
        if error.starts_with("wrong") {
            let found = error.rsplit(' ').next().unwrap();
            let label = format!("this is {found}");
            assert!(r.stderr.contains(&label), "{body}: {}", r.stderr);
            assert!(!r.stderr.contains("not supported"), "{}", r.stderr);
        }
    }
}

/// The value of such a `break` is evaluated, then dropped.
#[test]
fn a_break_value_in_a_while_or_for_is_dropped() {
    let src = "struct Hold { n: i64 }
impl Hold {
    fn pass(n: i64) i64 = n
}
pub fn main() {
    while true { break Hold.pass(5) }
    for i in 0..3 { break Hold.pass(i) }
    while let Some(x) = Some(1) { break Hold.pass(x) }
    print(\"end\")
}
";
    let r = run("break_value_dropped", src);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(r.stdout, "end\n");
}

/// An expression that gives a capability runs, also where only its kind counts.
#[test]
fn a_capability_receiver_is_evaluated() {
    let src = "fn all(caps: Caps) Caps {
    print(\"all\")
    caps
}
fn env(e: Env) Env {
    print(\"env\")
    e
}
pub fn main(caps: Caps) {
    let s = env(all(caps).env).get(\"MOBIUS_E2E_UNSET\")
}
";
    let r = run("capability_receiver", src);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(r.stdout, "all\nenv\n");
}

/// The root of `caps.fs` is not enforced by M1 builds, so its path methods
/// are refused rather than given the whole file system.
#[test]
fn fs_path_methods_are_refused_until_the_root_is_enforced() {
    for call in [
        "try caps.fs.readToString(\"/etc/passwd\")",
        "try caps.fs.writeString(\"../x\", \"y\")",
        "try caps.fs.remove(\"x\")",
    ] {
        let src = format!("pub fn main(caps: Caps) !void {{\n    let _ = {call}\n}}\n");
        let r = run("fs-refused", &src);
        assert_eq!(r.code, Some(1), "{call}: {}", r.stderr);
        assert!(r.stderr.contains("[E1805]"), "{call}: {}", r.stderr);
    }
}

#[cfg(unix)]
#[test]
fn planted_symlinks_in_target_are_refused() {
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR")).join("build/symlink-victim");
    std::fs::write(&outside, "keep").unwrap();
    for planted in ["target", "target/sym", "target/sym.o"] {
        let dir = package("sym", &[("main.mob", "pub fn main() {}\n")]);
        if planted != "target" {
            std::fs::create_dir_all(dir.join("target")).unwrap();
        }
        std::os::unix::fs::symlink(&outside, dir.join(planted)).unwrap();
        let out = mobius(&dir, &["build"]);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{planted}: {stderr}");
        assert!(stderr.contains("symbolic link"), "{planted}: {stderr}");
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep");
    }
}

#[test]
fn a_failed_link_removes_the_old_executable_and_hints() {
    let dir = package("relink", &[("main.mob", "pub fn main() {}\n")]);
    assert_eq!(mobius(&dir, &["build"]).status.code(), Some(0));
    assert!(dir.join("target/relink").exists());
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .args(["build"])
        .env("MOBIUS_LINKER", "/nonexistent/mobius-linker")
        .output()
        .unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("/nonexistent/mobius-linker"), "{stderr}");
    assert!(stderr.contains("only to link"), "{stderr}");
    assert!(stderr.contains("removed the previous"), "{stderr}");
    assert!(!dir.join("target/relink").exists());
    let leftovers: Vec<_> = std::fs::read_dir(dir.join("target")).unwrap().collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn modules_call_each_other() {
    let r = run_files(
        "mods",
        &[
            (
                "main.mob",
                "import mods.util\nimport mods.text.fmt\n\npub fn main() {\n    let u = util.User { name: \"Ada\".toString(), age: 36 }\n    print(util.describe(&u))\n    let t = \"${util.twice(21)}\"\n    print(fmt.bracket(&t))\n}\n",
            ),
            (
                "util.mob",
                "pub struct User {\n    pub name: String\n    pub age: i64\n}\n\npub fn describe(u: &User) String = \"${u.name} is ${u.age}\"\n\npub fn twice(n: i64) i64 = n * 2\n",
            ),
            (
                "text/fmt.mob",
                "pub fn bracket(s: &str) String = \"[${s}]\"\n",
            ),
        ],
    );
    assert_ok(&r, "Ada is 36\n[42]\n");
}

#[test]
fn arguments_evaluate_in_source_order() {
    let r = run(
        "order",
        r#"
fn tick(n: i64) i64 {
    print("tick ${n}")
    n
}

fn pair(a: i64, b: i64) i64 = a * 10 + b

pub fn main() {
    print("${pair(b: tick(1), a: tick(2))}")
}
"#,
    );
    assert_ok(&r, "tick 1\ntick 2\n21\n");
}

#[test]
fn only_checked_packages_are_built() {
    let dir = package(
        "unchecked",
        &[("main.mob", "pub fn main() {\n    let x: i64 = \"s\"\n}\n")],
    );
    let out = mobius(&dir, &["build"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8(out.stderr).unwrap().contains("[E0401]"));
    assert!(!dir.join("target").exists());
}

#[test]
fn unsupported_constructs_fail_with_e1805() {
    let r = run(
        "unsupported",
        "pub fn main() {\n    let xs = [1, 2, 3]\n    print(\"x\")\n}\n",
    );
    assert_eq!(r.code, Some(1));
    assert!(r.stderr.contains("[E1805]"), "{}", r.stderr);
    assert!(
        r.stderr
            .contains("a list literal is not supported by the code generator yet")
    );
    assert!(r.stdout.is_empty());
}

#[test]
fn a_package_without_main_fails_with_e1806() {
    let r = run("nomain", "fn f() i64 = 1\n");
    assert_eq!(r.code, Some(1));
    assert!(r.stderr.contains("[E1806]"), "{}", r.stderr);
}

#[test]
fn release_builds_refuse_todo() {
    let dir = package(
        "release",
        &[(
            "main.mob",
            "fn later() i64 = todo()\npub fn main() {\n    print(\"${later()}\")\n}\n",
        )],
    );
    let out = mobius(&dir, &["build", "--release"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8(out.stderr).unwrap().contains("[E1703]"));
    let ok = package(
        "release-ok",
        &[("main.mob", "pub fn main() {\n    print(\"fast\")\n}\n")],
    );
    let r = mobius(&ok, &["run", "--release"]);
    assert_eq!(r.status.code(), Some(0));
    assert_eq!(String::from_utf8(r.stdout).unwrap(), "fast\n");
}

#[test]
fn usage_errors_exit_2() {
    let dir = package("usage", &[("main.mob", "pub fn main() {}\n")]);
    assert_eq!(
        mobius(&dir, &["build", "--frobnicate"]).status.code(),
        Some(2)
    );
    assert_eq!(mobius(&dir, &["build", "a", "b"]).status.code(), Some(2));
    assert_eq!(
        mobius(&dir, &["build", "missing-dir"]).status.code(),
        Some(2)
    );
}

#[test]
fn a_package_name_cannot_escape_target() {
    let dir = package("escape", &[("main.mob", "pub fn main() {}\n")]);
    std::fs::write(
        dir.join("mobius.toml"),
        "[package]\nname = \"../escaped\"\n",
    )
    .unwrap();
    let out = mobius(&dir, &["build"]);
    let code = out.status.code();
    assert!(matches!(code, Some(1 | 2)), "{code:?}");
    assert!(!dir.join("escaped").exists());
}

/// The eval references are libraries graded by `mobius check` (no `main`,
/// and they use lists and floats): they still check clean, and building
/// one reports why it cannot be built yet instead of compiling it.
#[test]
fn eval_references_check_and_report_no_main() {
    let tasks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/eval/tasks");
    let mut n = 0;
    for task in std::fs::read_dir(&tasks).unwrap() {
        let task = task.unwrap().path();
        let src = std::fs::read_to_string(task.join("reference/src/main.mob")).unwrap();
        let name = format!("eval-{}", task.file_name().unwrap().to_string_lossy());
        let dir = package(&name, &[("main.mob", &src)]);
        assert_eq!(
            mobius(&dir, &["check", "."]).status.code(),
            Some(0),
            "{name}"
        );
        let out = mobius(&dir, &["build"]);
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}");
        assert!(
            stderr.contains("[E1806]") || stderr.contains("[E1805]"),
            "{name}: {stderr}"
        );
        n += 1;
    }
    assert!(n >= 3);
}

#[test]
fn distinct_round_trip_across_modules() {
    let r = run_files(
        "distinct_native",
        &[
            (
                "ids.mob",
                "pub distinct UserId = u64\npub type User = UserId\npub fn roundTrip(id: User) User = id\npub distinct Delta = i8\npub fn echoDelta(delta: Delta) Delta = delta\n",
            ),
            (
                "aliases.mob",
                "import distinct_native.ids as ids\npub type User = ids.User\npub type Delta = ids.Delta\n",
            ),
            (
                "main.mob",
                r#"import distinct_native.ids as ids
import distinct_native.aliases

distinct UserId = u64
type User = aliases.User

fn distinct(distinct: u64) u64 {
    let id: User = (if distinct == 0 { 1 } else { distinct }) as User
    let again = ids.roundTrip(id)
    let first = id as u64
    let second = again as u64
    assert(first == second)
    second
}

pub fn main() {
    print("${distinct(18446744073709551615)}")
    print("${ids.roundTrip((0xffff_ffff_ffff_ffff) as aliases.User) as u64}")
    print("${ids.echoDelta((-(128)) as aliases.Delta) as i8}")
}
"#,
            ),
        ],
    );
    assert_ok(&r, "18446744073709551615\n18446744073709551615\n-128\n");
}

#[test]
fn case_arguments_that_do_not_fit_are_reported_by_the_build() {
    let prelude = "enum E { X, Y(v: i64), Q(a: i64, b: i64) }
struct S { n: i64 }
impl S {
    fn a(e: E) {}
}
";
    for (i, body) in [
        "S.a(Y(1, 2))",
        "var x = E.X\n    x = Y(w: 2)",
        "var x = E.X\n    x = Q(1)",
        "var x = E.X\n    x = Q(a: 1, a: 2)",
        "var x = E.X\n    x = Q(b: 1, b: 2)",
        "var x = E.X\n    x = 2 |> Y(1)",
    ]
    .into_iter()
    .enumerate()
    {
        let src = format!("{prelude}pub fn main() {{\n    {body}\n}}\n");
        let r = run(&format!("case-arguments-{i}"), &src);
        assert_eq!(r.code, Some(1), "{body}: {}", r.stderr);
        assert!(r.stderr.contains("[E0309]"), "{body}: {}", r.stderr);
    }
}

/// Each row: the kind of the outer loop, a `break` or `continue` somewhere in
/// it, and what the program prints. `m` counts the rounds of an inner loop.
#[test]
fn break_and_continue_act_on_the_loop_whose_body_they_are_in() {
    let jump = |jump: &str| format!("if n == 2 {{ {jump} }} else {{ n }}");
    let places = [
        // In the value of an inner loop: the outer loop.
        ("while let Some(x) = opt(@ - m) { m += 1 }", "outer"),
        ("while (@) > m { m += 1 }", "outer"),
        ("for i in 0..(@) { m += 1 }", "outer"),
        ("while opt(@ - m) |> some() { m += 1 }", "outer"),
        ("if let Some(x) = opt(@) { m += x }", "outer"),
        ("match n { x if (@) > 0 => { m += x }, _ => { } }", "outer"),
        ("m += match @ { 1 => 1, x => x }", "outer"),
        ("m += @ |> add(0)", "outer"),
        ("m += fail() catch @", "outer"),
        // In the body of an inner loop: that loop.
        ("while m < n { m += 1\n @ }", "inner"),
        ("while let Some(x) = opt(n - m) { m += 1\n @ }", "inner"),
        ("for i in 0..n { m += 1\n @ }", "inner"),
        ("defer { while m < n { m += 1\n @ } }", "inner"),
    ];
    let mut src = String::from(
        "error E { A }
fn opt(n: i64) Option<i64> = if n > 0 { Some(n) } else { None }
fn some(o: Option<i64>) bool = match o { Some(_) => true, None => false }
fn add(a: i64, b: i64) i64 = a + b
fn fail() E!i64 = error.A
",
    );
    let (mut calls, mut want) = (String::new(), String::new());
    for (i, (place, on)) in places.iter().enumerate() {
        for (k, head) in [
            "loop",
            "while n < 9",
            "while let Some(r) = opt(9 - n)",
            "for r in 0..9",
        ]
        .iter()
        .enumerate()
        {
            for word in ["break", "continue"] {
                let name = format!("f{i}_{k}_{word}");
                let body = place.replace('@', &jump(word));
                src += &format!(
                    "fn {name}() {{\n    var n = 0\n    var ends = 0\n    {head} {{\n        n += 1\n        if n == 4 {{ break }}\n        var m = 0\n        {body}\n        ends += 1\n    }}\n    print(\"{name} ${{n}} ${{ends}}\")\n}}\n"
                );
                calls += &format!("    {name}()\n");
                let (n, ends) = match (*on, word) {
                    ("outer", "break") => (2, 1),
                    ("outer", _) => (4, 2),
                    _ => (4, 3),
                };
                want += &format!("{name} {n} {ends}\n");
            }
        }
    }
    let r = run_in_time(
        "break-target",
        &format!("{src}pub fn main() {{\n{calls}}}\n"),
    );
    assert_ok(&r, &want);
}

#[test]
fn a_break_with_a_value_gives_it_to_its_own_loop() {
    let r = run_in_time(
        "break-value-target",
        r#"
fn opt(n: i64) Option<i64> = if n > 0 { Some(n) } else { None }
fn whileLet(n: i64) i64 = loop {
    while let Some(v) = (if n == 0 { break 7 } else { opt(0) }) { break }
    break 8
}
fn whileValue(n: i64) i64 = loop {
    while (if n == 0 { break 7 } else { false }) { }
    break 8
}
fn forValue(n: i64) i64 = loop {
    for i in 0..(if n == 0 { break 7 } else { 1 }) { break }
    break 8
}
fn nested(n: i64) i64 = loop {
    while let Some(v) = opt(loop { break { if n == 0 { break 0 }
        1 } }) { break 9 }
    break 8
}
fn inBreak(n: i64) i64 = loop {
    break { while let Some(v) = opt(if n == 0 { break 7 } else { 0 }) { }
        8 }
}
fn cleanups(n: i64) i64 = loop {
    defer print("outer")
    while let Some(v) = { defer print("value")
        if n == 0 { break 7 }
        opt(0) } { }
    break 8
}
pub fn main() {
    print("${whileLet(0)} ${whileLet(1)} ${whileValue(0)} ${whileValue(1)} ${forValue(0)} ${forValue(1)}")
    print("${nested(0)} ${nested(1)} ${inBreak(0)} ${inBreak(1)}")
    print("${cleanups(0)}")
    print("${cleanups(1)}")
}
"#,
    );
    assert_ok(
        &r,
        "7 8 7 8 7 8\n8 8 7 8\nvalue\nouter\n7\nvalue\nouter\n8\n",
    );
}

#[test]
fn the_breaks_of_a_loop_agree_on_its_type_in_every_order() {
    let r = run_in_time(
        "break-order",
        r#"
pub error E { A, B(n: i64) }
pub error G { C }
fn num() E!i32 = 6
fn oth() G!i32 = error.C
fn show(v: E | G!i32) { match v { ok(n) => print("ok ${n}"), error e => print("${e:?}") } }
fn nested(b: bool) {
    let x = loop { break { if b { break error.B(n: 3) }
        num() } }
    show(x)
}
fn flat(b: bool) {
    let x = loop {
        if b { break error.B(n: 3) }
        break num()
    }
    show(x)
}
fn sets(k: i64) {
    let x = loop { break { if k == 0 { break error.B(n: 3) }
        if k == 1 { break G.C }
        if k == 2 { break oth() }
        num() } }
    show(x)
}
fn small(b: bool, v: i32) {
    let x = loop { break { if b { break v }
        1 } }
    let y = loop { break { if b { break v }
        if v > 9 { 1 } else { loop { break 2 } } } }
    let again: i32 = x
    print("${again} ${y}")
}
pub fn main() {
    nested(true)
    nested(false)
    flat(true)
    flat(false)
    sets(0)
    sets(1)
    sets(2)
    sets(3)
    small(true, 5)
    small(false, 5)
}
"#,
    );
    assert_ok(
        &r,
        "B(n: 3)\nok 6\nB(n: 3)\nok 6\nB(n: 3)\nC\nC\nok 6\n5 5\n1 2\n",
    );
}

#[test]
fn a_block_or_if_as_a_head_is_evaluated_as_the_head() {
    let r = run_in_time(
        "block-heads",
        r#"
fn yes(b: bool) bool = b
pub fn main() {
    var c = 0
    while { c < 2 } { c += 1 }
    while {
        let z = 4
        c < z
    } { c += 1 }
    while if c < 6 { true } else { false } { c += 1 }
    print("${c}")
    if {
        let z = 7
        c < z
    } { c += 10 }
    if { c < 0 } { c += 100 } else { c += 20 }
    print("${c}")
    let a = if { c > 0 } { 1 } else { 2 }
    let b = if c < 0 { 3 } else if { c > 0 } { 4 } else { 5 }
    print("${a} ${b}")
    if if c < 0 { true } else { false } { c = 0 }
    if if yes(true) { false } else { true } { c = 0 } else { c += 1 }
    {
        defer if { c > 0 } { print("deferred") }
        print("${c}")
    }
}
"#,
    );
    assert_ok(&r, "6\n36\n1 4\n37\ndeferred\n");
}

#[test]
fn a_for_over_a_block_is_refused_like_one_in_brackets() {
    for (name, head) in [("for-block", "{ 0..4 }"), ("for-brackets", "(0..4)")] {
        let dir = package(
            name,
            &[(
                "main.mob",
                &format!("pub fn main() {{\n    for i in {head} {{ }}\n}}\n"),
            )],
        );
        let out = mobius(&dir, &["build"]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert!(err.contains("E1805"), "{err}");
    }
}

#[test]
fn an_error_returned_from_an_if_reaches_the_caller() {
    let r = run(
        "if_return_error",
        r#"error E { A }
fn f(b: bool) E!void {
    if b { return error.A }
}
fn main() {
    match f(true) {
        ok(_) => print("ok"),
        error.A => print("A"),
    }
}
"#,
    );
    assert_ok(&r, "A\n");
}
