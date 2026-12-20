//! `--json` for `build`, `run`, `test` and `query` (spec §20.3): every
//! output, success or failure, is one JSON document on stdout, parsed here
//! by a small strict parser.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(BTreeMap<String, J>),
}

impl J {
    #[track_caller]
    fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(m) => m.get(k).unwrap_or_else(|| panic!("no `{k}` in {self:?}")),
            _ => panic!("not an object: {self:?}"),
        }
    }
    #[track_caller]
    fn str(&self) -> &str {
        match self {
            J::Str(s) => s,
            _ => panic!("not a string: {self:?}"),
        }
    }
    #[track_caller]
    fn num(&self) -> f64 {
        match self {
            J::Num(n) => *n,
            _ => panic!("not a number: {self:?}"),
        }
    }
    #[track_caller]
    fn arr(&self) -> &[J] {
        match self {
            J::Arr(a) => a,
            _ => panic!("not an array: {self:?}"),
        }
    }
    fn keys(&self) -> Vec<&str> {
        match self {
            J::Obj(m) => m.keys().map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> Result<(), String> {
        self.ws();
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` at {}", c as char, self.i))
        }
    }
    fn lit(&mut self, w: &str, v: J) -> Result<J, String> {
        if self.b[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Ok(v)
        } else {
            Err(format!("bad literal at {}", self.i))
        }
    }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        match self.b.get(self.i) {
            Some(b'n') => self.lit("null", J::Null),
            Some(b't') => self.lit("true", J::Bool(true)),
            Some(b'f') => self.lit("false", J::Bool(false)),
            Some(b'"') => Ok(J::Str(self.string()?)),
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(J::Arr(v));
                }
                loop {
                    v.push(self.value()?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(J::Arr(v));
                        }
                        _ => return Err(format!("bad array at {}", self.i)),
                    }
                }
            }
            Some(b'{') => {
                self.i += 1;
                let mut m = BTreeMap::new();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(J::Obj(m));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    let v = self.value()?;
                    if m.insert(k.clone(), v).is_some() {
                        return Err(format!("duplicate key `{k}`"));
                    }
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(J::Obj(m));
                        }
                        _ => return Err(format!("bad object at {}", self.i)),
                    }
                }
            }
            Some(c) if *c == b'-' || c.is_ascii_digit() => {
                let s = self.i;
                while self.i < self.b.len()
                    && matches!(
                        self.b[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.b[s..self.i])
                    .unwrap()
                    .parse()
                    .map(J::Num)
                    .map_err(|e| format!("bad number: {e}"))
            }
            _ => Err(format!("unexpected input at {}", self.i)),
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.b.get(self.i) != Some(&b'"') {
            return Err(format!("expected a string at {}", self.i));
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or("bad escape")?;
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let h = std::str::from_utf8(&self.b[self.i..self.i + 4]).unwrap();
                            self.i += 4;
                            char::from_u32(u32::from_str_radix(h, 16).map_err(|e| e.to_string())?)
                                .ok_or("surrogate escape")?
                        }
                        _ => return Err(format!("bad escape at {}", self.i)),
                    };
                    let mut buf = [0; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return Err(format!("raw control character at {}", self.i)),
                c => out.push(c),
            }
        }
    }
}

/// Parse `text` as exactly one JSON value followed only by a newline.
#[track_caller]
fn parse(text: &str) -> J {
    let mut p = P {
        b: text.as_bytes(),
        i: 0,
    };
    let v = p
        .value()
        .unwrap_or_else(|e| panic!("invalid JSON ({e}):\n{text}"));
    assert_eq!(&text[p.i..], "\n", "one document, then a newline:\n{text}");
    v
}

fn package(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("json")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("mobius.toml"),
        format!("[package]\nname = \"{name}\"\n"),
    )
    .unwrap();
    for (path, src) in files {
        std::fs::write(dir.join("src").join(path), src).unwrap();
    }
    dir
}

struct Out {
    code: Option<i32>,
    json: J,
    stderr: String,
}

#[track_caller]
fn mobius(dir: &Path, args: &[&str]) -> Out {
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(dir)
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("run mobius");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let json = parse(&stdout);
    Out {
        code: out.status.code(),
        json,
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

/// The common fields of spec §20.3, and their values for this output.
#[track_caller]
fn common(o: &Out, command: &str, ok: bool) {
    let j = &o.json;
    assert_eq!(j.get("version"), &J::Num(1.0));
    assert_eq!(j.get("command").str(), command);
    assert_eq!(j.get("ok"), &J::Bool(ok), "{j:?}\n{}", o.stderr);
    j.get("truncated").num();
    let errors = j.get("summary").get("errors").num() as usize;
    j.get("summary").get("warnings").num();
    let diags = j.get("diagnostics").arr();
    for d in diags {
        d.get("code").str();
        d.get("severity").str();
        d.get("message").str();
        match (d.get("file"), d.get("span")) {
            (J::Null, J::Null) => {}
            (J::Str(_), span @ J::Obj(_)) => {
                for end in ["start", "end"] {
                    for k in ["line", "col", "offset"] {
                        span.get(end).get(k).num();
                    }
                }
            }
            other => panic!("file and span: {other:?}"),
        }
        assert!(
            d.get("explain")
                .str()
                .starts_with("mobius check --explain ")
        );
    }
    let listed = diags
        .iter()
        .filter(|d| d.get("severity").str() == "error")
        .count();
    assert_eq!(errors, listed);
    // Nothing goes to stderr with `--json`.
    assert!(o.stderr.is_empty(), "{}", o.stderr);
}

fn codes(o: &Out) -> Vec<&str> {
    o.json
        .get("diagnostics")
        .arr()
        .iter()
        .map(|d| d.get("code").str())
        .collect()
}

const HELLO: &str = "pub fn main() {\n    print(\"hi \\\"there\\\"\")\n}\n";

#[test]
fn build_success() {
    let dir = package("build-ok", &[("main.mob", HELLO)]);
    let o = mobius(&dir, &["build", "--json"]);
    assert_eq!(o.code, Some(0));
    common(&o, "build", true);
    let exe = o.json.get("executable").str();
    assert!(dir.join(exe).is_file(), "{exe}");
    assert_eq!(
        o.json.keys(),
        [
            "command",
            "diagnostics",
            "executable",
            "ok",
            "summary",
            "truncated",
            "version"
        ]
    );
}

#[test]
fn build_type_error() {
    let dir = package(
        "build-err",
        &[("main.mob", "pub fn main() {\n    let x: i32 = \"no\"\n}\n")],
    );
    let o = mobius(&dir, &["build", "--json"]);
    assert_eq!(o.code, Some(1));
    common(&o, "build", false);
    assert_eq!(o.json.get("executable"), &J::Null);
    let d = &o.json.get("diagnostics").arr()[0];
    assert!(d.get("file").str().ends_with("main.mob"));
    assert_eq!(d.get("span").get("start").get("line").num(), 2.0);
}

#[test]
fn build_codegen_gap_and_missing_main() {
    let dir = package("build-nomain", &[("main.mob", "fn f() {}\n")]);
    let o = mobius(&dir, &["build", "--json"]);
    assert_eq!(o.code, Some(1));
    common(&o, "build", false);
    assert_eq!(codes(&o), ["E1806"]);
}

#[test]
fn build_usage_and_io_errors() {
    let dir = package("build-usage", &[("main.mob", HELLO)]);
    let o = mobius(&dir, &["build", "--json", "--bogus"]);
    assert_eq!(o.code, Some(2));
    common(&o, "build", false);
    assert_eq!(codes(&o), ["E1808"]);
    assert_eq!(o.json.get("executable"), &J::Null);

    std::fs::remove_file(dir.join("mobius.toml")).unwrap();
    let o = mobius(&dir, &["build", "--json"]);
    assert_eq!(o.code, Some(2));
    common(&o, "build", false);
    assert_eq!(codes(&o), ["E1809"]);
}

#[test]
fn run_captures_output() {
    let dir = package("run-ok", &[("main.mob", HELLO)]);
    let o = mobius(&dir, &["run", "--json"]);
    assert_eq!(o.code, Some(0));
    common(&o, "run", true);
    assert_eq!(o.json.get("exitCode").num(), 0.0);
    assert_eq!(o.json.get("stdout").str(), "hi \"there\"\n");
    assert_eq!(o.json.get("stderr").str(), "");
    assert_eq!(o.json.get("stdoutTruncated"), &J::Bool(false));
    assert_eq!(o.json.get("stderrTruncated"), &J::Bool(false));
}

#[test]
fn run_panic_keeps_the_exit_code() {
    let dir = package(
        "run-panic",
        &[(
            "main.mob",
            "pub fn main() {\n    panic(\"boom\\u{1b}\")\n}\n",
        )],
    );
    let o = mobius(&dir, &["run", "--json"]);
    assert_eq!(o.code, Some(101));
    common(&o, "run", false);
    assert_eq!(o.json.get("exitCode").num(), 101.0);
    assert!(o.json.get("stderr").str().contains("panic: boom"));
}

#[test]
fn run_check_error_and_usage_error() {
    let dir = package(
        "run-err",
        &[("main.mob", "pub fn main() {\n    nope()\n}\n")],
    );
    let o = mobius(&dir, &["run", "--json", "--", "--json"]);
    assert_eq!(o.code, Some(1));
    common(&o, "run", false);
    assert_eq!(o.json.get("exitCode"), &J::Null);
    assert!(!codes(&o).is_empty());

    let o = mobius(&dir, &["run", "a", "b", "--json"]);
    assert_eq!(o.code, Some(2));
    common(&o, "run", false);
    assert_eq!(codes(&o), ["E1808"]);
    assert_eq!(o.json.get("exitCode"), &J::Null);
}

#[test]
fn run_without_json_passes_args_named_json_through() {
    let dir = package("run-plain", &[("main.mob", HELLO)]);
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .args(["run", "--", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "hi \"there\"\n");
}

const TESTS: &str = "fn add(a: i32, b: i32) i32 = a + b\n\ntest \"adds\" {\n    assert(add(1, 1) == 2)\n}\n\ntest \"wrong\" {\n    print(\"out\")\n    assert(add(1, 1) == 3)\n}\n\ntest \"later\" {\n    skip(\"not yet\")\n}\n";

#[test]
fn test_results() {
    let dir = package("test-mixed", &[("main.mob", TESTS)]);
    let o = mobius(&dir, &["test", "--json"]);
    assert_eq!(o.code, Some(1));
    common(&o, "test", false);
    let tests = o.json.get("tests").arr();
    let got: Vec<(&str, &str)> = tests
        .iter()
        .map(|t| (t.get("name").str(), t.get("outcome").str()))
        .collect();
    assert_eq!(
        got,
        [
            ("adds", "passed"),
            ("wrong", "failed"),
            ("later", "skipped")
        ]
    );
    let wrong = &tests[1];
    assert_eq!(wrong.get("reason").str(), "panicked");
    assert!(wrong.get("output").str().starts_with("out\n"));
    assert_eq!(wrong.get("line").num(), 7.0);
    assert_eq!(wrong.get("col").num(), 1.0);
    assert!(wrong.get("file").str().ends_with("main.mob"));
    let t = o.json.get("totals");
    assert_eq!(
        [
            t.get("passed").num(),
            t.get("failed").num(),
            t.get("skipped").num(),
            t.get("filteredOut").num()
        ],
        [1.0, 1.0, 1.0, 0.0]
    );
}

#[test]
fn test_filter_pass_and_no_match() {
    let dir = package("test-filter", &[("main.mob", TESTS)]);
    let o = mobius(&dir, &["test", "adds", "--json"]);
    assert_eq!(o.code, Some(0));
    common(&o, "test", true);
    assert_eq!(o.json.get("totals").get("filteredOut").num(), 2.0);

    let o = mobius(&dir, &["test", "--json", "zzz"]);
    assert_eq!(o.code, Some(1));
    common(&o, "test", false);
    assert_eq!(codes(&o), ["E1810"]);
    assert!(o.json.get("tests").arr().is_empty());
}

#[test]
fn test_check_error_and_usage_error() {
    let dir = package("test-err", &[("main.mob", "test \"t\" {\n    nope()\n}\n")]);
    let o = mobius(&dir, &["test", "--json"]);
    assert_eq!(o.code, Some(1));
    common(&o, "test", false);
    assert!(!codes(&o).is_empty());
    assert!(o.json.get("tests").arr().is_empty());

    let o = mobius(&dir, &["test", "--json", "--timeout", "0"]);
    assert_eq!(o.code, Some(2));
    common(&o, "test", false);
    assert_eq!(codes(&o), ["E1808"]);
}

const QUERY: &str = "fn add(a: i32, b: i32) i32 = a + b\n\npub fn main() {\n    let total = add(1, 2)\n    let s = \"x${total}\"\n}\n";

#[test]
fn query_type_at() {
    let dir = package("query-ok", &[("main.mob", QUERY)]);
    for (pos, ty, (line, col)) in [
        ("src/main.mob:4:9", "i32", (4, 9)),
        ("src/main.mob:4:17", "fn(i32, i32) i32", (4, 17)),
        ("src/main.mob:4:21", "integer", (4, 21)),
        ("src/main.mob:5:9", "String", (5, 9)),
        ("src/main.mob:1:30", "i32", (1, 30)),
    ] {
        let o = mobius(&dir, &["query", "type-at", pos, "--json"]);
        assert_eq!(o.code, Some(0), "{pos}");
        common(&o, "query", true);
        assert_eq!(o.json.get("query").str(), "type-at");
        let r = o.json.get("result");
        assert_eq!(r.get("type").str(), ty, "{pos}");
        assert_eq!(r.get("file").str(), "src/main.mob");
        let start = r.get("span").get("start");
        assert_eq!(
            (start.get("line").num(), start.get("col").num()),
            (line as f64, col as f64),
            "{pos}"
        );
    }
    // Human output is the type alone.
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .args(["query", "type-at", "src/main.mob:4:9"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "i32\n");
}

#[test]
fn query_lone_file_and_imports() {
    let dir = package(
        "qpkg",
        &[
            (
                "main.mob",
                "import qpkg.util\n\npub fn main() {\n    let n = util.two()\n}\n",
            ),
            ("util.mob", "pub fn two() i64 = 2\n"),
        ],
    );
    let lone = dir.join("lone.mob");
    std::fs::write(&lone, "fn f() bool {\n    let b = true\n    b\n}\n").unwrap();
    let o = mobius(&dir, &["query", "type-at", "lone.mob:3:5", "--json"]);
    assert_eq!(o.code, Some(0));
    common(&o, "query", true);
    assert_eq!(o.json.get("result").get("type").str(), "bool");
}

#[test]
fn query_failures() {
    let dir = package(
        "query-bad",
        &[("main.mob", QUERY), ("broken.mob", "fn f( {\n")],
    );
    let cases: &[(&[&str], i32, &str)] = &[
        (
            &["query", "type-at", "src/main.mob:2:1", "--json"],
            1,
            "E1810",
        ),
        (
            &["query", "type-at", "src/main.mob:99:1", "--json"],
            1,
            "E1810",
        ),
        (
            &["query", "type-at", "src/main.mob:4", "--json"],
            2,
            "E1808",
        ),
        (
            &["query", "type-at", "src/none.mob:1:1", "--json"],
            2,
            "E1809",
        ),
        (&["query", "defs", "add", "--json"], 2, "E1811"),
        (&["query", "callers", "add", "--json"], 2, "E1811"),
        (&["query", "nope", "--json"], 2, "E1808"),
        (&["query", "--json"], 2, "E1808"),
        (&["query", "type-at", "--json", "--x"], 2, "E1808"),
    ];
    for (args, code, diag) in cases {
        let o = mobius(&dir, args);
        assert_eq!(o.code, Some(*code), "{args:?}");
        common(&o, "query", false);
        assert_eq!(codes(&o).last(), Some(diag), "{args:?}");
        assert_eq!(o.json.get("result"), &J::Null);
    }
    // A file with syntax errors lists them, then E1810.
    let o = mobius(&dir, &["query", "type-at", "src/broken.mob:1:4", "--json"]);
    assert_eq!(o.code, Some(1));
    common(&o, "query", false);
    let c = codes(&o);
    assert_eq!(c.last(), Some(&"E1810"));
    assert!(c.len() > 1, "{c:?}");
}

#[test]
fn json_strings_escape_control_characters() {
    let dir = package(
        "run-escape",
        &[(
            "main.mob",
            "pub fn main() {\n    print(\"a\\u{7}b\\u{202e}c\")\n}\n",
        )],
    );
    let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
        .current_dir(&dir)
        .args(["run", "--json"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        !text.contains('\u{7}') && !text.contains('\u{202e}'),
        "{text}"
    );
    assert_eq!(parse(&text).get("stdout").str(), "a\u{7}b\u{202e}c\n");
}

#[test]
fn query_refuses_files_over_16_mib() {
    let dir = package("query-big", &[("main.mob", HELLO)]);
    let big = dir.join("big.mob");
    std::fs::write(&big, vec![b' '; (16 << 20) + 1]).unwrap();
    let o = mobius(&dir, &["query", "type-at", "big.mob:1:1", "--json"]);
    assert_eq!(o.code, Some(2));
    common(&o, "query", false);
    assert_eq!(codes(&o), ["E1809"]);
}

#[test]
fn internal_panics_are_one_json_document() {
    let dir = package("panic-hook", &[("main.mob", HELLO)]);
    for cmd in ["build", "run", "test", "query"] {
        let out = Command::new(env!("CARGO_BIN_EXE_mobius"))
            .current_dir(&dir)
            .args([cmd, "--json"])
            .env("MOBIUS_TEST_INTERNAL_PANIC", "1")
            .output()
            .unwrap();
        if !cfg!(debug_assertions) {
            continue;
        }
        assert_eq!(out.status.code(), Some(101), "{cmd}");
        assert!(out.stderr.is_empty(), "{cmd}");
        let j = parse(&String::from_utf8(out.stdout).unwrap());
        assert_eq!(j.get("command").str(), cmd);
        assert_eq!(j.get("ok"), &J::Bool(false));
        let d = j.get("diagnostics").arr();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].get("code").str(), "E1812");
    }
}

#[test]
fn truncated_output_is_flagged() {
    // About 2 MiB on stdout, in a loop of prints.
    let src = "pub fn main() {\n    for i in 0..40000 {\n        print(\"0123456789012345678901234567890123456789012345678\")\n    }\n}\n";
    let dir = package("run-big", &[("main.mob", src)]);
    let o = mobius(&dir, &["run", "--json"]);
    assert_eq!(o.code, Some(0));
    assert_eq!(o.json.get("stdoutTruncated"), &J::Bool(true));
    assert_eq!(o.json.get("stderrTruncated"), &J::Bool(false));
    let test_src = "test \"big\" {\n    for i in 0..40000 {\n        print(\"0123456789012345678901234567890123456789012345678\")\n    }\n    assert(false)\n}\n";
    let dir = package("test-big", &[("main.mob", test_src)]);
    let o = mobius(&dir, &["test", "--json"]);
    assert_eq!(o.code, Some(1));
    let t = &o.json.get("tests").arr()[0];
    assert_eq!(t.get("stdoutTruncated"), &J::Bool(true));
    assert_eq!(t.get("stderrTruncated"), &J::Bool(false));
}

/// A package under a directory whose name holds a quote, a backslash and a
/// newline, so paths in every document need escaping.
fn odd_package(name: &str, src: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("json")
        .join(format!("odd \"q\" \\ \n{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("mobius.toml"), "[package]\nname = \"odd\"\n").unwrap();
    std::fs::write(dir.join("src/main.mob"), src).unwrap();
    dir
}

#[test]
fn quotes_backslashes_and_newlines_are_escaped() {
    let odd = r#"a \"q\" \\ b\nc"#;
    let decoded = "a \"q\" \\ b\nc";
    // build: the diagnostic message names the file under the odd path.
    let dir = odd_package("build", "pub fn main() {\n    let x: i32 = \"no\"\n}\n");
    let o = mobius(&dir, &["build", "--json", dir.to_str().unwrap()]);
    common(&o, "build", false);
    let f = o.json.get("diagnostics").arr()[0].get("file").str();
    assert!(f.contains("odd \"q\" \\ \nbuild"), "{f}");

    // run: the program prints the odd text; the executable path is odd.
    let dir = odd_package(
        "run",
        &format!("pub fn main() {{\n    print(\"{odd}\")\n}}\n"),
    );
    let o = mobius(&dir, &["run", "--json", dir.to_str().unwrap()]);
    common(&o, "run", true);
    assert_eq!(o.json.get("stdout").str(), format!("{decoded}\n"));
    assert!(o.json.get("executable").str().contains("\"q\" \\ \n"));

    // test: the test name and its output.
    let dir = odd_package(
        "test",
        &format!("test \"{odd}\" {{\n    print(\"{odd}\")\n    assert(false)\n}}\n"),
    );
    let o = mobius(&dir, &["test", "--json"]);
    common(&o, "test", false);
    let t = &o.json.get("tests").arr()[0];
    assert_eq!(t.get("name").str(), decoded);
    assert!(t.get("output").str().starts_with(&format!("{decoded}\n")));

    // query: the position's path, echoed in `file` and in messages.
    let dir = odd_package("query", "fn f() bool {\n    let b = true\n    b\n}\n");
    let file = dir.join("src/main.mob");
    let at = format!("{}:3:5", file.display());
    let o = mobius(&dir, &["query", "type-at", &at, "--json"]);
    common(&o, "query", true);
    assert_eq!(
        o.json.get("result").get("file").str(),
        file.to_str().unwrap()
    );
    let miss = format!("{}:1:1", file.display());
    let o = mobius(&dir, &["query", "type-at", &miss, "--json"]);
    common(&o, "query", false);
    let m = o.json.get("diagnostics").arr()[0].get("message").str();
    assert!(m.contains(file.to_str().unwrap()), "{m}");
}

#[test]
fn distinct_query_keeps_declaration_identity() {
    let main = r#"import distinct_query.aliases as aliases
import distinct_query.a as left
distinct Id = u64
type Local = aliases.Left
fn useIds() {
    let good: Local = left.echo(7 as Local)
    let other = 8 as aliases.Right
    left.echo(good)
    let raw = good as u64
}
"#;
    let dir = package(
        "distinct_query",
        &[
            (
                "a.mob",
                "pub distinct Id = u64\npub type Export = Id\npub fn echo(id: Export) Export = id\n",
            ),
            ("b.mob", "pub distinct Id = u64\n"),
            (
                "aliases.mob",
                "import distinct_query.a as a\nimport distinct_query.b as b\npub type Left = a.Export\npub type Right = b.Id\n",
            ),
            ("main.mob", main),
        ],
    );
    for (at, ty) in [
        ("src/main.mob:6:9", "distinct_query.a.Id"),
        ("src/main.mob:7:9", "distinct_query.b.Id"),
        ("src/main.mob:9:9", "u64"),
    ] {
        let o = mobius(&dir, &["query", "type-at", at, "--json"]);
        assert_eq!(o.code, Some(0), "{at}");
        assert_eq!(o.json.get("result").get("type").str(), ty);
        assert!(o.json.get("diagnostics").arr().is_empty(), "{at}");
    }
    std::fs::write(
        dir.join("src/main.mob"),
        main.replace("left.echo(good)", "left.echo(other)"),
    )
    .unwrap();
    let o = mobius(&dir, &["check", ".", "--json"]);
    assert_eq!(o.code, Some(1));
    let [d] = o.json.get("diagnostics").arr() else {
        panic!("expected one diagnostic")
    };
    assert_eq!(d.get("code").str(), "E0401");
    assert_eq!(
        d.get("message").str(),
        "mismatched types: expected distinct_query.a.Id, found distinct_query.b.Id"
    );
    let start = d.get("span").get("start");
    assert_eq!(
        (start.get("line").num(), start.get("col").num()),
        (8.0, 15.0)
    );
}
