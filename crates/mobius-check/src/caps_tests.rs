//! Capabilities `Fs`, `Env`, `Clock`, `Stdio` and `Caps` (spec §10, §18):
//! one passing and one failing program per case.

use crate::{ModuleSource, check_package, check_source};

const NONE: [&str; 0] = [];

fn codes(src: &str) -> Vec<&'static str> {
    check_source(src)
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

/// Every code of a package of (package, module, source) files.
fn pkg_codes(files: &[(&str, &str, &str)]) -> Vec<&'static str> {
    let sources: Vec<ModuleSource> = files
        .iter()
        .map(|(p, n, s)| ModuleSource {
            path: format!("{n}.mob"),
            package: p.to_string(),
            name: n.to_string(),
            src: s.to_string(),
        })
        .collect();
    check_package(&sources)
        .iter()
        .flat_map(|r| r.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>())
        .collect()
}

// ---- main and Caps ----

#[test]
fn main_receives_caps() {
    assert_eq!(
        codes(
            "pub fn main(caps: Caps) !void {
    let text = try caps.fs.readToString(\"in.txt\")
    let home = caps.env.get(\"HOME\")
    let now = caps.clock.now()
    let out = caps.stdio.stdout()
    print(text)
}
"
        ),
        NONE
    );
}

#[test]
fn caps_cannot_be_built() {
    assert_eq!(
        codes("fn f() {\n    let c = Caps { fs: f }\n}\n"),
        ["E1001"]
    );
    assert_eq!(codes("fn f() {\n    let c = Caps()\n}\n"), ["E1001"]);
}

#[test]
fn caps_fields() {
    assert_eq!(
        codes(
            "fn f(caps: Caps) {
    let a: Fs = caps.fs
    let b: Env = caps.env
    let c: Clock = caps.clock
    let d: Stdio = caps.stdio
}
"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(caps: Caps) {\n    let a = caps.files\n}\n"),
        ["E0308"]
    );
    // `Caps` has no methods.
    assert_eq!(codes("fn f(caps: Caps) {\n    caps.fs()\n}\n"), ["E0308"]);
}

#[test]
fn caps_field_types_differ() {
    assert_eq!(
        codes("fn f(caps: Caps) {\n    let a: Env = caps.fs\n}\n"),
        ["E0401"]
    );
}

#[test]
fn caps_moves_but_capabilities_copy() {
    // `Caps` is a struct (§4.9): it moves.
    assert_eq!(
        codes("fn run(caps: Caps) {}\nfn f(caps: Caps) {\n    run(caps)\n    run(caps)\n}\n"),
        ["E0701"]
    );
    // Capabilities are copy types (§10), and so is a field read out of `Caps`.
    assert_eq!(
        codes(
            "fn a(fs: Fs) {}
fn f(caps: Caps) {
    a(caps.fs)
    a(caps.fs)
    let fs = caps.fs
    a(fs)
    a(fs)
    run(caps)
}
fn run(caps: Caps) {}
"
        ),
        NONE
    );
}

// ---- std I/O methods (§18) ----

