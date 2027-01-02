//! Modules and imports (spec §15): one failing and one passing package per
//! case. A package is a list of (package, module, source).

use crate::{ModuleSource, check_package};

fn pkg(files: &[(&str, &str, &str)]) -> Vec<ModuleSource> {
    files
        .iter()
        .map(|(p, n, s)| ModuleSource {
            path: format!("{n}.mob"),
            package: p.to_string(),
            name: n.to_string(),
            src: s.to_string(),
        })
        .collect()
}

/// Codes per module, in order.
fn codes(files: &[(&str, &str, &str)]) -> Vec<Vec<&'static str>> {
    check_package(&pkg(files))
        .iter()
        .map(|r| r.diagnostics.iter().map(|d| d.code).collect())
        .collect()
}

/// Every code of the package, flattened.
fn all(files: &[(&str, &str, &str)]) -> Vec<&'static str> {
    codes(files).into_iter().flatten().collect()
}

const NONE: [&str; 0] = [];

#[test]
fn casts_through_imported_type_aliases() {
    let library = "
        import std.time as clock
        pub struct Point { x: i64 }
        pub enum Color { Red }
        pub type Position = Point
        pub type Shade = Color
        pub type Elapsed = clock.Duration
        pub type Count = i64
        pub type Fraction = f32
    ";
    for (target, expected) in [
        ("Position", &["E0401"][..]),
        ("Shade", &["E0401"][..]),
        ("Elapsed", &["E0401"][..]),
        ("Count", &NONE[..]),
        ("Fraction", &NONE[..]),
    ] {
        let source = format!("import app.lib\nfn f(n: u8) {{ let cast = n as lib.{target} }}");
        assert_eq!(
            codes(&[("app", "lib", library), ("app", "main", &source)]),
            vec![vec![], expected.to_vec()],
            "{source}"
        );
    }
}

#[test]
fn checked_tuple_lookup_patterns_respect_member_visibility() {
    let library = "pub struct User { pub id: i64, privateId: i64 }";
    for (input, setup, scrutinee) in [
        ("List<(m.User, i64)>", "let r = &xs[0]", "r"),
        ("List<(m.User, i64)>", "", "xs.first()!"),
        ("List<(m.User, i64)>", "", "xs.get(0).unwrap()"),
        ("Map<i64, (m.User, i64)>", "", "xs.get(0)!"),
    ] {
        for (field, expected) in [("id", &NONE[..]), ("privateId", &["E1505"][..])] {
            let main = format!(
                "import app.m
                 fn f(xs: {input}) {{
                     {setup}
                     match {scrutinee} {{ (u, _) => {{ let id: i64 = u.{field} }} }}
                 }}"
            );
            assert_eq!(
                all(&[("app", "m", library), ("app", "main", &main)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn generic_method_arguments_respect_receiver_visibility() {
    let library = "
        pub struct User { age: i64 }
        pub struct Host { id: i64 }
        pub struct Parent { pub h: Host }
        pub struct HiddenField { h: Host }
        pub struct Other { id: i64 }
        pub trait Taker { fn take(self: &Self, u: &mut User) }
        impl Host { pub fn take(self: &mut Self, u: &mut User) {} }
        impl Other { fn take(self: &Self, u: &mut User) {} }
    ";
    for (generics, receiver, body, expected) in [
        ("H: lib.Taker", "h: H", "h.take(u: x)", &["E0401"][..]),
        ("H: lib.Taker", "h: H", "h.take(u: u)", &[][..]),
        (
            "H",
            "p: &mut lib.Parent",
            "(&mut p.h).take(x)",
            &["E0401"][..],
        ),
        (
            "H",
            "p: &mut lib.HiddenField",
            "(&mut p.h).take(x)",
            &["E1505", "E0401"][..],
        ),
        (
            "H",
            "h: &lib.Other",
            "var alias = h\n alias.take(x)",
            &["E1505", "E0401"][..],
        ),
    ] {
        let src = format!(
            "import app.lib\nfn call<{generics}, T>({receiver}, x: T, u: &mut lib.User) {{ {body} }}"
        );
        assert_eq!(
            all(&[("app", "main", &src), ("app", "lib", library)]),
            expected,
            "{src}"
        );
    }
}

const USERS: &str = "pub struct User {
    pub name: String
    pub age: i64 = 0
}
pub fn make(name: String) User = User { name }
pub fn age(u: &User) i64 = u.age
fn secret() i64 = 1
pub(pkg) fn internal() i64 = 2
pub enum Color { Red, Green }
pub error LoadError { Missing }
pub fn load(n: i64) LoadError!i64 = n
impl User {
    pub fn greet(self: &User) {}
    pub fn consume(self: User) {}
    fn hidden(self: &User) {}
}
";

fn with_users(main: &str) -> Vec<&'static str> {
    all(&[("app", "main", main), ("app", "users", USERS)])
}

// ---- imports resolve ----

#[test]
fn import_of_package_module() {
    assert_eq!(
        with_users(
            "import app.users\npub fn main() {\n    let u = users.make(\"a\".toString())\n    let n: i64 = users.age(&u)\n}\n"
        ),
        NONE
    );
}

#[test]
fn import_as_renames() {
    assert_eq!(
        with_users("import app.users as u\nfn f() i64 = u.age(&u.make(\"a\".toString()))\n"),
        NONE
    );
    // The original name is not bound by a renamed import.
    assert_eq!(
        with_users("import app.users as u\nfn f() i64 = users.age(&u.make(\"a\".toString()))\n"),
        ["E0308"]
    );
}

#[test]
fn unknown_module_is_e1504() {
    assert_eq!(with_users("import app.userz\n"), ["E1504"]);
    assert_eq!(with_users("import other.users\n"), ["E1504"]);
    assert_eq!(with_users("import app.users\n"), NONE);
}

#[test]
fn package_import_is_e1504() {
    let files = [
        ("app", "main", "import app.net\n"),
        ("app.net", "http", "pub fn get() i64 = 1\n"),
    ];
    assert_eq!(all(&files), ["E1504"]);
    let files = [
        (
            "app",
            "main",
            "import app.net.http\nfn f() i64 = http.get()\n",
        ),
        ("app.net", "http", "pub fn get() i64 = 1\n"),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn std_imports() {
    assert_eq!(with_users("import std.json\n"), NONE);
    assert_eq!(with_users("import std.jsn\n"), ["E1504"]);
    assert_eq!(with_users("import std\n"), ["E1504"]);
}

#[test]
fn single_file_resolves_only_std() {
    let r = crate::check_source("import app.users\n");
    let c: Vec<_> = r.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(c, ["E1504"]);
    assert!(
        crate::check_source("import std.fs\n")
            .diagnostics
            .is_empty()
    );
}

#[test]
fn import_twice_is_e1507() {
    assert_eq!(
        with_users("import app.users\nimport app.users as u\n"),
        ["E1507"]
    );
    assert_eq!(with_users("import app.users as u\n"), NONE);
}

#[test]
fn self_import_is_e1507() {
    assert_eq!(all(&[("app", "main", "import app.main\n")]), ["E1507"]);
    assert_eq!(all(&[("app", "main", "fn f() {}\n")]), NONE);
}

#[test]
fn import_name_clash_is_e0302() {
    assert_eq!(with_users("import app.users\nfn users() {}\n"), ["E0302"]);
    assert_eq!(with_users("import app.users as u\nfn users() {}\n"), NONE);
}

#[test]
fn module_is_not_a_value() {
    assert_eq!(
        with_users("import app.users\nfn f() {\n    let x = users\n}\n"),
        ["E0308"]
    );
    assert_eq!(
        with_users("import std.json\nfn f() {\n    let x = json\n}\n"),
        ["E0308"]
    );
    // A local of the same name shadows the module.
    assert_eq!(
        with_users("import app.users\nfn f() {\n    let users = 1\n    let x = users\n}\n"),
        NONE
    );
}

// ---- module file names ----

#[test]
fn invalid_module_name_is_e1506() {
    assert_eq!(all(&[("app", "user-store", "fn f() {}\n")]), ["E1506"]);
    assert_eq!(all(&[("app", "match", "fn f() {}\n")]), ["E1506"]);
    assert_eq!(all(&[("app", "userStore", "fn f() {}\n")]), NONE);
}

#[test]
fn case_colliding_modules_are_e1506() {
    assert_eq!(
        all(&[
            ("app", "users", "fn f() {}\n"),
            ("app", "Users", "fn f() {}\n")
        ]),
        ["E1506"]
    );
    // The same name in two packages is fine.
    assert_eq!(
        all(&[
            ("app", "users", "fn f() {}\n"),
            ("app.x", "users", "fn f() {}\n")
        ]),
        NONE
    );
}

// ---- cycles ----

#[test]
fn cycle_within_package_is_allowed() {
    let files = [
        (
            "app",
            "a",
            "import app.b\npub fn fa() i64 = 1\nfn g() i64 = b.fb()\n",
        ),
        ("app", "b", "import app.a\npub fn fb() i64 = a.fa()\n"),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn cycle_between_packages_is_e1501() {
    let files = [
        ("app", "main", "import app.net.http\npub fn v() i64 = 1\n"),
        ("app.net", "http", "import app.main\npub fn get() i64 = 1\n"),
    ];
    assert_eq!(codes(&files), [vec!["E1501"], vec!["E1501"]]);
    let files = [
        (
            "app",
            "main",
            "import app.net.http\npub fn v() i64 = http.get()\n",
        ),
        ("app.net", "http", "pub fn get() i64 = 1\n"),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn longer_package_cycle_is_e1501() {
    let files = [
        ("app", "main", "import app.a.x\n"),
        ("app.a", "x", "import app.b.y\n"),
        ("app.b", "y", "import app.main\n"),
    ];
    assert_eq!(all(&files), ["E1501", "E1501", "E1501"]);
}

// ---- visibility ----

#[test]
fn private_item_is_e1505() {
    assert_eq!(
        with_users("import app.users\nfn f() i64 = users.secret()\n"),
        ["E1505"]
    );
}

#[test]
fn pkg_item_visible_within_package() {
    assert_eq!(
        with_users("import app.users\nfn f() i64 = users.internal()\n"),
        NONE
    );
}

#[test]
fn pkg_item_hidden_from_other_package() {
    let files = [
        ("app", "users", USERS),
        (
            "app.net",
            "http",
            "import app.users\nfn f() i64 = users.internal()\n",
        ),
    ];
    assert_eq!(all(&files), ["E1505"]);
    let files = [
        ("app", "users", USERS),
        (
            "app.net",
            "http",
            "import app.users\nfn f() i64 = users.age(&users.make(\"a\".toString()))\n",
        ),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn private_type_is_e1505() {
    let files = [
        ("app", "main", "import app.m\nfn f(x: m.Hidden) {}\n"),
        (
            "app",
            "m",
            "struct Hidden { a: i64 }\npub struct Shown { pub a: i64 }\n",
        ),
    ];
    assert_eq!(all(&files), ["E1505"]);
    let files = [
        ("app", "main", "import app.m\nfn f(x: m.Shown) i64 = x.a\n"),
        (
            "app",
            "m",
            "struct Hidden { a: i64 }\npub struct Shown { pub a: i64 }\n",
        ),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn unknown_member_is_e0308() {
    assert_eq!(
        with_users("import app.users\nfn f() i64 = users.agee(todo())\n"),
        ["E0308"]
    );
    assert_eq!(
        with_users("import app.users\nfn f(u: users.Usr) {}\n"),
        ["E0308"]
    );
}

#[test]
fn private_field_is_e1505() {
    let files = [
        ("app", "main", "import app.m\nfn f(p: m.P) i64 = p.hidden\n"),
        (
            "app",
            "m",
            "pub struct P {\n    pub shown: i64\n    hidden: i64\n}\n",
        ),
    ];
    assert_eq!(all(&files), ["E1505"]);
    let files = [
        ("app", "main", "import app.m\nfn f(p: m.P) i64 = p.shown\n"),
        (
            "app",
            "m",
            "pub struct P {\n    pub shown: i64\n    hidden: i64\n}\n",
        ),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn borrowed_option_match_requires_visible_copy_field() {
    let main = "import app.payloads
struct Other { pub hidden: i64 }
fn f(value: Option<payloads.Payload>) {
    match &value {
        Some(item) => { let b: bool = item.hidden },
        None => {}
    }
}";
    let start = main.find("item.hidden").unwrap();
    let field = start..start + "item.hidden".len();
    for (payload, other, expected) in [
        ("pub struct Payload { hidden: i64 }", "", None),
        ("pub struct Payload { pub hidden: i64 }", "", Some("i64")),
        (
            "pub struct Payload { pub hidden: i64 }",
            "pub struct Unrelated { hidden: i64 }",
            Some("i64"),
        ),
    ] {
        let sources = pkg(&[
            ("app", "main", main),
            ("app", "payloads", payload),
            ("app", "other", other),
        ]);
        let result = crate::type_at(&sources, 0, start + "item.".len());
        let actual = result
            .found
            .and_then(|(span, ty)| (span == field).then_some(ty));
        assert_eq!(actual.as_deref(), expected);
        let codes: Vec<_> = result.check.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(
            codes,
            if expected.is_some() {
                &["E0401"][..]
            } else {
                &["E1505"][..]
            }
        );
    }
}

#[test]
fn while_let_reference_payload_checks_its_own_member_visibility() {
    let main = "import app.payloads
struct Other { pub age: String }
fn f(opt: Option<&payloads.Payload>) {
    while let Some(opt) = opt {
        let alias = opt
        let n: i64 = alias.age
        break
    }
}";
    for (field, expected) in [("pub age", &NONE[..]), ("age", &["E1505"][..])] {
        let payload = format!("pub struct Payload {{ {field}: i64 }}");
        let other = "pub struct Unrelated { age: String }";
        let sources = pkg(&[
            ("app", "main", main),
            ("app", "payloads", &payload),
            ("app", "other", other),
        ]);
        let result = crate::check_package(&sources);
        let codes: Vec<_> = result[0].diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(codes, expected);
    }
}

#[test]
fn option_payload_string_method_uses_the_field_visibility() {
    let main = "import app.payloads
struct Other { pub name: String }
fn f(value: Option<payloads.Payload>) {
    while let Some(item) = &value {
        let name: String = item.name.clone()
        break
    }
}";
    for (field, expected) in [("pub name", &NONE[..]), ("name", &["E1505"][..])] {
        let payload = format!("pub struct Payload {{ {field}: String }}");
        assert_eq!(
            all(&[("app", "main", main), ("app", "payloads", &payload)]),
            expected
        );
    }
}

#[test]
fn option_payload_field_methods_check_every_members_visibility() {
    let main = "import app.payloads
fn f(value: Option<payloads.Wrap>) {
    while let Some(item) = &value {
        let n: i64 = (item.inner.user).age()
        break
    }
}";
    for (inner, user, method, expected) in [
        ("pub", "pub", "pub", &NONE[..]),
        ("", "pub", "pub", &["E1505"][..]),
        ("pub", "", "pub", &["E1505"][..]),
        ("pub", "pub", "", &["E1505"][..]),
    ] {
        let payload = format!(
            "pub struct Wrap {{ {inner} inner: Inner }}
             pub struct Inner {{ {user} user: User }}
             pub struct User {{ name: String }}
             impl User {{ {method} fn age(self: &User) i64 = 0 }}"
        );
        assert_eq!(
            all(&[("app", "main", main), ("app", "payloads", &payload)]),
            expected,
            "{payload}",
        );
    }
}

#[test]
fn option_reference_payload_resolves_visibility_and_copy_on_its_owner() {
    for if_let in [false, true] {
        let branch = if if_let {
            "if let Some(opt) = opt { let alias = opt\n let n: i64 = alias.age }"
        } else {
            "match opt { Some(opt) => { let alias = opt\n let n: i64 = alias.age }, None => {} }"
        };
        for (params, setup) in [
            ("", "let opt = Some(&user)"),
            ("", "let opt: Option<&payloads.Payload> = Some(&user)"),
            ("opt: Option<&payloads.Payload>", ""),
            ("opt: Option<&mut payloads.Payload>", ""),
        ] {
            let main = format!(
                "import app.payloads
             struct Other {{ pub age: String }}
             fn f({params}) {{
                 let user: payloads.Payload = todo()
                 {setup}
                 {branch}
             }}"
            );
            for (field, expected) in [("pub age", &NONE[..]), ("age", &["E1505"][..])] {
                let payload = format!("pub struct Payload {{ {field}: i64 }}");
                let sources = pkg(&[("app", "main", &main), ("app", "payloads", &payload)]);
                let start = main.find("alias.age").unwrap();
                let result = crate::type_at(&sources, 0, start + "alias.".len());
                let codes: Vec<_> = result.check.diagnostics.iter().map(|d| d.code).collect();
                assert_eq!(codes, expected, "{if_let} {field}");
                if expected.is_empty() {
                    assert_eq!(
                        result.found,
                        Some((start..start + "alias.age".len(), "i64".into()))
                    );
                }
            }
        }
    }
}

#[test]
fn private_field_visible_in_own_module() {
    let files = [(
        "app",
        "m",
        "pub struct P {\n    hidden: i64\n}\nfn f(p: &P) i64 = p.hidden\nfn g() P = P { hidden: 1 }\n",
    )];
    assert_eq!(all(&files), NONE);
}

#[test]
fn literal_with_private_field_is_e1505() {
    let m = "pub struct P {\n    pub shown: i64\n    hidden: i64 = 0\n}\npub fn make() P = P { shown: 1 }\n";
    assert_eq!(
        all(&[
            (
                "app",
                "main",
                "import app.m\nfn f() m.P = m.P { shown: 1 }\n"
            ),
            ("app", "m", m)
        ]),
        ["E1505"]
    );
    assert_eq!(
        all(&[
            ("app", "main", "import app.m\nfn f() m.P = m.make()\n"),
            ("app", "m", m)
        ]),
        NONE
    );
}

#[test]
fn foreign_struct_literal_is_typed() {
    assert_eq!(
        with_users("import app.users\nfn f() users.User = users.User { name: \"a\".toString() }\n"),
        NONE
    );
    assert_eq!(
        with_users("import app.users\nfn f() users.User = users.User { name: 1 }\n"),
        ["E0401"]
    );
    assert_eq!(
        with_users("import app.users\nfn f() users.User = users.User { age: 1 }\n"),
        ["E0404"]
    );
}

#[test]
fn private_method_is_e1505() {
    assert_eq!(
        with_users("import app.users\nfn f(u: users.User) {\n    u.hidden()\n}\n"),
        ["E1505"]
    );
    assert_eq!(
        with_users("import app.users\nfn f(u: users.User) {\n    u.greet()\n}\n"),
        NONE
    );
}

// ---- types across modules ----

#[test]
fn foreign_types_are_distinct_by_module() {
    // Two modules each declare `User`; they are different types.
    let files = [
        (
            "app",
            "main",
            "import app.users\nstruct User { name: String }\nfn f(u: users.User) User = u\n",
        ),
        ("app", "users", USERS),
    ];
    assert_eq!(all(&files), ["E0401"]);
    let files = [
        (
            "app",
            "main",
            "import app.users\nstruct User { name: String }\nfn f(u: users.User) users.User = u\n",
        ),
        ("app", "users", USERS),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn distinct_alias_respects_visibility_in_its_declaration() {
    let files = [
        ("app", "ids", "distinct Id = u64\n"),
        (
            "app",
            "aliases",
            "import app.ids\ntype Alias = ids.Id\nfn make() Alias = 7 as Alias\n",
        ),
    ];
    assert_eq!(codes(&files), [vec![], vec!["E1505"]]);
}

#[test]
fn same_type_through_another_module() {
    // `make` returns `users.User` as `users` writes it (`User`).
    let files = [
        (
            "app",
            "main",
            "import app.users as u\nfn f() u.User = u.make(\"a\".toString())\n",
        ),
        ("app", "users", USERS),
    ];
    assert_eq!(all(&files), NONE);
    let files = [
        (
            "app",
            "main",
            "import app.users as u\nfn f() i64 = u.make(\"a\".toString())\n",
        ),
        ("app", "users", USERS),
    ];
    assert_eq!(all(&files), ["E0401"]);
}

#[test]
fn foreign_call_arguments_are_checked() {
    let ret = "users.LoadError!i64";
    assert_eq!(
        with_users(&format!(
            "import app.users\nfn f() {ret} = users.load(true)\n"
        )),
        ["E0401"]
    );
    assert_eq!(
        with_users(&format!("import app.users\nfn f() {ret} = users.load()\n")),
        ["E0309"]
    );
    assert_eq!(
        with_users(&format!(
            "import app.users\nfn f() {ret} = users.load(m: 1)\n"
        )),
        ["E0308"]
    );
    assert_eq!(
        with_users(&format!(
            "import app.users\nfn f() {ret} = users.load(n: 1)\n"
        )),
        NONE
    );
    // The error set is `users.LoadError`; a bare `LoadError` is unknown here.
    assert_eq!(
        with_users("import app.users\nfn f() LoadError!i64 = users.load(1)\n"),
        ["E0308"]
    );
}

#[test]
fn foreign_enum_match() {
    let ok = "import app.users\nfn f(c: users.Color) i64 = match c {\n    users.Color.Red => 1,\n    users.Color.Green => 2,\n}\n";
    assert_eq!(with_users(ok), NONE);
    let missing =
        "import app.users\nfn f(c: users.Color) i64 = match c {\n    users.Color.Red => 1,\n}\n";
    assert_eq!(with_users(missing), ["E0501"]);
}

#[test]
fn foreign_cases_are_not_in_scope_bare() {
    assert_eq!(
        with_users("import app.users\nfn f() {\n    let c = Red\n}\n"),
        ["E0308"]
    );
}

#[test]
fn private_enum_in_pattern_is_e1505() {
    let files = [
        (
            "app",
            "main",
            "import app.m\nfn f(x: i64) i64 = match x {\n    m.E.A => 1,\n    _ => 2,\n}\n",
        ),
        ("app", "m", "enum E { A }\n"),
    ];
    assert!(all(&files).contains(&"E1505"));
}

// ---- moves and borrows across modules ----

#[test]
fn foreign_method_moves_receiver() {
    let src = "import app.users\nfn f(u: users.User) {\n    u.consume()\n    u.greet()\n}\n";
    assert_eq!(with_users(src), ["E0701"]);
    let src = "import app.users\nfn f(u: users.User) {\n    u.greet()\n    u.consume()\n}\n";
    assert_eq!(with_users(src), NONE);
}

#[test]
fn foreign_fn_argument_moves() {
    let m = "pub struct B { pub s: String }\npub fn take(b: B) {}\npub fn look(b: &B) {}\n";
    let src = "import app.m\nfn f(b: m.B) {\n    m.take(b)\n    m.look(&b)\n}\n";
    assert_eq!(all(&[("app", "main", src), ("app", "m", m)]), ["E0701"]);
    let src = "import app.m\nfn f(b: m.B) {\n    m.look(&b)\n    m.take(b)\n}\n";
    assert_eq!(all(&[("app", "main", src), ("app", "m", m)]), NONE);
}

#[test]
fn foreign_fn_returning_borrow_holds_argument() {
    let m = "pub struct B { pub s: String }\npub fn first(b: &B) &str = b.s\n";
    let src =
        "import app.m\nfn f(b: m.B) {\n    let r = m.first(&b)\n    let c = b\n    let n = r\n}\n";
    assert!(all(&[("app", "main", src), ("app", "m", m)]).contains(&"E0709"));
    let src =
        "import app.m\nfn f(b: m.B) {\n    let r = m.first(&b)\n    let n = r\n    let c = b\n}\n";
    assert_eq!(all(&[("app", "main", src), ("app", "m", m)]), NONE);
}

#[test]
fn errors_stay_in_their_module() {
    // An error in `m` is reported once, in `m`, not in its importers.
    let files = [
        ("app", "main", "import app.m\nfn f() i64 = m.g()\n"),
        ("app", "m", "pub fn g() i64 = true\n"),
    ];
    assert_eq!(codes(&files), [vec![], vec!["E0401"]]);
}

#[test]
fn foreign_generic_enum() {
    let m = "pub enum Pair<A, B> { Both(a: A, b: B), Neither }\npub fn none() Pair<i64, bool> = Neither\n";
    let ok = "import app.m\nfn f() m.Pair<i64, bool> = m.none()\n";
    assert_eq!(all(&[("app", "main", ok), ("app", "m", m)]), NONE);
    let bad = "import app.m\nfn f() m.Pair<bool, bool> = m.none()\n";
    assert_eq!(all(&[("app", "main", bad), ("app", "m", m)]), ["E0401"]);
    let arity = "import app.m\nfn f(p: m.Pair<i64>) {}\n";
    assert_eq!(all(&[("app", "main", arity), ("app", "m", m)]), ["E0309"]);
}

#[test]
fn foreign_generic_struct_annotation() {
    let util = "pub struct Box<T> { pub value: T }\nstruct Hidden<T> { value: T }\n";
    let check = |main| all(&[("app", "main", main), ("app", "util", util)]);
    assert_eq!(
        check("import app.util\nfn get(b: util.Box<Fs>) Fs = b.value\n"),
        NONE
    );
    assert_eq!(
        check("import app.util as u\nfn get(b: u.Box<Fs>) bool = b.value\n"),
        ["E0401"]
    );
    assert_eq!(
        check("import app.util\nfn get(b: util.Box<Fs>) util.Box<Env> = b\n"),
        ["E0401"]
    );
    assert_eq!(
        check(
            "import app.util\nimport std.fs as disk\nfn get(b: util.Box<disk.Fs>) Fs = b.value.readOnly()\n"
        ),
        NONE
    );
    assert_eq!(
        check("import app.util\nfn get(b: util.Box<Fs>) Env = b.value.readOnly()\n"),
        ["E0401"]
    );
    assert_eq!(
        check("import app.util\nfn get(b: util.Hidden<Fs>) {}\n"),
        ["E1505"]
    );
}

#[test]
fn foreign_generic_struct_fields_use_declaration_scope() {
    let util = "pub struct Metadata { pub count: i64 }\npub struct Box<T> {
    pub value: T
    pub metadata: Metadata
    private: T
}\n";
    let check = |main| all(&[("app", "main", main), ("app", "util", util)]);
    assert_eq!(
        check("import app.util\nfn get(b: util.Box<Fs>) util.Metadata = b.metadata\n"),
        NONE
    );
    assert_eq!(
        check("import app.util\nfn get(b: util.Box<Fs>) bool = b.metadata\n"),
        ["E0401"]
    );
    assert_eq!(
        check("import app.util\nfn get(b: util.Box<Fs>) {\n    let v = b.private\n}\n"),
        ["E1505"]
    );
}

#[test]
fn types_through_a_third_module() {
    // `b.wrap` returns an `a.Inner` as `b` names it; `main` names it `a.Inner`.
    let a = "pub struct Inner { pub n: i64 }\n";
    let b = "import app.a\npub struct Outer { pub inner: a.Inner }\npub fn get(o: Outer) a.Inner = o.inner\n";
    let ok = "import app.a\nimport app.b\nfn f(o: b.Outer) a.Inner = b.get(o)\nfn g(o: b.Outer) i64 = o.inner.n\n";
    assert_eq!(
        all(&[("app", "main", ok), ("app", "a", a), ("app", "b", b)]),
        NONE
    );
    let bad = "import app.b\nfn f(o: b.Outer) b.Outer = b.get(o)\n";
    assert_eq!(
        all(&[("app", "main", bad), ("app", "a", a), ("app", "b", b)]),
        ["E0401"]
    );
}

// ---- visibility through borrows and unknown receiver types ----

const PM: &str = "pub struct P {\n    pub x: i64\n    y: i64\n}\nimpl P {\n    fn private(self: &P) {}\n    pub fn open(self: &P) {}\n}\npub fn mk() P = P { x: 1, y: 2 }\n";

fn with_p(main: &str) -> Vec<&'static str> {
    all(&[("app", "main", main), ("app", "m", PM)])
}

#[test]
fn hidden_field_through_borrow_is_e1505() {
    assert_eq!(with_p("import app.m\nfn f(p: &m.P) i64 = p.y\n"), ["E1505"]);
    assert_eq!(
        with_p("import app.m\nfn f(p: &mut m.P) i64 = p.y\n"),
        ["E1505"]
    );
    assert_eq!(with_p("import app.m\nfn f(p: &m.P) i64 = p.x\n"), NONE);
}

#[test]
fn hidden_method_through_borrow_is_e1505() {
    assert_eq!(
        with_p("import app.m\nfn f(p: &m.P) {\n    p.private()\n}\n"),
        ["E1505"]
    );
    assert_eq!(
        with_p("import app.m\nfn f(p: &mut m.P) {\n    p.private()\n}\n"),
        ["E1505"]
    );
    assert_eq!(
        with_p("import app.m\nfn f(p: &m.P) {\n    p.open()\n}\n"),
        NONE
    );
}

#[test]
fn hidden_field_through_local_borrow_is_e1505() {
    assert_eq!(
        with_p("import app.m\nfn f() i64 {\n    let p = m.mk()\n    let r = &p\n    r.y\n}\n"),
        ["E1505"]
    );
    assert_eq!(
        with_p("import app.m\nfn f() i64 {\n    let p = m.mk()\n    let r = &p\n    r.x\n}\n"),
        NONE
    );
}

#[test]
fn hidden_field_of_loop_element_is_e1505() {
    assert_eq!(
        with_p("import app.m\nfn f() {\n    for p in [m.mk()] {\n        let v = p.y\n    }\n}\n"),
        ["E1505"]
    );
    assert_eq!(
        with_p("import app.m\nfn f() {\n    for p in [m.mk()] {\n        let v = p.x\n    }\n}\n"),
        NONE
    );
}

#[test]
fn own_struct_with_same_field_does_not_unlock_it() {
    // With the type unknown, a hidden candidate is enough: declaring a
    // struct with a visible `y` must not unlock `m.P`'s private `y`.
    let main = "import app.m\nstruct Dummy { y: i64 }\nfn f() {\n    for p in [m.mk()] {\n        let v = p.y\n    }\n}\n";
    assert_eq!(with_p(main), ["E1505"]);
    // Annotated, the binding's type decides.
    let main = "import app.m\nstruct Dummy { y: i64 }\nfn f(d: Dummy) i64 = d.y\n";
    assert_eq!(with_p(main), NONE);
}

#[test]
fn own_struct_with_same_method_does_not_unlock_it() {
    let main = "import app.m\nstruct Dummy { a: i64 }\nimpl Dummy {\n    fn private(self: &Dummy) {}\n}\nfn f() {\n    for p in [m.mk()] {\n        p.private()\n    }\n}\n";
    assert_eq!(with_p(main), ["E1505"]);
    let main = "import app.m\nstruct Dummy { a: i64 }\nimpl Dummy {\n    fn private(self: &Dummy) {}\n}\nfn f(d: Dummy) {\n    d.private()\n}\n";
    assert_eq!(with_p(main), NONE);
}

#[test]
fn copy_fact_comes_from_the_known_struct() {
    // `r` borrows `p`, a `m.P`: `x` is its `i64`, read twice as two copies,
    // even though another struct has a `String` field `x`.
    let main = "import app.m\nstruct S { x: String }\nfn f() {\n    let p = m.mk()\n    let r = &p\n    let a = r.x\n    let b = r.x\n}\n";
    assert_eq!(with_p(main), NONE);
}

#[test]
fn shared_struct_copy_fields_use_the_resolved_type() {
    for (param, receiver) in [("p: &m.P", "(p)"), ("p: m.P", "(&p)")] {
        for (ret, field, expected) in [
            ("i64", "x", NONE.as_slice()),
            ("bool", "x", &["E0401"]),
            ("i64", "y", &["E1505"]),
        ] {
            let main = format!("import app.m\nfn f({param}) {ret} = {receiver}.{field}\n");
            assert_eq!(with_p(&main), expected, "{main}");
        }
    }
    // The same return type is a mismatch on the immutable parameter above.
    let rebindable = "import app.m\nfn f(var p: &m.P) bool = (p).x\n";
    assert_eq!(with_p(rebindable), NONE);
}

#[test]
fn self_field_reads_resolve_the_inherent_struct_owner() {
    let foreign = "pub struct P { x: String }\n";
    for receiver in ["self: P", "self: Self", "self: &P", "self: &Self", "self"] {
        for (ret, expected) in [("i64", NONE.as_slice()), ("bool", &["E0401"][..])] {
            let main = format!(
                "import app.m\nstruct P {{ x: i64 }}\nimpl P {{ fn read({receiver}) {ret} = (self).x }}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", foreign)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn self_field_resolution_preserves_privacy_and_fallback() {
    let foreign = "pub struct P { x: i64 }\n";
    let local = "struct P { other: i64 }\nimpl P { fn read(self: &Self) bool = self.x == 0 }\n";
    assert_eq!(
        all(&[("app", "main", local), ("app", "m", foreign)]),
        ["E0308"]
    );
    // An ordinary binding keeps its own identity inside the method.
    let shadowed = "import app.m\nstruct P { x: i64 }\nimpl P {\n fn read(self: &Self, p: P) i64 {\n {\n let p: m.P = todo()\n p.x\n }\n }\n}\n";
    assert_eq!(
        all(&[("app", "main", shadowed), ("app", "m", foreign)]),
        ["E1505"]
    );
    let unresolved = "struct P<T> { x: T }\nimpl<T> P<T> { fn read(self: &Self) i64 = self.x }\n";
    assert_eq!(
        all(&[("app", "main", unresolved), ("app", "m", foreign)]),
        ["E1505"]
    );
}

#[test]
fn self_field_reads_keep_owned_and_borrowed_field_move_rules() {
    let foreign = "pub struct Q { x: i64 }\n";
    for (receiver, ret, expected) in [
        ("self", "String", NONE.as_slice()),
        ("self", "i64", &["E0401"][..]),
        ("self: Self", "String", NONE.as_slice()),
        ("self: &Self", "String", &["E0702"][..]),
    ] {
        let main = format!(
            "import app.m\nstruct P {{ x: String }}\nimpl P {{ fn read({receiver}) {ret} = self.x }}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", foreign)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn shared_struct_alias_copy_fields_use_the_resolved_type() {
    for (param, binding) in [("p: &m.P", "let r = p"), ("p: m.P", "let r = &p")] {
        for (ret, field, expected) in [
            ("i64", "x", NONE.as_slice()),
            ("bool", "x", &["E0401"]),
            ("i64", "y", &["E1505"]),
        ] {
            let main = format!(
                "import app.m\nfn f({param}) {ret} {{\n {binding}\n let alias = (r)\n alias.{field}\n}}\n"
            );
            assert_eq!(with_p(&main), expected, "{main}");
        }
    }
    let rebindable =
        "import app.m\nfn f(p: &m.P) bool {\n var r = p\n let alias = r\n alias.x\n}\n";
    assert_eq!(with_p(rebindable), NONE);
    let unresolved = "fn f<T>(p: &T) bool {\n let alias = p\n alias.y == 0\n}\n";
    assert_eq!(with_p(unresolved), ["E1505"]);
}

#[test]
fn shared_struct_alias_method_results_use_the_declared_type() {
    let model = "pub struct P { n: i64 }\npub struct String { pub value: bool, hidden: bool }\nimpl P {\n pub fn clone(self: &Self) String = String { value: true, hidden: false }\n pub fn view(self: &Self) &Self = self\n fn secret(self: &Self) bool = true\n}\n";
    for (receiver, binding) in [
        ("p: &model.P", "let r = p"),
        ("p: model.P", "let r = &p"),
        ("p: model.P", "let r = p.view()"),
    ] {
        for (ret, expr, expected) in [
            ("bool", "result.value", NONE.as_slice()),
            ("i64", "result.value", &["E0401"]),
            ("bool", "result.hidden", &["E1505"]),
            ("bool", "alias.secret()", &["E1505"]),
        ] {
            let main = format!(
                "import app.model\nfn f({receiver}) {ret} {{\n {binding}\n let alias = ((r))\n let result = (alias).clone()\n {expr}\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "model", model)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn method_result_member_chains_preserve_visibility_and_copy_types() {
    let model = "pub struct P { pub child: Child, hidden: Child }\npub struct Child { n: i64 }\nimpl P { pub fn view(self: &Self) &Self = self }\nimpl Child { pub fn len(self: &Self) bool = true }\n";
    for (body, ret, expected) in [
        (
            "let n = p.view().child.len()\n let copy = n\n n",
            "bool",
            NONE.as_slice(),
        ),
        ("p.view().child.len()", "i64", &["E0401"]),
        ("p.view().hidden.len()", "bool", &["E1505"]),
    ] {
        let main = format!("import app.model\nfn f(p: &model.P) {ret} {{\n {body}\n}}\n");
        assert_eq!(
            all(&[("app", "main", &main), ("app", "model", model)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn method_result_fallback_distinguishes_generic_and_unresolved_receivers() {
    let generic = "fn f<T>(x: T) {\n let n = x.count()\n n.qty\n}\n";
    assert_eq!(with_priv(generic), ["E1505"]);
    let unresolved = "fn f() {\n let n = todo().count()\n n.qty\n}\n";
    assert_eq!(with_priv(unresolved), NONE);
}

#[test]
fn method_result_enum_receivers_use_their_own_method_visibility() {
    let model = "pub struct P { n: i64 }\npub enum Status { Ready }\nimpl P { pub fn status(self: &Self) Status = Ready }\nimpl Status {\n pub fn show(self: &Self) bool = true\n fn secret(self: &Self) bool = false\n}\n";
    let other = "pub struct Other { n: i64 }\nimpl Other { fn show(self: &Self) bool = true }\n";
    for (method, expected) in [("show", NONE.as_slice()), ("secret", &["E1505"])] {
        let main = format!(
            "import app.model\nfn f(p: &model.P) bool {{\n let value = p.status()\n let alias = value\n alias.{method}()\n}}\n"
        );
        assert_eq!(
            all(&[
                ("app", "main", &main),
                ("app", "model", model),
                ("app", "other", other),
            ]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn copy_fact_of_unknown_receiver_needs_agreement() {
    // Truly unknown receiver: the candidates are the package's structs
    // only. With one candidate (`m.P.x: i64`) the read copies.
    let main = "import app.m\nfn f() {\n    for p in todo() {\n        let a = p.x\n        let b = p.x\n    }\n}\n";
    assert_eq!(with_p(main), NONE);
    // Candidates disagree (`i64` and `String`): nothing is assumed.
    let main = "import app.m\nstruct S { x: String }\nfn f(r: &S) {}\nfn g() {\n    for p in todo() {\n        let r = &p\n        let a = r.x\n    }\n}\n";
    assert_eq!(with_p(main), ["E0702"]);
}

// ---- E1508 ----

#[test]
fn private_type_in_pub_signature_is_e1508() {
    let m = "struct Hidden { a: i64 }\npub fn f() Hidden = Hidden { a: 1 }\n";
    assert_eq!(all(&[("app", "m", m)]), ["E1508"]);
    let m = "pub struct Shown { a: i64 }\npub fn f(s: &Shown) {}\n";
    assert_eq!(all(&[("app", "m", m)]), NONE);
    let m = "struct Hidden { a: i64 }\nfn f() Hidden = Hidden { a: 1 }\n";
    assert_eq!(all(&[("app", "m", m)]), NONE);
}

#[test]
fn private_type_in_pub_field_or_case_is_e1508() {
    assert_eq!(
        all(&[(
            "app",
            "m",
            "struct H { a: i64 }\npub struct S { pub h: H }\n"
        )]),
        ["E1508"]
    );
    // A private field may hold a private type.
    assert_eq!(
        all(&[("app", "m", "struct H { a: i64 }\npub struct S { h: H }\n")]),
        NONE
    );
    assert_eq!(
        all(&[("app", "m", "struct H { a: i64 }\npub enum E { A(h: H) }\n")]),
        ["E1508"]
    );
}

#[test]
fn pkg_type_in_pub_signature_is_e1508() {
    let m = "pub(pkg) struct T { a: i64 }\npub fn f(t: Option<T>) {}\n";
    assert_eq!(all(&[("app", "m", m)]), ["E1508"]);
    let m = "pub(pkg) struct T { a: i64 }\npub(pkg) fn f(t: Option<T>) {}\n";
    assert_eq!(all(&[("app", "m", m)]), NONE);
    // A `pub(pkg)` type of another module in a `pub` signature.
    let files = [
        ("app", "main", "import app.m\npub fn g(t: m.T) {}\n"),
        ("app", "m", "pub(pkg) struct T { a: i64 }\n"),
    ];
    assert_eq!(all(&files), ["E1508"]);
}

#[test]
fn invalid_directory_name_is_e1506() {
    assert_eq!(all(&[("app.my-net", "http", "fn f() {}\n")]), ["E1506"]);
    assert_eq!(all(&[("app.net", "http", "fn f() {}\n")]), NONE);
}

// ---- known receivers skip the by-name fallback ----

const LEN: &str = "pub struct P {\n    len: i64\n}\nimpl P {\n    fn count(self: &P) i64 = 1\n}\n";

#[test]
fn std_element_method_is_not_flagged() {
    // `app.a.P` has a private `len`; a `String` element's `len()` is std.
    let main = "import app.a\nfn f(xs: List<String>) {\n    for s in xs {\n        let n = s.len()\n    }\n}\n";
    assert_eq!(all(&[("app", "main", main), ("app", "a", LEN)]), NONE);
    let main =
        "import app.a\nfn f(xs: []String) {\n    for s in xs {\n        let n = s.len\n    }\n}\n";
    assert_eq!(all(&[("app", "main", main), ("app", "a", LEN)]), NONE);
    let main = "import app.a\nfn f() {\n    for i in 0..3 {\n        let n = i.len\n    }\n}\n";
    assert_eq!(all(&[("app", "main", main), ("app", "a", LEN)]), NONE);
}

#[test]
fn borrow_of_std_local_is_not_flagged() {
    let main = "import app.a\nfn f() {\n    let s: String = \"a\".toString()\n    let r = &s\n    let n = r.len()\n}\n";
    assert_eq!(all(&[("app", "main", main), ("app", "a", LEN)]), NONE);
}

#[test]
fn element_of_known_struct_list_is_checked_on_it() {
    let main =
        "import app.m\nfn f(xs: List<m.P>) {\n    for p in xs {\n        let v = p.y\n    }\n}\n";
    assert_eq!(with_p(main), ["E1505"]);
    let main =
        "import app.m\nfn f(xs: List<m.P>) {\n    for p in xs {\n        let v = p.x\n    }\n}\n";
    assert_eq!(with_p(main), NONE);
}

#[test]
fn dummy_struct_does_not_unlock_known_receiver() {
    // The Security bypass: a same-named visible field elsewhere.
    let main = "import app.m\nstruct Dummy { y: i64 }\nfn f(p: &m.P) i64 = p.y\n";
    assert_eq!(with_p(main), ["E1505"]);
    let main = "import app.m\nstruct Dummy { y: i64 }\nfn f() i64 {\n    let p = m.mk()\n    let r = &p\n    r.y\n}\n";
    assert_eq!(with_p(main), ["E1505"]);
}

#[test]
fn all_hiding_candidates_are_named() {
    let a = "pub struct A {\n    k: i64\n}\n";
    let b = "pub struct B {\n    k: i64\n}\n";
    let main = "import app.a\nimport app.b\nfn f(xs: List<i64>) {\n    for p in todo() {\n        let v = p.k\n    }\n}\n";
    let r = crate::check_package(&pkg(&[
        ("app", "main", main),
        ("app", "a", a),
        ("app", "b", b),
    ]));
    let d = &r[0].diagnostics;
    assert_eq!(
        d.len(),
        1,
        "{:?}",
        d.iter().map(|x| &x.message).collect::<Vec<_>>()
    );
    assert!(d[0].message.contains("`app.a.A`") && d[0].message.contains("`app.b.B`"));
}

#[test]
fn generic_params_are_not_leaks() {
    let m = "struct P { a: i64 }\npub fn id<P>(v: P) P = v\n";
    assert_eq!(all(&[("app", "m", m)]), NONE);
    let m = "struct P { a: i64 }\npub fn id(v: P) P = v\n";
    assert_eq!(all(&[("app", "m", m)]), ["E1508", "E1508"]);
}

// ---- receivers typed through lambdas, method results and fields ----

/// Another module with private members named like common ones.
const PRIV: &str = "pub struct H {\n    price: f64\n    qty: i64\n    len: i64\n    name: String\n    names: List<String>\n}\n";

fn with_priv(main: &str) -> Vec<&'static str> {
    all(&[("app", "main", main), ("app", "h", PRIV)])
}

#[test]
fn lambda_param_takes_element_type() {
    let main = "struct Item {\n    price: f64\n    qty: i64\n}\nfn total(items: List<Item>) f64 = items.iter().map(i => i.price * (i.qty as f64)).sum()\n";
    assert_eq!(with_priv(main), NONE);
    let main = "struct Item { price: f64 }\nfn f(items: List<Item>) bool = items.iter().any(i => i.price > 1.0)\n";
    assert_eq!(with_priv(main), NONE);
    // Without a typed iterable, the strict fallback still refuses.
    let main = "fn f() f64 = todo().map(i => i.price).sum()\n";
    assert_eq!(with_priv(main), ["E1505"]);
}

#[test]
fn for_over_method_result_takes_element_type() {
    let main = "struct Item { price: f64 }\nfn f(xs: List<Item>) {\n    for i in xs.iter() {\n        let p = i.price\n    }\n}\n";
    assert_eq!(with_priv(main), NONE);
    let main = "fn f(text: &str) {\n    for line in text.lines() {\n        let n = line.len()\n    }\n    for w in text.split(\",\") {\n        let n = w.len()\n    }\n    for c in text.chars() {\n        let n = c.len\n    }\n}\n";
    assert_eq!(with_priv(main), NONE);
}

#[test]
fn nested_for_takes_inner_element_type() {
    let main = "struct Item { price: f64 }\nfn f(grid: List<List<Item>>) {\n    for row in grid {\n        for i in row {\n            let p = i.price\n        }\n    }\n}\n";
    assert_eq!(with_priv(main), NONE);
}

#[test]
fn shared_list_iteration_checks_the_resolved_element_type() {
    for (param, setup, iterable) in [
        ("xs: &List<i64>", "", "xs"),
        ("xs: &List<i64>", "let alias = xs", "(alias)"),
        ("xs: List<i64>", "", "(&xs)"),
    ] {
        for (ty, expected) in [("i64", NONE.as_slice()), ("bool", &["E0401"])] {
            let src = format!(
                "fn f({param}) {{\n {setup}\n for n in {iterable} {{\n let copy: {ty} = n\n }}\n}}\n"
            );
            assert_eq!(with_p(&src), expected, "{src}");
        }
    }
}

#[test]
fn shared_nested_list_iteration_keeps_field_visibility() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"])] {
        let src = format!(
            "import app.m\nfn f(input: List<List<m.{ty}>>) {{\n let r = &input\n let alias = r\n for row in alias {{\n for p in row {{\n let n = p.n\n }}\n }}\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &src), ("app", "m", defs)]),
            expected,
            "{ty}"
        );
    }
    let src = "fn f() {\n let xs = []\n for p in &xs {\n let n = p.y\n }\n}\n";
    assert_eq!(with_p(src), ["E1505"]);
}

#[test]
fn unresolved_iterables_keep_written_element_visibility() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for collection in ["Set", "Iter"] {
        for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"])] {
            let src = format!(
                "import app.m\nfn f(xs: {collection}<m.{ty}>) {{\n for p in xs {{\n let n = p.n\n }}\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &src), ("app", "m", defs)]),
                expected,
                "{src}"
            );
        }
    }
}

#[test]
fn field_of_known_struct_takes_its_written_type() {
    let main = "struct W {\n    name: String\n    names: List<String>\n}\nfn f(w: &W) {\n    let a = w.name.len()\n    let r = &w.names\n    let n = r.len()\n    for s in &w.names {\n        let k = s.len()\n    }\n}\n";
    assert_eq!(with_priv(main), NONE);
}

#[test]
fn std_method_result_types_local() {
    let main = "fn f(text: String) {\n    let s = \"a\".toString()\n    let n = s.len()\n    let c = text.clone()\n    let k = c.len()\n}\n";
    assert_eq!(with_priv(main), NONE);
    // The by-name fallback still applies to a truly unknown local.
    let main = "fn f() {\n    let s = todo()\n    let n = s.len\n}\n";
    assert_eq!(with_priv(main), ["E1505"]);
}

// ---- std-named methods never type a receiver as std by name alone ----

#[test]
fn inherent_method_result_uses_declaring_scope_and_visibility() {
    let model = "pub struct P { n: i64 }\npub struct Result { pub value: i64, hidden: i64 }\nimpl P {\n pub fn read(self: &Self) Result = Result { value: 1, hidden: 2 }\n pub fn wrap(self: Self) Option<Self> = Some(self)\n pub fn len(self: &Self) bool = true\n fn secret(self: &Self) bool = true\n}\n";
    for (receiver, expression, ret, expected) in [
        ("p: model.P", "p.read().value", "i64", NONE.as_slice()),
        ("p: &model.P", "((p)).read().value", "bool", &["E0401"][..]),
        ("p: model.P", "((&p)).read().hidden", "i64", &["E1505"][..]),
        ("p: model.P", "((&p)).secret()", "i64", &["E1505"][..]),
        ("p: model.P", "p.wrap()!", "model.P", NONE.as_slice()),
        ("p: model.P", "p.wrap()!", "bool", &["E0401"][..]),
        ("p: model.P", "p.len()", "i64", &["E0401"][..]),
    ] {
        let main = format!(
            "import app.model\nstruct Result {{ value: bool }}\nfn f({receiver}) {ret} = {expression}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "model", model)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn inherent_method_result_uses_a_shadowing_list() {
    let model = "pub struct P { n: i64 }\npub enum List<T> { Item(value: T) }\nimpl P { pub fn items(self: &Self) List<i64> = Item(1) }\n";
    let main = "import app.model\nfn f(p: model.P) bool = p.items()\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "model", model)]),
        ["E0401"]
    );
}

#[test]
fn inherent_method_result_preserves_receiver_ownership() {
    let setup = "struct P { n: i64 }\nimpl P { fn size(self: &Self) i64 = self.n }\n";
    let main = format!("{setup}fn f(p: P) P {{\n let size = p.size()\n p\n}}\n");
    assert_eq!(all(&[("app", "main", &main)]), NONE);
    let owned = main.replace("self: &Self", "self");
    assert_eq!(all(&[("app", "main", &owned)]), ["E0701"]);
    let copy =
        format!("{setup}fn f(p: P) i64 {{\n let size = p.size()\n let first = size\n size\n}}\n");
    assert_eq!(all(&[("app", "main", &copy)]), NONE);
}

#[test]
fn inherent_method_result_is_the_written_one() {
    for (method, receiver, call, expected) in [
        (
            "fn read<T>(self: &Self) bool = true",
            "P",
            "p.read()",
            &["E0401"][..],
        ),
        (
            "fn read(self: &Self, flag: bool) bool = flag",
            "P",
            "p.read(true)",
            &["E0401"][..],
        ),
        (
            "fn read(self: &Self) = true",
            "P",
            "p.read()",
            NONE.as_slice(),
        ),
        ("fn read() bool = true", "P", "p.read()", &["E0401"][..]),
        (
            "fn read(self: i64) bool = true",
            "P",
            "p.read()",
            &["E0401"][..],
        ),
        (
            "fn read(self: &Self) []i64 = [1]",
            "P",
            "p.read()",
            &["E0401"][..],
        ),
        (
            "fn read(self: &Self) bool = true",
            "P",
            "p.read(flag: true)",
            &["E0401"][..],
        ),
        (
            "fn read(self: &Self) bool = true",
            "P",
            "p.read(...[])",
            NONE.as_slice(),
        ),
        (
            "fn read(self: &mut Self) bool = true",
            "&mut P",
            "p.read()",
            &["E0401"][..],
        ),
    ] {
        let param = if receiver == "var" {
            "var p: P".into()
        } else {
            format!("p: {receiver}")
        };
        let main =
            format!("struct P {{ n: i64 }}\nimpl P {{ {method} }}\nfn f({param}) i64 = {call}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    // The receiver is borrowed, so only the ownership error is reported.
    let main = "struct P { n: i64 }
        impl P { fn read(self: Self) bool = true }
        fn f(p: &P) bool = (p).read()";
    assert_eq!(all(&[("app", "main", main)]), ["E0702"]);
}

#[test]
fn explicit_user_clone_uses_its_written_result() {
    let methods = "struct P { n: i64 }\nimpl P { fn clone(self: &P) bool = true }\n";
    for receiver in ["P", "&P"] {
        for (ret, expected) in [("bool", NONE.as_slice()), ("P", &["E0401"][..])] {
            let main = format!("{methods}fn f(p: {receiver}) {ret} = (p).clone()\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }

    let public = "pub struct P { n: i64 }\npub struct R { pub n: i64 }\nimpl P { pub fn clone(self: &Self) R = R { n: 1 } }\n";
    for (body, ret, expected) in [
        ("let copy = p.clone()\n copy.n", "i64", NONE.as_slice()),
        ("p.clone()", "m.P", &["E0401"][..]),
    ] {
        let main = format!("import app.m\nfn f(p: &m.P) {ret} {{\n {body}\n}}\n");
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", public)]),
            expected
        );
    }
    let private = "pub struct P { n: i64 }\nimpl P { fn clone(self: &P) bool = true }\n";
    let main = "import app.m\nfn f(p: m.P) i64 = p.clone()\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "m", private)]),
        ["E1505"]
    );
}

#[test]
fn explicit_user_clone_resolves_written_self_as_its_owner() {
    let model =
        "pub struct P { pub n: i64 }\nimpl P { pub fn clone(self: &Self) Self = P { n: 1 } }\n";
    for (prefix, owner) in [(model, "P"), ("import app.model\n", "model.P")] {
        for (ret, expected) in [(owner, NONE.as_slice()), ("bool", &["E0401"][..])] {
            let main = format!("{prefix}fn f(p: {owner}) {ret} = p.clone()\n");
            assert_eq!(
                all(&[("app", "main", &main), ("app", "model", model)]),
                expected,
                "{main}"
            );
        }
    }
    let nested =
        "struct P { n: i64 }\nimpl P { fn clone(self: &Self) Option<Self> = Some(P { n: 1 }) }\n";
    for (ret, expected) in [("P", NONE.as_slice()), ("bool", &["E0401"][..])] {
        let main = format!("{nested}fn f(p: &P) {ret} = p.clone()!\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn explicit_user_clone_checks_written_self_in_its_body() {
    for (body, expected) in [
        ("P { n: 1 }", NONE.as_slice()),
        ("Q { n: 1 }", &["E0401"][..]),
        ("true", &["E0401"][..]),
        ("{\n let copy: Self = P { n: 1 }\n copy\n}", NONE.as_slice()),
        ("{\n let copy: Self = Q { n: 1 }\n copy\n}", &["E0401"][..]),
    ] {
        let model = format!(
            "pub struct P {{ n: i64 }}\nstruct Q {{ n: i64 }}\nimpl P {{ pub fn clone(self: &Self) Self = {body} }}\n"
        );
        let main = "import app.model\nfn f(p: &model.P) model.P = p.clone()\n";
        assert_eq!(
            all(&[("app", "main", main), ("app", "model", &model)]),
            expected,
            "{body}"
        );
    }
}

#[test]
fn explicit_user_clone_resolves_grouped_inline_shared_receiver() {
    let public = "pub struct P { n: i64 }\nimpl P { pub fn clone(self: &Self) bool = true }\n";
    let hidden = "pub struct Q { n: i64 }\nimpl Q { fn clone(self: &Self) bool = true }\n";
    for (owner, ret, expected) in [
        ("model.P", "bool", NONE.as_slice()),
        ("model.P", "i64", &["E0401"][..]),
        ("other.Q", "i64", &["E1505"][..]),
    ] {
        let main = format!(
            "import app.model\nimport app.other\nfn f(p: {owner}) {ret} = ((&p)).clone()\n"
        );
        assert_eq!(
            all(&[
                ("app", "main", &main),
                ("app", "model", public),
                ("app", "other", hidden)
            ]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn explicit_user_clone_result_needs_no_checked_arguments() {
    for (method, args, expected) in [
        (
            "fn clone(self: &P, flag: bool) bool = flag",
            "true",
            &["E0401"][..],
        ),
        ("fn clone(self: &P) = true", "", NONE.as_slice()),
        ("fn clone(self: &P) bool = true", "true", &["E0401"][..]),
    ] {
        for (param, receiver) in [("P", "p"), ("&P", "(p)"), ("P", "(&p)")] {
            let main = format!(
                "struct P {{ n: i64 }}\nimpl P {{ {method} }}\nfn f(p: {param}) i64 = {receiver}.clone({args})\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn explicit_user_clone_preserves_receiver_ownership() {
    let shared = "struct P { n: i64 }\nimpl P { fn clone(self: &P) bool = true }\nfn f(p: P) P {\n let copy = p.clone()\n p\n}\n";
    assert_eq!(all(&[("app", "main", shared)]), NONE);
    let owned = shared.replace("self: &P", "self: P");
    assert_eq!(all(&[("app", "main", &owned)]), ["E0701"]);
    let std = "struct P { n: i64 }\nimpl P { fn clone(self: &P) bool = true }\nfn f(s: String) String = s.clone()\nfn g<T>(x: T) T = x.clone()\n";
    assert_eq!(all(&[("app", "main", std)]), NONE);
}

#[test]
fn clone_keeps_the_struct_type() {
    let main = "import app.m\nfn f(p: &m.P) i64 {\n    let c = p.clone()\n    c.y\n}\n";
    assert_eq!(with_p(main), ["E1505"]);
    let main = "import app.m\nfn f() {\n    for p in todo() {\n        let c = p.clone()\n        let v = c.y\n    }\n}\n";
    assert_eq!(with_p(main), ["E1505"]);
    let main = "import app.m\nfn f(p: &m.P) i64 {\n    let c = p.clone()\n    c.x\n}\n";
    assert_eq!(with_p(main), NONE);
}

#[test]
fn implicit_clone_types_supported_shared_struct_receivers() {
    for (param, receiver) in [
        ("&m.P", "p"),
        ("&m.P", "((p))"),
        ("m.P", "((&p))"),
        ("m.P", "p"),
    ] {
        for (ret, expected) in [("m.P", NONE.as_slice()), ("bool", &["E0401"][..])] {
            let main = format!("import app.m\nfn f(p: {param}) {ret} = {receiver}.clone()\n");
            assert_eq!(with_p(&main), expected, "{main}");
        }
    }
    let main = "import app.m\nfn f(p: m.P) m.P {\n let copy: m.P = (&p).clone()\n p\n}\n";
    assert_eq!(with_p(main), NONE);
}

#[test]
fn resolved_implicit_clone_rejects_arguments() {
    for param in ["String", "&String", "T", "m.P", "&m.P"] {
        for args in ["true", "flag: true", "...[]"] {
            let main =
                format!("import app.m\nfn f<T>(p: {param}) {{ let copy = p.clone({args}) }}\n");
            assert_eq!(with_p(&main), ["E0309"], "{main}");
        }
    }
}

#[test]
fn resolved_field_receiver_types_collection_callbacks() {
    let defs = "pub struct Box { pub items: List<bool> }\n";
    for (callback, expected) in [("x => x", NONE.as_slice()), ("x => x + 1", &["E0401"][..])] {
        let main =
            format!("import app.m\nfn f(b: m.Box) List<bool> = (b.items).filter({callback})\n");
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn implicit_clone_keeps_unknown_result_outside_shared_receiver_support() {
    for (param, call) in [
        ("&m.P", "(p).clone(true)"),
        ("m.P", "(&p).clone(true)"),
        ("&mut m.P", "(p).clone()"),
    ] {
        let main = format!("import app.m\nfn f(p: {param}) bool = {call}\n");
        assert_eq!(with_p(&main), NONE, "{main}");
    }
}

#[test]
fn package_method_named_like_std_is_not_std() {
    // `Doc.lines()` returns `m.P`s; on an unknown receiver the loop binding
    // must not be typed as a std string.
    let doc = "import app.m\npub struct Doc { a: i64 }\nimpl Doc {\n    pub fn lines(self: &Doc) List<m.P> = todo()\n    pub fn iter(self: &Doc) List<m.P> = todo()\n    pub fn split(self: &Doc) List<m.P> = todo()\n    pub fn len(self: &Doc) m.P = todo()\n}\n";
    for m in ["lines", "iter", "split"] {
        let main = format!(
            "fn f() {{\n    for d in todo() {{\n        for p in d.{m}() {{\n            let v = p.y\n        }}\n    }}\n}}\n"
        );
        let r = all(&[
            ("app", "main", &main),
            ("app", "m", PM),
            ("app", "doc", doc),
        ]);
        assert_eq!(r, ["E1505"], "{m}");
    }
    let main =
        "fn f() {\n    for d in todo() {\n        let p = d.len()\n        let v = p.y\n    }\n}\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "m", PM), ("app", "doc", doc)]),
        ["E1505"]
    );
}

#[test]
fn package_enum_method_is_not_std() {
    let e = "import app.m\npub enum E { A }\nimpl E {\n    pub fn lines(self: &E) List<m.P> = todo()\n}\n";
    let main =
        "import app.e\nfn f(x: e.E) {\n    for p in x.lines() {\n        let v = p.y\n    }\n}\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "m", PM), ("app", "e", e)]),
        ["E1505"]
    );
}

// ---- round 4: maps, options, string-only methods, lambdas ----

/// A module whose `O` has a private `qty`.
const OM: &str = "pub struct O {\n    pub id: i64\n    qty: i64\n}\n";

fn with_o(main: &str) -> Vec<&'static str> {
    all(&[("app", "main", main), ("app", "om", OM)])
}

#[test]
fn map_values_carry_the_value_type() {
    let main = "import app.om\nfn f(m: Map<String, om.O>) {\n    for o in m.values() {\n        let q = o.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main = "import app.om\nfn f(m: Map<String, om.O>) i64 = m.values().map(o => o.qty).sum()\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main = "import app.om\nfn f(m: Map<String, om.O>) i64 = m.values().map(o => o.id).sum()\n";
    assert_eq!(with_o(main), NONE);
    let main = "import app.om\nfn f(m: Map<om.O, i64>) {\n    for k in m.keys() {\n        let q = k.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn string_methods_need_a_string_receiver() {
    // `xs` is a list, not a string: `lines()` is not a std string method.
    let main = "import app.om\nfn f(xs: List<om.O>) {\n    for p in xs.lines() {\n        let q = p.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn element_results_are_options_of_the_element() {
    let main = "import app.om\nfn f(xs: List<om.O>) i64 = xs.first()!.qty\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main = "import app.om\nfn f(xs: List<om.O>) i64 = xs.get(0)!.id\n";
    assert_eq!(with_o(main), NONE);
    let main = "import app.om\nfn f(xs: List<om.O>) i64 = match xs.first() {\n    Some(o) => o.qty,\n    None => 0,\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main = "import app.om\nfn f(xs: List<om.O>) {\n    if let Some(o) = xs.last() {\n        let i = o.id\n    }\n}\n";
    assert_eq!(with_o(main), NONE);
}

#[test]
fn checked_option_unwraps_follow_the_payload_declaration() {
    let model = "pub struct P { pub leaf: Leaf }\npub struct Leaf { pub id: i64, secret: i64 }\nimpl Leaf { pub fn measure(self: &Self) i64 = self.id }";
    for (param, lookup) in [
        ("xs: &mut List<model.P>", "xs.get(0)"),
        ("xs: Map<i64, model.P>", "xs.get(0)"),
        ("xs: List<model.P>", "xs.iter().next()"),
        ("value: model.P", "wrap(value)"),
        ("value: &model.P", "reference(value)"),
    ] {
        for (member, ret, expected) in [
            ("leaf.measure()", "i64", NONE.as_slice()),
            ("leaf.measure()", "bool", &["E0401"]),
            ("leaf.id", "i64", NONE.as_slice()),
            ("leaf.secret", "i64", &["E1505"]),
        ] {
            let default = if ret == "bool" { "false" } else { "0" };
            for expr in [
                format!("({lookup}!).{member}"),
                format!("alias.unwrap().{member}"),
                format!("{{ let item = alias!\n let again = item\n again.{member} }}"),
                format!(
                    "match alias {{ Some(item) => {{ let value: {ret} = item.{member}\n value }}, _ => {default} }}"
                ),
            ] {
                let main = format!(
                    "import app.model\nfn wrap<T>(x: T) Option<T> = Some(x)\nfn reference(x: &model.P) Option<&model.P> = Some(x)\nfn f({param}) {ret} {{\n let alias = {lookup}\n {expr}\n}}"
                );
                let source = if expr.starts_with('(') {
                    main.replace(&format!(" let alias = {lookup}\n"), "")
                } else {
                    main
                };
                assert_eq!(
                    all(&[("app", "main", &source), ("app", "model", model)]),
                    expected,
                    "{source}"
                );
            }
        }
    }
}

#[test]
fn unresolved_postfix_payloads_use_strict_visibility() {
    for (decl, parameter, result) in [
        ("", "xs: &mut Set<om.O>", "xs.first(0)"),
        ("", "xs: &mut List<om.O>", "xs.get(true)"),
        ("", "xs: Map<i64, om.O>", "xs.get(false)"),
        ("struct Iter<T> { value: T }", "xs: Iter<om.O>", "xs.next()"),
        ("fn Some(value: om.O) { }", "xs: om.O", "Some(xs)"),
    ] {
        for expr in [format!("({result}!).id"), format!("{result}.unwrap().id")] {
            let main = format!("import app.om\n{decl}\nfn f({parameter}) {{ let n = {expr} }}");
            let expected = if decl.starts_with("fn Some") && expr.contains('!') {
                &["E0401", "E1505"][..]
            } else {
                &["E1505"][..]
            };
            assert_eq!(
                all(&[
                    ("app", "main", &main),
                    ("app", "om", OM),
                    ("app", "other", "pub struct Other { id: i64 }")
                ]),
                expected,
                "{main}"
            );
        }
    }
    assert_eq!(
        with_o("enum Option<T> { Case(value: T) }\nfn f(value: Option<i64>) i64 = value!"),
        ["E0401"],
    );
}

#[test]
fn option_patterns_use_the_resolved_case_payload() {
    for branch in [
        "if let Some(value) = value { let local = value\n need(local) }",
        "match value { Some(value) => { let local = value\n need(local) }, None => {} }",
    ] {
        for (decl, expected) in [
            ("", NONE.as_slice()),
            // The local enum's case carries bool even though its type argument is i64.
            ("enum Option<T> { None, Some(flag: bool) }\n", &["E0401"]),
        ] {
            let main =
                format!("{decl}fn need(n: i64) {{}}\nfn f(value: Option<i64>) {{\n {branch}\n}}\n");
            assert_eq!(with_o(&main), expected, "{main}");
        }
    }
}

#[test]
fn option_pattern_checks_the_result_of_a_borrowed_list_lookup() {
    for (field, ty, expected) in [
        ("id", "i64", NONE.as_slice()),
        ("id", "bool", &["E0401"]),
        ("qty", "i64", &["E1505"]),
    ] {
        for branch in [
            format!("if let Some(xs) = found {{ let n: {ty} = xs.{field} }}"),
            format!("match found {{ Some(xs) => {{ let n: {ty} = xs.{field} }}, _ => {{}} }}"),
            format!("while let Some(xs) = found {{ let n: {ty} = xs.{field}\n break }}"),
        ] {
            let main = format!(
                "import app.om\nfn f(xs: &mut List<om.O>) {{\n let alias = xs\n let found = (alias).first()\n {branch}\n}}\n"
            );
            assert_eq!(
                all(&[
                    ("app", "main", &main),
                    ("app", "om", OM),
                    ("app", "other", "pub struct Other { id: i64 }"),
                ]),
                expected,
                "{main}",
            );
        }
    }
}

#[test]
fn checked_list_indexed_payloads_use_the_selected_declaration() {
    for parameter in ["xs: &mut List<om.O>", "var xs: &mut List<om.O>"] {
        for (lookup, field, use_item, expected) in [
            ("get", "id", "", NONE.as_slice()),
            ("get", "qty", "", &["E1505"]),
            ("getMut", "id", "x.id = 2\n", NONE.as_slice()),
            ("getMut", "qty", "", &["E1505"]),
        ] {
            let main = format!(
                "import app.om\nfn f({parameter}, i: usize) {{\n let alias = xs\n if let Some(x) = alias.{lookup}(i) {{ {use_item} let n: i64 = x.{field} }}\n}}"
            );
            assert_eq!(
                all(&[
                    ("app", "main", &main),
                    ("app", "om", OM),
                    ("app", "other", "pub struct Other { id: i64, pub qty: i64 }"),
                ]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn option_pattern_keeps_strict_visibility_for_unresolved_some_payloads() {
    for (decl, param, lookup) in [
        ("", "xs: &mut List<om.O>", "xs.first(0)"),
        ("", "xs: &mut [2]om.O", "xs.first()"),
        ("", "xs: &mut Set<om.O>", "xs.last(0)"),
        ("", "xs: &mut List<om.O>", "todo()"),
        ("", "xs: &mut List<om.O>", "xs.get(true)"),
        ("", "xs: &mut List<om.O>", "xs.getMut()"),
        ("", "xs: &mut List<om.O>", "xs.get(0, 1)"),
        (
            "struct List<T> { n: i64 }",
            "xs: &mut List<om.O>",
            "xs.get(0)",
        ),
        (
            "enum Option<T> { None, Some(value: bool) }",
            "xs: &mut List<om.O>",
            "xs.getMut(0)",
        ),
        (
            "enum Option<T> { None, Some(value: bool) }",
            "xs: &mut List<om.O>",
            "xs.first()",
        ),
        (
            "fn Some(x: bool) bool = x",
            "xs: List<om.O>",
            "xs.iter().next()",
        ),
    ] {
        let main = format!(
            "import app.om\n{decl}\nfn f({param}) {{\n if let Some(x) = {lookup} {{ print(x.id) }}\n}}\n"
        );
        assert_eq!(
            all(&[
                ("app", "main", &main),
                ("app", "om", OM),
                ("app", "other", "pub struct Other { id: i64 }"),
            ]),
            ["E1505"],
            "{main}"
        );
    }
    let rebound = "import app.om\nfn f(var xs: &mut List<om.O>, other: &mut List<om.O>) {\n xs = other\n let alias = xs\n if let Some(x) = alias.get(0) { print(x.id) }\n}";
    assert_eq!(
        all(&[
            ("app", "main", rebound),
            ("app", "om", OM),
            ("app", "other", "pub struct Other { id: i64 }"),
        ]),
        ["E1505"]
    );
    // A function named `Some` is not what the pattern names.
    let main = "import app.om
fn Some(x: bool) bool = x
fn f(xs: &mut List<om.O>) {
 if let Some(x) = xs.get(0) { print(x.id) }
}";
    assert_eq!(all(&[("app", "main", main), ("app", "om", OM)]), NONE);
}

#[test]
fn map_result_carries_the_lambda_body() {
    let main = "import app.om\nstruct W { o: om.O }\nfn f(ws: List<W>) {\n    for o in ws.intoIter().map(w => w.o) {\n        let q = o.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main = "import app.om\nstruct W { o: om.O }\nfn f(ws: List<W>) {\n    for o in ws.intoIter().map(w => w.o) {\n        let i = o.id\n    }\n}\n";
    assert_eq!(with_o(main), NONE);
}

#[test]
fn checked_list_map_infers_callback_and_result_types() {
    let prefix = "fn positive(n: i64) bool = n > 0\n";
    for (receiver, callback) in [
        ("xs", "n => n > 0"),
        ("xs.iter()", "(n => n > 0)"),
        ("xs", "positive"),
    ] {
        for (result, expected) in [("bool", NONE.as_slice()), ("i64", &["E0401"][..])] {
            let main = format!(
                "{prefix}fn f(xs: List<i64>) {result} {{\n let mapped = {receiver}.map({callback})\n mapped.first()!\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn checked_list_map_requires_a_matching_positional_callback() {
    let prefix = "fn positive(n: i64) bool = n > 0\n";
    for (element, args, expected) in [
        ("bool", "positive", NONE.as_slice()),
        ("i64", "", NONE.as_slice()),
        ("i64", "callback: n => n == true", NONE.as_slice()),
        ("i64", "n => n == true, ...[]", NONE.as_slice()),
        ("i64", "n => n == true, 0", NONE.as_slice()),
        ("i64", "(a, b) => true", NONE.as_slice()),
        ("i64", "n => { return true }", NONE.as_slice()),
        ("i64", "(n: bool) => n", &["E0401"][..]),
    ] {
        let main = format!("{prefix}fn f(xs: List<{element}>) i64 = xs.map({args}).first()!\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn checked_list_map_requires_return_evidence_for_stored_callbacks() {
    for (initializer, expected) in [
        ("(n: i64) => n > 0", &["E0401"][..]),
        ("positive", &["E0401"][..]),
        (
            "(n: i64) => {\n if n > 0 { return (1, 2) }\n false\n }",
            NONE.as_slice(),
        ),
    ] {
        for (alias, callback) in [("", "cb"), (" let alias = (cb)\n", "alias")] {
            let main = format!(
                "fn positive(n: i64) bool = n > 0\nfn f(xs: List<i64>) i64 {{\n let cb = {initializer}\n{alias} xs.map({callback}).first()!\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn checked_list_map_requires_contextual_explicit_returns_to_fit() {
    for (returned, expected) in [
        ("(127)", &["E0401"][..]),
        ("(128)", NONE.as_slice()),
        ("(-(128))", &["E0401"][..]),
        ("(-(129))", NONE.as_slice()),
    ] {
        for (alias, callback) in [("", "cb"), (" let alias = (cb)\n", "alias")] {
            let main = format!(
                "fn f(xs: List<i64>) bool {{\n let cb: fn(i64) i8 = n => {{\n if n > 0 {{ return {returned} }}\n 0\n }}\n{alias} xs.map({callback}).first()!\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn checked_list_map_requires_literals_to_fit_the_default_integer() {
    for (literal, expected) in [
        ("9223372036854775807", &["E0401"][..]),
        ("9223372036854775808", NONE.as_slice()),
        ("-(9223372036854775808)", &["E0401"][..]),
        ("-(9223372036854775809)", NONE.as_slice()),
    ] {
        for (binding, callback) in [
            (String::new(), format!("n => ({literal})")),
            (
                format!(" let cb = (n: i64) => {{ ({literal}) }}\n let alias = cb\n"),
                "alias".into(),
            ),
        ] {
            let main =
                format!("fn f(xs: List<i64>) bool {{\n{binding} xs.map({callback}).first()!\n}}\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn checked_list_map_unknown_result_does_not_inherit_a_body_hint() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    let main =
        "import app.m\nfn f(xs: List<m.P>) {\n for item in xs.map(p => &p) { let n = item.n }\n}\n";
    assert_eq!(all(&[("app", "main", main), ("app", "m", defs)]), ["E1505"]);
}

#[test]
fn flat_map_result_carries_the_callback_element_type() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, result, tail, expected) in [
        ("P", "i64", "items.first()!.n", NONE.as_slice()),
        ("P", "bool", "items.first()!.n", &["E0401"]),
        ("Hidden", "bool", "items.first()!.n == 0", &["E1505"]),
    ] {
        let main = format!(
            "import app.m\nfn f(xs: List<List<m.{ty}>>) {result} {{\n let items = xs.iter().flatMap(row => row)\n {tail}\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn flat_map_result_requires_a_resolved_std_receiver_and_callback() {
    let prefix = "fn expand(n: i64) List<i64> = [n]\n";
    for (receiver, callback, expected) in [
        ("List<i64>", "expand", &["E0401"][..]),
        ("List<i64>", "n => todo()", NONE.as_slice()),
        ("List<i64>", "n => n", NONE.as_slice()),
        ("List<bool>", "expand", NONE.as_slice()),
        ("Set<i64>", "expand", NONE.as_slice()),
    ] {
        let main = format!("{prefix}fn f(xs: {receiver}) bool = xs.flatMap({callback})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let main = format!(
        "{prefix}struct S {{ n: i64 }}\nimpl S {{\n fn flatMap(self: &S, f: fn(i64) List<i64>) i64 = self.n\n}}\nfn f(s: &S) bool = s.flatMap(expand)\n"
    );
    assert_eq!(all(&[("app", "main", &main)]), ["E0401"]);
}

#[test]
fn filter_map_result_retains_the_option_payload_type() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, result, tail, expected) in [
        ("P", "i64", "items.first()!.n", NONE.as_slice()),
        ("P", "bool", "items.first()!.n", &["E0401"]),
        ("Hidden", "bool", "items.first()!.n == 0", &["E1505"]),
    ] {
        let main = format!(
            "import app.m\nfn f(xs: List<m.{ty}>) {result} {{\n let items = xs.iter().filterMap(x => Some(x))\n {tail}\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn filter_map_result_requires_a_resolved_std_option_callback() {
    let prefix = "fn pick(n: i64) Option<i64> = Some(n)\n";
    for (receiver, arg, expected) in [
        ("List<i64>", "pick", &["E0401"][..]),
        ("List<i64>", "n => todo()", NONE.as_slice()),
        ("List<i64>", "n => n", NONE.as_slice()),
        ("List<i64>", "callback: pick", NONE.as_slice()),
        ("List<i64>", "pick, ...[]", NONE.as_slice()),
        ("List<bool>", "pick", NONE.as_slice()),
        ("Set<i64>", "pick", NONE.as_slice()),
    ] {
        let main = format!("{prefix}fn f(xs: {receiver}) bool = xs.filterMap({arg})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let main = "enum Option<T> { Value(v: T) }\nfn pick(n: i64) Option<i64> = Value(n)\nfn f(xs: List<i64>) bool = xs.filterMap(pick)\n";
    assert_eq!(all(&[("app", "main", main)]), NONE);
    let main = format!(
        "{prefix}struct S {{ n: i64 }}\nimpl S {{\n fn filterMap(self: &S, f: fn(i64) Option<i64>) i64 = self.n\n}}\nfn f(s: &S) bool = s.filterMap(pick)\n"
    );
    assert_eq!(all(&[("app", "main", &main)]), ["E0401"]);
}

#[test]
fn filter_map_contextually_types_only_a_single_positional_lambda() {
    for (arg, expected) in [
        ("n => Some(n == true)", &["E0401"][..]),
        ("callback: n => Some(n == true)", NONE.as_slice()),
        ("n => Some(n == true), ...[]", NONE.as_slice()),
        ("n => Some(n == true), 0", NONE.as_slice()),
    ] {
        let main = format!("fn f(xs: List<i64>) {{\n let items = xs.filterMap({arg})\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn option_or_else_retains_the_payload_type() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, result, tail, expected) in [
        ("P", "i64", "item!.n", NONE.as_slice()),
        ("P", "bool", "item!.n", &["E0401"]),
        ("Hidden", "bool", "item!.n == 0", &["E1505"]),
    ] {
        let main = format!(
            "import app.m\nfn f(xs: List<m.{ty}>) {result} {{\n let item = xs.first().orElse(() => None)\n {tail}\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn option_or_else_checks_a_single_positional_callback() {
    let prefix = "fn spare() Option<i64> = Some(1)\n";
    for (receiver, arg, ret, expected) in [
        ("Option<i64>", "spare", "bool", &["E0401"][..]),
        (
            "Option<i64>",
            "() => Some(true)",
            "Option<i64>",
            &["E0401"][..],
        ),
        (
            "Option<i64>",
            "fallback: () => Some(true)",
            "bool",
            NONE.as_slice(),
        ),
        (
            "Option<i64>",
            "() => Some(true), ...[]",
            "bool",
            NONE.as_slice(),
        ),
        ("Option<bool>", "spare", "bool", NONE.as_slice()),
        ("Set<i64>", "spare", "bool", NONE.as_slice()),
    ] {
        let main = format!("{prefix}fn f(o: {receiver}) {ret} = o.orElse({arg})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let main = "enum Option<T> { Value(v: T) }\nfn spare() Option<i64> = Value(1)\nfn f(o: Option<i64>) bool = o.orElse(spare)\n";
    assert_eq!(all(&[("app", "main", main)]), NONE);
    let main = "fn f(o: Option<i64>, s: String) bool = o.orElse(() => s.lines().len())\n";
    assert_eq!(all(&[("app", "main", main)]), NONE);
}

#[test]
fn fold_checks_the_callback_against_the_seed_and_element() {
    let prefix = "fn step(a: String, x: i64) String = \"${a}${x}\"\n\
                  fn wrong_item(a: String, x: bool) String = a\n\
                  fn wrong_result(a: String, x: i64) bool = true\n";
    for (callback, expected) in [
        ("((a, x) => \"${a}${x}\")", NONE.as_slice()),
        ("step", NONE.as_slice()),
        ("(a, x) => \"\"", &["E0401"][..]),
        ("a => a", &["E0401"][..]),
        ("wrong_item", &["E0401"][..]),
        ("wrong_result", &["E0401"][..]),
        ("true", &["E0401"][..]),
        ("xs.handle()", NONE.as_slice()),
        ("callback: true", &["E0401"][..]),
        ("true, ...[]", &["E0401"][..]),
    ] {
        let main =
            format!("{prefix}fn f(xs: List<i64>) String = xs.fold(\"\".toString(), {callback})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    for main in [
        "fn f(xs: List<i64>) { let result: str = xs.fold(\"\", (a, x) => a) }",
        "fn f(xs: List<i64>) String = xs.fold(xs.handle(), true)",
        "fn f(xs: Set<i64>) String = xs.fold(\"\".toString(), true)",
    ] {
        assert_eq!(all(&[("app", "main", main)]), NONE, "{main}");
    }
}

#[test]
fn fold_uses_expected_prelude_option_for_a_deferred_seed() {
    for (main, expected) in [
        (
            "fn f(xs: List<i64>) Option<i64> = xs.fold(None, (a, x) => Some(x))\n",
            NONE.as_slice(),
        ),
        (
            "fn f(xs: &List<i64>) Option<i64> {\n let r = xs\n ((r).fold((Option.None), ((a, x) => a)))\n}\n",
            NONE.as_slice(),
        ),
        (
            "fn f(xs: List<i64>) {\n let found: Option<i64> = xs.fold(None, (a, x) => None)\n}\n",
            NONE.as_slice(),
        ),
        (
            "fn f(xs: List<i64>) Option<i64> = xs.fold(None, (a, x) => Some(true))\n",
            &["E0401"][..],
        ),
        (
            "fn f(xs: List<i64>) Option<i64> = xs.fold(Some(true), (a, x) => a)\n",
            &["E0401"][..],
        ),
        (
            "fn f(xs: List<i64>) { let found = xs.fold(None, (a, x) => Some(x)) }\n",
            &["E0401"][..],
        ),
        (
            "fn f(xs: Set<i64>) Option<i64> = xs.fold(None, (a, x) => Some(x))\n",
            &["E0401"][..],
        ),
        (
            "fn f(xs: List<i64>) Option<i64> = xs.fold(init: None, callback: (a, x) => a)\n",
            NONE.as_slice(),
        ),
        (
            "fn f(xs: List<i64>) Option<i64> = xs.fold(None, (a, x) => a, ...[])\n",
            NONE.as_slice(),
        ),
        (
            "fn f(xs: List<i64>) Option<i64> = xs.fold(None, a => a)\n",
            &["E0401"][..],
        ),
        (
            "fn take(x: Option<i64>) {}\nfn f(xs: List<i64>) { take(xs.fold(None, (a, x) => Some(x))) }\n",
            NONE.as_slice(),
        ),
        (
            "enum Option<T> { None, Some(t: T) }\nfn f(xs: List<i64>) Option<i64> = xs.fold(None, (a, x) => Some(x))\n",
            &["E0401"][..],
        ),
        (
            "fn f(xs: List<String>) String = xs.fold(\"\".toString(), (a, x) => \"${a}${x}\")\n",
            NONE.as_slice(),
        ),
        (
            "fn f(xs: List<String>) String = xs.fold(\"\", (a, x) => \"${a}${x}\")\n",
            &["E0401", "E0401"][..],
        ),
    ] {
        assert_eq!(all(&[("app", "main", main)]), expected, "{main}");
    }
    let defs = "pub struct Items { pub n: i64 }\nimpl Items { fn fold(self: &Items, init: Option<i64>, f: fn(Option<i64>, i64) Option<i64>) Option<i64> = init }\n";
    let custom = "import app.m\nfn f(xs: m.Items) Option<i64> = xs.fold(None, (a: Option<i64>, x: i64) => a)\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn option_predicates_type_only_resolved_zero_argument_calls() {
    for method in ["isSome", "isNone"] {
        for (receiver, args, ret, expected) in [
            ("Option<i64>", "", "bool", NONE.as_slice()),
            ("Option<i64>", "", "i64", &["E0401"][..]),
            ("Option<i64>", "0", "i64", NONE.as_slice()),
            ("Option<i64>", "...[]", "i64", NONE.as_slice()),
            ("Set<i64>", "", "i64", NONE.as_slice()),
        ] {
            let main = format!("fn f(o: {receiver}) {ret} = o.{method}({args})\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
        let shadowed = format!(
            "enum Option<T> {{ Value(v: T) }}\nimpl Option {{ fn {method}(self: &Option<i64>) i64 = 1 }}\nfn f(o: Option<i64>) i64 = o.{method}()\n"
        );
        assert_eq!(all(&[("app", "main", &shadowed)]), NONE);
        let defs = format!(
            "pub struct S {{ pub n: i64 }}\nimpl S {{ fn {method}(self: &S) i64 = self.n }}\n"
        );
        let std = format!("fn f(o: Option<i64>) bool = o.{method}()\n");
        assert_eq!(
            all(&[("app", "main", &std), ("app", "hidden", &defs)]),
            NONE
        );
        let custom = format!("import app.hidden\nfn f(s: hidden.S) i64 = s.{method}()\n");
        assert_eq!(
            all(&[("app", "main", &custom), ("app", "hidden", &defs)]),
            ["E1505"]
        );
    }
}

#[test]
fn grouped_shared_option_predicates_keep_resolved_prelude_identity() {
    for method in ["isSome", "isNone"] {
        for (param, call, ret, expected) in [
            ("&Option<i64>", "o", "i64", &["E0401"][..]),
            ("&Option<i64>", "((o))", "i64", &["E0401"][..]),
            ("&Option<i64>", "((o))", "bool", NONE.as_slice()),
            ("&Set<i64>", "(o)", "i64", NONE.as_slice()),
        ] {
            let main = format!("fn f(o: {param}) {ret} = {call}.{method}()\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
        let unsupported = format!("fn f(o: &Option<i64>) i64 = (o).{method}(0)\n");
        assert_eq!(all(&[("app", "main", &unsupported)]), NONE);
        let defs = format!(
            "pub struct Option {{ pub n: i64 }}\nimpl Option {{ fn {method}(self: &Option) i64 = self.n }}\n"
        );
        let std = format!("fn f(o: &Option<i64>) bool = (o).{method}()\n");
        assert_eq!(all(&[("app", "main", &std), ("app", "m", &defs)]), NONE);
        let custom = format!("import app.m\nfn f(o: &m.Option) i64 = (o).{method}()\n");
        assert_eq!(
            all(&[("app", "main", &custom), ("app", "m", &defs)]),
            ["E1505"]
        );
    }
}

#[test]
fn option_predicates_distinguish_or_else_callback_shapes() {
    let defs = "fn stop() never = todo()\nfn pick(n: i64) Option<i64> = Some(n)\n";
    for (callback, expected) in [
        ("stop", &["E0401"][..]),
        ("pick", NONE.as_slice()),
        ("n => Some(n)", NONE.as_slice()),
    ] {
        let main = format!("{defs}fn f(o: Option<i64>) i64 = o.orElse({callback}).isSome()\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn fold_lambdas_are_typed() {
    let main =
        "import app.om\nfn f(xs: List<om.O>) i64 = xs.iter().fold(0, (acc, o) => acc + o.qty)\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main =
        "import app.om\nfn f(xs: List<om.O>) i64 = xs.iter().fold(0, (acc, o) => acc + o.id)\n";
    assert_eq!(with_o(main), NONE);
}

#[test]
fn reduce_callback_checks_the_resolved_element_type() {
    for (callback, expected) in [
        ("(a, b) => a + b", NONE.as_slice()),
        ("(a, b) => true", &["E0401"][..]),
        ("(a: bool, b) => b", &["E0401"][..]),
        ("(a, b: bool) => a", &["E0401"][..]),
        ("(a, b) => todo()", NONE.as_slice()),
    ] {
        let main = format!(
            "fn f(xs: &List<i64>) {{\n let alias = xs\n let r = alias.iter().reduce({callback})\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn reduce_callback_uses_receiver_visibility_and_retains_fallback() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for collection in ["List", "Set"] {
        for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"][..])] {
            let main = format!(
                "import app.m\nfn f(xs: {collection}<m.{ty}>) {{\n let r = xs.reduce((a, b) => if a.n == 0 {{ a }} else {{ b }})\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
    for (receiver, args) in [
        ("List<i64>", "callback: (a, b) => true"),
        ("List<i64>", "(a, b) => true, ...[]"),
        ("List<i64>", "(a, b) => true, 0"),
        ("List<i64>", "a => true"),
        ("Set<i64>", "(a, b) => true"),
        ("UserList", "(a, b) => true"),
    ] {
        let main = format!(
            "struct UserList {{ n: i64 }}\nimpl UserList {{ fn reduce(self: &UserList, f: fn(i64, i64) bool) bool = f(self.n, self.n) }}\nfn f(xs: {receiver}) {{\n let r = xs.reduce({args})\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
    }
}

#[test]
fn reduce_result_retains_the_element_type() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, ret, tail, expected) in [
        ("P", "i64", "item!.n", NONE.as_slice()),
        ("P", "bool", "item!.n", &["E0401"][..]),
        ("Hidden", "bool", "item!.n == 0", &["E1505"][..]),
    ] {
        let main = format!(
            "import app.m\nfn f(xs: &List<m.{ty}>) {ret} {{\n let alias = xs\n let item = alias.iter().reduce((a, b) => a)\n {tail}\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn reduce_result_requires_a_resolved_std_call() {
    let defs = "fn add(a: i64, b: i64) i64 = a + b\nfn wrong(a: i64) i64 = a\nfn wrongReturn(a: i64, b: i64) bool = true\n";
    for (receiver, args, expected) in [
        ("List<i64>", "add", &["E0401"][..]),
        ("List<i64>", "(a, b) => 1", &["E0401"][..]),
        ("List<i64>", "(a, b) => s.lines().len()", NONE.as_slice()),
        ("List<i64>", "wrong", NONE.as_slice()),
        ("List<i64>", "wrongReturn", NONE.as_slice()),
        ("List<i64>", "add, ...[]", NONE.as_slice()),
        ("List<bool>", "add", NONE.as_slice()),
        ("Set<i64>", "add", NONE.as_slice()),
    ] {
        let main = format!("{defs}fn f(xs: {receiver}, s: String) bool = xs.reduce({args})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let shadowed = format!(
        "{defs}enum Option<T> {{ Value(v: T) }}\nfn f(xs: List<i64>) bool = xs.reduce(add)\n"
    );
    assert_eq!(all(&[("app", "main", &shadowed)]), NONE);
    let custom = format!(
        "{defs}struct Bag {{ n: i64 }}\nimpl Bag {{ fn reduce(self: &Bag, f: fn(i64, i64) i64) i64 = f(self.n, self.n) }}\nfn f(xs: Bag) bool = xs.reduce(add)\n"
    );
    assert_eq!(all(&[("app", "main", &custom)]), ["E0401"]);
}

#[test]
fn grouped_callbacks_keep_contextual_result_inference_and_fallback() {
    for (args, expected) in [
        ("(((a, b) => a + b))", &["E0401"][..]),
        ("((a, b) => s.lines().len())", NONE.as_slice()),
        ("callback: ((a, b) => true)", NONE.as_slice()),
        ("((a, b) => true), ...[]", NONE.as_slice()),
    ] {
        let main = format!("fn f(xs: List<i64>, s: String) bool = xs.reduce({args})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    for (callback, expected) in [
        ("(() => None)", &["E0401"][..]),
        ("(() => s.lines().len())", NONE.as_slice()),
    ] {
        let main = format!("fn f(o: Option<i64>, s: String) bool = o.orElse({callback})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn grouped_callbacks_use_resolved_visibility_and_strict_fallback() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for collection in ["List", "Set"] {
        for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"][..])] {
            let main = format!(
                "import app.m\nfn f(xs: {collection}<m.{ty}>) {{\n let item = xs.reduce(((a, b) => if a.n == 0 {{ a }} else {{ b }}))\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn lambda_to_user_fn_takes_written_param_type() {
    let main = "import app.om\nfn apply(f: fn(om.O) i64, o: om.O) i64 = f(o)\nfn g(o: om.O) i64 = apply(x => x.qty, o)\n";
    assert_eq!(with_o(main), ["E1505"]);
    let main = "import app.om\nfn apply(f: fn(om.O) i64, o: om.O) i64 = f(o)\nfn g(o: om.O) i64 = apply(x => x.id, o)\n";
    assert_eq!(with_o(main), NONE);
}

// ---- std hints only for the real std types ----

#[test]
fn package_struct_named_map_is_not_std() {
    let main = "import app.om\nstruct Map<K, V> { k: K }\nfn f(m: Map<String, om.O>) {\n    for o in m.values() {\n        let q = o.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn package_struct_named_list_is_not_std() {
    let main =
        "import app.om\nstruct List<T> { t: T }\nfn f(xs: List<om.O>) i64 = xs.first()!.qty\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn package_struct_named_iter_is_not_std() {
    let main = "import app.om\nstruct Iter<T> { t: T }\nfn f(xs: Iter<om.O>) {\n    for o in xs.iter() {\n        let q = o.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn imported_struct_named_like_std_is_not_std() {
    let c = "import app.om\npub struct List { pub a: i64 }\n";
    let main = "import app.c\nfn f(xs: c.List) {\n    for o in xs.iter() {\n        let q = o.qty\n    }\n}\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "om", OM), ("app", "c", c)]),
        ["E1505"]
    );
}

#[test]
fn generic_receiver_is_not_std() {
    let main = "import app.om\nfn f<T>(xs: T) {\n    for o in xs.iter() {\n        let q = o.qty\n    }\n    let v = xs.first()!.qty\n}\n";
    // iter moves the unresolved generic receiver before first uses it.
    assert_eq!(with_o(main), ["E1505", "E0701", "E1505"]);
}

#[test]
fn package_struct_named_string_is_not_std() {
    let main = "import app.om\nstruct String { a: i64 }\nfn f(s: String) {\n    for o in s.lines() {\n        let q = o.qty\n    }\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn indexed_element_of_an_imported_struct() {
    let m = "pub struct P {\n    pub y: i64\n    pub name: String\n}\npub struct Bag {\n    pub ps: List<P>\n}\n";
    // A local struct with a `String` field `y` makes the field-name
    // candidates disagree, so only the written types decide.
    let local = "import app.m\nstruct Q {\n    y: String\n}\n";
    let run = |f: &str| all(&[("app", "main", &format!("{local}{f}")), ("app", "m", m)]);
    assert_eq!(run("fn f(ps: &List<m.P>) i64 = ps[0].y\n"), NONE);
    assert_eq!(run("fn f(b: &m.Bag) i64 = b.ps[0].y\n"), NONE);
    assert_eq!(run("fn f(ps: &List<m.P>) String = ps[0].name\n"), ["E0702"]);
    assert_eq!(run("fn f(b: &m.Bag) String = b.ps[0].name\n"), ["E0702"]);
}

#[test]
fn indexing_shared_lists_checks_resolved_element_fields() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, result, tail, expected) in [
        ("P", "i64", "(alias)[i][0].n", NONE.as_slice()),
        ("P", "bool", "(alias)[i][0].n", &["E0401"]),
        ("Hidden", "bool", "(alias)[i][0].n != 0", &["E1505"]),
    ] {
        let main = format!(
            "import app.m\nfn f(xs: &List<List<m.{ty}>>, i: i64) {result} {{\n let alias = xs\n {tail}\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
    let unresolved = "fn f() i64 {\n let xs = []\n let r = &xs\n r[0].y\n}\n";
    assert_eq!(with_p(unresolved), ["E1505"]);

    let unknown_index = "import app.m\nfn f(xs: &List<m.P>, s: String) bool {\n let alias = xs\n alias[s.lines().len()].n == 0\n}\n";
    assert_eq!(
        all(&[("app", "main", unknown_index), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn imported_struct_named_string_stays_strict() {
    let m = "pub struct String {\n    pub n: i64\n}\nimpl String {\n    pub fn trim(self) i64 = self.n\n}\npub struct Bag {\n    pub s: String\n}\n";
    let main = "import app.m\nfn f(bs: &[]m.Bag) i64 = bs[0].s.trim()\n";
    let got = all(&[("app", "main", main), ("app", "m", m)]);
    assert!(got.contains(&"E0702"), "{got:?}");
}

#[test]
fn std_name_declared_in_another_module_keeps_std_here() {
    let m = "pub struct List {\n    pub n: i64\n}\n";
    for main in [
        "import app.m\nfn f(s: String) String {\n    let t = s.trim()\n    s\n}\n",
        "import app.m\nfn f(xs: List<i64>) List<i64> {\n    let t = xs.any((x) => x > 1)\n    xs\n}\n",
        "import app.m\nfn f(s: String) String {\n    let t = s.split(\",\")\n    s\n}\n",
        "import app.m\nfn f(bs: &[]String) i64 = bs[0].trim().len()\n",
    ] {
        assert_eq!(
            all(&[("app", "main", main), ("app", "m", m)]),
            NONE,
            "{main}"
        );
    }
}

#[test]
fn declared_string_cannot_be_assigned_to_std_string_in_another_module() {
    // #55: accepting this annotation would let the move checker treat s as
    // std String and miss the consuming get followed by use(s) (#53).
    let a = "pub struct String {\n    pub n: i64\n}\nimpl String {\n    pub fn get(self) i64 = self.n\n}\npub fn make() String = String { n: 1 }\n";
    let b = "import app.a\nfn use(s: String) {}\nfn f() {\n    let s: String = a.make()\n    let x = s.get()\n    use(s)\n}\n";
    assert_eq!(
        codes(&[("app", "a", a), ("app", "b", b)]),
        [vec![], vec!["E0401"]]
    );

    // With the correct module-qualified annotation the assignment is valid,
    // and the consuming user method must still cause E0701.
    let b = b.replace("s: String", "s: a.String");
    assert_eq!(
        codes(&[("app", "a", a), ("app", "b", &b)]),
        [vec![], vec!["E0701"]]
    );
    // Inference must preserve the same user type and move semantics.
    let b = b.replace("let s: a.String", "let s");
    assert_eq!(
        codes(&[("app", "a", a), ("app", "b", &b)]),
        [vec![], vec!["E0701"]]
    );
}

#[test]
fn map_receivers_from_function_results_use_standard_move_rules() {
    let factory = "pub fn make() Map<i64, i64> = todo()\n";
    for (method, expected) in [
        ("containsKey(1)", NONE.as_slice()),
        ("drain()", &["E0701"][..]),
        ("unknownMethod()", &["E0701"][..]),
    ] {
        let main = format!(
            "import app.factory\nstruct Map {{ n: i64 }}\nfn f() {{\n let xs = factory.make()\n let result = xs.{method}\n print(xs)\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "factory", factory)]),
            expected,
            "{method}"
        );
    }
    let user = "pub struct Map { n: i64 }\nimpl Map { pub fn containsKey(self: Map, key: i64) bool = true }\npub fn make() Map = Map { n: 0 }\n";
    let main = "import app.factory\nfn f() {\n let xs = factory.make()\n let result = xs.containsKey(1)\n print(xs)\n}\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "factory", user)]),
        ["E0701"]
    );
}

#[test]
fn named_calls_check_known_shared_pointees_at_the_bound_slot() {
    let factory = "pub fn read(tag: i64, xs: &List<List<i64>>) {}\n";
    for (parameters, args, expected) in [
        ("xs: &List<List<bool>>", "xs: xs, tag: 0", &["E0401"][..]),
        ("xs: List<List<bool>>", "0, xs: (&xs)", &["E0401"][..]),
        ("xs: &List<List<i64>>", "xs: xs, tag: 0", NONE.as_slice()),
        ("xs: List<List<i64>>", "0, xs: &xs", NONE.as_slice()),
        ("xs: Set<i64>", "xs: xs.opaque(), tag: 0", NONE.as_slice()),
        (
            "var xs: &List<List<bool>>",
            "xs: xs, tag: 0",
            NONE.as_slice(),
        ),
        ("xs: &List<List<bool>>", "0, xs", NONE.as_slice()),
    ] {
        let main = format!("import app.factory\nfn f({parameters}) {{ factory.read({args}) }}\n");
        assert_eq!(
            all(&[("app", "main", &main), ("app", "factory", factory)]),
            expected,
            "{main}"
        );
    }
    let factory = "pub fn read(a: &List<i64>, b: &List<bool>) {}\n";
    for (args, expected) in [
        ("b: bits, a: ints", NONE.as_slice()),
        ("ints, b: bits", NONE.as_slice()),
        ("b: ints, a: bits", &["E0401", "E0401"][..]),
    ] {
        let main = format!(
            "import app.factory\nfn f(ints: &List<i64>, bits: &List<bool>) {{ factory.read({args}) }}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "factory", factory)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn named_calls_distinguish_known_written_sequence_types() {
    for (want, source, setup, args, errors) in [
        ("List<i64>", "&[]i64", "", "xs: src, tag: 0", &["E0401"][..]),
        ("List<i64>", "[2]i64", "", "0, xs: &src", &["E0401"][..]),
        (
            "[2]i64",
            "&[3]i64",
            "let alias = (src)",
            "xs: alias, tag: 0",
            &["E0401"][..],
        ),
        ("[2]i64", "&[2]i64", "", "xs: src, tag: 0", NONE.as_slice()),
        ("[]i64", "&[]i64", "", "0, xs: src", NONE.as_slice()),
        (
            "[2]i64",
            "&[1 + 1]i64",
            "",
            "xs: src, tag: 0",
            NONE.as_slice(),
        ),
        (
            "[2]i64",
            "&List<i64>",
            "",
            "xs: src, tag: 0",
            &["E0401"][..],
        ),
        (
            "List<[2]i64>",
            "&List<List<i64>>",
            "",
            "xs: src, tag: 0",
            &["E0401"][..],
        ),
        (
            "List<[2]i64>",
            "&List<[2]i64>",
            "",
            "xs: src, tag: 0",
            NONE.as_slice(),
        ),
    ] {
        let main = format!(
            "fn read(tag: i64, xs: &{want}) {{}}\nfn f(src: {source}) {{\n {setup}\n read({args})\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), errors, "{main}");
    }
    let mixed = "fn read(xs: &List<i64>, tag: i64) {}\nfn f(src: &[2]i64) { read(src, tag: 0) }\n";
    assert_eq!(all(&[("app", "main", mixed)]), ["E0401"]);
    let mixed = mixed.replace("&[2]i64", "&List<i64>");
    assert_eq!(all(&[("app", "main", &mixed)]), NONE);

    let indirect = "fn get(src: &[3]i64) &[3]i64 = src\nfn read(xs: &[2]i64) {}\nfn f(src: &[3]i64) { read(xs: get(src)) }\n";
    assert_eq!(all(&[("app", "main", indirect)]), NONE);
}

#[test]
fn named_reference_generic_map_and_list_keep_existing_comparison() {
    for (want, source, expected) in [
        ("List<List<i64>>", "List<List<T>>", NONE.as_slice()),
        ("List<Map<i64, i64>>", "List<Map<i64, T>>", &["E0401"][..]),
    ] {
        let main =
            format!("fn read(xs: &{want}) {{}}\nfn f<T>(src: &{source}) {{ read(xs: src) }}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn named_iterator_factories_require_complete_proven_arguments() {
    let defs = "pub fn make(xs: &List<i64>, tag: i64 = 0) Iter<&i64> = xs.iter()\n";
    for (params, setup, args, expected) in [
        ("xs: &List<i64>", "", "tag: 0, xs: xs", NONE.as_slice()),
        ("xs: &List<i64>", "", "xs, tag: 0", NONE.as_slice()),
        ("xs: &List<i64>", "", "xs: xs", &["E0701"][..]),
        (
            "xs: &List<i64>",
            "let typed: &List<i64> = xs",
            "tag: 0, xs: typed",
            &["E0701"][..],
        ),
        (
            "xs: Set<i64>",
            "",
            "tag: 0, xs: xs.opaque()",
            &["E0701"][..],
        ),
        (
            "xs: &List<i64>",
            "",
            "tag: xs.opaque(), xs: xs",
            &["E0701"][..],
        ),
        ("xs: &[2]i64", "", "tag: 0, xs: xs", &["E0401", "E0701"][..]),
        (
            "xs: &List<i64>",
            "",
            "tag: 0, tag: 1, xs: xs",
            &["E0310", "E0701"][..],
        ),
    ] {
        let main = format!(
            "import app.factory\nfn f({params}) {{\n {setup}\n let it = factory.make({args})\n let alias = it\n let next = alias.map(x => x)\n print(alias.count())\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "factory", defs)]),
            expected,
            "{main}"
        );
    }
    for source in ["[1 + 1]i64", "List<Map<i64, [2]i64>>"] {
        let main = format!(
            "fn make(xs: &{source}, tag: i64) Iter<&i64> = todo()\nfn f(xs: &{source}) {{\n let alias = make(tag: 0, xs: xs)\n let next = alias.map(x => x)\n print(alias.count())\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), ["E0701"], "{main}");
    }
}

#[test]
fn named_iterator_factories_require_independent_initializer_evidence() {
    let factory = "pub fn make(xs: &List<i64>, tag: i64) Iter<&i64> = xs.iter()\n";
    for (setup, args, expected) in [
        (
            "let owned: List<i64> = array",
            "tag: 0, xs: &owned",
            &["E0701"][..],
        ),
        (
            "let owned: List<i64> = xs.opaque()",
            "tag: 0, xs: &owned",
            &["E0701"][..],
        ),
        (
            "let tag: i64 = xs.opaque()",
            "tag: tag, xs: xs",
            &["E0701"][..],
        ),
        (
            "let tag: i64 = xs.opaque()\n let alias = tag",
            "tag: alias, xs: xs",
            &["E0701"][..],
        ),
        (
            "var tag = 0\n (tag) = xs.opaque()",
            "tag: tag, xs: xs",
            &["E0701"][..],
        ),
        (
            "let owned: List<i64> = [1, 2]\n let tag: i64 = 0",
            "tag: tag, xs: &owned",
            NONE.as_slice(),
        ),
    ] {
        let main = format!(
            "import app.factory\nfn f(xs: &List<i64>, array: [2]i64) {{\n {setup}\n let alias = factory.make({args})\n let result = alias.map(x => x)\n print(alias.count())\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "factory", factory)]),
            expected,
            "{main}"
        );
    }
    let main = "import app.factory\nfn f() {\n let owned = [1, 2]\n let alias = factory.make(tag: 0, xs: &owned)\n let result = alias.map(x => x)\n print(alias.count())\n}\n";
    let user_factory = format!("pub struct List<T> {{ item: T }}\n{factory}");
    assert_eq!(
        all(&[("app", "main", main), ("app", "factory", &user_factory)]),
        ["E0701"]
    );
    let caller_shadow = format!("struct List<T> {{ item: T }}\n{main}");
    assert_eq!(
        all(&[("app", "main", &caller_shadow), ("app", "factory", factory)]),
        NONE
    );
}

#[test]
fn written_iterator_results_keep_receiver_identity_in_immutable_aliases() {
    let factory = "pub fn make(xs: &List<i64>) Iter<&i64> = xs.iter()\n";
    for (prefix, call) in [
        (factory, "make(xs)"),
        ("import app.factory\n", "factory.make(xs)"),
    ] {
        for (binding, method, expected) in [
            ("let", "map(x => x)", NONE.as_slice()),
            ("let", "filter(x => true)", NONE.as_slice()),
            ("var", "map(x => x)", &["E0701"][..]),
            ("let", "drain()", &["E0701"][..]),
        ] {
            let main = format!(
                "{prefix}fn f(xs: &List<i64>) {{\n {binding} it = ({call})\n let alias = (it)\n let result = alias.{method}\n print(alias.count())\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "factory", factory)]),
                expected,
                "{main}"
            );
        }
    }
    let shadow = "pub struct Iter<T> { value: T }\npub fn make(xs: &List<i64>) Iter<i64> = Iter { value: 1 }\n";
    let main = "import app.factory\nfn f(xs: &List<i64>) {\n let it = factory.make(xs)\n let mapped = it.map(x => x)\n print(it.count())\n}\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "factory", shadow)]),
        ["E0701"]
    );
    let private =
        "pub struct Hidden { n: i64 }\nimpl Hidden { fn map(self: &Hidden) bool = true }\n";
    let main = "import app.factory\nimport app.other\nfn f(xs: &List<i64>) {\n let it = factory.make(xs)\n let mapped = it.map(x => x)\n print(it.count())\n}\n";
    assert_eq!(
        all(&[
            ("app", "main", main),
            ("app", "factory", factory),
            ("app", "other", private)
        ]),
        NONE
    );
}

#[test]
fn written_iterator_adapter_results_keep_identity_only_for_supported_forms() {
    let setup = "fn make(xs: &List<i64>) Iter<&i64> = xs.iter()\nfn f(xs: &List<i64>) {\n let it = make(xs)\n";
    for (binding, adapter, next, expected) in [
        ("let", "map((x => x))", "filter(x => true)", NONE.as_slice()),
        ("let", "filter(x => true)", "map(x => x)", NONE.as_slice()),
        ("let", "map(x => x)", "drain()", &["E0701"][..]),
        ("var", "map(x => x)", "map(x => x)", &["E0701"][..]),
        (
            "let",
            "filter(pred: x => true)",
            "map(x => x)",
            &["E0701"][..],
        ),
        ("let", "map((a, b) => a)", "map(x => x)", &["E0701"][..]),
        ("let", "map(1)", "map(x => x)", &["E0701"][..]),
        ("let", "map(...xs)", "map(x => x)", &["E0701"][..]),
        ("let", "filter(x => 1)", "map(x => x)", &["E0701"][..]),
        ("let", "filter(x => x)", "map(x => x)", &["E0701"][..]),
        (
            "let",
            "filter(x => { return 1 })",
            "map(x => x)",
            &["E0701"][..],
        ),
        (
            "let",
            "filter(x => { if true { return 1 }\n true })",
            "map(x => x)",
            &["E0701"][..],
        ),
        (
            "let",
            "filter(x => panic(\"stop\"))",
            "map(x => x)",
            NONE.as_slice(),
        ),
        (
            "let",
            "filter(x => { let nested = () => { return 1 }\n true })",
            "map(x => x)",
            NONE.as_slice(),
        ),
    ] {
        let main = format!(
            "{setup} {binding} result = it.{adapter}\n let alias = (result)\n let next = alias.{next}\n print(alias.count())\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let factory = "pub struct Iter<T> { value: T }\npub fn make(xs: &List<i64>) Iter<i64> = Iter { value: 1 }\n";
    let main = "import app.factory\nfn f(xs: &List<i64>) {\n let result = factory.make(xs).map(x => x)\n let alias = result\n let next = alias.filter(x => true)\n print(alias.count())\n}\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "factory", factory)]),
        ["E0701"]
    );
}

#[test]
fn stored_iterator_predicates_require_checked_return_evidence() {
    let setup = "fn make(xs: &List<i64>) Iter<&i64> = xs.iter()\nfn checked(x: &i64) bool { return true }\nfn f(xs: &List<i64>) {\n let it = make(xs)\n";
    for (binding, alias, expected) in [
        (
            "pred = (x: &i64) => { return 1 }",
            "alias = (pred)",
            &["E0701"][..],
        ),
        (
            "pred = (x: &i64) => { if true { return (1, 2) }\n true }",
            "alias: fn(&i64) bool = pred",
            &["E0701"][..],
        ),
        (
            "pred = (x: &i64) => panic(\"stop\")",
            "alias = (pred)",
            NONE.as_slice(),
        ),
        (
            "pred = (x: &i64) => { let nested = () => { return 1 }\n true }",
            "alias = (pred)",
            NONE.as_slice(),
        ),
        ("pred = checked", "alias = (pred)", NONE.as_slice()),
        (
            "pred: fn(&i64) bool = x => { return true }",
            "alias = (pred)",
            NONE.as_slice(),
        ),
    ] {
        let main = format!(
            "{setup} let {binding}\n let {alias}\n let result = it.filter(alias)\n let next = result.map(x => x)\n print(result.count())\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn inferred_std_reads_ignore_unrelated_shadows_and_module_aliases() {
    let shadow = "pub struct String {\n    pub n: i64\n}\npub struct List {\n    pub n: i64\n}\n";
    let factory = "pub fn make() String = \"hello\".toString()\n";
    for import in ["import app.factory", "import app.factory as List"] {
        let alias = if import.ends_with("List") {
            "List"
        } else {
            "factory"
        };
        let main = format!(
            "{import}\nfn f() String {{\n    let s = {alias}.make()\n    let n = s.len()\n    let t = s.trim()\n    s\n}}\n"
        );
        assert_eq!(
            all(&[
                ("app", "main", &main),
                ("app", "factory", factory),
                ("app", "shadow", shadow)
            ]),
            NONE,
            "{import}"
        );
    }
}

#[test]
fn list_module_alias_does_not_shadow_std_list_receiver() {
    assert_eq!(
        all(&[
            (
                "app",
                "main",
                "import app.m as List\nfn f(xs: List<i64>) List<i64> {\n    let n = xs.len()\n    xs\n}\n"
            ),
            ("app", "m", "pub fn g() i64 = 1\n")
        ]),
        NONE
    );
}

#[test]
fn inferred_values_binding_keeps_payload_type() {
    let main = "import app.om\nfn f(m: Map<String, om.O>) {\n    let values = m.values()\n    let selected = values.find(o => o.id == 1)\n    let q = selected!.qty\n}\n";
    assert_eq!(with_o(main), ["E1505"]);
}

#[test]
fn inferred_shared_collection_receivers_keep_payload_types() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"])] {
        for (input, selected) in [
            (format!("List<m.{ty}>"), "(alias).find(p => true)"),
            (format!("Map<String, m.{ty}>"), "alias.values().first()"),
        ] {
            let main = format!(
                "import app.m\nfn f(input: {input}) {{\n let r = (&input)\n let alias = r\n let selected = {selected}\n let n = selected!.n\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{input}"
            );
        }
    }
}

#[test]
fn inferred_shared_collection_lambda_checks_the_element_type() {
    let main = "import app.om\nfn f(o: om.O) {\n let xs = [o]\n let r = &xs\n let found = r.find(p => p.id == true)\n}\n";
    assert_eq!(with_o(main), ["E0401"]);
}

#[test]
fn unresolved_shared_collection_receivers_keep_the_visibility_fallback() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (binding, input) in [("let r = &input", "[]"), ("var r = &input", "[p]")] {
        let main = format!(
            "import app.m\nfn f(p: m.P) {{\n let input = {input}\n {binding}\n let n = r.first()!.n\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            ["E1505"],
            "{binding} with {input}"
        );
    }
}

#[test]
fn inferred_list_binding_types_predicate_and_reuse() {
    let main = "import app.om\nfn f(o: om.O) {\n    let values = [o]\n    let found = values.any(x => x.id == 1)\n    let again = values.any(x => x.id == 2)\n}\n";
    assert_eq!(with_o(main), NONE);
}

#[test]
fn list_predicates_infer_owned_boolean_results() {
    for method in ["any", "all"] {
        for (ty, ret, expected) in [
            ("P", "bool", NONE.as_slice()),
            ("P", "i64", &["E0401"][..]),
            ("Hidden", "bool", &["E1505"][..]),
        ] {
            let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
            let main = format!(
                "import app.m\nfn f(xs: List<m.{ty}>) {ret} {{\n let hit = xs.{method}((p => p.n == 0))\n hit\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn list_predicate_results_require_a_resolved_compatible_callback() {
    let defs = "fn testItem(n: i64) bool = n == 0\nfn stop(n: i64) never = todo()\nfn wrongReturn(n: i64) i64 = n\n";
    for (receiver, args, ret, expected) in [
        ("List<i64>", "testItem", "i64", &["E0401"][..]),
        ("List<i64>", "stop", "i64", &["E0401"][..]),
        ("List<i64>", "wrongReturn", "i64", NONE.as_slice()),
        ("List<i64>", "n => n", "bool", &["E0401"][..]),
        ("List<i64>", "n => s.lines().len()", "i64", NONE.as_slice()),
        ("List<i64>", "callback: n => n", "i64", NONE.as_slice()),
        ("List<i64>", "testItem, ...[]", "i64", NONE.as_slice()),
        ("List<bool>", "testItem", "i64", NONE.as_slice()),
        ("Set<i64>", "testItem", "i64", NONE.as_slice()),
    ] {
        let main = format!("{defs}fn f(xs: {receiver}, s: String) {ret} = xs.any({args})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let custom = format!(
        "{defs}struct Bag {{ n: i64 }}\nimpl Bag {{ fn any(self: &Bag, f: fn(i64) bool) i64 = self.n }}\nfn f(b: Bag) i64 = b.any(testItem)\n"
    );
    assert_eq!(all(&[("app", "main", &custom)]), NONE);
}

#[test]
fn list_position_infers_the_index_payload() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, ret, expected) in [
        ("P", "i64", NONE.as_slice()),
        ("P", "usize", &["E0401"][..]),
        ("Hidden", "i64", &["E1505"][..]),
    ] {
        let main = format!(
            "import app.m\nfn f(xs: &List<m.{ty}>) {ret} {{\n let alias = xs\n let found = alias.iter().position((p => p.n == 0))\n found!\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn list_position_requires_a_resolved_standard_predicate_call() {
    let defs = "fn pick(n: i64) bool = n == 0\nfn wrong(n: i64) i64 = n\n";
    for (receiver, args, expected) in [
        ("List<i64>", "pick", &["E0401"][..]),
        ("List<i64>", "n => n", &["E0401"][..]),
        ("List<i64>", "n => s.lines().len()", NONE.as_slice()),
        ("List<i64>", "wrong", NONE.as_slice()),
        ("List<i64>", "predicate: pick", NONE.as_slice()),
        ("List<i64>", "pick, ...[]", NONE.as_slice()),
        ("List<bool>", "pick", NONE.as_slice()),
        ("Set<i64>", "pick", NONE.as_slice()),
    ] {
        let main = format!("{defs}fn f(xs: {receiver}, s: String) bool = xs.position({args})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let shadowed = format!(
        "{defs}enum Option<T> {{ Value(v: T) }}\nfn f(xs: List<i64>) bool = xs.position(pick)\n"
    );
    assert_eq!(all(&[("app", "main", &shadowed)]), NONE);
    let custom = format!(
        "{defs}struct Bag {{ n: i64 }}\nimpl Bag {{ fn position(self: &Bag, f: fn(i64) bool) i64 = self.n }}\nfn f(b: Bag) i64 = b.position(pick)\n"
    );
    assert_eq!(all(&[("app", "main", &custom)]), NONE);
}

#[test]
fn collection_is_empty_infers_bool_only_for_resolved_zero_argument_calls() {
    for receiver in [
        "List<i64>",
        "&List<i64>",
        "&mut List<i64>",
        "Map<String, i64>",
        "&Map<String, i64>",
        "&mut Map<String, i64>",
    ] {
        for (args, ret, expected) in [
            ("", "bool", NONE.as_slice()),
            ("", "i64", &["E0401"][..]),
            ("1", "i64", NONE.as_slice()),
            ("...[]", "i64", NONE.as_slice()),
            ("value: 1", "i64", NONE.as_slice()),
        ] {
            for body in [
                format!("= xs.isEmpty({args})"),
                format!("{{ let alias = xs\nalias.isEmpty({args}) }}"),
            ] {
                let main = format!("fn f(xs: {receiver}) {ret} {body}\n");
                assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
            }
        }
    }
    let unknown = "fn f(xs: Set<i64>) i64 = xs.isEmpty()\n";
    assert_eq!(all(&[("app", "main", unknown)]), NONE);

    let defs = "pub struct Bag { pub n: i64 }\nimpl Bag { fn isEmpty(self: &Bag) i64 = self.n }\n";
    let std = "fn f(xs: &Map<String, i64>) bool {\n let alias = xs\n alias.isEmpty()\n}\n";
    assert_eq!(all(&[("app", "main", std), ("app", "m", defs)]), NONE);
    let custom = "import app.m\nfn f(xs: m.Bag) i64 = xs.isEmpty()\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn map_contains_key_infers_bool_from_the_resolved_key_type() {
    for (map, arg, ret, expected) in [
        ("Map<String, i64>", "key", "bool", NONE.as_slice()),
        ("Map<String, i64>", "key", "i64", &["E0401"][..]),
        ("Map<i64, f64>", "1", "i64", &["E0401"][..]),
        ("Map<String, i64>", "1", "i64", NONE.as_slice()),
        ("Map<String, i64>", "key: key", "i64", NONE.as_slice()),
        ("Map<String, i64>", "key, ...[]", "i64", NONE.as_slice()),
        ("Map<f64, i64>", "1.0", "i64", NONE.as_slice()),
        ("Set<String>", "key", "i64", NONE.as_slice()),
    ] {
        let main = format!("fn f(m: {map}, key: String) {ret} = m.containsKey({arg})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct Map { pub n: i64 }\nimpl Map { fn containsKey(self: &Map, k: i64) i64 = self.n }\n";
    let standard = "fn f(xs: &Map<i64, i64>) bool {\n let alias = xs\n alias.containsKey(1)\n}\n";
    assert_eq!(all(&[("app", "main", standard), ("app", "m", defs)]), NONE);
    let custom = "import app.m\nfn f(xs: m.Map) i64 = xs.containsKey(1)\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn map_contains_key_distinguishes_defaulted_literals_from_u32_keys() {
    let literal = "fn f(m: Map<u32, i64>) i64 = m.containsKey(1)\n";
    assert_eq!(all(&[("app", "main", literal)]), NONE);
    let typed = "fn f(m: Map<u32, i64>, key: u32) i64 = m.containsKey(key)\n";
    assert_eq!(all(&[("app", "main", typed)]), ["E0401"]);
}

#[test]
fn list_contains_infers_bool_for_a_matching_positional_element() {
    for (list, arg, ret, expected) in [
        ("List<i64>", "1", "bool", NONE.as_slice()),
        ("List<i64>", "1", "i64", &["E0401"][..]),
        ("List<u32>", "key", "i64", &["E0401"][..]),
        ("List<u32>", "1", "i64", NONE.as_slice()),
        ("List<i64>", "true", "i64", NONE.as_slice()),
        ("List<i64>", "value: 1", "i64", NONE.as_slice()),
        ("List<i64>", "1, ...[]", "i64", NONE.as_slice()),
        ("List<f64>", "1.0", "i64", NONE.as_slice()),
        ("Set<i64>", "1", "i64", NONE.as_slice()),
    ] {
        let main = format!("fn f(xs: {list}, key: u32) {ret} = xs.contains({arg})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let iterator = "fn f(xs: List<i64>) i64 { let alias = xs.iter()\n alias.contains(1)\n}\n";
    assert_eq!(all(&[("app", "main", iterator)]), ["E0401"]);
    let defs = "pub struct List { pub n: i64 }\nimpl List { fn contains(self: &List, k: i64) i64 = self.n }\n";
    let standard = "fn f(xs: &List<i64>) bool {\n let alias = xs\n alias.contains(1)\n}\n";
    assert_eq!(all(&[("app", "main", standard), ("app", "m", defs)]), NONE);
    let custom = "import app.m\nfn f(xs: m.List) i64 = xs.contains(1)\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn collection_is_empty_types_list_backed_iterators_and_aliases() {
    for method in ["iter", "intoIter"] {
        for (ret, expected) in [("bool", NONE.as_slice()), ("i64", &["E0401"][..])] {
            let direct = format!("fn f(xs: List<i64>) {ret} = xs.{method}().isEmpty()\n");
            let alias = format!(
                "fn f(xs: List<i64>) {ret} {{\n let it = xs.{method}()\n let alias = it\n alias.isEmpty()\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &direct)]), expected, "{direct}");
            assert_eq!(all(&[("app", "main", &alias)]), expected, "{alias}");
        }
    }
    let unresolved = "fn f(it: Iter<i64>) i64 = it.isEmpty()\n";
    assert_eq!(all(&[("app", "main", unresolved)]), NONE);
}

#[test]
fn string_is_empty_infers_bool_only_for_resolved_zero_argument_calls() {
    for receiver in ["String", "&str", "&String"] {
        for (args, ret, expected) in [
            ("", "bool", NONE.as_slice()),
            ("", "i64", &["E0401"][..]),
            ("1", "i64", NONE.as_slice()),
            ("...[]", "i64", NONE.as_slice()),
        ] {
            let main = format!("fn f(s: {receiver}) {ret} = s.isEmpty({args})\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
    let local = "struct String { n: i64 }\nimpl String { fn isEmpty(self: &String) i64 = self.n }\nfn f(s: String) i64 = s.isEmpty()\nfn literal() i64 = \"\".isEmpty()\n";
    assert_eq!(all(&[("app", "main", local)]), ["E0401"]);
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn isEmpty(self: &String) i64 = self.n }\n";
    let main = "import app.m\nfn std(s: String) bool = s.isEmpty()\nfn custom(s: m.String) i64 = s.isEmpty()\n";
    assert_eq!(all(&[("app", "main", main), ("app", "m", defs)]), ["E1505"]);
}

#[test]
fn string_len_infers_i64_only_for_resolved_zero_argument_calls() {
    for receiver in ["String", "&str", "&String"] {
        for (args, ret, expected) in [
            ("", "i64", NONE.as_slice()),
            ("", "usize", &["E0401"][..]),
            ("1", "bool", NONE.as_slice()),
            ("...[]", "bool", NONE.as_slice()),
        ] {
            let main = format!("fn f(s: {receiver}) {ret} = s.len({args})\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
    let local = "struct String { n: i64 }\nimpl String { fn len(self: &String) i64 = self.n }\nfn f(s: String) bool = s.len()\nfn literal() bool = \"á\".len()\n";
    assert_eq!(all(&[("app", "main", local)]), ["E0401", "E0401"]);
    let defs =
        "pub struct String { pub n: i64 }\nimpl String { fn len(self: &String) i64 = self.n }\n";
    let main =
        "import app.m\nfn std(s: String) i64 = s.len()\nfn custom(s: m.String) i64 = s.len()\n";
    assert_eq!(all(&[("app", "main", main), ("app", "m", defs)]), ["E1505"]);
}

#[test]
fn immutable_shared_string_aliases_retain_the_pointee() {
    for (param, setup, call, ret, expected) in [
        ("String", "let r = &s", "r.len()", "i64", NONE.as_slice()),
        ("String", "let r = &s", "r.len()", "bool", &["E0401"][..]),
        (
            "String",
            "let r = &s\n let alias = r",
            "((alias)).len()",
            "bool",
            &["E0401"][..],
        ),
        ("&String", "let r = s", "r.len()", "bool", &["E0401"][..]),
        (
            "String",
            "let r = &s\n let alias = r",
            "alias.asStr()",
            "bool",
            &["E0401"][..],
        ),
        (
            "String",
            "let r = &s\n let alias = r",
            "\"abc\".startsWith(alias)",
            "i64",
            &["E0401"][..],
        ),
        ("String", "let r = &s", "r.len(1)", "bool", NONE.as_slice()),
        ("String", "var r = &s", "r.len()", "bool", NONE.as_slice()),
        ("String", "var r = &s", "(r).len()", "bool", NONE.as_slice()),
        ("Set<i64>", "let r = &s", "r.len()", "bool", NONE.as_slice()),
    ] {
        let main = format!("fn f(s: {param}) {ret} {{\n {setup}\n {call}\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    for method in ["startsWith", "endsWith"] {
        for (recv, arg, ret, expected) in [
            ("\"abc\"", "alias", "bool", NONE.as_slice()),
            ("(alias)", "(alias)", "bool", NONE.as_slice()),
            ("(alias)", "(alias)", "i64", &["E0401"][..]),
            ("(alias)", "pattern: alias", "i64", NONE.as_slice()),
        ] {
            let main = format!(
                "fn f(s: String) {ret} {{\n let r = &s\n let alias = r\n {recv}.{method}({arg})\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
    let defs =
        "pub struct String { pub n: i64 }\nimpl String { fn len(self: &String) i64 = self.n }\n";
    let std = "import app.m\nfn f(s: String) bool {\n let r = &s\n (r).len()\n}\n";
    assert_eq!(all(&[("app", "main", std), ("app", "m", defs)]), ["E0401"]);
    let custom = "import app.m\nfn f(s: m.String) i64 {\n let r = &s\n (r).len()\n}\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn inline_shared_string_receiver_retains_its_resolved_type() {
    for (param, call, ret, expected) in [
        ("s: String", "(&s).len()", "i64", NONE.as_slice()),
        ("s: String", "((&s)).len()", "bool", &["E0401"][..]),
        ("s: String", "(&s).len()", "usize", &["E0401"][..]),
        ("s: String", "(&(s)).asStr()", "i64", &["E0401"][..]),
        ("s: String", "(&s).len(0)", "bool", NONE.as_slice()),
        ("s: String", "(&s).len(...[])", "bool", NONE.as_slice()),
        ("s: Set<i64>", "(&s).len()", "bool", NONE.as_slice()),
        ("s: String", "(&s.unknown()).len()", "bool", NONE.as_slice()),
    ] {
        let main = format!("fn f({param}) {ret} = {call}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let exclusive = "fn f(s: String) bool {\n var local = s\n (&mut local).len()\n}\n";
    assert_eq!(all(&[("app", "main", exclusive)]), NONE);
    let defs =
        "pub struct String { pub n: i64 }\nimpl String { fn len(self: &String) i64 = self.n }\n";
    let std = "import app.m\nfn f(s: String) bool = (&s).len()\n";
    assert_eq!(all(&[("app", "main", std), ("app", "m", defs)]), ["E0401"]);
    let custom = "import app.m\nfn f(s: m.String) i64 = (&s).len()\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn to_string_infers_owned_results_only_for_resolved_primitive_receivers() {
    for receiver in ["String", "&str", "&String", "i64", "bool"] {
        for (args, ret, expected) in [
            ("", "String", NONE.as_slice()),
            ("", "i64", &["E0401"][..]),
            ("1", "i64", NONE.as_slice()),
            ("...[]", "i64", NONE.as_slice()),
        ] {
            let main = format!("fn f(s: {receiver}) {ret} = s.toString({args})\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
    let literal = "fn f() i64 = 42.toString()\n";
    assert_eq!(all(&[("app", "main", literal)]), ["E0401"]);
    let unresolved = "fn f(s: Set<i64>) i64 = s.toString()\n";
    assert_eq!(all(&[("app", "main", unresolved)]), NONE);
}

#[test]
fn to_string_distinguishes_string_literals_from_a_shadowing_type() {
    let local =
        "struct String { n: i64 }\nimpl String { fn toString(self: &String) i64 = self.n }\n";
    let custom = format!("{local}fn f(s: String) i64 = s.toString()\n");
    assert_eq!(all(&[("app", "main", &custom)]), NONE);
    let literal = format!("{local}fn f() i64 = \"hi\".toString()\n");
    assert_eq!(all(&[("app", "main", &literal)]), ["E0401"]);
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn toString(self: &String) i64 = self.n }\n";
    let std = "import app.m\nfn f(s: String) String = s.toString()\n";
    assert_eq!(all(&[("app", "main", std), ("app", "m", defs)]), NONE);
    let custom = "import app.m\nfn f(s: m.String) i64 = s.toString()\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn string_boundary_predicates_infer_bool_for_a_resolved_pattern() {
    for method in ["startsWith", "endsWith"] {
        for (receiver, arg, ret, expected) in [
            ("String", "\"x\"", "bool", NONE.as_slice()),
            ("&str", "\"x\"", "i64", &["E0401"][..]),
            ("&String", "&pattern", "i64", &["E0401"][..]),
            ("String", "borrowed", "i64", &["E0401"][..]),
            ("&mut String", "\"x\"", "i64", &["E0401"][..]),
            ("&mut String", "borrowed", "i64", &["E0401"][..]),
            ("&mut String", "unknown", "i64", NONE.as_slice()),
            ("&mut String", "prefix: \"x\"", "i64", NONE.as_slice()),
            ("String", "pattern", "i64", NONE.as_slice()),
            ("String", "unknown", "i64", NONE.as_slice()),
            ("String", "prefix: \"x\"", "i64", NONE.as_slice()),
            ("String", "\"x\", ...[]", "i64", NONE.as_slice()),
            ("String", "\"x\", \"y\"", "i64", NONE.as_slice()),
            ("String", "", "i64", NONE.as_slice()),
            ("List<String>", "\"x\"", "i64", NONE.as_slice()),
            ("Set<String>", "\"x\"", "i64", NONE.as_slice()),
        ] {
            let main = format!(
                "fn f(s: {receiver}, pattern: String, borrowed: &String, unknown: &Set<String>) {ret} = s.{method}({arg})\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
        let defs = format!(
            "pub struct String {{ pub n: i64 }}\nimpl String {{ fn {method}(self: &String, p: &str) i64 = self.n }}\n"
        );
        let std = format!("fn f() bool = \"abc\".{method}(\"a\")\n");
        assert_eq!(all(&[("app", "main", &std), ("app", "m", &defs)]), NONE);
        let custom = format!("import app.m\nfn f(s: m.String) i64 = s.{method}(\"a\")\n");
        assert_eq!(
            all(&[("app", "main", &custom), ("app", "m", &defs)]),
            ["E1505"]
        );
    }
}

#[test]
fn string_case_conversion_infers_an_owned_string_for_zero_arguments() {
    for method in ["toUpper", "toLower"] {
        for (receiver, args, ret, expected) in [
            ("String", "", "String", NONE.as_slice()),
            ("String", "", "i64", &["E0401"][..]),
            ("&str", "", "bool", &["E0401"][..]),
            ("&String", "", "i64", &["E0401"][..]),
            ("String", "1", "i64", NONE.as_slice()),
            ("String", "mode: 1", "i64", NONE.as_slice()),
            ("String", "...[]", "i64", NONE.as_slice()),
            ("i64", "", "i64", NONE.as_slice()),
            ("Set<i64>", "", "i64", NONE.as_slice()),
        ] {
            let main = format!("fn f(s: {receiver}) {ret} = s.{method}({args})\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
        let pipe = format!("fn f(s: String) i64 = 1 |> s.{method}()\n");
        assert_eq!(all(&[("app", "main", &pipe)]), NONE);
        let defs = format!(
            "pub struct String {{ pub value: i64 }}\nimpl String {{ fn {method}(self: &String) i64 = self.value }}\n"
        );
        let std = format!("fn f() i64 = \"abc\".{method}()\n");
        assert_eq!(
            all(&[("app", "main", &std), ("app", "m", &defs)]),
            ["E0401"]
        );
        let custom = format!("import app.m\nfn f(s: m.String) i64 = s.{method}()\n");
        assert_eq!(
            all(&[("app", "main", &custom), ("app", "m", &defs)]),
            ["E1505"]
        );
    }
}

#[test]
fn trim_infers_a_borrowed_string_for_resolved_zero_argument_calls() {
    for (receiver, args, ret, expected) in [
        ("&String", "", "&str", NONE.as_slice()),
        ("&String", "", "String", &["E0401"][..]),
        ("&str", "", "i64", &["E0401"][..]),
        ("String", "", "i64", &["E0401"][..]),
        ("String", "0", "i64", NONE.as_slice()),
        ("String", "mode: 0", "i64", NONE.as_slice()),
        ("String", "...[]", "i64", NONE.as_slice()),
        ("Set<i64>", "", "i64", NONE.as_slice()),
    ] {
        let main = format!("fn f(s: {receiver}) {ret} = s.trim({args})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct String { pub value: i64 }\nimpl String { fn trim(self: &String) i64 = self.value }\n";
    let std = "fn f() i64 = \" abc \".trim().len()\n";
    assert_eq!(all(&[("app", "main", std), ("app", "m", defs)]), NONE);
    let wrong_len = "fn f() bool = \" abc \".trim().len()\n";
    assert_eq!(
        all(&[("app", "main", wrong_len), ("app", "m", defs)]),
        ["E0401"]
    );
    let custom = "import app.m\nfn f(s: m.String) i64 = s.trim()\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn as_str_infers_a_view_for_resolved_owned_string_receivers() {
    for (receiver, args, ret, expected) in [
        ("&String", "", "&str", NONE.as_slice()),
        ("&String", "", "String", &["E0401"][..]),
        ("String", "", "i64", &["E0401"][..]),
        ("String", "0", "i64", NONE.as_slice()),
        ("String", "mode: 0", "i64", NONE.as_slice()),
        ("String", "...[]", "i64", NONE.as_slice()),
        ("&str", "", "i64", NONE.as_slice()),
        ("Set<i64>", "", "i64", NONE.as_slice()),
    ] {
        let main = format!("fn f(s: {receiver}) {ret} = s.asStr({args})\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct String { pub value: i64 }\nimpl String { fn asStr(self: &String) i64 = self.value }\n";
    let chained = "import app.m\nfn f(s: String) bool = s.asStr().len()\n";
    assert_eq!(
        all(&[("app", "main", chained), ("app", "m", defs)]),
        ["E0401"]
    );
    let custom = "import app.m\nfn f(s: m.String) i64 = s.asStr()\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn string_bytes_infers_u8_for_direct_for_bindings() {
    for (receiver, iterable, binding, expected) in [
        ("String", "s.bytes()", "u8", NONE.as_slice()),
        ("String", "s.bytes()", "i64", &["E0401"][..]),
        ("&String", "s.bytes()", "i64", &["E0401"][..]),
        ("&str", "(s.bytes())", "bool", &["E0401"][..]),
        ("String", "s.bytes(0)", "i64", NONE.as_slice()),
        ("String", "s.bytes(mode: 0)", "i64", NONE.as_slice()),
        ("String", "s.bytes(...[])", "i64", NONE.as_slice()),
        ("String", "it", "i64", &["E0401"][..]),
        ("Set<i64>", "s.bytes()", "i64", NONE.as_slice()),
    ] {
        let setup = if iterable == "it" {
            "let it = s.bytes()\n"
        } else {
            ""
        };
        let main = format!(
            "fn f(s: {receiver}) {{\n {setup} for byte in {iterable} {{ let n: {binding} = byte }}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn bytes(self: &String) List<i64> = [self.n] }\n";
    let literal = "fn f() { for byte in \"abc\".bytes() { let n: bool = byte } }\n";
    assert_eq!(
        all(&[("app", "main", literal), ("app", "m", defs)]),
        ["E0401"]
    );
    let custom =
        "import app.m\nfn f(s: m.String) { for byte in s.bytes() { let n: i64 = byte } }\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn string_lines_infers_str_for_direct_for_bindings() {
    for (receiver, iterable, setup, tail, expected) in [
        (
            "String",
            "s.lines()",
            "",
            "let n: i64 = line.len()",
            NONE.as_slice(),
        ),
        (
            "&String",
            "s.lines()",
            "",
            "let n: String = line",
            &["E0401"][..],
        ),
        (
            "&str",
            "(s.lines())",
            "",
            "let n: bool = line.len()",
            &["E0401"][..],
        ),
        (
            "String",
            "s.lines(mode: 0)",
            "",
            "let n: i64 = line",
            NONE.as_slice(),
        ),
        (
            "String",
            "s.lines(...[])",
            "",
            "let n: i64 = line",
            NONE.as_slice(),
        ),
        (
            "String",
            "it",
            "let it = s.lines()",
            "let n: i64 = line",
            &["E0401"][..],
        ),
        (
            "Set<i64>",
            "s.lines()",
            "",
            "let n: i64 = line",
            NONE.as_slice(),
        ),
    ] {
        let main =
            format!("fn f(s: {receiver}) {{\n {setup}\n for line in {iterable} {{ {tail} }}\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn lines(self: &String) List<i64> = [self.n] }\n";
    let literal = "fn f() { for line in \"abc\".lines() { let n: i64 = line } }\n";
    assert_eq!(
        all(&[("app", "main", literal), ("app", "m", defs)]),
        ["E0401"]
    );
    let custom =
        "import app.m\nfn f(s: m.String) { for line in s.lines() { let n: i64 = line } }\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn string_chars_infers_char_for_direct_for_bindings() {
    for (param, setup, iterable, ret, expected) in [
        ("String", "", "s.chars()", "char", NONE.as_slice()),
        ("String", "", "s.chars()", "u32", &["E0401"][..]),
        ("&str", "", "(s.chars())", "u8", &["E0401"][..]),
        ("&String", "", "s.chars()", "bool", &["E0401"][..]),
        (
            "String",
            "let alias = &s",
            "((alias).chars())",
            "u32",
            &["E0401"][..],
        ),
        ("String", "", "s.chars(0)", "u32", NONE.as_slice()),
        ("String", "", "s.chars(mode: 0)", "u32", NONE.as_slice()),
        ("String", "", "s.chars(...[])", "u32", NONE.as_slice()),
        ("String", "let it = s.chars()", "it", "u32", &["E0401"][..]),
        ("Set<i64>", "", "s.chars()", "u32", NONE.as_slice()),
    ] {
        let main = format!(
            "fn f(s: {param}) {{\n {setup}\n for c in {iterable} {{ let value: {ret} = c }}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn chars(self: &String) List<i64> = [self.n] }\n";
    let literal = "fn f() { for c in \"é\".chars() { let n: u32 = c } }\n";
    assert_eq!(
        all(&[("app", "main", literal), ("app", "m", defs)]),
        ["E0401"]
    );
    let custom = "import app.m\nfn f(s: m.String) { for c in s.chars() { let n: i64 = c } }\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn for_iterable_resolves_before_loop_and_body_bindings() {
    for (head, body) in [
        ("for s in s.chars()", "let value: u32 = s"),
        ("for c in s.chars()", "let s = false\n let value: u32 = c"),
        ("for xs in xs", "let value: bool = xs"),
        ("for n in xs", "let xs = false\n let value: bool = n"),
        ("for (i, xs) in xs.enumerate()", "let value: bool = xs"),
    ] {
        let main = format!("fn f(s: String, xs: List<i64>) {{\n {head} {{ {body} }}\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
    }
    let main = "fn f(s: String) {\n for s in s.chars() { let ch: char = s }\n}\n";
    assert_eq!(all(&[("app", "main", main)]), NONE);
    let bad_iterable = "fn f() { for n in [true + 1] {} }\n";
    assert_eq!(all(&[("app", "main", bad_iterable)]), ["E0401"]);
}

#[test]
fn split_whitespace_infers_borrowed_str_items_for_direct_calls() {
    for (receiver, iterable, ty, expected) in [
        ("String", "s.splitWhitespace()", "&str", NONE.as_slice()),
        ("String", "s.splitWhitespace()", "String", &["E0401"][..]),
        ("&String", "((s).splitWhitespace())", "i64", &["E0401"][..]),
        ("&str", "s.splitWhitespace()", "bool", &["E0401"][..]),
        (
            "&str",
            "s.splitWhitespace(mode: 0)",
            "bool",
            NONE.as_slice(),
        ),
        ("Set<i64>", "s.splitWhitespace()", "bool", NONE.as_slice()),
        ("String", r#"s.split(",")"#, "bool", &["E0401"][..]),
    ] {
        let main = format!(
            "fn f(s: {receiver}) {{\n for word in {iterable} {{ let value: {ty} = word }}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn splitWhitespace(self: &String) List<i64> = [self.n] }\n";
    let main = "import app.m\nfn f(s: m.String) {\n let it = s.splitWhitespace()\n for word in it { let value: i64 = word }\n}\n";
    assert_eq!(all(&[("app", "main", main), ("app", "m", defs)]), ["E1505"]);
}

#[test]
fn immutable_string_iterator_aliases_retain_items_from_their_initializer() {
    for (method, ty) in [
        ("bytes", "u8"),
        ("chars", "char"),
        ("lines", "&str"),
        ("splitWhitespace", "&str"),
    ] {
        let setup = format!("let r = &s\n let it = ((r).{method}())\n let alias = (it)");
        for (expected_type, expected) in [(ty, NONE.as_slice()), ("bool", &["E0401"][..])] {
            let main = format!(
                "fn f(s: String) {{\n {setup}\n for alias in (alias) {{ let n: {expected_type} = alias }}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
        for (receiver, binding, args) in [
            ("String", "var", ""),
            ("String", "let", "0"),
            ("String", "let", "...[]"),
            ("Set<i64>", "let", ""),
        ] {
            let main = format!(
                "fn f(s: {receiver}) {{\n {binding} it = s.{method}({args})\n let alias = it\n for v in alias {{ let n: bool = v }}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
        }
    }
    let defs = "pub struct String { pub n: i64 }\nimpl String { fn chars(self: &String) List<i64> = [self.n] }\n";
    let custom = "import app.m\nfn f(s: m.String) {\n let it = s.chars()\n for c in it { let n: i64 = c }\n}\n";
    assert_eq!(
        all(&[("app", "main", custom), ("app", "m", defs)]),
        ["E1505"]
    );
}

#[test]
fn enumerate_types_each_named_slot_without_shifting_wildcards() {
    for (receiver, iterable, pattern, tail, expected) in [
        (
            "List<bool>",
            "xs.enumerate()",
            "(_, item)",
            "let n: i64 = item",
            &["E0401"][..],
        ),
        (
            "List<bool>",
            "xs.enumerate()",
            "(i, _)",
            "let n: usize = i",
            &["E0401"][..],
        ),
        (
            "&List<bool>",
            "((xs)).enumerate()",
            "(i, item)",
            "let n: i64 = i\n let b: bool = item",
            NONE.as_slice(),
        ),
        (
            "&List<bool>",
            "((xs)).enumerate()",
            "(_, item)",
            "let n: i64 = item",
            &["E0401"][..],
        ),
        (
            "List<bool>",
            "(&xs).iter().enumerate()",
            "(i, _)",
            "let n: bool = i",
            &["E0401"][..],
        ),
        (
            "List<bool>",
            "xs.enumerate()",
            "(_, _)",
            "",
            NONE.as_slice(),
        ),
        (
            "Set<bool>",
            "((xs.enumerate()))",
            "(_, item)",
            "let n: i64 = item",
            NONE.as_slice(),
        ),
        (
            "List<bool>",
            "xs.enumerate()",
            "((i, j), item)",
            "let n: i64 = item",
            &["E0401", "E0401"][..],
        ),
    ] {
        let main =
            format!("fn f(xs: {receiver}) {{\n for {pattern} in {iterable} {{ {tail} }}\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let defs = "pub struct Public { pub value: bool }\npub struct Hidden { value: bool }\n";
    for (ty, expected) in [("Public", NONE.as_slice()), ("Hidden", &["E1505"][..])] {
        let main = format!(
            "import app.m\nfn f(xs: &List<m.{ty}>) {{\n for (_, item) in (xs).enumerate() {{ let b: bool = item.value }}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main), ("app", "m", defs)]), expected);
    }
}

#[test]
fn written_rebindable_shared_lists_check_known_assignment_sources() {
    for (params, setup, rhs, expected) in [
        (
            "var xs: &List<i64>, ys: &List<i64>",
            "",
            "ys",
            NONE.as_slice(),
        ),
        (
            "var xs: &List<i64>, ys: &List<bool>",
            "",
            "ys",
            &["E0401"][..],
        ),
        (
            "var xs: &List<List<i64>>, ys: List<List<bool>>",
            "",
            "(&ys)",
            &["E0401"][..],
        ),
        (
            "var xs: &List<i64>, ys: List<i64>",
            "",
            "ys",
            &["E0401"][..],
        ),
        ("var xs: &List<i64>", "", "false", &["E0401"][..]),
        ("var xs: &List<i64>", "", "[]", &["E0401"][..]),
        (
            "var xs: &List<i64>",
            "let empty = []",
            "&empty",
            NONE.as_slice(),
        ),
        (
            "var xs: &List<i64>, ys: List<bool>",
            "let shared = &ys",
            "(shared)",
            &["E0401"][..],
        ),
        (
            "var xs: &List<i64>, ys: List<i64>",
            "var other = ys",
            "&mut other",
            &["E0401"][..],
        ),
        (
            "var xs: &List<i64>, ys: &mut List<i64>",
            "",
            "ys",
            &["E0401"][..],
        ),
        (
            "var xs: &List<i64>, ys: Set<bool>",
            "",
            "ys.opaque()",
            NONE.as_slice(),
        ),
        (
            "seed: &List<i64>, ys: List<i64>",
            "var xs: &List<i64> = seed",
            "&ys",
            NONE.as_slice(),
        ),
        (
            "seed: &List<i64>, ys: &List<bool>",
            "var xs: &List<i64> = seed",
            "ys",
            &["E0401"][..],
        ),
        (
            "seed: &List<i64>, ys: &List<bool>",
            "var xs = seed",
            "ys",
            NONE.as_slice(),
        ),
    ] {
        let main = format!("fn f({params}) {{\n {setup}\n (xs) = {rhs}\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let generic = "fn g<T>(var xs: &List<T>, ys: &List<T>) {\n xs = ys\n}\n";
    assert_eq!(all(&[("app", "main", generic)]), NONE);
    let generic_mismatch = "fn g<T, U>(var xs: &List<T>, ys: &List<U>) {\n xs = ys\n}\n";
    assert_eq!(all(&[("app", "main", generic_mismatch)]), ["E0401"]);
    let generic_unknown = "fn g<T>(var xs: &List<T>, ys: &List<Set<i64>>) {\n xs = ys\n}\n";
    assert_eq!(all(&[("app", "main", generic_unknown)]), NONE);
    let lambda = "fn f(ys: &List<bool>) {\n let set = (var xs: &List<i64>) => { xs = ys }\n}\n";
    assert_eq!(all(&[("app", "main", lambda)]), ["E0401"]);
    let method =
        "fn g<T>(var xs: &List<T>, ys: &List<T>) List<T> {\n xs = ys\n xs.filter(x => true)\n}\n";
    assert_eq!(all(&[("app", "main", method)]), NONE);
}

#[test]
fn shared_list_assignment_preserves_written_sequence_identity() {
    for (target, source, setup, value, errors) in [
        ("List<i64>", "&[2]i64", "", "ys", &["E0401"][..]),
        ("List<i64>", "&[]i64", "", "ys", &["E0401"][..]),
        ("List<i64>", "[2]i64", "", "(&ys)", &["E0401"][..]),
        (
            "List<i64>",
            "[]i64",
            "let alias = &ys",
            "(alias)",
            &["E0401"][..],
        ),
        ("[2]i64", "&List<bool>", "", "ys", NONE.as_slice()),
        ("[]i64", "&List<bool>", "", "ys", NONE.as_slice()),
        ("List<List<i64>>", "&List<[2]i64>", "", "ys", &["E0401"][..]),
        (
            "List<[]i64>",
            "&List<List<i64>>",
            "",
            "ys",
            &["E0703", "E0401"][..],
        ),
        (
            "List<[]i64>",
            "&List<[]i64>",
            "",
            "ys",
            &["E0703", "E0703"][..],
        ),
        (
            "List<List<i64>>",
            "[2]i64",
            "let nested = [ys]\n let r = &nested",
            "r",
            &["E0401"][..],
        ),
        ("List<[2]i64>", "&List<[3]i64>", "", "ys", &["E0401"][..]),
        ("List<[2]i64>", "&List<[2]i64>", "", "ys", NONE.as_slice()),
    ] {
        let main =
            format!("fn f(var xs: &{target}, ys: {source}) {{\n {setup}\n xs = {value}\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), errors, "{main}");
    }
    for sequence in ["[2]i64", "[]i64"] {
        let params = format!("seed: &{sequence}, ys: &List<bool>");
        let main = format!("fn f({params}) {{\n var xs: &{sequence} = seed\n xs = ys\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
    }
}

#[test]
fn shared_list_assignment_requires_known_element_identity() {
    for (target, source, errors) in [
        ("List<E!i64>", "List<i64>", &["E0401"][..]),
        ("List<i64>", "List<E!i64>", &["E0401"][..]),
        ("List<List<E!i64>>", "List<List<i64>>", &["E0401"][..]),
        ("List<E|F!i64>", "List<E!i64>", &["E0401"][..]),
        ("List<E|F!i64>", "List<F|E!i64>", NONE.as_slice()),
        ("List<List<E!i64>>", "List<List<E!i64>>", NONE.as_slice()),
    ] {
        let main = format!(
            "error E {{ A }}\nerror F {{ B }}\nfn f(var xs: &{target}, ys: &{source}) {{\n xs = ys\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), errors, "{main}");
    }
}

#[test]
fn shared_list_assignment_keeps_sequence_evidence_inside_resolved_elements() {
    for wrapper in [
        "Option<_>",
        "Map<_, bool>",
        "Map<bool, _>",
        "E!_",
        "E!(_)",
        "Option<Map<bool, E!_>>",
    ] {
        for (left, right) in [
            ("List<i64>", "[]i64"),
            ("List<i64>", "[2]i64"),
            ("[]i64", "[2]i64"),
            ("[2]i64", "[3]i64"),
        ] {
            for (target, source) in [(left, right), (right, left), (left, left), (right, right)] {
                let target_type = wrapper.replace('_', target);
                let source_type = wrapper.replace('_', source);
                let signature = format!(
                    "error E {{ A }}\nfn f(var xs: &List<{target_type}>, ys: &List<{source_type}>)"
                );
                // Slices can independently trigger the collection borrow check.
                let baseline = format!("{signature} {{}}\n");
                let mut expected = all(&[("app", "main", &baseline)]);
                assert!(expected.iter().all(|code| *code == "E0703"), "{baseline}");
                if target != source {
                    expected.push("E0401");
                }
                let main = format!("{signature} {{\n let alias = (ys)\n xs = alias\n}}\n");
                assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
            }
        }
    }
}

#[test]
fn wrapped_sequence_evidence_applies_only_to_shared_list_assignment() {
    let main = "fn accept(xs: &List<Option<[2]i64>>) {}
fn f(ys: &List<Option<[3]i64>>, owned: List<Option<[3]i64>>) {
 let initial: &List<Option<[2]i64>> = ys
 accept(xs: ys)
 var target: &List<Option<[2]i64>> = initial
 let alias = owned
 target = &alias
}
";
    let result = check_package(&pkg(&[("app", "main", main)]));
    let [diagnostic] = result[0].diagnostics.as_slice() else {
        panic!(
            "expected one assignment diagnostic, got {:?}",
            result[0].diagnostics
        );
    };
    assert_eq!(diagnostic.code, "E0401");
    assert_eq!(&main[diagnostic.span.clone()], "&alias");
    assert_eq!(
        diagnostic.message,
        "mismatched types: expected &List<Option<[2]i64>>, found &List<Option<[3]i64>>"
    );
}

#[test]
fn shared_list_assignment_retains_exclusive_mode_through_immutable_aliases() {
    for (parameter, setup) in [
        ("ys: &mut List<i64>", "let first = ys"),
        ("ys: List<i64>", "var local = ys\n let first = &mut local"),
    ] {
        let main = format!(
            "fn f(var xs: &List<i64>, {parameter}) {{\n {setup}\n let alias = (first)\n xs = (alias)\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
    }
}

#[test]
fn parenthesized_enumerate_types_the_non_wildcard_slot() {
    for (receiver, pattern, valid, mismatch) in [
        ("xs", "(_, item)", "let b: bool = item", "let n: i64 = item"),
        (
            "xs.iter()",
            "(index, _)",
            "let n: i64 = index",
            "let b: bool = index",
        ),
    ] {
        for (body, expected) in [(valid, NONE.as_slice()), (mismatch, &["E0401"][..])] {
            let main = format!(
                "fn f(xs: &List<bool>) {{\n for {pattern} in (({receiver}.enumerate())) {{ {body} }}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn enumerate_argument_forms_only_type_the_zero_argument_pair() {
    let tail = "let wrong_index: bool = i\n let wrong_item: i64 = item";
    for (args, expected) in [
        ("", &["E0401", "E0401"][..]),
        ("0", NONE.as_slice()),
        ("start: 0", NONE.as_slice()),
        ("...start", NONE.as_slice()),
    ] {
        for iterable in [
            format!("xs.enumerate({args})"),
            format!("(xs).iter().enumerate({args})"),
            format!("((xs.iter().enumerate({args})))"),
        ] {
            let main = format!(
                "fn f(xs: &List<bool>, start: List<i64>) {{\n for (i, item) in {iterable} {{ {tail} }}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
    let visible =
        "pub struct P { n: i64 }\nimpl P { pub fn enumerate(self: &P, start: i64) bool = true }\n";
    let hidden = visible.replace("pub fn", "fn");
    let main = format!(
        "import app.m\nfn f(xs: &m.P) {{\n for (i, item) in (xs.enumerate(0)) {{ {tail} }}\n}}\n"
    );
    assert_eq!(
        all(&[("app", "main", &main), ("app", "m", visible)]),
        ["E0401"]
    );
    assert_eq!(
        all(&[("app", "main", &main), ("app", "m", &hidden)]),
        ["E0401", "E1505"]
    );
}

#[test]
fn inferred_list_binding_keeps_loop_and_find_payload() {
    for body in [
        "for x in values { let q = x.qty }",
        "let selected = values.find(x => x.id == 1)\n    let q = selected!.qty",
    ] {
        let main =
            format!("import app.om\nfn f(o: om.O) {{\n    let values = [o]\n    {body}\n}}\n");
        assert_eq!(with_o(&main), ["E1505"], "{body}");
    }
}

#[test]
fn inferred_list_rejects_incompatible_elements() {
    let defs = "pub struct A { pub n: i64 }\npub struct B { n: i64 }\n";
    for elems in ["a, b", "b, a", "a, true", "true, a"] {
        let main = format!("import app.m\nfn f(a: m.A, b: m.B) {{ let xs = [{elems}] }}\n");
        assert!(
            all(&[("app", "main", &main), ("app", "m", defs)]).contains(&"E0401"),
            "{elems}"
        );
    }
}

#[test]
fn inferred_list_loop_predicates_preserve_reuse() {
    let main = "import app.om\nfn f(o: om.O) {\n let xs = [o]\n for i in 0..2 {\n let a = xs.any(x => x.id == i)\n let b = xs.find(x => x.id == i)\n }\n let c = xs.any(x => x.id == 0)\n}\n";
    assert_eq!(with_o(main), NONE);
}

#[test]
fn inferred_list_noncopy_payload_still_moves() {
    let main =
        "import app.om\nfn consume(o: om.O) {}\nfn f(o: om.O) { let xs = [o]\n consume(xs[0])\n}\n";
    assert!(with_o(main).contains(&"E0702"));
}

#[test]
fn inferred_user_list_consuming_impl_stays_strict() {
    let main = "struct List { n: i64 }\nimpl List { fn any(self: List) bool = true }\nfn f() { let xs = List { n: 1 }\n let a = xs.any()\n let b = xs.any()\n}\n";
    assert!(all(&[("app", "main", main)]).contains(&"E0701"));
}

#[test]
fn inferred_list_recursive_shape_compatibility() {
    for literal in [
        "[1, [2]]",
        "[[2], 1]",
        "[[1, [2]]]",
        "[[[2], 1]]",
        "[[1], [[2]]]",
        "[[[2]], [1]]",
    ] {
        let main = format!("fn f() {{ let xs = {literal} }}\n");
        assert!(
            all(&[("app", "main", &main)]).contains(&"E0401"),
            "{literal}"
        );
    }
    for literal in [
        "[[1], [2]]",
        "[[[1]], [[2]]]",
        "[]",
        "[[], [1]]",
        "[[1], []]",
    ] {
        let main = format!("fn f() {{ let xs = {literal} }}\n");
        assert_eq!(all(&[("app", "main", &main)]), NONE, "{literal}");
    }
}

#[test]
fn inferred_list_branch_results_preserve_known_shapes() {
    for (left, right, tail, expected) in [
        ("[1]", "false", "let n: i64 = items", &["E0401"][..]),
        ("false", "[1]", "let n: i64 = items", &["E0401"][..]),
        ("[[1]]", "[[false]]", "", &["E0401"][..]),
        ("[[1]]", "[1]", "", &["E0401"][..]),
        (
            "[[1]]",
            "[[2]]",
            "let n: bool = items[0][0]",
            &["E0401"][..],
        ),
        (
            "[[1]]",
            "[[2]]",
            "let n: i64 = items[0][0]",
            NONE.as_slice(),
        ),
        ("[1]", "todo()", "let n: bool = items[0]", &["E0401"][..]),
        ("todo()", "[1]", "let n: i64 = items[0]", NONE.as_slice()),
        ("[]", "[1]", "accept(items)", NONE.as_slice()),
        ("[1]", "[]", "accept(items)", NONE.as_slice()),
        ("[]", "[]", "", NONE.as_slice()),
        (
            "[1]",
            "opaque.value()",
            "let n: bool = items",
            NONE.as_slice(),
        ),
    ] {
        for expr in [
            format!("if b {{ {left} }} else {{ {right} }}"),
            format!("match side {{ Left => {left}, Right => {right} }}"),
        ] {
            let main = format!(
                "enum Side {{ Left, Right }}\nfn accept(xs: List<i64>) {{}}\nfn f(b: bool, side: Side, opaque: Set<i64>) {{\n let items = {expr}\n {tail}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn inferred_union_and_list_arms_require_a_join_in_both_orders() {
    let defs = "error E { Bad }\nenum Side { Left, Right }\n";
    for (left, right) in [("fallible", "[1]"), ("[1]", "fallible")] {
        for expr in [
            format!("if b {{ {left} }} else {{ {right} }}"),
            format!("match side {{ Left => {left}, Right => {right} }}"),
        ] {
            let head = format!("{defs}fn f(b: bool, side: Side, fallible: E!List<i64>)");
            let inferred = format!("{head} {{ let items = {expr} }}\n");
            assert_eq!(all(&[("app", "main", &inferred)]), ["E0401"], "{inferred}");
            let explicit = format!("{head} E!List<i64> = {expr}\n");
            assert_eq!(all(&[("app", "main", &explicit)]), NONE, "{explicit}");
        }
    }
}

#[test]
fn unknown_match_arms_do_not_hide_known_list_conflicts() {
    for (left, right) in [("[1]", "false"), ("[[1]]", "[[false]]")] {
        for middle in ["opaque.value()", "[]"] {
            for arms in [
                [left, middle, right],
                [right, middle, left],
                [middle, left, right],
                [middle, right, left],
                [left, right, middle],
                [right, left, middle],
            ] {
                let [a, b, c] = arms;
                let main = format!(
                    "enum Side {{ A, B, C }}\nfn f(side: Side, opaque: Set<i64>) {{\n let items = match side {{ A => {a}, B => {b}, C => {c} }}\n}}\n"
                );
                assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
            }
        }
    }
    let nested_unknown = "enum Side { A, B, C }\nfn f(side: Side, unknown: List<List<Set<i64>>>) {\n let items = match side { A => [[1]], B => unknown, C => [[false]] }\n}\n";
    assert_eq!(all(&[("app", "main", nested_unknown)]), ["E0401"]);
    for (middle, tail) in [
        ("opaque.value()", "let n: bool = items"),
        ("[]", "let n: bool = items"),
        ("todo()", "let n: i64 = items[0][0]"),
    ] {
        let main = format!(
            "enum Side {{ A, B, C }}\nfn f(side: Side, opaque: Set<i64>) {{\n let items = match side {{ A => [[1]], B => {middle}, C => [[2]] }}\n {tail}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
    }
    let scalar_fallback = "enum Side { A, B, C }\nfn f(side: Side, opaque: Set<i64>) {\n let item = match side { A => 1, B => opaque.value(), C => false }\n let n: String = item\n}\n";
    assert_eq!(all(&[("app", "main", scalar_fallback)]), NONE);
}

#[test]
fn scalar_match_preserves_known_list_arm_shapes() {
    for (a, b, tail, expected) in [
        ("[1]", "false", "", &["E0401"][..]),
        ("false", "[1]", "", &["E0401"][..]),
        ("[[1]]", "[[false]]", "", &["E0401"][..]),
        (
            "[[1]]",
            "[[2]]",
            "let n: bool = items[0][0]",
            &["E0401"][..],
        ),
        (
            "[[1]]",
            "[[2]]",
            "let n: i64 = items[0][0]",
            NONE.as_slice(),
        ),
        ("[1]", "todo()", "let n: i64 = items[0]", NONE.as_slice()),
        ("todo()", "[1]", "let n: bool = items[0]", &["E0401"][..]),
        ("[]", "[1]", "let n: bool = items", NONE.as_slice()),
        ("[1]", "[]", "let n: bool = items", NONE.as_slice()),
        ("[]", "[]", "", NONE.as_slice()),
        (
            "opaque.value()",
            "[1]",
            "let n: bool = items",
            NONE.as_slice(),
        ),
        ("1", "false", "let n: String = items", &["E0401"][..]),
    ] {
        let main = format!(
            "fn f(b: bool, opaque: Set<i64>) {{\n let items = match b {{ true => {a}, false => {b} }}\n {tail}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn scalar_match_list_conflicts_survive_opaque_guarded_arms() {
    for (a, b) in [("[1]", "false"), ("[[1]]", "[[false]]")] {
        for unknown in ["[]", "opaque.value()", "unknown"] {
            for [x, y, z] in [
                [a, unknown, b],
                [b, unknown, a],
                [unknown, a, b],
                [unknown, b, a],
                [a, b, unknown],
                [b, a, unknown],
            ] {
                // A partially known nested list agrees in shape with the
                // nested lists, so it must not erase their item conflict.
                if unknown == "unknown" && a == "[1]" {
                    continue;
                }
                let main = format!(
                    "fn f(n: i64, b: bool, opaque: Set<i64>, unknown: List<List<Set<i64>>>) {{\n let items = match n {{ 0 if b => {x}, 1 => {y}, _ => {z} }}\n}}\n"
                );
                assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
            }
        }
    }
}

#[test]
fn scalar_match_list_join_preserves_pattern_and_union_checks() {
    let invalid = "fn f(b: bool) {\n let items = match b { Some(n) => [1], _ => false }\n}\n";
    assert_eq!(all(&[("app", "main", invalid)]), ["E0501"]);
    let partial =
        "fn f(b: bool) {\n let items = match b { true => [1] }\n let n: i64 = items[0]\n}\n";
    assert_eq!(all(&[("app", "main", partial)]), ["E0501"]);
    let opaque =
        "fn f(s: Set<i64>) {\n let items = match s.value() { _ => [1] }\n let n: bool = items\n}\n";
    assert_eq!(all(&[("app", "main", opaque)]), ["E0401"]);
    let expected = "error E { Bad }\nfn f(b: bool, x: E!List<i64>) E!List<i64> = match b { true => x, false => [1] }\n";
    assert_eq!(all(&[("app", "main", expected)]), NONE);
}

#[test]
fn inferred_loop_breaks_preserve_known_list_shapes() {
    for (a, b, tail, expected) in [
        ("[1]", "false", "let n: i64 = items", &["E0401"][..]),
        ("false", "[1]", "", &["E0401"][..]),
        ("[1]", "[false]", "", &["E0401"][..]),
        ("[[1]]", "[[false]]", "", &["E0401"][..]),
        ("[[1]]", "[1]", "", &["E0401"][..]),
        (
            "[[1]]",
            "[[2]]",
            "let n: bool = items[0][0]",
            &["E0401"][..],
        ),
        (
            "[[1]]",
            "[[2]]",
            "let n: i64 = items[0][0]",
            NONE.as_slice(),
        ),
        ("[1]", "[]", "let n: bool = items", NONE.as_slice()),
        (
            "opaque.value()",
            "[1]",
            "let n: bool = items",
            NONE.as_slice(),
        ),
        ("todo()", "[1]", "let n: i64 = items[0]", NONE.as_slice()),
    ] {
        let main = format!(
            "fn f(b: bool, opaque: Set<i64>) {{\n let items = loop {{ if b {{ break {a} }}\n break {b} }}\n {tail}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
}

#[test]
fn opaque_loop_breaks_do_not_hide_known_list_conflicts() {
    for (a, b) in [("[1]", "false"), ("[[1]]", "[[false]]")] {
        for unknown in ["[]", "opaque.value()"] {
            for [x, y, z] in [
                [a, unknown, b],
                [b, unknown, a],
                [unknown, a, b],
                [unknown, b, a],
                [a, b, unknown],
                [b, a, unknown],
            ] {
                let main = format!(
                    "fn f(first: bool, second: bool, opaque: Set<i64>) {{\n let items = loop {{\n if first {{ break {x} }}\n if second {{ break {y} }}\n break {z}\n }}\n}}\n"
                );
                assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
            }
        }
    }
    let nested_unknown = "fn f(first: bool, second: bool, unknown: List<List<Set<i64>>>) {\n let items = loop { if first { break [[1]] }\n if second { break unknown }\n break [[false]] }\n}\n";
    assert_eq!(all(&[("app", "main", nested_unknown)]), ["E0401"]);
}

#[test]
fn list_loop_breaks_keep_target_and_expected_type_rules() {
    for main in [
        "fn f() {\n let outer = loop {\n let inner = loop { break false }\n let b: bool = inner\n break [1]\n }\n let n: i64 = outer[0]\n}\n",
        "fn f() {\n let outer = loop {\n while true { break }\n let inner = loop { break }\n let unit: void = inner\n break [1]\n }\n let n: i64 = outer[0]\n}\n",
        "fn f() i64 = loop { continue }\n",
    ] {
        assert_eq!(all(&[("app", "main", main)]), NONE, "{main}");
    }
    let defs = "error E { Bad }\n";
    for (a, b) in [("[1]", "fallible"), ("fallible", "[1]")] {
        let expr = format!("loop {{ if pick {{ break {a} }}\n break {b} }}");
        let head = format!("{defs}fn f(pick: bool, fallible: E!List<i64>)");
        let expected = format!("{head} E!List<i64> = {expr}\n");
        assert_eq!(all(&[("app", "main", &expected)]), NONE, "{expected}");
        let inferred = format!("{head} {{ let items = {expr} }}\n");
        assert_eq!(all(&[("app", "main", &inferred)]), ["E0401"], "{inferred}");
    }
    let invalid =
        "error E { Bad }\nfn f(b: bool) E!List<i64> = loop { if b { break [1] }\n break false }\n";
    assert_eq!(all(&[("app", "main", invalid)]), ["E0401"]);
}

#[test]
fn loop_bare_breaks_join_as_void_in_both_orders() {
    for (first, last) in [("break", "break [1]"), ("break [1]", "break")] {
        let main = format!(
            "fn f(b: bool) {{\n let value = loop {{ if b {{ {first} }}\n {last}\n }}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
    }
}

#[test]
fn unrelated_breaks_do_not_make_an_outer_loop_return() {
    for nested in [
        "let inner = loop { break }",
        "while true { break }",
        "for i in 0..1 { break }",
        "let closure = () => loop { break }",
    ] {
        let main = format!("fn f() bool = loop {{\n {nested}\n continue\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
    }
    for expected in ["bool", "E!List<i64>"] {
        let main = format!("error E {{ Bad }}\nfn f() {expected} = loop {{ break todo() }}\n");
        assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
    }
}

#[test]
fn explicit_union_checks_loop_exits_even_when_the_join_is_unknown() {
    for unknown in ["[]", "opaque.value()"] {
        for [a, b, c] in [
            ["[1]", unknown, "[false]"],
            ["[false]", unknown, "[1]"],
            [unknown, "[false]", "[1]"],
            [unknown, "[1]", "[false]"],
        ] {
            let main = format!(
                "error E {{ Bad }}\nfn f(first: bool, second: bool, opaque: Set<i64>) E!List<i64> = loop {{\n if first {{ break {a} }}\n if second {{ break {b} }}\n break {c}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
        }
        for (a, b) in [("[false]", unknown), (unknown, "[false]")] {
            let main = format!(
                "error E {{ Bad }}\nfn f(b: bool, opaque: Set<i64>) E!List<i64> = loop {{\n if b {{ break {a} }}\n break {b}\n}}\n"
            );
            assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
        }
        let positive = format!(
            "error E {{ Bad }}\nfn f(first: bool, second: bool, opaque: Set<i64>, fallible: E!List<i64>) E!List<i64> = loop {{\n if first {{ break {unknown} }}\n if second {{ break fallible }}\n break [1]\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &positive)]), NONE, "{positive}");
    }
    let empty = "error E { Bad }\nfn f() E!void = loop { break }\n";
    assert_eq!(all(&[("app", "main", empty)]), NONE);
}

#[test]
fn agreeing_list_branches_preserve_element_visibility() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"][..])] {
        let main = format!(
            "import app.m\nfn f(b: bool, a: List<m.{ty}>, c: List<m.{ty}>) {{\n let items = if b {{ a }} else {{ c }}\n for item in items {{ let n: i64 = item.n }}\n}}\n"
        );
        assert_eq!(all(&[("app", "main", &main), ("app", "m", defs)]), expected);
    }
}

#[test]
fn resolved_values_bindings_keep_lambda_and_payload_identity() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, expected) in [("P", false), ("Hidden", true)] {
        for body in [
            "let selected = mapped.find(x => x.n == 1)",
            "let selected = mapped.find(x => true)\n let payload = selected!\n let n = payload.n",
        ] {
            let main = format!(
                "import app.m\nfn f(xs: Map<String, m.{ty}>) {{\n let values = xs.values()\n let mapped = values.map(x => x)\n {body}\n}}\n"
            );
            let got = all(&[("app", "main", &main), ("app", "m", defs)]);
            assert_eq!(got.contains(&"E1505"), expected, "{ty}: {body}: {got:?}");
            if !expected {
                assert_eq!(got, NONE);
            }
        }
    }
}

#[test]
fn checked_map_and_option_results_supply_local_types() {
    for (parameters, bind, result) in [
        (
            "m: Map<i64, bool>",
            "let values = m.values()",
            "values.first()!",
        ),
        (
            "m: &Map<i64, bool>",
            "let alias = m\n let keys = (alias).keys()",
            "keys.map(k => k == 0).first()!",
        ),
        ("m: Map<i64, bool>", "let item = (&m).get(0)", "item!"),
        (
            "o: Option<i64>",
            "let mapped = o.map(n => n == 0)",
            "mapped!",
        ),
        (
            "o: Option<i64>",
            "let mapped = o.andThen(n => Some(n == 0))",
            "mapped!",
        ),
        (
            "o: Option<bool>",
            "let recovered = o.orElse(() => Some(false))",
            "recovered!",
        ),
    ] {
        for (ty, expected) in [("bool", NONE.as_slice()), ("i64", &["E0401"][..])] {
            let main = format!("fn f({parameters}) {ty} {{\n {bind}\n {result}\n}}\n");
            let results = check_package(&pkg(&[("app", "main", &main)]));
            let diagnostics = &results[0].diagnostics;
            let codes: Vec<_> = diagnostics.iter().map(|d| d.code).collect();
            assert_eq!(codes, expected, "{main} {diagnostics:?}");
        }
    }
}

#[test]
fn checked_map_value_lookups_use_their_resolved_declaration() {
    let model = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }";
    for (param, init, method) in [
        ("input: Map<String, model.Value>", "var map = input", "get"),
        (
            "input: Map<String, model.Value>",
            "var map = input",
            "getMut",
        ),
        ("map: &Map<String, model.Value>", "", "get"),
        ("map: &mut Map<String, model.Value>", "", "get"),
        ("map: &mut Map<String, model.Value>", "", "getMut"),
        ("var map: &mut Map<String, model.Value>", "", "getMut"),
    ] {
        for (value, ty, expected) in [
            ("P", "i64", NONE.as_slice()),
            ("P", "bool", &["E0401"]),
            ("Hidden", "i64", &["E1505"]),
        ] {
            for lookup in [
                format!("let n: {ty} = map.{method}(key)!.n"),
                format!("let holder = map.{method}(key)\n let n: {ty} = holder.unwrap().n"),
                format!("if let Some(item) = map.{method}(key) {{ let n: {ty} = item.n }}"),
            ] {
                let parameter = param.replace("model.Value", &format!("model.{value}"));
                let lookup = lookup.replace("map.", "alias.");
                let binding = if param.starts_with("input:") && method == "getMut" {
                    "var"
                } else {
                    "let"
                };
                let main = format!(
                    "import app.model\nfn f({parameter}, key: String) {{\n {init}\n {binding} alias = map\n {lookup}\n}}"
                );
                assert_eq!(
                    all(&[("app", "main", &main), ("app", "model", model)]),
                    expected,
                    "{main}"
                );
            }
        }
    }
}

#[test]
fn unproved_map_value_lookups_keep_strict_visibility() {
    for (declaration, parameter, init, lookup) in [
        ("", "map: &mut Map<i8, om.O>", "", "map.get(128)"),
        ("", "map: &mut Map<i8, om.O>", "", "map.getMut(true)"),
        ("", "map: &mut Map<i8, om.O>", "", "map.get(index: 0)"),
        ("", "map: &mut Map<i8, om.O>", "", "map.get(0, 1)"),
        (
            "",
            "var map: &mut Map<i8, om.O>, other: &mut Map<i8, om.O>",
            "map = other",
            "map.get(0)",
        ),
        (
            "struct Map<K, V> { value: V }",
            "map: &mut Map<i8, om.O>",
            "",
            "map.get(0)",
        ),
        (
            "enum Option<T> { Some(value: T), None }",
            "map: &mut Map<i8, om.O>",
            "",
            "map.getMut(0)",
        ),
    ] {
        let main = format!(
            "import app.om\n{declaration}\nfn f({parameter}) {{\n {init}\n let n = {lookup}.unwrap().id\n}}"
        );
        assert_eq!(
            all(&[
                ("app", "main", &main),
                ("app", "om", OM),
                ("app", "other", "pub struct Other { id: i64 }"),
            ]),
            ["E1505"],
            "{main}"
        );
    }
    let mismatch =
        "import app.om\nfn f(map: &mut Map<i8, om.O>) { let alias: &mut Map<bool, om.O> = map }";
    assert_eq!(with_o(mismatch), ["E0401"]);
}

#[test]
fn checked_map_and_option_chains_require_supported_arguments() {
    for (parameters, supported, unsupported) in [
        (
            "m: Map<bool, i64>",
            "m.keys().first()!",
            "m.keys(0).first()!",
        ),
        (
            "m: Map<i64, bool>",
            "m.values().first()!",
            "m.values(...[]).first()!",
        ),
        (
            "m: &Map<i64, bool>",
            "(m).get(0).unwrap()",
            "(m).get(key: 0).unwrap()",
        ),
        (
            "input: Map<i64, bool>",
            "{ var m = input\n m.getMut(0)! }",
            "{ var m = input\n m.getMut(false)! }",
        ),
        (
            "m: Map<i64, bool>",
            "m.containsKey(0).clone()",
            "m.containsKey(key: 0).clone()",
        ),
        (
            "m: Map<i64, bool>",
            "m.isEmpty().clone()",
            "m.isEmpty(0).clone()",
        ),
        (
            "o: Option<i64>",
            "o.isSome().clone()",
            "o.isSome(...[]).clone()",
        ),
        (
            "o: Option<bool>",
            "o.filter((x => x)).unwrap()",
            "o.filter(x => 0).unwrap()",
        ),
        (
            "o: Option<bool>",
            "o.filter(x => x)!",
            "o.filter(pred: x => x)!",
        ),
        (
            "o: Option<i64>",
            "o.map(x => x == 0)!",
            "o.map(x => x == 0, 0)!",
        ),
        (
            "o: Option<i64>",
            "o.andThen(x => Some(x == 0))!",
            "o.andThen(x => x == 0)!",
        ),
        (
            "o: Option<bool>",
            "o.orElse(() => Some(false))!",
            "o.orElse(f: () => Some(false))!",
        ),
        (
            "o: Option<bool>",
            "o.unwrapOrElse(() => false).clone()",
            "o.unwrapOrElse(false).clone()",
        ),
        (
            "o: Option<bool>",
            "o.unwrapOr(false).clone()",
            "o.unwrapOr(0).clone()",
        ),
        (
            "o: Option<bool>",
            r#"o.expect("value").clone()"#,
            "o.expect(0).clone()",
        ),
        (
            "o: Option<bool>",
            "o.unwrap().clone()",
            "o.unwrap(0).clone()",
        ),
        ("o: Option<bool>", "o.okOr(Fail.Missing)!", "o.okOr(false)!"),
    ] {
        for (call, ty, expected) in [
            (supported, "bool", NONE.as_slice()),
            (supported, "i64", &["E0401"][..]),
            (unsupported, "i64", NONE.as_slice()),
        ] {
            let main = format!("error Fail {{ Missing }}\nfn f({parameters}) {ty} = {call}\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn checked_chains_require_integer_literal_width_evidence() {
    for (parameters, call, result, wrong_result, fitting, out_of_range) in [
        (
            "m: &Map<i8, bool>",
            "m.get(@).unwrap()",
            "bool",
            "i64",
            "-128",
            "-129",
        ),
        (
            "input: Map<u8, bool>",
            "{ var m = input\n m.getMut(@)! }",
            "bool",
            "i64",
            "255",
            "256",
        ),
        (
            "o: Option<i8>",
            "o.unwrapOr(@).clone()",
            "i8",
            "bool",
            "(127)",
            "(128)",
        ),
        (
            "o: Option<u8>",
            "o.unwrapOrElse(() => (@)).clone()",
            "u8",
            "bool",
            "255",
            "256",
        ),
        (
            "xs: List<i8>",
            "xs.reduce((a, b) => (@)).unwrap()",
            "i8",
            "bool",
            "127",
            "128",
        ),
        (
            "m: Map<i64, bool>",
            "m.containsKey(@).clone()",
            "bool",
            "i64",
            "9223372036854775807",
            "9223372036854775808",
        ),
        (
            "xs: List<i64>",
            "xs.contains(@).clone()",
            "bool",
            "i64",
            "9223372036854775807",
            "9223372036854775808",
        ),
    ] {
        for (operand, ty, expected) in [
            (fitting, result, NONE.as_slice()),
            (fitting, wrong_result, &["E0401"][..]),
            (out_of_range, wrong_result, NONE.as_slice()),
        ] {
            let call = call.replace('@', operand);
            let main = format!("fn f({parameters}) {ty} = {call}\n");
            assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
        }
    }
}

#[test]
fn resolved_get_mut_keeps_list_element_identity() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"])] {
        let main = format!(
            "import app.m\nfn f(input: List<m.{ty}>) {{\n var xs: List<m.{ty}> = input\n let n = xs.getMut(0)!.n\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{ty}"
        );
    }
}

#[test]
fn resolved_get_mut_keeps_map_value_identity() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for (ty, expected) in [("P", NONE.as_slice()), ("Hidden", &["E1505"])] {
        let main = format!(
            "import app.m\nfn f(input: Map<String, m.{ty}>, key: String) {{\n var xs: Map<String, m.{ty}> = input\n let value = xs.getMut(key)!\n let n = value.n\n}}\n"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{ty}"
        );
    }
}

#[test]
fn collection_extrema_keep_resolved_payload_types() {
    let defs = "pub struct P { pub n: i64 }\npub struct Hidden { n: i64 }\n";
    for method in ["min", "max"] {
        for (ty, field_type, expected) in [
            ("P", "i64", NONE.as_slice()),
            ("P", "bool", &["E0401"]),
            ("Hidden", "i64", &["E1505"]),
        ] {
            let main = format!(
                "import app.m\nfn f(xs: List<m.{ty}>) {field_type} {{\n let shared = &xs\n let alias = shared\n let result = alias.iter().{method}()\n result!.n\n}}\n"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn collection_extrema_leave_unresolved_receivers_conservative() {
    for method in ["min", "max"] {
        let main = format!("fn f() i64 {{\n let xs = []\n xs.{method}()!.y\n}}\n");
        assert_eq!(with_p(&main), ["E1505"]);
        let main = format!(
            "import app.m\nstruct Bag {{ n: i64 }}\nimpl Bag {{\n fn {method}(self: &Bag) Option<m.P> = todo()\n}}\nfn f(b: Bag) i64 = b.{method}()!.y\n"
        );
        assert_eq!(with_p(&main), ["E1505"]);
    }
}

#[test]
fn split_checks_resolved_positional_separators_and_items() {
    for (receiver, separator, item, expected) in [
        ("String", "\",\"", "&str", NONE.as_slice()),
        ("&str", "view", "bool", &["E0401"][..]),
        ("&String", "(&sep)", "&str", NONE.as_slice()),
        ("String", "sep", "&str", &["E0401"][..]),
        ("String", "true", "&str", &["E0401"][..]),
        ("String", "&flag", "&str", &["E0401"][..]),
        ("String", "','", "&str", &["E0401"][..]),
        ("String", "s.opaque()", "bool", NONE.as_slice()),
        ("String", "separator: view", "bool", NONE.as_slice()),
    ] {
        let main = format!(
            "fn f(s: {receiver}, sep: String, view: &str, flag: bool) {{
 let it = (s).split({separator})
 let alias = it
 for part in alias {{ let value: {item} = part }}
}}
"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let unresolved = "fn f<T>(s: T) { for part in s.split(\",\") { let value: bool = part } }";
    assert_eq!(all(&[("app", "main", unresolved)]), NONE);
    let user = "pub struct String { pub n: i64 }
impl String { fn split(self: &String, sep: bool) List<i64> = [self.n] }
";
    let main = "import app.m
fn f(s: m.String) { let result = s.split(true) }
";
    assert_eq!(all(&[("app", "main", main), ("app", "m", user)]), ["E1505"]);
    let visible = user.replace("fn split", "pub fn split");
    assert_eq!(all(&[("app", "main", main), ("app", "m", &visible)]), NONE);
}

#[test]
fn written_shared_list_parameter_receiver_requires_a_body_wide_proof() {
    for (params, prefix, expected) in [
        ("xs: &List<T>", "", NONE.as_slice()),
        ("var xs: &List<T>", "", NONE.as_slice()),
        (
            "var xs: &List<T>, ys: &List<T>",
            "(xs) = (ys)",
            NONE.as_slice(),
        ),
        (
            "var xs: &List<T>, ys: &List<U>",
            "xs = ys",
            &["E0401", "E0401"],
        ),
        (
            "var xs: &List<T>, ys: &[2]T",
            "xs = ys",
            &["E0401", "E0401"],
        ),
        (
            "var xs: &List<T>",
            "let alias = &mut xs",
            &["E0301", "E0401"],
        ),
        ("var xs: &List<T>", "xs = xs.opaque()", &["E0401"]),
        (
            "var xs: &List<T>, ys: &List<T>",
            "if true { xs = ys }",
            &["E0401"],
        ),
        (
            "var xs: &List<T>, ys: &List<T>",
            "let ys: &List<T> = xs.opaque()\n xs = ys",
            &["E0401"],
        ),
        ("var xs: &List<T>, var ys: &List<T>", "xs = ys", &["E0401"]),
        (
            "var xs: &List<T>",
            "let written: &List<T> = xs\n xs = written",
            &["E0401"],
        ),
    ] {
        let main =
            format!("fn g<T, U>({params}) List<T> {{\n {prefix}\n (xs).filter(x => true)\n}}\n");
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let shadow = "struct List<T> { value: T }\nimpl<T> List<T> { fn filter(self: &List<T>) bool = true }\nfn f(var xs: &List<i64>) i64 = xs.filter()\n";
    assert_eq!(all(&[("app", "main", shadow)]), ["E0401"]);
}

#[test]
fn borrowed_option_payload_checks_projected_enum_method_visibility() {
    for (visibility, expected) in [("", &["E1505"][..]), ("pub ", NONE.as_slice())] {
        let model = format!(
            "pub enum Color {{ Red, Blue(value: String) }}
            impl Color {{ {visibility}fn isRed(self: &Self) bool = true }}
            pub struct Item {{ pub color: Color }}"
        );
        let main = "import app.model
            struct Other { name: String }
            impl Other { fn isRed(self) bool = false }
            fn f(opt: Option<&model.Item>) {
                while let Some(item) = opt { item.color.isRed() }
            }";
        assert_eq!(
            all(&[("app", "main", main), ("app", "model", &model)]),
            expected,
            "{model}",
        );
    }
}

#[test]
fn iterator_item_receivers_respect_visibility() {
    for (field_vis, method_vis, action, expected) in [
        (
            "pub ",
            "pub ",
            "let n: i64 = item.name.len()",
            NONE.as_slice(),
        ),
        (
            "pub ",
            "pub ",
            r#"item.rename("a".toString())"#,
            NONE.as_slice(),
        ),
        ("", "pub ", "let n: i64 = item.name.len()", &["E1505"][..]),
        ("pub ", "", r#"item.rename("a".toString())"#, &["E1505"][..]),
    ] {
        let model = format!(
            "pub struct Item {{ {field_vis}name: String }}
             impl Item {{ {method_vis}fn rename(self: &mut Self, name: String) {{}} }}
             pub fn items(xs: &mut List<Item>) Iter<&mut Item> = xs.iterMut()"
        );
        for body in [
            format!("for item in it {{ {action} }}"),
            format!(
                "while let Some((_, item)) = it.take(1).enumerate().next() {{ {action}
break }}"
            ),
            format!(
                "let (_, item) = model.items(xs).enumerate().next()!
{action}"
            ),
        ] {
            let main = format!(
                "import app.model
                 struct Item {{ pub name: String }}
                 impl Item {{ fn rename(self) {{}} }}
                 fn f(it: Iter<&mut model.Item>, xs: &mut List<model.Item>) {{
                     {body}
                 }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "model", &model)]),
                expected,
                "{main}
{model}",
            );
        }
    }
}

#[test]
fn checked_local_patterns_use_field_visibility_from_the_declaration() {
    let defs = "pub struct Public { pub value: String }
                pub struct Hidden { value: String }";
    for (ty, expected) in [("Public", NONE.as_slice()), ("Hidden", &["E1505"][..])] {
        for setup in [
            format!(
                "pair: (m.{ty}, bool)) {{ let ({{
                value: item
            }}, _) = pair"
            ),
            format!("it: Iter<m.{ty}>) {{ let {{ value: item }} = it.next()!"),
        ] {
            let main = format!(
                "import app.lib as m
                 fn f({setup}
                     let alias = item
                     print(alias.len())
                 }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "lib", defs)]),
                expected,
                "{main}"
            );
        }
    }

    let hidden = "pub struct Hidden { value: String }";
    let main = "import app.lib as m
                fn f(pair: (Set<i64>, bool)) {
                    let (unknown, _) = pair
                    let value = unknown.value
                }";
    assert_eq!(
        all(&[("app", "main", main), ("app", "lib", hidden)]),
        ["E1505"]
    );
}

#[test]
fn checked_local_patterns_missing_field_diagnostic_hides_private_names() {
    let defs = "pub struct Item { pub age: i64, pub count: i64, private_name: String }";
    for (fields, visible_missing) in [("age", true), ("age, count", false), ("age, ..", false)] {
        let main = format!("import app.lib as m\nfn f(x: m.Item) {{ let {{ {fields} }} = x }}");
        let results = check_package(&pkg(&[("app", "main", &main), ("app", "lib", defs)]));
        let diagnostics = &results[0].diagnostics;
        if fields.ends_with("..") {
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
        } else {
            assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
            let diagnostic = &diagnostics[0];
            assert_eq!(diagnostic.code, "E0503");
            assert_eq!(diagnostic.message.contains("count"), visible_missing);
            assert!(!diagnostic.message.contains("private_name"));
        }
    }
}

#[test]
fn checked_local_patterns_nested_borrowed_fields_use_declared_visibility() {
    let defs = "pub struct User { pub age: i64, name: String }
                pub struct Inner { pub u: User, t: (i64, i64) }
                pub struct Outer { pub v: Inner }";
    for (operation, expected) in [
        ("let { age, .. } = w.v.u", &NONE[..]),
        ("let { name, .. } = w.v.u", &["E1505"][..]),
        ("let (_, n) = w.v.t", &["E1505"][..]),
    ] {
        for access in ["&", "&mut "] {
            let main = format!("import app.lib as m\nfn f(w: {access}m.Outer) {{ {operation} }}");
            assert_eq!(
                all(&[("app", "main", &main), ("app", "lib", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn checked_lambda_receivers_use_the_parameter_declaration() {
    let defs = "pub struct Public { pub value: i64 }
                pub struct Hidden { value: i64 }
                pub type Alias = Public";
    for (ty, expected) in [("Alias", NONE.as_slice()), ("Hidden", &["E1505"][..])] {
        for (params, body) in [
            (
                String::new(),
                format!(
                    "let f = (item: &m.{ty}) => {{ let alias = item
                    let nested = () => alias.value }}"
                ),
            ),
            (
                String::new(),
                format!(
                    "let f: fn(&m.{ty}) i64 = item => {{ let alias = item
                    alias.value }}"
                ),
            ),
            (
                format!("run: fn(fn(&m.{ty}) i64)"),
                "let call = run
                 call(item => item.value)"
                    .into(),
            ),
            (
                format!("items: List<(m.{ty}, bool)>"),
                "let f = items.inspect(((item, _)) => { let alias = item
                    alias.value })"
                    .into(),
            ),
            (
                format!("it: Iter<&m.{ty}>"),
                "let f = it.enumerate().filter(((_, item)) => {
                    let alias = item
                    alias.value == 0
                })"
                .into(),
            ),
            (
                format!("it: Iter<m.{ty}>"),
                "let f = it.map(item => { let alias = item
                    alias }).filter(item => item.value == 0)"
                    .into(),
            ),
        ] {
            let main = format!(
                "import app.model as m
                fn f({params}) {{ {body} }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "model", defs)]),
                expected,
                "{main}",
            );
        }
    }
}

#[test]
fn checked_lambda_receivers_keep_strict_fallback_for_shadowed_adapters() {
    let defs = "pub struct Hidden { value: i64 }
                pub struct Public { pub value: i64 }";
    for (setup, ty, expected) in [
        ("", "Iter<m.Public>", NONE.as_slice()),
        ("struct Iter<T> { n: T }", "Iter<m.Public>", &["E1505"][..]),
        ("struct List<T> { n: T }", "List<m.Public>", &["E1505"][..]),
    ] {
        let main = format!(
            "import app.model as m
            {setup}
            fn f(values: {ty}) {{ values.filter(item => item.value == 0) }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "model", defs)]),
            expected,
            "{main}",
        );
    }
}

#[test]
fn checked_lambda_receivers_keep_item_access_and_loans() {
    let defs = "pub struct Item { pub name: String }
                impl Item { pub fn change(self: &mut Self) {} }
                pub fn make() Item = Item { name: \"x\".toString() }";
    for (ty, action, expected) in [
        ("&", "alias.change()", &["E0301"][..]),
        ("&mut ", "alias.change()", NONE.as_slice()),
        ("&", "let name = alias.name", &["E0702"][..]),
        ("", "let name = alias.name", NONE.as_slice()),
        ("&", "consume(alias)\n consume(alias)", NONE.as_slice()),
        ("&mut ", "consume(alias)\n consume(alias)", &["E0701"][..]),
    ] {
        let main = format!(
            "import app.model as m
            fn consume<T>(x: T) {{}}
            fn f(it: Iter<{ty}m.Item>) {{
                let result = it.inspect(item => {{ let alias = item
                    {action}
                }})
            }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "model", defs)]),
            expected,
            "{main}",
        );
    }
    for (field, expected) in [("name", &["E0702"][..]), ("count", NONE.as_slice())] {
        let main = format!(
            "struct Item {{ name: String, count: i64 }}
            fn f(it: Iter<&Item>) {{ it.inspect(({{ {field}, .. }}) => ()) }}"
        );
        assert_eq!(all(&[("app", "main", &main)]), expected, "{main}");
    }
    let wrong_access = "struct Item { name: String }
        fn f(it: Iter<&Item>) { it.inspect((item: &mut Item) => ()) }";
    assert_eq!(all(&[("app", "main", wrong_access)]), ["E0401"]);
    for (later, expected) in [
        ("", NONE.as_slice()),
        ("print(result.count())", &["E0709"][..]),
    ] {
        let main = format!(
            "import app.model as m
            fn f() {{
                var xs = [m.make()]
                let result = xs.iter().filter(item => item.name.len() != 0)
                xs = [m.make()]
                {later}
            }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "model", defs)]),
            expected,
            "{main}",
        );
    }
}

#[test]
fn checked_set_lookups_use_the_element_declaration() {
    let model = "pub struct Public { pub n: i64 }\npub struct Private { n: i64 }";
    for access in ["", "&", "&mut "] {
        for lookup in ["first", "last"] {
            for (declaration, element, call_args, ty, expected) in [
                ("", "Public", "", "i64", NONE.as_slice()),
                ("", "Public", "", "bool", &["E0401"]),
                ("", "Private", "", "i64", &["E1505"]),
                ("", "Public", "0", "i64", &["E1505"]),
                ("", "Public", "index: 0", "i64", &["E1505"]),
                ("", "Public", "...[]", "i64", &["E1505"]),
                (
                    "struct Set<T> { value: T }",
                    "Public",
                    "",
                    "i64",
                    &["E1505"],
                ),
                (
                    "enum Option<T> { Some(value: T), None }",
                    "Public",
                    "",
                    "i64",
                    &["E1505"],
                ),
            ] {
                let lookup = format!("{lookup}({call_args})");
                for body in [
                    format!("let x: {ty} = xs.{lookup}!.n"),
                    format!("let value = alias.{lookup}\n let x: {ty} = value.unwrap().n"),
                    format!("if let Some(item) = alias.{lookup} {{ let x: {ty} = item.n }}"),
                ] {
                    let main = format!(
                        "import app.model\n{declaration}\nfn f(xs: {access}Set<model.{element}>) {{\n{} {body}\n}}",
                        if body.contains("alias.") {
                            "let alias = xs\n"
                        } else {
                            ""
                        },
                    );
                    assert_eq!(
                        all(&[("app", "main", &main), ("app", "model", model)]),
                        expected,
                        "{main}"
                    );
                }
            }
        }
    }
}

#[test]
fn set_callbacks_use_resolved_element_declarations() {
    let defs = "pub struct Public { pub n: i64 }
                pub struct Private { n: i64 }";
    for (setup, element, expected) in [
        ("", "Public", NONE.as_slice()),
        ("", "Private", &["E1505"][..]),
        ("struct Set<T> { value: T }", "Public", &["E1505"][..]),
    ] {
        for call in [
            "alias.iter().filter((p => p.n == 0))",
            "alias.filter((p => p.n == 0))",
        ] {
            let main = format!(
                "import app.m
                 {setup}
                 fn f(xs: Set<m.{element}>) {{
                    let alias = xs
                    let result = {call}
                 }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
    let main = "import app.m
        fn f(xs: Set<Set<m.Public>>) { let result = xs.iter().filter(p => p.n == 0) }";
    assert_eq!(all(&[("app", "main", main), ("app", "m", defs)]), ["E1505"]);
}

#[test]
fn named_and_empty_spread_collection_callbacks_match_main() {
    let defs = "pub struct Public { pub n: i64 }
                pub struct Private { n: i64 }";
    for (receiver, call) in [
        (
            "Set",
            "xs.reduce(callback: (a,b) => if a.n == 0 { a } else { b })",
        ),
        (
            "Set",
            "xs.reduce((a,b) => if a.n == 0 { a } else { b }, ...[])",
        ),
        ("List", "xs.iter().filter(pred: x => x.n > 0)"),
    ] {
        let main = format!(
            "import app.m
            fn f(xs: {receiver}<m.Public>) {{ let result = {call} }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            NONE,
            "{main}"
        );
    }
}

#[test]
fn standard_callback_slots_require_checked_receivers_and_unambiguous_arguments() {
    let defs = "pub struct Public { pub n: i64 }
                pub struct Private { n: i64 }";
    for (setup, params, call, expected) in [
        (
            "",
            "xs: Set<m.Public>",
            "alias.reduce(...([]), callback: ((a,b) => if a.n == 0 { a } else { b }))",
            NONE.as_slice(),
        ),
        (
            "",
            "xs: List<m.Public>",
            "(alias.iter()).filter(pred: (x => x.n > 0), ...[])",
            NONE.as_slice(),
        ),
        (
            "",
            "xs: List<m.Public>, seed: m.Public",
            "alias.fold(callback: ((a,x) => if a.n == x.n { a } else { x }), init: seed)",
            NONE.as_slice(),
        ),
        (
            "",
            "xs: List<m.Public>, seed: m.Public",
            "alias.fold(seed, callback: ((a,x) => if a.n == x.n { a } else { x }))",
            NONE.as_slice(),
        ),
        (
            "",
            "xs: List<m.Private>",
            "alias.iter().filter(pred: x => x.n > 0)",
            &["E1505"][..],
        ),
        (
            "",
            "xs: Set<m.Private>",
            "alias.reduce(callback: (a,b) => if a.n == 0 { a } else { b })",
            &["E1505"][..],
        ),
        (
            "struct Set<T> { value: T }",
            "xs: Set<m.Public>",
            "alias.reduce(callback: (a,b) => if a.n == 0 { a } else { b })",
            &["E1505"][..],
        ),
        (
            "struct List<T> { value: T }",
            "xs: List<m.Public>",
            "alias.iter().filter(pred: x => x.n > 0)",
            &["E1505"][..],
        ),
        (
            "struct Iter<T> { value: T }",
            "xs: Iter<m.Public>",
            "alias.filter(pred: x => x.n > 0)",
            &["E1505"][..],
        ),
        (
            "",
            "xs: List<m.Public>",
            "alias.iter().filter(wrong: x => x.n > 0)",
            &["E1505"][..],
        ),
        (
            "",
            "xs: Set<m.Public>",
            "alias.reduce(wrong: (a,b) => if a.n == 0 { a } else { b })",
            &["E1505"][..],
        ),
        (
            "",
            "xs: Set<m.Public>, opaque: List<i64>",
            "alias.reduce(callback: (a,b) => if a.n == 0 { a } else { b }, ...opaque)",
            &["E1505"][..],
        ),
        (
            "",
            "xs: List<m.Public>",
            "alias.iter().filter(...[1], pred: x => x.n > 0)",
            &["E1505"][..],
        ),
        (
            "",
            "xs: List<m.Public>, seed: m.Public",
            "alias.fold(callback: (a,x) => if x.n == 0 { a } else { x }, seed)",
            &["E1505"][..],
        ),
        (
            "",
            "xs: List<m.Public>",
            "alias.iter().filter(pred: x => x.n > 0, pred: x => true)",
            &["E1505"][..],
        ),
    ] {
        let main = format!(
            "import app.m
            {setup}
            fn f({params}) {{
                let alias = xs
                let result = {call}
            }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn resolved_fold_uses_the_seed_slot_for_context_and_result() {
    let defs = "pub struct Item { pub n: i64 }";
    let cases = [
        ("0, (a,x) => a + x", "i64", "result + 1", NONE.as_slice()),
        (
            "callback: ((a,x) => a + x), init: 0",
            "i64",
            "result + 1",
            NONE.as_slice(),
        ),
        (
            "...[], callback: ((a,x) => a + x), init: 0, ...([])",
            "i64",
            "result + 1",
            NONE.as_slice(),
        ),
        (
            "seed, callback: (a,x) => m.Item { n: a.n + x }",
            "m.Item",
            "result.n",
            NONE.as_slice(),
        ),
        (
            "callback: (a,x) => m.Item { n: a.n + x }, init: seed",
            "m.Item",
            "result.n",
            NONE.as_slice(),
        ),
        (
            "init: seed, callback: (a,x) => true",
            "m.Item",
            "result.n",
            &["E0401"][..],
        ),
        (
            "callback: (a,x) => true, init: seed, ...[]",
            "m.Item",
            "result.n",
            &["E0401"][..],
        ),
        (
            "callback: (a,x) => a + x, init: 0",
            "bool",
            "0",
            &["E0401"][..],
        ),
    ];
    let failures: Vec<_> = cases
        .into_iter()
        .filter_map(|(args, ty, tail, expected)| {
            let main = format!(
                "import app.m
                 fn f(xs: List<i64>, seed: m.Item, opaque: List<i64>) i64 {{
                    let alias = xs
                    let result: {ty} = alias.fold({args})
                    {tail}
                 }}"
            );
            let found = all(&[("app", "main", &main), ("app", "m", defs)]);
            (found != expected).then(|| format!("{main}\nexpected {expected:?}, found {found:?}"))
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn unresolved_fold_slots_keep_main_result_diagnostics() {
    let mut failures = Vec::new();
    for (args, known_result, checks_callback_return) in [
        ("wrong: 0, callback: (a,x) => true", true, true),
        ("init: 0, callback: (a,x) => true, ...o", true, true),
        ("init: 0, init: 0, callback: (a,x) => true", true, false),
        ("...o, init: 0, callback: (a,x) => true", true, true),
        ("init: 0, callback: (a,x) => true, ...[1]", true, true),
        ("callback: (a,x) => true, init: 0, ...o", false, false),
        ("...o", false, false),
    ] {
        for (setup, std_list) in [("", true), ("struct List<T> { value: T }", false)] {
            for ty in ["bool", "i64"] {
                let main = format!(
                    "{setup}
                     fn f(xs: List<i64>, o: List<i64>) {{
                         let alias = xs
                         let result: {ty} = alias.fold({args})
                     }}"
                );
                let count = usize::from(std_list && checks_callback_return)
                    + usize::from(std_list && known_result && ty == "bool");
                let expected = vec!["E0401"; count];
                let found = all(&[("app", "main", &main)]);
                if found != expected {
                    failures.push(format!("{main}\nexpected {expected:?}, found {found:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn unresolved_fold_slots_do_not_supply_callback_parameter_evidence() {
    let defs = "pub struct Item { pub n: i64 }
                pub struct Decoy { n: i64 }";
    for (args, expected) in [
        (
            "init: 0, callback: (a,x) => if x.n == 0 { a } else { 0 }",
            NONE.as_slice(),
        ),
        (
            "wrong: 0, callback: (a,x) => if x.n == 0 { a } else { 0 }",
            &["E1505"][..],
        ),
        (
            "init: 0, callback: (a,x) => if x.n == 0 { a } else { 0 }, ...opaque",
            &["E1505"][..],
        ),
    ] {
        let main = format!(
            "import app.m
            fn f(xs: List<m.Item>, opaque: List<i64>) i64 {{
                xs.fold({args})
            }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn checked_iterator_extraction_uses_the_resolved_item_declaration() {
    let defs = "pub struct Public<T> { pub n: T }
                pub struct Private<T> { n: T }
                pub struct Decoy { n: i64 }";
    for (setup, item, next, expected) in [
        ("", "Public", "next()", NONE.as_slice()),
        ("", "Private", "next()", &["E1505"][..]),
        ("", "Public", "next(0)", &["E1505"][..]),
        (
            "struct Iter<T> { value: i64 }",
            "Public",
            "next()",
            // The declared `Iter` is a generic struct given a borrow.
            &["E0703", "E1505"][..],
        ),
        (
            "enum Option<T> { Other }",
            "Public",
            "next()",
            &["E1505"][..],
        ),
    ] {
        for access in ["&", "&mut "] {
            for shape in [
                "let value = cursor.CALL!\nlet n: i64 = value.n",
                "let value = cursor.CALL.unwrap()\nlet n: i64 = value.n",
                "let option = cursor.CALL\nlet copy = option\nif let Some(value) = copy { let n: i64 = value.n }",
                "match cursor.CALL { Some(value) => { let n: i64 = value.n }, _ => {} }",
            ] {
                let body = shape.replace("CALL", next);
                let main = format!(
                    "import app.m
                     {setup}
                     fn f(it: Iter<{access}m.{item}<i64>>) {{
                         let cursor = it
                         {body}
                     }}"
                );
                assert_eq!(
                    all(&[("app", "main", &main), ("app", "m", defs)]),
                    expected,
                    "{main}"
                );
            }
        }
    }
}

#[test]
fn checked_for_elements_use_resolved_declarations() {
    let defs = "pub struct Public<T> { pub n: T }
                pub struct Private<T> { n: T }
                pub struct Decoy { n: i64 }";
    for (setup, item, iterable, expected) in [
        ("", "Public", "xs", NONE.as_slice()),
        ("", "Public", "&xs", NONE.as_slice()),
        ("", "Public", "cursor.rev()", NONE.as_slice()),
        ("", "Private", "cursor.rev()", &["E1505"][..]),
        (
            "struct List<T> { value: i64 }",
            "Public",
            "xs",
            &["E0401", "E1505"][..],
        ),
        ("", "Public", "xs.iter(0)", &["E1505"][..]),
    ] {
        let cursor = if iterable == "cursor.rev()" {
            "let cursor = xs.iter()"
        } else {
            ""
        };
        let main = format!(
            "import app.m
             {setup}
             fn f(xs: List<m.{item}<i64>>) {{
                 {cursor}
                 for value in {iterable} {{ let alias = value
                     let n: i64 = alias.n }}
             }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn checked_filter_map_consumers_use_the_callback_payload_declaration() {
    let defs = "pub struct Public { pub n: i64 }
                pub struct Private { n: i64 }";
    for (setup, params, callback, expected) in [
        ("", "xs: List<m.Public>", "x => Some(x)", NONE.as_slice()),
        ("", "xs: List<m.Private>", "x => Some(x)", &["E1505"][..]),
        (
            "",
            "xs: List<m.Public>",
            "callback: x => Some(x)",
            &["E1505"][..],
        ),
        (
            "struct Iter<T> { other: i64 }",
            "xs: Iter<m.Public>",
            "x => Some(x)",
            &["E1505"][..],
        ),
        (
            "fn Some(n: i64) m.Public = todo()",
            "xs: List<i64>",
            "x => Some(1)",
            &["E1505"][..],
        ),
    ] {
        let iterator = if params.starts_with("xs: Iter") {
            "xs"
        } else {
            "xs.iter()"
        };
        for tail in [
            "let value = view.next().unwrap()\nlet n: i64 = value.n",
            "for value in view { let n: i64 = value.n }",
        ] {
            let main = format!(
                "import app.m
                 {setup}
                 fn f({params}) {{
                     let view = {iterator}.filterMap({callback})
                     {tail}
                 }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn checked_flat_map_consumers_use_resolved_inner_element_declarations() {
    let defs = "pub struct Public<T> { pub n: T }
                pub struct Private<T> { n: T }
                pub struct Decoy { n: i64 }";
    for (setup, outer, item, callback, expected) in [
        (
            "",
            "List<i64>",
            "Public",
            "x => inner.iter()",
            NONE.as_slice(),
        ),
        (
            "",
            "List<i64>",
            "Private",
            "x => inner.iter()",
            &["E1505"][..],
        ),
        (
            "",
            "List<i64>",
            "Public",
            "callback: x => inner.iter()",
            &["E1505"][..],
        ),
        ("", "List<i64>", "Public", "x => inner", &["E1505"][..]),
        (
            "struct Iter<T> { other: i64 }",
            "Iter<i64>",
            "Public",
            "x => inner.iter()",
            &["E1505"][..],
        ),
    ] {
        let receiver = if outer.starts_with("Iter") {
            "input"
        } else {
            "input.iter()"
        };
        for tail in [
            "let value = view.next().unwrap()\nlet n: i64 = value.n",
            "for value in view { let n: i64 = value.n }",
        ] {
            let main = format!(
                "import app.m
                 {setup}
                 fn f(input: {outer}, inner: &List<m.{item}<i64>>) {{
                     let view = {receiver}.flatMap({callback})
                     {tail}
                 }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn checked_borrowed_option_payload_uses_its_own_field_type() {
    for (setup, scrutinee) in [
        ("", "&value"),
        ("let r: &Option<payloads.Payload> = &value", "r"),
        (
            "let r: &Option<payloads.Payload> = &value\nlet alias = r",
            "alias",
        ),
    ] {
        for (public, expected) in [("pub ", &NONE[..]), ("", &["E1505"][..])] {
            let defs = format!(
                "pub struct Payload {{ {public}n: i64 }}
                 pub struct Unrelated {{ n: String }}"
            );
            for body in [
                format!(
                    "match {scrutinee} {{ Some(item) => {{ let alias = item\nlet n: i64 = alias.n }}, None => {{}} }}"
                ),
                format!("if let Some(item) = {scrutinee} {{ let n: i64 = item.n }}"),
                format!("while let Some(item) = {scrutinee} {{ let n: i64 = item.n\nbreak }}"),
            ] {
                let main = format!(
                    "import app.payloads
                     fn f(value: Option<payloads.Payload>) {{
                         {setup}
                         {body}
                     }}"
                );
                assert_eq!(
                    all(&[("app", "main", &main), ("app", "payloads", &defs)]),
                    expected,
                    "{main}"
                );
            }
        }
    }
}

#[test]
fn checked_borrowed_option_requires_prelude_constructor_and_proven_holder() {
    let defs = "pub struct Payload { pub n: i64 }
                pub struct Unrelated { n: String }";
    for (decl, setup, scrutinee) in [
        ("enum Option<T> { Some(value: T)\n None }", "", "&value"),
        ("", "let Some = 0", "&value"),
        ("", "let r: &Option<payloads.Payload> = todo()", "r"),
    ] {
        let main = format!(
            "import app.payloads
             {decl}
             fn f(value: Option<payloads.Payload>) {{
                {setup}
                match {scrutinee} {{ Some(item) => {{ let n: i64 = item.n }}, _ => {{}} }}
             }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "payloads", defs)]),
            ["E1505"],
            "{main}"
        );
    }
}

#[test]
fn checked_map_literal_keys_keep_the_unresolved_fallback() {
    let defs = "pub struct Value { pub n: i64 }
                pub struct Other { n: String }";
    for (key, expected) in [
        ("\"key\"", &["E1505"][..]),
        ("\"key\".toString()", NONE.as_slice()),
        ("true", &["E1505"][..]),
    ] {
        for method in ["get", "getMut"] {
            let main = format!(
                "import app.m
                 fn f(map: &mut Map<String, m.Value>) {{
                     let n: i64 = map.{method}({key}).unwrap().n
                 }}"
            );
            assert_eq!(
                all(&[("app", "main", &main), ("app", "m", defs)]),
                expected,
                "{main}"
            );
        }
    }
}

#[test]
fn checked_rebound_map_receiver_uses_its_payload_declaration() {
    let defs = "pub struct Value { pub n: i64 }
                pub struct Other { n: String }";
    for (rebind, key, expected) in [
        ("chosen = &b", "127", NONE.as_slice()),
        ("chosen = &b", "128", &["E1505"][..]),
        ("chosen = &b", "true", &["E1505"][..]),
        ("chosen = &b", "key: 0", &["E1505"][..]),
        ("if flag { chosen = &b }", "0", &["E1505"][..]),
        ("chosen = todo()", "0", &["E1505"][..]),
        (
            "let b: Map<i8, m.Value> = todo()\nchosen = &b",
            "0",
            &["E1505"][..],
        ),
    ] {
        let main = format!(
            "import app.m
             fn f(a: Map<i8, m.Value>, b: Map<i8, m.Value>, flag: bool) {{
                 var chosen: &Map<i8, m.Value> = &a
                 {rebind}
                 let n: i64 = chosen.get({key}).unwrap().n
             }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn checked_option_reference_parameter_uses_its_payload_declaration() {
    for (setup, signature, public, expected) in [
        ("", "&Option<m.Payload>", "pub ", NONE.as_slice()),
        ("", "&mut Option<m.Payload>", "pub ", NONE.as_slice()),
        ("", "&mut Option<m.Payload>", "", &["E1505"][..]),
        (
            "enum Option<T> { Some(value: T)\n None }",
            "&Option<m.Payload>",
            "pub ",
            &["E1505"][..],
        ),
        ("", "&Option<&m.Payload>", "pub ", &["E1505"][..]),
    ] {
        let defs = format!(
            "pub struct Payload {{ {public}n: i64 }}
                            pub struct Decoy {{ n: String }}"
        );
        let main = format!(
            "import app.m
            {setup}
            fn f(opt: {signature}) {{
                match opt {{ Some(item) => {{ let n: i64 = item.n }}, _ => {{}} }}
            }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", &defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn checked_filter_map_option_join_uses_only_proven_payload_declarations() {
    let defs = "pub struct Public { pub n: i64 }
                pub struct Private { n: i64 }";
    for (item, callback, expected) in [
        (
            "Public",
            "x => if true { Some(x) } else { None }",
            NONE.as_slice(),
        ),
        (
            "Private",
            "x => if true { None } else { Some(x) }",
            &["E1505"][..],
        ),
        (
            "Public",
            "x => { let None = Some(x)\n if true { Some(x) } else { None } }",
            &["E0501", "E1505"][..],
        ),
        (
            "Public",
            "x => if true { Some(x) } else { let x: m.Public = todo()\n Some(x) }",
            &["E1505"][..],
        ),
        (
            "Public",
            "callback: x => if true { Some(x) } else { None }",
            &["E1505"][..],
        ),
    ] {
        let main = format!(
            "import app.m
             fn f(xs: List<m.{item}>) {{
                 let cursor = xs.iter().filterMap({callback})
                 let n: i64 = cursor.next().unwrap().n
             }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn checked_for_struct_patterns_use_visible_field_declarations() {
    let defs = "pub struct Public<T> { pub value: T }
                pub struct Private<T> { value: T }";
    for (setup, item, field, iterable, expected) in [
        ("", "Public", "i64", "xs.iter()", NONE.as_slice()),
        ("", "Public", "String", "xs.iter()", &["E0702"][..]),
        ("", "Public", "String", "xs.intoIter()", NONE.as_slice()),
        ("", "Private", "String", "xs.iter()", &["E1505"][..]),
        ("", "Private", "i64", "xs.iterMut()", &["E1505"][..]),
        (
            "struct List<T> { unrelated: i64 }",
            "Public",
            "String",
            "xs.iter()",
            NONE.as_slice(),
        ),
        ("", "Public", "String", "xs.iter(0)", NONE.as_slice()),
    ] {
        let main = format!(
            "import app.m
             {setup}
             fn f(input: List<m.{item}<{field}>>) {{
                 var xs = input
                 for {{value: bound, ..}} in {iterable} {{}}
             }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn checked_string_results_from_exclusive_references_ignore_unrelated_members() {
    let defs = "pub struct Other { n: i64 }
                impl Other { fn len(self: &Other) i64 = self.n }";
    for (receiver, setup, expr, ret, expected) in [
        (
            "&mut String",
            "",
            "text.asStr().len()",
            "i64",
            NONE.as_slice(),
        ),
        (
            "&mut String",
            "let alias = text",
            "alias.asStr().len()",
            "i64",
            NONE.as_slice(),
        ),
        (
            "&mut String",
            "let alias = text",
            "alias.trim().toLower()",
            "String",
            NONE.as_slice(),
        ),
        (
            "&mut String",
            "let alias = text",
            "alias.len()",
            "bool",
            &["E0401"][..],
        ),
        ("&mut String", "", "text.isEmpty()", "i64", &["E0401"][..]),
        ("&mut String", "", "text.len(0)", "bool", NONE.as_slice()),
        (
            "&mut String",
            "",
            "text.toUpper(...[])",
            "i64",
            NONE.as_slice(),
        ),
        ("&String", "", "text.trim().len()", "i64", NONE.as_slice()),
        ("&str", "", "text.trim().len()", "i64", NONE.as_slice()),
        ("m.Other", "", "text.len()", "i64", &["E1505"][..]),
    ] {
        let main = format!(
            "import app.m
             fn f(text: {receiver}) {ret} {{
                 {setup}
                 let result = {expr}
                 result
             }}"
        );
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", defs)]),
            expected,
            "{main}"
        );
    }
}

#[test]
fn opaque_string_holder_alias_keeps_unchecked_result_fallback() {
    let main = "fn pick(t: &mut String) &mut String = t
                fn f(t: &mut String) bool {
                    var own = \"a\".toString()
                    var h = &mut own
                    h = pick(t)
                    let a = h
                    let b = a
                    b.push(\"x\")
                    a.push(\"y\")
                    a.len(0)
                }";
    assert_eq!(all(&[("app", "main", main)]), NONE);
}

#[test]
fn checked_collection_receiver_access_requires_resolved_supported_calls() {
    use crate::typeck::BorrowAccess::{Exclusive, Shared};

    for source in [
        "fn f(m: &mut Map<i64, i64>) i64 = m.containsKey(0)",
        "fn f(xs: &mut List<i64>) i64 = xs.contains(0)",
    ] {
        assert_eq!(all(&[("app", "main", source)]), ["E0401"], "{source}");
    }
    for (source, access) in [
        (
            "fn f(m: &mut Map<i64, i64>) bool { let a = m\na.containsKey(0) }",
            Some(Shared),
        ),
        (
            "fn f(xs: &mut List<i64>) bool { let a = xs\na.contains(0) }",
            Some(Shared),
        ),
        (
            "fn f(m: Map<i64, i64>) bool = m.containsKey(0)",
            Some(Shared),
        ),
        (
            "fn f(m: &Map<i64, i64>) bool { let a = m\na.containsKey(0) }",
            Some(Shared),
        ),
        (
            "fn f(m: &mut Map<i64, i64>) { let a = m\nlet result = a.getMut(0) }",
            Some(Exclusive),
        ),
        (
            "fn f(m: &mut Map<i64, (i64, i64)>) { let result = m.getMut(0) }",
            Some(Exclusive),
        ),
        (
            "fn f(xs: List<i64>) bool { let a = &xs\na.contains(0) }",
            Some(Shared),
        ),
        ("fn f(m: Map<u32, i64>) bool = m.containsKey(0)", None),
        ("fn f(m: Map<i64, i64>) bool = m.containsKey(key: 0)", None),
        ("fn f(m: Map<i64, i64>) bool = m.containsKey(0, 1)", None),
        ("fn f(m: &Map<i64, i64>) { let r = m.getMut(0) }", None),
        (
            "fn f(m: &mut Map<String, i64>) { let r = m.getMut(\"x\") }",
            None,
        ),
        ("fn f(xs: List<i64>) bool = xs.contains(true)", None),
        (
            "fn f(xs: List<f64>, key: f64) bool = xs.contains(key)",
            None,
        ),
        ("fn f(xs: List<i64>) bool = xs.contains(...[0])", None),
        ("fn f(m: Map<i64, i64>) bool = m.isEmpty()", Some(Shared)),
        ("fn f(xs: &mut List<i64>) bool = xs.isEmpty()", Some(Shared)),
        (
            "fn f(m: &mut Map<i64, i64>) bool { let a = m\na.isEmpty() }",
            Some(Shared),
        ),
        ("fn f(xs: &mut List<i64>) i64 = xs.isEmpty(0)", None),
        ("fn f(m: &mut Map<i64, i64>) i64 = m.isEmpty(...[])", None),
        ("fn f(xs: Set<i64>) i64 = xs.isEmpty()", None),
    ] {
        let parsed = mobius_syntax::parse(source);
        assert!(parsed.diagnostics.is_empty(), "{source}");
        let files = pkg(&[("app", "main", source)]);
        let (package, _) = crate::modules::resolve(&files, &[parsed.syntax()]);
        let (_, facts) = crate::typeck::check_module(&package, 0, false, &Default::default());
        assert_eq!(
            facts
                .checked_collection_receiver_access
                .values()
                .copied()
                .collect::<Vec<_>>(),
            access.into_iter().collect::<Vec<_>>(),
            "{source}",
        );
    }
}

#[test]
fn checked_collection_receiver_access_does_not_override_shadowed_declarations() {
    let source = "struct Map<T, U> { value: i64 }
        impl<T, U> Map<T, U> {
            fn getMut(self: &Map<T, U>, key: i64) i64 = self.value
            fn containsKey(self: &Map<T, U>, key: i64) i64 = self.value
            fn isEmpty(self: &Map<T, U>) i64 = self.value
        }
        struct List<T> { value: i64 }
        impl<T> List<T> {
            fn contains(self: &List<T>, key: i64) i64 = self.value
            fn isEmpty(self: &List<T>) i64 = self.value
        }
        fn f(m: Map<i64, i64>, xs: List<i64>) i64 {
            m.getMut(0) + m.containsKey(0) + xs.contains(0) + m.isEmpty() + xs.isEmpty()
        }";
    let files = pkg(&[("app", "main", source)]);
    let parsed = mobius_syntax::parse(source);
    assert!(parsed.diagnostics.is_empty());
    let (package, _) = crate::modules::resolve(&files, &[parsed.syntax()]);
    let (_, facts) = crate::typeck::check_module(&package, 0, false, &Default::default());
    assert!(facts.checked_collection_receiver_access.is_empty());
    assert_eq!(all(&[("app", "main", source)]), NONE);
}

#[test]
fn checked_map_views_resolve_chained_members_without_name_hints() {
    let defs = "pub struct Hidden { n: i64 }
                impl Hidden { fn isEmpty(self: &Hidden) bool = false }";
    for receiver in ["Map<i64, i64>", "&Map<i64, i64>", "&mut Map<i64, i64>"] {
        for method in ["keys", "values"] {
            for alias in ["", "let alias = map\n"] {
                let name = if alias.is_empty() { "map" } else { "alias" };
                let main = format!(
                    "import app.m
                     fn f(map: {receiver}) bool {{
                         {alias}
                         {name}.{method}().isEmpty()
                     }}"
                );
                assert_eq!(
                    all(&[("app", "main", &main), ("app", "m", defs)]),
                    NONE,
                    "{main}"
                );
                let main = format!(
                    "fn f(map: {receiver}) bool {{
                         {alias}
                         {name}.{method}()
                     }}"
                );
                assert_eq!(all(&[("app", "main", &main)]), ["E0401"], "{main}");
            }
        }
    }
    for method in ["keys", "values"] {
        for args in ["1", "...[]", "ignored: 1"] {
            let main = format!("fn f(map: &mut Map<i64, i64>) bool = map.{method}({args})");
            assert_eq!(all(&[("app", "main", &main)]), NONE, "{main}");
        }
    }
    let custom = "struct Map<K, V> { n: bool }
                  impl<K, V> Map<K, V> {
                      fn keys(self: &Map<K, V>) bool = self.n
                      fn values(self: &Map<K, V>) bool = self.n
                  }
                  fn f(map: Map<i64, i64>) bool = map.keys() && map.values()";
    assert_eq!(all(&[("app", "main", custom)]), NONE);
}

#[test]
fn checked_option_predicates_and_collection_clone_use_proved_pointees() {
    for method in ["isSome", "isNone"] {
        for ty in ["Option<String>", "&Option<String>", "&mut Option<String>"] {
            let source = format!("fn f(x: {ty}) i64 {{ let alias = x\nalias.{method}() }}");
            assert_eq!(all(&[("app", "main", &source)]), ["E0401"], "{source}");
        }
    }
    for ty in ["List<i64>", "Map<i64, i64>"] {
        for alias in ["let alias = x", &format!("let alias: &mut {ty} = x")] {
            let source = format!("fn f(x: &mut {ty}) bool {{ {alias}\nalias.clone() }}");
            assert_eq!(all(&[("app", "main", &source)]), ["E0401"], "{source}");
        }
        let source = format!("fn f(x: &mut {ty}) bool = x.clone(0)");
        assert_eq!(all(&[("app", "main", &source)]), NONE, "{source}");
    }
}

#[test]
fn enum_case_borrowing_a_private_type_of_another_module_is_only_e0703() {
    let result = codes(&[
        (
            "app",
            "main",
            "import app.geo\nenum E { A(x: &geo.Priv) }\n",
        ),
        ("app", "geo", "struct Priv { n: i64 }\n"),
    ]);
    assert_eq!(result, vec![vec!["E0703"], Vec::new()]);
    let main = "import app.geo\nenum E { A(x: Iter<geo.Priv>) }\n";
    let geo = "struct Priv { n: i64 }\n";
    assert_eq!(
        all(&[("app", "main", main), ("app", "geo", geo)]),
        ["E1505"]
    );
}

#[test]
fn a_private_type_in_a_part_of_a_written_type_is_e1505() {
    let geo = "struct Priv { n: i64 }\n";
    for part in [
        "(geo.Priv, i64)",
        "((i64, geo.Priv), i64)",
        "Set<geo.Priv>",
        "fn((geo.Priv, i64)) void",
        "R<geo.Priv>",
        "(R<geo.Priv>, i64)",
    ] {
        for at in [
            "struct H { f: @ }",
            "struct H<Z> { f: @, z: Z }",
            "enum H { C(v: @), N }",
            "fn g(k: @) {}",
            "fn g() @ { todo() }",
            "fn g() { let k: @ = todo() }",
            "fn g() { let h = (k: @) => {} }",
            "trait T { fn m(self, k: @) void }",
            "struct P { n: i64 }\nimpl P { fn m(self, k: @) {} }",
            "const C: @ = todo()",
        ] {
            let main = format!(
                "import app.geo\ntype R<X> = Option<X>\n{}\n",
                at.replace('@', part)
            );
            let mut found = all(&[("app", "main", &main), ("app", "geo", geo)]);
            // A constant or a result may not be a function type either.
            found.retain(|&code| !matches!(code, "E0703" | "E0706"));
            assert_eq!(found, ["E1505"], "{main}");
        }
    }
}

#[test]
fn generic_call_across_modules_does_not_compare_type_parameters_with_references() {
    let library = "pub fn g<T>(a: &T, b: T) {}\npub fn h<T>(a: []T, b: T) {}\n";
    let main = "import app.lib
fn f(x: &u8, bytes: List<u8>) { lib.g(x, 1)\nlib.h(&bytes, 1) }\n";
    assert_eq!(all(&[("app", "lib", library), ("app", "main", main)]), NONE);
}

#[test]
fn unused_generic_struct_leaves_private_field_lookup_alone() {
    let library = "pub struct Box<V> { val: V }";
    let main = "import app.lib
struct S { val: i64 }
struct W<U> { b: lib.Box<String>, u: U }
type R = &S
fn take(x: i64) {}
fn f(r: R) {
    take(r.val)
}";
    let files = [("app", "lib", library), ("app", "main", main)];
    assert_eq!(all(&files), NONE);
}

#[test]
fn issue_187_struct_layouts_follow_module_imports() {
    let a = "import app.b\npub struct A { next: b.Link }";
    let b = "import app.a\npub type Link = B\npub struct B { back: a.A }";
    assert_eq!(all(&[("app", "a", a), ("app", "b", b)]), ["E0313", "E0313"]);
    let b = "import app.a\npub type Link = List<a.A>";
    assert_eq!(all(&[("app", "a", a), ("app", "b", b)]), NONE);
}

#[test]
fn recursive_generic_type_in_imported_module() {
    let library = "pub struct A<T> { n: List<A<List<T>>> }";
    let unused = "import app.lib\nfn f() {}";
    assert_eq!(
        all(&[("app", "lib", library), ("app", "main", unused)]),
        NONE
    );
    let used = "import app.lib\nfn f(a: lib.A<i64>) {}";
    assert_eq!(
        all(&[("app", "lib", library), ("app", "main", used)]),
        ["E0311"]
    );
    let library = "pub enum E<T> { A(n: List<E<Option<T>>>), B }";
    let used = "import app.lib\nfn f(a: lib.E<i64>) {}";
    assert_eq!(
        all(&[("app", "lib", library), ("app", "main", used)]),
        ["E0311"]
    );
}

#[test]
fn a_limit_passed_where_diagnostics_are_dropped_is_reported_across_modules() {
    let library = "pub struct S<T> { next: List<S<List<T>>> }\npub type E = Option<S<i64>>";
    let used = "import app.lib\nfn main() { let x = lib.E.None }";
    let found = all(&[("app", "lib", library), ("app", "main", used)]);
    assert_eq!(found, ["E0311"]);
    // Each module builds the other's type first, among what it imports.
    let library = "pub struct S<T> { next: List<S<List<T>>> }";
    let main = "import app.lib\nimport app.b\nfn f(a: lib.S<i64>) {}";
    let b = "import app.lib\npub fn g(a: lib.S<i64>) {}";
    let files = [
        ("app", "lib", library),
        ("app", "main", main),
        ("app", "b", b),
    ];
    // Neither of `main` and `b` imports the other, whose declarations build
    // the type first when it is checked.
    assert_eq!(codes(&files), [vec![], vec!["E0311"], vec!["E0311"]]);
    // `b` builds the type, a list of it, and then `H`, which only holds that
    // list, before `main` asks for `H`.
    let library = "pub struct S<T> { next: List<S<List<T>>> }\npub struct H<T> { f: List<S<T>> }";
    let main = "import app.lib\nfn f(h: lib.H<i64>) {}";
    let b = "import app.lib\nfn g(s: lib.S<i64>, x: List<lib.S<i64>>, y: lib.H<i64>) {}";
    let files = [
        ("app", "lib", library),
        ("app", "main", main),
        ("app", "b", b),
    ];
    assert_eq!(codes(&files)[1], ["E0311"]);
    // `main` only infers the type that `b` has built.
    let library = "pub struct S<T> { next: List<S<List<T>>> }\npub struct W<T> { pub v: T, pub g: List<S<T>> }";
    let main = "import app.lib\nfn main() { let x = lib.W { v: 1, g: [] } }";
    let b = "import app.lib\nfn g(w: lib.W<i64>) {}";
    let files = [
        ("app", "lib", library),
        ("app", "main", main),
        ("app", "b", b),
    ];
    assert_eq!(codes(&files)[1], ["E0311"]);
}

#[test]
fn an_imported_type_over_a_limit_is_not_placed_by_its_offset_there() {
    let library = "pub struct S<T> { next: List<S<List<T>>> }\npub struct W<T> { pub v: T, pub g: List<S<T>> }";
    // No type is written here, and the declaration is in another file.
    let main = "import app.lib\nfn main() { let x = lib.W { v: 1, g: [] } }";
    let sources = pkg(&[("app", "lib", library), ("app", "main", main)]);
    let results = crate::check_package(&sources);
    assert_eq!(results[1].diagnostics[0].span, 0..0);
}

/// A library with a generic struct, and 101 types for each of its arguments.
fn pairs_library() -> String {
    let names: String = (0..101)
        .map(|i| format!("pub struct S{i} {{}}\n"))
        .collect();
    format!("pub struct P<A, B> {{ pub a: List<A>, pub b: List<B> }}\n{names}")
}

/// Functions whose parameters write the instances of `P` in `range`.
fn writes_pairs(range: std::ops::Range<usize>) -> String {
    let mut src = "import app.lib\n".to_string();
    for (f, chunk) in range.collect::<Vec<_>>().chunks(100).enumerate() {
        let params: String = (chunk.iter())
            .map(|i| format!("a{i}: lib.P<lib.S{}, lib.S{}>, ", i / 101, i % 101))
            .collect();
        src.push_str(&format!("fn f{f}({params}) {{}}\n"));
    }
    src
}

#[test]
fn each_module_counts_only_the_instances_it_needs() {
    // Neither do those of a module that it imports.
    let library = pairs_library();
    let a = writes_pairs(0..5_001);
    let b = format!("import app.a\n{}", writes_pairs(5_001..10_002));
    let files = [
        ("app", "lib", &*library),
        ("app", "a", &a),
        ("app", "b", &b),
    ];
    assert_eq!(all(&files), NONE);
}

#[test]
fn a_type_that_another_module_built_counts_where_it_is_inferred() {
    let library = pairs_library();
    let last = "fn main() { let x = lib.P { a: [lib.S99 {}], b: [lib.S1 {}] } }";
    let main = format!("{}{last}", writes_pairs(0..10_000));
    let b = writes_pairs(10_000..10_001);
    let files = [
        ("app", "lib", &*library),
        ("app", "main", &main),
        ("app", "b", &b),
    ];
    assert_eq!(codes(&files), [vec![], vec!["E0311"], vec![]]);
}

#[test]
fn foreign_type_argument_counts() {
    let m = "pub struct B<T> { pub v: T }\npub struct P { pub n: i64 }\n";
    for main in [
        "import app.m\nfn f(p: m.B<i64, i64>) {}\n",
        "import app.m\nfn f(p: m.P<i64>) {}\n",
        "import app.m\nfn f() { let x = m.P<i64> { n: 1 } }\n",
    ] {
        let found = all(&[("app", "main", main), ("app", "m", m)]);
        assert!(found.contains(&"E0309"), "{main}{found:?}");
    }
}

#[test]
fn foreign_trait_signature_with_a_locally_reused_type_name() {
    let a = "pub trait Taker { fn take(self: &Self, s: String) List<i64> }";
    let main = "import app.a
struct List { n: i64 }
fn call<H: a.Taker>(h: &H, s: &String) { h.take(s) }";
    assert_eq!(all(&[("app", "main", main), ("app", "a", a)]), ["E0702"]);
}

#[test]
fn local_binding_named_like_an_import_takes_method_type_arguments() {
    let m = "pub struct size { pub n: i64 }\npub struct pair { pub n: i64 }\n";
    let main = "import app.m
struct C {}
impl C {
    fn size<T>(self, x: T) {}
    fn pair<T>(self, x: T) {}
}
fn f(m: C) { m.size<i64>(1) }
fn g(c: C) {
    let m = c
    m.pair<i64>(1)
}";
    assert_eq!(all(&[("app", "main", main), ("app", "m", m)]), NONE);
}

#[test]
fn stored_borrows_are_found_through_imported_aliases() {
    let library = "pub type R = &i64\npub type Chain = R\npub type Id = i64\npub struct W<T> { pub value: T }\npub type L<T> = List<T>\npub type B<T> = W<T>\npub type Ph<T> = i64";
    for (main, errors) in [
        ("struct S { x: m.R }\n", &["E0703"][..]),
        ("fn f(x: List<m.Chain>) {}\n", &["E0703"][..]),
        ("fn f(x: m.W<&i64>) {}\n", &["E0703"][..]),
        ("fn f(x: m.L<&i64>) {}\n", &["E0703"][..]),
        ("fn f(x: m.B<m.R>) {}\n", &["E0703"][..]),
        ("fn f(x: m.L<m.Id>, y: m.Ph<&i64>) {}\n", NONE.as_slice()),
        ("fn f(x: m.R, y: m.W<m.Id>) {}\n", NONE.as_slice()),
        ("struct S { x: m.Id, y: List<m.Id> }\n", NONE.as_slice()),
    ] {
        let main = format!("import app.m\n{main}");
        assert_eq!(
            all(&[("app", "main", &main), ("app", "m", library)]),
            errors,
            "{main}"
        );
    }
}

#[test]
fn comptime_let_arguments_and_imported_names() {
    let library = "pub struct Buffer<comptime N: usize> {}\npub fn take<comptime N: usize>() {}\npub const LIMIT: usize = 4";
    let check = |import: &str, usage: &str| {
        let main = format!(
            "import app.lib{import}\nfn f() {{\n    comptime {{\n        let size: usize = 4\n        {usage}\n    }}\n}}"
        );
        all(&[("app", "lib", library), ("app", "main", &main)])
    };
    assert_eq!(check("", "let xs: List<lib.Buffer<size>> = []"), NONE);
    assert_eq!(check("", "lib.take<size>()"), ["E0315"]);
    // The import has the name of the `let`.
    assert_eq!(
        check(" as size", "let xs: List<size.Buffer<size>> = []"),
        ["E0315"]
    );
    assert_eq!(check(" as size", "size.take<size>()"), ["E0315"]);
}

#[test]
fn never_is_proved_through_an_imported_module() {
    let lib = "pub error LE { NotFound, Bad(path: String) }
pub enum En { A, B(n: i64) }
pub struct S { pub k: i64 }
impl S {
pub fn new() S = S { k: 1 }
pub fn stop() never { panic(\"a\") }
pub fn fail(self: &Self) never { panic(\"a\") }
pub fn len(self: &Self) i64 { 1 }
}
impl En { pub fn fail(self: &Self) never { panic(\"a\") } }
";
    let check = |item: &str| {
        let main = format!("import app.h\n{item}\n");
        all(&[("app", "main", &main), ("app", "h", lib)])
    };
    for item in [
        "fn f() h.LE!never { return h.LE.NotFound }",
        "fn f() h.LE!never { return h.LE.Bad(path: \"a\".toString()) }",
        "fn f() h.LE!never { h.LE.Bad(path: \"a\".toString()) }",
        "fn f(e: h.LE) h.LE!never { return e }",
        "fn f() never { h.S.stop() }",
        "fn f() never { let s = h.S.new()\ns.fail() }",
        "fn f() never { h.S.new().fail() }",
        "fn f(e: h.En) never { e.fail() }",
        "fn f(e: &h.En) never { e.fail() }",
        "type A = h.S\nfn f() never { A.stop() }",
    ] {
        assert_eq!(check(item), NONE, "{item}");
    }
    for item in [
        "fn f() never { h.S.new() }",
        "fn f(s: &h.S) never { s.len() }",
        "fn f() h.LE!never { h.S.new() }",
    ] {
        assert!(check(item).contains(&"E0401"), "{item}");
    }
}

#[test]
fn arguments_of_imported_methods_take_the_type_of_the_parameter() {
    let library = "
        pub struct P { pub n: i64 }
        pub distinct Id = u32
        impl P { pub fn take(self: &Self, x: Option<u8>) {} }
        impl Id { pub fn take(self: &Self, x: Option<u8>) {} }
        impl Iterator for Id { fn next(self: &mut Self) Option<i64> = None }
    ";
    for (value, expected) in [("1", &NONE[..]), ("'c'", &["E0401"; 4])] {
        let user = format!(
            "import app.m
            fn f(p: &m.P, id: m.Id) {{
                p.take(Some({value}))
                id.take(Some({value}))
                Some({value}) |> p.take()
                Some({value}) |> id.take()
                for x in id {{ }}
            }}"
        );
        let found = all(&[("app", "m", library), ("app", "main", &user)]);
        assert_eq!(found, expected);
    }
}

#[test]
fn a_literal_of_an_imported_generic_struct_takes_the_expected_type() {
    let model = "pub struct H<T> { pub f: T }\npub struct P<T> { pub a: T }\n";
    for (body, expected) in [
        ("let h: m.H<u8> = m.H { f: 3 }", &[][..]),
        ("let h: m.H<u8> = m.H { f: 300 }", &["E0101"]),
        ("let h: m.H<u8> = m.H { f: \"s\" }", &["E0401"]),
        ("let p: m.P<u8> = m.H { f: y }", &["E0401"]),
    ] {
        let main = format!("import app.model as m\nfn f(y: u8) {{ {body} }}\n");
        let found = all(&[("app", "main", &main), ("app", "model", model)]);
        assert_eq!(found, expected, "{body}");
    }
}