#[test]
fn fs_methods() {
    assert_eq!(
        codes(
            "fn f(fs: Fs) !void {
    let file = try fs.open(\"a\")
    let made = try fs.create(\"b\")
    let text = try fs.readToString(\"a\")
    try fs.writeString(\"b\", text)
    let names = try fs.listDir(\".\")
    try fs.remove(\"b\")
}
"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(fs: Fs) {\n    let t = fs.readToStrin(\"a\")\n}\n"),
        ["E0308"]
    );
    // A capability has no fields.
    assert_eq!(codes("fn f(fs: Fs) {\n    let r = fs.root\n}\n"), ["E0308"]);
}

#[test]
fn env_clock_stdio_methods() {
    assert_eq!(
        codes(
            "fn f(env: Env, clock: Clock, stdio: Stdio) {
    let home = env.get(\"HOME\")
    let args = env.args()
    let now = clock.now()
    let out = stdio.stdout()
    let err = stdio.stderr()
    let input = stdio.stdin()
}
"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(env: Env) {\n    env.set(\"A\", \"b\")\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        codes("fn f(clock: Clock) {\n    clock.sleep(1)\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        codes("fn f(stdio: Stdio) {\n    stdio.readLine()\n}\n"),
        ["E0308"]
    );
}

#[test]
fn narrowing_keeps_the_capability() {
    assert_eq!(
        codes(
            "fn f(fs: Fs) Fs {
    let dir: Fs = fs.subdir(\"data/\")
    dir.readOnly()
}
"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(fs: Fs) {\n    let e: Env = fs.subdir(\"data/\").readOnly()\n}\n"),
        ["E0401"]
    );
}

// ---- no forging ----

#[test]
fn capability_literals_and_calls() {
    assert_eq!(codes("fn f() {\n    let fs = Fs {}\n}\n"), ["E1001"]);
    assert_eq!(codes("fn f() {\n    let fs = Fs()\n}\n"), ["E1001"]);
    assert_eq!(codes("fn f() {\n    let fs = Fs.new()\n}\n"), ["E1001"]);
    assert_eq!(
        codes("fn f() {\n    let e = Env.get(\"HOME\")\n}\n"),
        ["E1001"]
    );
    assert_eq!(codes("fn f() {\n    let c = Clock.now()\n}\n"), ["E1001"]);
    assert_eq!(
        codes("fn f() {\n    let o = Stdio.stdout()\n}\n"),
        ["E1001"]
    );
    assert_eq!(codes("fn f() {\n    let x = Fs\n}\n"), ["E1001"]);
    // The handles a capability hands out are not built by hand either.
    assert_eq!(
        codes("fn f() {\n    let x = File { fd: 1 }\n}\n"),
        ["E1001"]
    );
    assert_eq!(codes("fn f() {\n    let x = Writer()\n}\n"), ["E1001"]);
    // Passing one on is how a callee gets it.
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(fs: Fs) {\n    g(fs)\n}\n"),
        NONE
    );
}

#[test]
fn capability_from_a_non_capability_value() {
    assert_eq!(codes("fn f(n: i64) {\n    let fs: Fs = n\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f() {\n    let fs: Fs = \"/\"\n}\n"), ["E0401"]);
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(env: Env) {\n    g(env)\n}\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn f(n: i64) Fs = n\n"), ["E0401"]);
    assert_eq!(codes("fn f(fs: Fs) Fs = fs\n"), NONE);
}

#[test]
fn capability_casts() {
    assert_eq!(
        codes("fn f(n: i64) {\n    let fs = n as Fs\n}\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn f(fs: Fs) i64 = fs as i64\n"), ["E0401"]);
    assert_eq!(codes("fn f(n: i32) i64 = n as i64\n"), NONE);
}

#[test]
fn capability_is_not_data() {
    assert_eq!(codes("fn f(fs: Fs) {\n    let n: i64 = fs\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f(fs: Fs) {\n    let n = fs + 1\n}\n"), ["E0401"]);
    assert_eq!(codes("fn f(fs: Fs) {\n    fs()\n}\n"), ["E0401"]);
}

// ---- resolved names, not bare names ----

#[test]
fn user_type_named_like_a_capability() {
    assert_eq!(
        codes(
            "struct Fs { root: i64 }
impl Fs {
    fn read(self: &Fs) i64 = self.root
}
fn f() i64 {
    let fs = Fs { root: 1 }
    let n: Fs = fs
    n.read()
}
"
        ),
        NONE
    );
    // The user's `Fs` is not the capability: it has no `readToString`, and
    // a std capability does not fit it.
    assert_eq!(
        codes("struct Fs { root: i64 }\nfn f(caps: Caps) {\n    let fs: Fs = caps.fs\n}\n"),
        ["E0401"]
    );
}

#[test]
fn generic_parameter_named_like_a_capability() {
    assert_eq!(codes("fn f<Fs>(x: Fs) Fs = x\n"), NONE);
}

#[test]
fn imported_type_named_like_a_capability() {
    let other = "pub struct Fs { pub root: i64 }\npub fn make() Fs = Fs { root: 1 }\n";
    assert_eq!(
        pkg_codes(&[
            (
                "app",
                "main",
                "import app.disk\nfn f() disk.Fs {\n    disk.Fs { root: 1 }\n}\n",
            ),
            ("app", "disk", other),
        ]),
        NONE
    );
    // The bare name in the importer is still the std capability.
    assert_eq!(
        pkg_codes(&[
            (
                "app",
                "main",
                "import app.disk\nfn f() {\n    let fs = Fs { root: 1 }\n}\n",
            ),
            ("app", "disk", other),
        ]),
        ["E1001"]
    );
}

#[test]
fn std_io_modules_have_no_free_functions() {
    assert_eq!(
        codes("import std.fs\nfn f() {\n    let t = fs.readToString(\"a\")\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        codes("import std.time\nfn f() {\n    let t = time.now()\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        codes("import std.env\nfn f() {\n    let t = env.get(\"HOME\")\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        codes("import std.io\nfn f() {\n    let t = io.stdout()\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        codes("import std.fs\nfn f() {\n    let x = fs.Fs {}\n}\n"),
        ["E1001"]
    );
    assert_eq!(
        codes("import std.fs as files\nfn f() {\n    let x = files.File()\n}\n"),
        ["E1001"]
    );
    // A parameter shadows the import: `fs` is the capability.
    assert_eq!(
        codes("import std.fs\nfn f(fs: Fs) !String {\n    try fs.readToString(\"a\")\n}\n"),
        NONE
    );
}

#[test]
fn qualified_capability_types() {
    assert_eq!(
        codes(
            "import std.fs as files
import std.time
fn f(fs: files.Fs, clock: time.Clock) {
    let g: Fs = fs
    let now = clock.now()
}
"
        ),
        NONE
    );
    assert_eq!(
        codes("import std.fs as files\nfn f(fs: files.Fs) {\n    let n: i64 = fs\n}\n"),
        ["E0401"]
    );
}

// ---- where a capability may live ----

#[test]
fn capability_in_struct_field() {
    assert_eq!(
        codes(
            "struct Ctx { fs: Fs, id: i64 }
fn make(fs: Fs) Ctx = Ctx { fs, id: 1 }
fn read(c: &Ctx) !String {
    try c.fs.readToString(\"a\")
}
"
        ),
        NONE
    );
    // Not in a field of another type.
    assert_eq!(
        codes("struct Ctx { id: i64 }\nfn make(fs: Fs) Ctx = Ctx { id: fs }\n"),
        ["E0401"]
    );
}

#[test]
fn capability_in_enum_payload() {
    assert_eq!(
        codes(
            "fn f(o: Option<Fs>) {
    match o {
        Some(fs) => {
            let t = fs.readToString(\"a\")
        }
        None => {}
    }
}
"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f() {\n    let o: Option<Fs> = Some(5)\n}\n"),
        ["E0401"]
    );
}

#[test]
fn capability_in_const() {
    assert_eq!(codes("const F: Fs = Fs {}\n"), ["E1403", "E1001"]);
    assert_eq!(codes("const F: Option<Fs> = todo()\n"), ["E1403"]);
    assert_eq!(
        codes("struct Ctx { fs: Fs }\nfn mk() Ctx = todo()\nconst C: Ctx = mk()\n"),
        ["E1403"]
    );
    assert_eq!(codes("fn mk() Fs = todo()\nconst F = mk()\n"), ["E1403"]);
    assert_eq!(
        codes("struct Point { x: i64 }\nconst LIMIT: i64 = 10\nconst NAME = \"fs\"\n"),
        NONE
    );
}

#[test]
fn tests_receive_caps() {
    assert_eq!(
        codes(
            "test \"reads\" {
    let text = try caps.fs.readToString(\"testdata/a.txt\")
    let fs: Fs = caps.fs
}
"
        ),
        NONE
    );
    assert_eq!(codes("test \"t\" {\n    let x = caps.disk\n}\n"), ["E0308"]);
    // Outside a test there is no ambient `caps`.
    assert_eq!(
        codes("fn f() {\n    let t = caps.fs.readToString(\"a\")\n}\n"),
        ["E0308"]
    );
}

#[test]
fn ambient_print_needs_no_capability() {
    assert_eq!(
        codes("fn f() {\n    print(\"a\")\n    eprint(\"b\")\n}\n"),
        NONE
    );
    // Other output goes through `Stdio`, which is not ambient.
    assert_eq!(
        codes("fn f() {\n    let o = stdio.stdout()\n}\n"),
        ["E0308"]
    );
}

// ---- lambdas and captures ----

#[test]
fn lambdas_capture_and_take_capabilities() {
    assert_eq!(
        codes(
            "fn f(fs: Fs) {
    let read = () => fs.readToString(\"a\")
    let keep: escaping fn() = () => {
        let t = fs.readToString(\"b\")
    }
    let with: fn(Fs) = (g: Fs) => {
        let t = g.readToString(\"c\")
    }
    with(fs)
}
"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(n: i64) {
    let with: fn(Fs) = (g: Fs) => {
        let t = g.readToString(\"c\")
    }
    with(n)
}
"
        ),
        ["E0401"]
    );
    assert_eq!(
        codes("fn f() {\n    let with: fn(Fs) = (g: i64) => {}\n}\n"),
        ["E0401"]
    );
}

// ---- default arguments are pure (§3) ----

#[test]
fn default_uses_capability() {
    let mk = "fn mk() Fs = todo()\nstruct Ctx { fs: Fs }\nfn ctx() Ctx = todo()\n";
    assert_eq!(codes(&format!("{mk}fn g(fs: Fs = mk()) {{}}\n")), ["E0307"]);
    assert_eq!(
        codes(&format!(
            "{mk}fn g(n: usize = mk().readToString(\"a\").len()) {{}}\n"
        )),
        ["E0307"]
    );
    assert_eq!(
        codes(&format!("{mk}fn g(c: Ctx = ctx()) {{}}\n")),
        ["E0307"]
    );
    assert_eq!(codes("fn g(fs: Fs = Fs {}) {}\n"), ["E1001"]);
}

#[test]
fn default_lambda_takes_capability() {
    assert_eq!(
        codes(
            "fn g(read: fn(Fs) = (f: Fs) => {
    let t = f.readToString(\"a\")
}, n: i64 = 2) {}
"
        ),
        NONE
    );
}

// ---- nothing untyped stands in for a capability ----

#[test]
fn untyped_local_is_not_a_capability() {
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(xs: List<i64>) {\n    let x = xs.first()\n    g(x)\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(fs: Fs) {\n    let x = fs\n    g(x)\n}\n"),
        NONE
    );
}

#[test]
fn todo_binding_is_not_a_capability() {
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f() {\n    let t = todo()\n    g(t)\n}\n"),
        ["E0401"]
    );
    // A diverging expression in place still fits.
    assert_eq!(codes("fn g(fs: Fs) {}\nfn f() {\n    g(todo())\n}\n"), NONE);
}

#[test]
fn unknown_method_result_is_not_a_capability() {
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(xs: List<i64>) {\n    g(xs.handle())\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn f(xs: List<i64>) {\n    let c: Caps = xs.caps()\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("struct H { fs: Fs }\nfn k(xs: List<i64>) H = H { fs: xs.first() }\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(fs: Fs) {\n    g(fs.subdir(\"d\"))\n}\n"),
        NONE
    );
}

#[test]
fn a_borrowed_capability_has_only_its_own_methods() {
    for receiver in ["(&clock)", "r"] {
        let f = |call: &str| {
            codes(&format!(
                "fn f(clock: Clock) {{\n    let r = &clock\n    let x = {receiver}.{call}\n}}\n"
            ))
        };
        assert_eq!(f("get(\"HOME\")"), ["E0308"]);
        assert_eq!(f("now()"), NONE);
    }
    assert_eq!(
        codes("fn f(caps: Caps) {\n    let r = &caps\n    let e: Env = r.env\n}\n"),
        NONE
    );
}

#[test]
fn handles_are_typed() {
    assert_eq!(
        codes(
            "import std.fs
import std.io
fn f(fs: Fs, stdio: Stdio) !void {
    let file: fs.File = try fs.create(\"a\")
    file.close()
    let out: io.Writer = stdio.stdout()
    let input: io.Reader = stdio.stderr()
}
"
        ),
        ["E0401"]
    );
    assert_eq!(
        codes("import std.fs\nfn f(xs: List<i64>) {\n    let file: fs.File = xs.first()\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes(
            "import std.fs\nfn f(fs: Fs) !void {\n    let file = try fs.open(\"a\")\n    file.seek(1)\n}\n"
        ),
        ["E0308"]
    );
}

// ---- main (§10) ----

#[test]
fn main_signature() {
    assert_eq!(codes("pub fn main() {}\n"), NONE);
    assert_eq!(codes("pub fn main(caps: Caps) !void {}\n"), NONE);
    assert_eq!(codes("pub fn main(fs: Fs) {}\n"), ["E1002"]);
    assert_eq!(codes("pub fn main(caps: Caps, n: i64) {}\n"), ["E1002"]);
    assert_eq!(codes("pub fn main(args: List<String>) {}\n"), ["E1002"]);
    // A method named `main` is not the entry point.
    assert_eq!(
        codes("struct App {}\nimpl App {\n    fn main(self: &App, n: i64) {}\n}\n"),
        NONE
    );
}

#[test]
fn untyped_value_inside_a_capability_type() {
    assert_eq!(
        codes("fn f(xs: List<i64>) {\n    let o: Option<Fs> = xs.first()\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("error E { A }\nfn f(xs: List<i64>) E!Fs {\n    xs.first()\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("struct H { fs: Fs }\nfn f(xs: List<i64>) H = xs.first()\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("error E { A }\nfn f(fs: Fs) E!Fs = fs\nfn g(o: Option<Fs>) Option<Fs> = o\n"),
        NONE
    );
}

// ---- generics (§13) ----

#[test]
fn generic_result_from_known_argument() {
    let id = "fn id<T>(x: T) T = x\nfn use(fs: Fs) {}\n";
    assert_eq!(
        codes(&format!(
            "{id}fn f(caps: Caps) {{\n    use(id(caps.fs))\n    let f: Fs = id(caps.fs)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn generic_result_not_from_expected_type() {
    assert_eq!(
        codes(
            "fn forge<T>() T {\n    let xs = [1]\n    xs[0]\n}\nfn f() {\n    let fs: Fs = forge()\n}\n"
        ),
        // The inferred integer element copies; generic return mismatches remain.
        ["E0401", "E0401"]
    );
    assert_eq!(
        codes("fn id<T>(x: T) T = x\nfn f(xs: List<i64>) {\n    let fs2: Fs = id(xs[0])\n}\n"),
        ["E0401"]
    );
}

#[test]
fn unknown_value_does_not_fit_type_parameter() {
    assert_eq!(
        codes("fn forge<T>(xs: List<i64>) T {\n    xs.first()\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn forge<T>(xs: List<i64>) {\n    let t: T = xs.first()\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes(
            "fn id<T>(x: T) T {\n    let y: T = x\n    return y\n}\nfn twice<T>(x: T) T = id(x)\n"
        ),
        NONE
    );
}

#[test]
fn later_capability_methods_are_untyped() {
    assert_eq!(
        codes("fn g(fs: Fs) {}\nfn f(net: Net) {\n    g(net.fs())\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes(
            "fn g(fs: Fs) {}\nfn f(stdio: Stdio, fs: Fs) {\n    let w = stdio.stdout()\n    g(fs)\n}\n"
        ),
        NONE
    );
}

#[test]
fn list_of_capabilities_is_not_one() {
    let r = check_source("fn g(fs: Fs) {}\nfn f(xs: List<Fs>) {\n    g(xs)\n}\n");
    let d: Vec<_> = r
        .diagnostics
        .iter()
        .map(|d| (d.code, d.message.as_str()))
        .collect();
    assert_eq!(
        d,
        [("E0401", "mismatched types: expected Fs, found List<Fs>")]
    );
    assert!(r.diagnostics[0].notes.is_empty());
}

#[test]
fn moved_caps_help_does_not_clone() {
    let r = check_source(
        "fn run(caps: Caps) {}\nfn f(caps: Caps) {\n    run(caps)\n    run(caps)\n}\n",
    );
    let d = &r.diagnostics[0];
    assert_eq!(d.code, "E0701");
    assert!(d.fixes.is_empty());
    assert!(d.notes.iter().any(|n| n.contains("caps.fs")));
}

#[test]
fn generic_result_needs_agreeing_arguments() {
    let pick = "fn pick<T>(a: T, b: T) T = a\nfn use(fs: Fs) {}\n";
    assert_eq!(
        codes(&format!(
            "{pick}fn f(fs: Fs, xs: List<i64>) {{\n    use(pick(fs, xs.first()))\n}}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{pick}fn f(fs: Fs, xs: List<i64>) {{\n    use(pick(b: xs.first(), a: fs))\n}}\n"
        )),
        // `T` is `Option<i64>` from `b`: `a` and the result mismatch.
        ["E0401", "E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{pick}fn f(fs: Fs, env: Env) {{\n    use(pick(fs, env))\n}}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{pick}fn f(fs: Fs) {{\n    use(pick(fs, fs))\n}}\n"
        )),
        NONE
    );
}

#[test]
fn generic_method_does_not_shadow_free_function() {
    assert_eq!(
        codes(
            "struct S {}\nimpl S {\n    fn id<T>(self: &S, x: T) T = x\n}\nfn id(x: Fs) i64 = 1\nfn f(fs: Fs) {\n    let g: Fs = id(fs)\n}\n"
        ),
        ["E0401"]
    );
}

#[test]
fn shadowed_type_parameter_binding() {
    assert_eq!(
        codes("fn forge<T>(x: T, xs: List<i64>) T {\n    let x = xs.first()\n    x\n}\n"),
        ["E0401"]
    );
}

#[test]
fn ordinary_generic_code_is_clean() {
    for src in [
        "fn f<T>(a: T) T {\n    let b = a\n    b\n}\n",
        "fn pick<T>(c: bool, a: T, b: T) T = if c { a } else { b }\n",
        "fn un<T>(o: Option<T>) T = o.unwrap()\n",
        "fn un<T>(o: Option<T>, d: T) T {\n    match o {\n        Some(x) => x,\n        None => d,\n    }\n}\n",
        "fn un<T>(o: Option<T>, d: T) T {\n    if let Some(x) = o { return x }\n    d\n}\n",
        "fn ap<T>(f: fn(T) T, x: T) T = f(x)\n",
    ] {
        assert_eq!(codes(src), NONE, "{src}");
    }
    // Indexing moves a `T` out of the list (E0702, §7.1), but it is a `T`.
    assert_eq!(codes("fn first<T>(xs: List<T>) T = xs[0]\n"), ["E0702"]);
    // mobius-syntax tests/fixtures/ok/items.mob line 53.
    assert_eq!(
        codes("fn sum<T: Add, comptime N: usize>(xs: [N]T) T = xs[0]\n"),
        ["E0702"]
    );
}

#[test]
fn container_of_type_parameter_is_not_one() {
    for src in [
        "fn f<T>(o: Option<T>) T = o\n",
        "fn f<T>(xs: List<T>) T = xs\n",
        "fn f<T>(g: fn(T) T) T = g\n",
        "fn f<T>(o: Option<T>) T {\n    let p = o\n    p\n}\n",
    ] {
        assert!(codes(src).contains(&"E0401"), "{src}: {:?}", codes(src));
    }
    assert_eq!(
        codes("fn f<T>(xs: List<T>) Option<T> {\n    let ys = xs\n    ys.first()\n}\n"),
        NONE
    );
}

// ---- type parameters are real types (§13) ----

const USE: &str = "fn use(fs: Fs) {}\n";

#[test]
fn env_through_if_arm_is_not_t() {
    assert_eq!(
        codes(&format!(
            "{USE}fn sel<T>(c: bool, x: T, e: Env) T = if c {{ e }} else {{ x }}\nfn f(fs: Fs, env: Env) {{\n    use(sel(true, fs, env))\n}}\n"
        )),
        ["E0401"]
    );
}

#[test]
fn env_through_chained_or_field_receiver_is_not_t() {
    assert_eq!(
        codes(&format!(
            "{USE}fn g<T>(x: T, es: List<Env>) T = es.first().unwrap()\nfn f(fs: Fs, es: List<Env>) {{\n    use(g(fs, es))\n}}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{USE}struct H {{ e: Env }}\nfn g<T>(x: T, h: H) T = h.e\nfn f(fs: Fs, h: H) {{\n    use(g(fs, h))\n}}\n"
        )),
        ["E0401"]
    );
}

#[test]
fn assignment_keeps_the_binding_type() {
    assert_eq!(
        codes(&format!(
            "{USE}fn g<T>(x: T, e: Env) T {{\n    var y = x\n    y = e\n    y\n}}\nfn f(fs: Fs, env: Env) {{\n    use(g(fs, env))\n}}\n"
        )),
        ["E0401"]
    );
}

#[test]
fn type_parameters_are_told_apart() {
    assert_eq!(codes("fn sw<T, U>(a: T, b: U) T = b\n"), ["E0401"]);
    assert_eq!(codes("fn sw<T, U>(a: T, b: U) U = b\n"), NONE);
}

#[test]
fn option_of_t_is_not_t() {
    assert_eq!(codes("fn f<T>(o: Option<T>) T = o\n"), ["E0401"]);
    assert_eq!(codes("fn f<T>(o: Option<T>) T = o.unwrap()\n"), NONE);
}

#[test]
fn launder_through_unknown_body_value() {
    assert_eq!(
        codes(&format!(
            "{USE}fn launder<T>(x: T, xs: List<i64>) T {{\n    let v = xs.handle()\n    v\n}}\nfn f(fs: Fs, xs: List<i64>) {{\n    use(launder(fs.readOnly(), xs))\n}}\n"
        )),
        ["E0401"]
    );
}

#[test]
fn list_of_env_is_not_list_of_fs() {
    assert_eq!(
        codes("fn g(xs: List<Fs>) {}\nfn f(es: List<Env>) {\n    g(es)\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn g(xs: List<Fs>) {}\nfn f(fss: List<Fs>) {\n    g(fss)\n}\n"),
        NONE
    );
}

#[test]
fn untyped_value_does_not_become_option_or_list_of_t() {
    assert_eq!(
        codes("fn f<T>(x: T, xs: List<i64>) Option<T> = xs.handle()\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn f<T>(x: T, xs: List<i64>) List<T> = xs.handle()\n"),
        ["E0401"]
    );
}

#[test]
fn spread_leaves_type_parameter_unknown() {
    let src = "struct A { a: Env }\nfn pick<T>(a: T) T = a\nfn use(fs: Fs) {}\nfn f(fs: Fs, s: A) {\n    use(pick(fs, ...s))\n}\n";
    assert!(codes(src).contains(&"E0401"), "{:?}", codes(src));
}

// ---- typed generic code (§13) ----

#[test]
fn more_generic_code_is_typed() {
    for src in [
        "fn f<T>(xs: List<T>, d: T) T {\n    for v in xs {\n        return v\n    }\n    d\n}\n",
        "fn f<T>(x: T) T = x.clone()\n",
        "fn f<T>(o: Option<T>, d: T) T = o.unwrapOr(d)\n",
        "fn f<T>(x: T) T {\n    let y = loop {\n        break x\n    }\n    y\n}\n",
        "struct Box<T> { v: T }\nfn f<T>(b: Box<T>) T = b.v\n",
        "fn f<K, V>(m: Map<K, V>, k: K, d: V) V {\n    match m.get(k) {\n        Some(v) => v.clone(),\n        None => d,\n    }\n}\n",
    ] {
        assert_eq!(codes(src), NONE, "{src}");
    }
}

// ---- strict default: unknown values at each T sink are E0401 ----

#[test]
fn unknown_into_t_assignment() {
    assert_eq!(
        codes("fn f<T>(x: T, xs: List<i64>) {\n    var y: T = x\n    y = xs.handle()\n}\n"),
        ["E0401"]
    );
}

#[test]
fn struct_literal_field_of_type_t() {
    let b = "struct Box<T> { v: T }\n";
    assert_eq!(
        codes(&format!(
            "{b}fn mk<T>(x: T, e: Env) Box<T> = Box {{ v: e }}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{b}fn mk<T>(x: T, xs: List<i64>) Box<T> = Box {{ v: xs.handle() }}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!("{b}fn mk<T>(x: T) Box<T> = Box {{ v: x }}\n")),
        NONE
    );
}

#[test]
fn some_of_unknown_as_option_of_t() {
    assert_eq!(
        codes("fn f<T>(x: T, xs: List<i64>) Option<T> = Some(xs.handle())\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn f<T>(x: T) Option<T> = Some(x)\n"), NONE);
}

#[test]
fn unknown_argument_to_t_parameter() {
    assert_eq!(
        codes("fn f<T>(x: T, xs: List<i64>) {\n    f(xs.handle(), [])\n}\n"),
        ["E0401"]
    );
    assert_eq!(
        codes("fn h<T, R>(x: T, k: fn(T) R, xs: List<i64>) R = k(xs.handle())\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn h<T, R>(x: T, k: fn(T) R) R = k(x)\n"), NONE);
}

#[test]
fn join_of_t_and_unknown() {
    assert_eq!(
        codes("fn f<T>(c: bool, x: T, xs: List<i64>) T = if c { x } else { xs.handle() }\n"),
        ["E0401"]
    );
    assert_eq!(
        codes(
            "fn f<T>(c: bool, x: T, xs: List<i64>) T = match c {\n    true => x,\n    false => xs.handle(),\n}\n"
        ),
        ["E0401"]
    );
}

#[test]
fn list_literal_of_t_and_unknown() {
    assert_eq!(
        codes("fn f<T>(x: T, xs: List<i64>) List<T> = [x, xs.handle()]\n"),
        ["E0401"]
    );
    assert_eq!(codes("fn f<T>(x: T) List<T> = [x]\n"), NONE);
}

#[test]
fn names_show_element_types() {
    let r = check_source("fn f(es: List<Env>) {\n    let a: List<Fs> = es\n}\n");
    assert_eq!(
        r.diagnostics[0].message,
        "mismatched types: expected List<Fs>, found List<Env>"
    );
    let r = check_source("fn f<T>(o: Option<T>) T = o\n");
    assert!(
        r.diagnostics[0].message.contains("Option<T>"),
        "{}",
        r.diagnostics[0].message
    );
}

// ---- std methods typed from the receiver and the lambda (§18) ----

#[test]
fn std_methods_on_generic_receivers_are_typed() {
    // Generic clone is unresolved and cannot move a lambda capture out.
    assert_eq!(
        codes("fn f<T>(o: Option<T>, d: T) T = o.unwrapOrElse(() => d.clone())\n"),
        ["E0702"]
    );
    for src in [
        "fn f<T>(xs: List<T>) List<T> = xs.filter(x => true)\n",
        "fn f<T: Clone>(xs: List<T>) List<T> = xs.map(x => x.clone())\n",
        "fn f<T>(xs: List<T>) List<T> = xs.sorted()\n",
        "fn f<T>(xs: List<T>) List<T> {\n    let ys = xs.sorted()\n    ys\n}\n",
        "fn f<T>(xs: List<T>) List<T> = xs.reversed()\n",
        "fn f<T>(o: Option<T>) Option<T> = o.map(x => x)\n",
        "fn f<T>(o: Option<T>) Option<T> = o.andThen(x => Some(x))\n",
        "fn f<K, V>(m: Map<K, V>) List<V> = m.values()\n",
        "fn f<K, V>(m: Map<K, V>) List<K> = m.keys()\n",
        // spec §7.7, made generic.
        "fn g<T>(xs: &List<T>, p: fn(&T) bool) List<T> = xs.iter().filter(p).copied().collect()\n",
        "struct Box<T> { v: List<T> }\nfn f<T>(b: Box<T>) List<T> = b.v.filter(x => true)\n",
        "fn f<T>(xs: List<T>, init: T) T = xs.fold(init, (acc, x) => acc)\n",
        "fn f<T>(xs: List<T>, d: T) T = xs.find(x => true).unwrapOr(d)\n",
        "fn f<T>(xs: List<T>, d: T) T {\n    for (i, v) in xs.enumerate() {\n        return v\n    }\n    d\n}\n",
        "error E { A }\nfn f<T>(r: E!T, d: T) T = match r {\n    ok(v) => v,\n    error e => d,\n}\n",
        "error E { A }\nfn f<T>(o: Option<T>, e: E) E!T = o.okOr(e)\n",
    ] {
        assert_eq!(codes(src), NONE, "{src}");
    }
}

#[test]
fn typed_std_methods_keep_capabilities_apart() {
    let u = "fn use(fs: Fs) {}\n";
    assert_eq!(
        codes(&format!(
            "{u}fn f(es: List<Env>) {{\n    use(es.filter(e => true).first().unwrap())\n}}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{u}fn f(o: Option<Fs>, e: Env) {{\n    use(o.map(x => e).unwrap())\n}}\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        codes(&format!(
            "{u}fn f(fss: List<Fs>) {{\n    use(fss.map(x => x).first().unwrap())\n}}\n"
        )),
        NONE
    );
}

#[test]
fn lambda_results_are_checked_where_they_become_the_value() {
    let u = "fn use(fs: Fs) {}\n";
    assert!(
        codes(&format!(
            "{u}fn f(o: Option<Fs>, e: Env) {{\n    use(o.unwrapOrElse(() => e))\n}}\n"
        ))
        .contains(&"E0401")
    );
    assert!(
        codes(&format!(
            "{u}fn f(xs: List<i64>, fs: Fs, e: Env) {{\n    use(xs.fold(fs, (acc, x) => e))\n}}\n"
        ))
        .contains(&"E0401")
    );
    assert_eq!(
        codes(&format!(
            "{u}fn f(o: Option<Fs>, fs: Fs) {{\n    use(o.unwrapOrElse(() => fs))\n}}\n"
        )),
        NONE
    );
}

#[test]
fn var_borrow_binding_is_not_typed_through() {
    let src = "fn use(fs: Fs) {}\nfn f(var xs: &List<Fs>, ys: List<i64>) {\n    xs = ys.handle()\n    use(xs.first().unwrap())\n}\n";
    assert!(codes(src).contains(&"E0401"), "{:?}", codes(src));
}

#[test]
fn fold_and_unwrap_or_else_check_the_lambda_return() {
    for src in [
        "fn f(xs: List<i64>, e: Env, fs: Fs) Env = xs.fold(e, (a, x) => fs)\n",
        "fn f(xs: List<Env>, fs: Fs) Fs = xs.fold(fs, (a, x) => x)\n",
        "fn f(o: Option<Env>, fs: Fs) Env = o.unwrapOrElse(() => fs)\n",
        "fn f<T, U>(xs: List<U>, d: T) T = xs.fold(d, (a, x) => x)\n",
        "fn h<T>(o: Option<T>, d: i64) T = o.unwrapOrElse(() => d)\n",
    ] {
        assert!(codes(src).contains(&"E0401"), "{src}: {:?}", codes(src));
    }
    assert_eq!(
        codes("fn f(xs: List<i64>, fs: Fs) Fs = xs.fold(fs, (a, x) => a)\n"),
        NONE
    );
}

// ---- tests (§17) ----

#[test]
fn test_bodies_have_assert_eq_and_skip() {
    assert_eq!(
        codes(
            "fn two() i32 = 2
test \"two\" {
    assertEq(two(), 2)
    assertEq(\"a\", \"a\")
}
test \"later\" {
    skip(\"not yet\")
}
"
        ),
        NONE
    );
}

#[test]
fn assert_eq_needs_two_values_of_one_type() {
    assert_eq!(
        codes("test \"t\" {\n    assertEq(1, \"a\")\n}\n"),
        ["E0401"]
    );
    assert_eq!(codes("test \"t\" {\n    assertEq(1)\n}\n"), ["E0309"]);
}

#[test]
fn skip_is_only_in_scope_in_a_test() {
    assert_eq!(codes("fn f() {\n    skip(\"x\")\n}\n"), ["E0308"]);
    assert_eq!(codes("test \"t\" {\n    skip(1)\n}\n"), ["E0401"]);
    assert_eq!(codes("test \"t\" {\n    skip()\n}\n"), ["E0309"]);
}

#[test]
fn duplicate_test_names_compare_decoded() {
    assert_eq!(
        pkg_codes(&[(
            "p",
            "main",
            "test \"a\" {\n    assert(true)\n}\ntest \"\\u{61}\" {\n    assert(true)\n}\n"
        )]),
        ["E1807"]
    );
    assert_eq!(
        pkg_codes(&[(
            "p",
            "main",
            "test \"a\" {\n    assert(true)\n}\ntest \"b\" {\n    assert(true)\n}\n"
        )]),
        NONE
    );
}
