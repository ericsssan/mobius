//! Move checking (spec §7.1, §4.9): one failing and one passing program per
//! case.

use crate::check_source;

fn codes(src: &str) -> Vec<&'static str> {
    check_source(&format!("{PRELUDE}{src}"))
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

fn notes(src: &str) -> Vec<String> {
    check_source(&format!("{PRELUDE}{src}"))
        .diagnostics
        .iter()
        .flat_map(|d| d.notes.clone())
        .collect()
}

const PRELUDE: &str = "struct User {
    name: String
    age: i64 = 0
}
fn mk() User = todo()
fn take(u: User) {}
fn show(u: &User) {}
";

const NONE: [&str; 0] = [];

#[test]
fn use_after_move() {
    assert_eq!(
        codes("fn f() {\n    let a = mk()\n    let b = a\n    print(&a.name)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f() {\n    let a = mk()\n    let b = a.clone()\n    print(&a.name)\n}\n"),
        NONE
    );
}

#[test]
fn message_names_the_line_and_fix_clones() {
    let src = format!("{PRELUDE}fn f() {{\n    let a = mk()\n    let b = a\n    show(&a)\n}}\n");
    let r = check_source(&src);
    let d = &r.diagnostics[0];
    assert_eq!(d.message, "use of moved value `a` (moved on line 10)");
    let fixed = mobius_diagnostics::apply_fix(&src, &d.fixes[0]);
    assert!(fixed.contains("let b = a.clone()"));
    assert!(check_source(&fixed).diagnostics.is_empty());
}

#[test]
fn move_through_argument() {
    assert_eq!(
        codes("fn f(u: User) {\n    take(u)\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    show(&u)\n    take(u)\n}\n"),
        NONE
    );
}

#[test]
fn move_in_loop() {
    assert_eq!(
        codes("fn f(u: User) {\n    for i in 0..3 {\n        take(u)\n    }\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User, c: bool) {\n    while c {\n        take(u)\n    }\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    loop {\n        take(u)\n        break\n    }\n}\n"),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(u: User) {\n    for i in 0..3 {\n        take(u.clone())\n    }\n    take(u)\n}\n"
        ),
        NONE
    );
}

#[test]
fn move_in_loop_reassigned_each_iteration() {
    assert_eq!(
        codes(
            "fn f() {\n    var u = mk()\n    for i in 0..3 {\n        take(u)\n        u = mk()\n    }\n    take(u)\n}\n"
        ),
        NONE
    );
}

#[test]
fn while_let_owned_copy_shadows_condition_and_body_bindings() {
    assert_eq!(
        codes(
            "fn step(n: i64) Option<i64> = if n > 0 { Some(n - 1) } else { None }
fn f() {
    var n: i64 = 3
    while let Some(n) = step(n) {
        let first: i64 = n
        let second: i64 = n
        let n = first == second
        assert(n)
        break
    }
    n = n + 1
}
"
        ),
        NONE
    );
}

#[test]
fn while_let_owned_move_on_each_loop_edge() {
    for edge in ["", "continue", "break"] {
        assert_eq!(
            codes(&format!(
                "fn next(n: i64) Option<String> = if n > 0 {{ Some(\"item ${{n}}\") }} else {{ None }}
fn consume(s: String) {{}}
fn f() {{
    var remaining: i64 = 2
    while let Some(s) = next(remaining) {{
        let len: i64 = s.len()
        consume(s)
        remaining = remaining - len
        {edge}
    }}
    print(remaining)
}}
"
            )),
            NONE,
            "{edge}"
        );
    }
}

#[test]
fn while_let_condition_loan_requires_a_backedge_from_the_access() {
    for (edge, expected) in [
        ("break", &[][..]),
        ("return", &[][..]),
        ("continue", &["E0709"][..]),
        ("", &["E0709"][..]),
    ] {
        assert_eq!(
            codes(&format!(
                "fn next(value: &i64) Option<i64> = Some(1)
fn f(change: bool) {{
    var value: i64 = 0
    let holder = &value
    while let Some(item) = next(holder) {{
        if change {{
            value = item
            {edge}
        }}
    }}
}}
"
            )),
            expected,
            "{edge}"
        );
    }
}

#[test]
fn move_in_one_branch() {
    assert_eq!(
        codes("fn f(u: User, c: bool) {\n    if c {\n        take(u)\n    }\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes(
            "fn f(u: User, c: bool) {\n    if c {\n        take(u)\n    } else {\n        show(&u)\n    }\n    show(&u)\n}\n"
        ),
        ["E0701"]
    );
    assert_eq!(
        codes(
            "fn f(u: User, c: bool) {\n    if c {\n        take(u)\n    } else {\n        take(u)\n    }\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(u: User, c: bool) {\n    if c {\n        take(u)\n        return\n    }\n    take(u)\n}\n"
        ),
        NONE
    );
}

#[test]
fn move_in_one_match_arm() {
    let e = "enum E {\n    A\n    B\n}\n";
    assert_eq!(
        codes(&format!(
            "{e}fn f(u: User, e: E) {{\n    match e {{\n        A => take(u)\n        B => {{}}\n    }}\n    take(u)\n}}\n"
        )),
        ["E0701"]
    );
    assert_eq!(
        codes(&format!(
            "{e}fn f(u: User, e: E) {{\n    match e {{\n        A => take(u)\n        B => show(&u)\n    }}\n}}\n"
        )),
        NONE
    );
}

#[test]
fn match_binding_moves_scrutinee() {
    let e = "enum Box {\n    Full(u: User)\n    Num(n: i64)\n    Empty\n}\n";
    assert_eq!(
        codes(&format!(
            "{e}fn f(b: Box) {{\n    match b {{\n        Full(u) => take(u)\n        _ => {{}}\n    }}\n    match b {{\n        _ => {{}}\n    }}\n}}\n"
        )),
        ["E0701"]
    );
    assert_eq!(
        codes(&format!(
            "{e}fn f(b: Box) {{\n    match b {{\n        Num(n) => {{}}\n        _ => {{}}\n    }}\n    match b {{\n        _ => {{}}\n    }}\n}}\n"
        )),
        NONE
    );
}

#[test]
fn move_into_lambda_capture() {
    assert_eq!(
        codes(
            "fn f(u: User) {\n    let g = (x: i64) => u.age > x\n    take(u)\n    let b = g(1)\n}\n"
        ),
        ["E0709"]
    );
    // A lambda kept in a local borrows its captures (§7.6), so the move
    // after its last call is fine.
    assert_eq!(
        codes(
            "fn f(u: User) {\n    let g = (x: i64) => u.age > x\n    let b = g(1)\n    take(u)\n}\n"
        ),
        NONE
    );
    // An escaping lambda moves its captures in.
    assert_eq!(
        codes(
            "fn keep(g: escaping fn(i64) bool) {}\nfn f(u: User) {\n    keep((x: i64) => u.age > x)\n    take(u)\n}\n"
        ),
        ["E0701"]
    );
    // A lambda passed straight to a non-escaping parameter borrows.
    assert_eq!(
        codes(
            "fn each(g: fn(i64) bool) {}\nfn f(u: User) {\n    each(x => u.age > x)\n    take(u)\n}\n"
        ),
        NONE
    );
    // Copy captures never move.
    assert_eq!(
        codes("fn f(n: i64) {\n    let g = (x: i64) => x + n\n    let m = n\n}\n"),
        NONE
    );
}

#[test]
fn move_out_of_capture_is_e0702() {
    assert_eq!(
        codes("fn each(g: fn(i64) void) {}\nfn f(u: User) {\n    each(x => take(u))\n}\n"),
        ["E0702"]
    );
    assert_eq!(
        codes("fn each(g: fn(i64) void) {}\nfn f(u: User) {\n    each(x => take(u.clone()))\n}\n"),
        NONE
    );
}

#[test]
fn partial_move() {
    assert_eq!(
        codes("fn f(u: User) {\n    let n = u.name\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    let n = u.name\n    let m = u.name\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) i64 {\n    let n = u.name\n    let a = u.age\n    a + u.age\n}\n"),
        NONE
    );
}

#[test]
fn partial_move_by_destructuring() {
    assert_eq!(
        codes("fn f(u: User) {\n    let { name, .. } = u\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) i64 {\n    let { name, .. } = u\n    u.age\n}\n"),
        NONE
    );
}

#[test]
fn reassigned_field_restores_whole() {
    assert_eq!(
        codes(
            "fn f(var u: User) {\n    let n = u.name\n    u.name = \"b\".toString()\n    take(u)\n}\n"
        ),
        NONE
    );
}

#[test]
fn move_out_of_borrow_is_e0702() {
    assert_eq!(codes("fn f(r: &User) String = r.name\n"), ["E0702"]);
    assert_eq!(codes("fn f(r: &User) String = r.name.clone()\n"), NONE);
    assert_eq!(codes("fn f(r: &User) i64 = r.age\n"), NONE);
    assert_eq!(
        codes("impl User {\n    fn n(self: &Self) String = self.name\n}\n"),
        ["E0702"]
    );
    assert_eq!(
        codes("impl User {\n    fn n(self) String = self.name\n}\n"),
        NONE
    );
}

#[test]
fn copy_types_never_move() {
    assert_eq!(
        codes(
            "fn f(r: &User, s: &str) {\n    let a = 1\n    let b = a\n    let c = a\n    let t = true\n    let t2 = t\n    let t3 = t\n    let s2 = s\n    let s3 = s\n    show(r)\n    show(r)\n    let x: f64 = 1.5\n    let y = x\n    let z = x\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(s: String) {\n    let a = s\n    let b = s\n}\n"),
        ["E0701"]
    );
}

#[test]
fn reassign_after_move() {
    assert_eq!(
        codes("fn f() {\n    var u = mk()\n    take(u)\n    u = mk()\n    take(u)\n}\n"),
        NONE
    );
    assert_eq!(
        codes("fn f() {\n    var u = mk()\n    take(u)\n    take(u)\n    u = mk()\n}\n"),
        ["E0701"]
    );
}

#[test]
fn moved_value_in_defer() {
    assert_eq!(
        codes("fn f(u: User) {\n    defer show(&u)\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    defer show(&u)\n    show(&u)\n}\n"),
        NONE
    );
    assert!(
        notes("fn f(u: User) {\n    defer show(&u)\n    take(u)\n}\n")
            .iter()
            .any(|n| n.contains("defer"))
    );
}

#[test]
fn moved_value_in_errdefer() {
    let set = "error E {\n    Bad\n}\nfn g() E!i64 = 1\n";
    assert_eq!(
        codes(&format!(
            "{set}fn f(u: User) E!i64 {{\n    errdefer show(&u)\n    take(u)\n    let x = try g()\n    x\n}}\n"
        )),
        ["E0701"]
    );
    // The success return does not run the errdefer.
    assert_eq!(
        codes(&format!(
            "{set}fn f(u: User) E!User {{\n    errdefer show(&u)\n    let x = try g()\n    u\n}}\n"
        )),
        NONE
    );
}

#[test]
fn defer_in_loop_consumes_each_iteration() {
    assert_eq!(
        codes("fn f(u: User) {\n    for i in 0..2 {\n        defer take(u)\n    }\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    for i in 0..2 {\n        defer show(&u)\n    }\n}\n"),
        NONE
    );
}

#[test]
fn unknown_type_is_treated_as_moved() {
    // Strict: a value whose type the checker does not know is moved, and the
    // diagnostic says why.
    let src = "fn f(xs: List<i64>) {\n    let n = xs.sum()\n    let a = n\n    let b = n\n}\n";
    assert_eq!(codes(src), ["E0701"]);
    assert!(notes(src).iter().any(|n| n.contains("does not know")));
    assert_eq!(
        codes(
            "fn f(xs: List<i64>) {\n    let n: i64 = xs.sum()\n    let a = n\n    let b = n\n}\n"
        ),
        NONE
    );
}

#[test]
fn struct_literal_moves_fields_and_spread() {
    assert_eq!(
        codes("fn f(n: String) {\n    let u = User { name: n }\n    let v = User { name: n }\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    let v = User { age: 1, ...u }\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(u: User) {\n    let v = User { age: 1, ...u }\n    take(v)\n}\n"),
        NONE
    );
}

#[test]
fn for_range_binding_is_copy() {
    assert_eq!(
        codes(
            "fn f() i64 {\n    var s = 0\n    for i in 0..3 {\n        s = s + i * i\n    }\n    s\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f() {\n    for i in 0..3 {\n        let a = i\n        let b = i\n    }\n}\n"),
        NONE
    );
    // A non-range iterable is not typed yet: its items are treated as moved.
    assert_eq!(
        codes(
            "fn f(xs: List<User>) {\n    for u in xs {\n        take(u)\n        take(u)\n    }\n}\n"
        ),
        ["E0701"]
    );
}

#[test]
fn if_let_payload_takes_scrutinee_type() {
    assert_eq!(
        codes(
            "fn f(o: Option<i64>) i64 {\n    let r = if let Some(x) = o {\n        let y = x\n        x + y\n    } else {\n        0\n    }\n    r\n}\n"
        ),
        NONE
    );
    // Binding a copy payload leaves the scrutinee usable.
    assert_eq!(
        codes(
            "fn f(o: Option<i64>) Option<i64> {\n    if let Some(x) = o {\n        print(\"${x}\")\n    }\n    o\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(o: Option<User>) Option<User> {\n    if let Some(u) = o {\n        take(u)\n    }\n    o\n}\n"
        ),
        ["E0701"]
    );
}

#[test]
fn if_let_shadowed_outer_move_is_joined() {
    let src = format!(
        "{PRELUDE}fn f(value: User, candidate: Option<User>) {{
    if let Some(value) = candidate {{
        take(value)
    }} else {{
        take(value)
    }}
    show(&value)
}}
"
    );
    let result = check_source(&src);
    assert_eq!(result.diagnostics.len(), 1, "{:?}", result.diagnostics);
    let diagnostic = &result.diagnostics[0];
    assert_eq!(diagnostic.code, "E0701");
    assert_eq!(diagnostic.span.start, src.rfind("value").unwrap());

    let without_else_move = src.replace(
        "else {\n        take(value)",
        "else {\n        show(&value)",
    );
    assert!(check_source(&without_else_move).diagnostics.is_empty());
}

#[test]
fn option_pattern_binding_can_shadow_its_scrutinee() {
    for (ty, use_value, expected) in [
        ("i64", "let copy = n\n print(n)", NONE.as_slice()),
        ("User", "take(n)", &["E0701"]),
    ] {
        for branch in [
            format!("if let Some(n) = n {{ {use_value} }}"),
            format!("match n {{ Some(n) => {{ {use_value} }}, None => {{}} }}"),
        ] {
            assert_eq!(
                codes(&format!(
                    "fn f(n: Option<{ty}>) Option<{ty}> {{\n {branch}\n n\n}}\n"
                )),
                expected,
                "{branch}",
            );
        }
    }
}

#[test]
fn operator_operands_are_read() {
    assert_eq!(
        codes(
            "fn f(xs: List<i64>) {\n    let n = xs.len()\n    let m = n + n\n    let b = n > 1 && n < 5\n    var t = 0\n    t += n\n    t += n\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(xs: &List<i64>) {\n    let t = xs.iter().sum()\n    let u = t + t\n    let v = -t\n}\n"
        ),
        NONE
    );
    // Passing the same unknown value on twice still moves it.
    assert_eq!(
        codes(
            "fn g(x: i64) {}\nfn f(xs: List<i64>) {\n    let n = xs.sum()\n    g(n)\n    g(n)\n}\n"
        ),
        ["E0701"]
    );
    // A length is an `i64`, which copies (§4.1).
    assert_eq!(
        codes("fn f(xs: List<i64>) {\n    let n = xs.len()\n    let a = n\n    let b = n\n}\n"),
        NONE
    );
}

#[test]
fn join_note_only_after_a_join() {
    let straight = "fn f(u: User) {\n    take(u)\n    take(u)\n}\n";
    assert!(!notes(straight).iter().any(|n| n.contains("paths join")));
    let branch = "fn f(u: User, c: bool) {\n    if c {\n        take(u)\n    }\n    take(u)\n}\n";
    assert!(notes(branch).iter().any(|n| n.contains("paths join")));
}

#[test]
fn unknown_method_moves_receiver() {
    // `frob` is declared in no `impl`: the receiver moves.
    assert_eq!(
        codes("fn f(u: User) {\n    u.frob()\n    take(u)\n}\n"),
        ["E0701"]
    );
    assert_eq!(
        codes("fn f(s: String) {\n    let n = s.frob()\n    print(s)\n}\n"),
        ["E0701"]
    );
    // A copy receiver never moves; a borrow is copy.
    assert_eq!(
        codes(
            "fn f(n: i64, r: &User) {\n    n.frob()\n    let m = n\n    r.frob()\n    show(r)\n}\n"
        ),
        NONE
    );
    // Declared methods use their `self` mode.
    assert_eq!(
        codes(
            "impl User {\n    fn greet(self: &Self) i64 = 1\n    fn into(self) String = self.name\n}\nfn f(u: User) {\n    u.greet()\n    take(u)\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "impl User {\n    fn into(self) String = self.name\n}\nfn f(u: User) {\n    u.into()\n    take(u)\n}\n"
        ),
        ["E0701"]
    );
}

#[test]
fn index_move_is_e0702() {
    assert_eq!(
        codes("fn f(xs: []User) {\n    let u = xs[0]\n}\n"),
        ["E0702"]
    );
    assert_eq!(
        codes("fn f(xs: List<User>) {\n    take(xs[0])\n}\n"),
        ["E0702"]
    );
    assert_eq!(
        codes(
            "fn f(xs: []User) {\n    let u = xs[0].clone()\n    show(&xs[1])\n    let a = xs[0].age\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(xs: []i64) i64 {\n    let a = xs[0]\n    a + xs[1]\n}\n"),
        NONE
    );
}

#[test]
fn std_methods_borrow() {
    assert_eq!(
        codes("fn f(s: String) {\n    let n = s.len()\n    print(s)\n}\n"),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(xs: List<i64>) List<i64> {\n    let a = xs.contains(1)\n    let b = xs.isEmpty()\n    xs\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(xs: List<i64>) List<i64> {\n    let a = xs.frob()\n    xs\n}\n"),
        ["E0701"]
    );
}

#[test]
fn method_lookup_uses_receiver_type() {
    // A by-value `get` on `Bag` does not make `List.get` move.
    let bag = "struct Bag {\n    n: i64\n}\nimpl Bag {\n    fn get(self) i64 = self.n\n}\n";
    assert_eq!(
        codes(&format!(
            "{bag}fn f(xs: List<User>) List<User> {{\n    let a = xs.get(0)\n    xs\n}}\n"
        )),
        NONE
    );
    assert_eq!(
        codes(&format!(
            "{bag}fn f(b: Bag) {{\n    let a = b.get()\n    let c = b\n}}\n"
        )),
        ["E0701"]
    );
    // `User` declares no `get`, so its std-named `clone` still borrows.
    assert_eq!(
        codes(&format!(
            "{bag}fn f(u: User) {{\n    let a = u.clone()\n    take(u)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn list_and_map_index_element_type() {
    assert_eq!(
        codes("fn f(xs: List<i64>) i64 {\n    let a = xs[0]\n    a + xs[1]\n}\n"),
        NONE
    );
    assert_eq!(
        codes("fn f(m: Map<String, i64>) i64 {\n    let a = m[\"k\"]\n    a\n}\n"),
        NONE
    );
    assert_eq!(
        codes("fn f(xs: List<User>) {\n    let u = xs[0]\n}\n"),
        ["E0702"]
    );
    assert_eq!(
        codes("fn f(m: Map<String, User>) {\n    let u = m[\"k\"]\n}\n"),
        ["E0702"]
    );
    assert_eq!(codes("fn f(xs: List<User>) i64 = xs[0].age\n"), NONE);
}

#[test]
fn indexing_shared_list_alias_copies_only_copy_elements() {
    assert_eq!(
        codes(
            "fn f(xs: List<i64>) i64 {\n let r = &xs\n let alias = r\n let n = alias[0]\n n\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes("fn f(xs: List<User>) User {\n let r = &xs\n let alias = r\n alias[0]\n}\n"),
        ["E0702"]
    );
    assert_eq!(codes("fn f(xs: List<i64>) i64 = (&xs)[0]\n"), NONE);
}

#[test]
fn shared_struct_non_copy_field_follows_borrow_rules() {
    assert_eq!(codes("fn f(p: &User) String = (p).name\n"), ["E0702"]);
    assert_eq!(codes("fn f(p: &User) &str = (p).name\n"), NONE);
}

#[test]
fn shared_struct_alias_cannot_move_a_non_copy_field() {
    assert_eq!(
        codes("fn f(p: &User) String {\n let alias = p\n alias.name\n}\n"),
        ["E0702"]
    );
}

#[test]
fn resolved_option_predicate_result_can_be_copied() {
    assert_eq!(
        codes(
            "fn useFlag(b: bool) {}\nfn f(o: Option<i64>) {\n let present = o.isSome()\n useFlag(present)\n useFlag(present)\n}\n"
        ),
        NONE
    );
}

#[test]
fn not_on_bool_param_reads() {
    assert_eq!(
        codes("fn f(b: bool) bool {\n    let c = !b\n    !b && c\n}\n"),
        NONE
    );
}

const PS: &str = "struct P {\n    y: i64\n    name: String\n}\nstruct S {\n    items: List<i64>\n    ps: List<P>\n    names: List<String>\n}\n";

#[test]
fn index_through_struct_field_uses_its_written_type() {
    assert_eq!(codes(&format!("{PS}fn f(s: &S) i64 = s.items[0]\n")), NONE);
    assert_eq!(
        codes(&format!("{PS}fn f(s: &S) {{\n    let n = s.names[0]\n}}\n")),
        ["E0702"]
    );
    assert_eq!(
        codes(&format!("{PS}fn f(s: &S) {{\n    let p = s.ps[0]\n}}\n")),
        ["E0702"]
    );
}

#[test]
fn nested_index_follows_the_element_type() {
    assert_eq!(codes("fn f(xs: &List<List<i64>>) i64 = xs[0][1]\n"), NONE);
    assert_eq!(codes("fn f(xs: &[][]i64) i64 = xs[0][1]\n"), NONE);
    assert_eq!(
        codes("fn f(xs: &List<List<User>>) {\n    take(xs[0][1])\n}\n"),
        ["E0702"]
    );
    assert_eq!(
        codes("fn f(xs: &List<List<User>>) {\n    let ys = xs[0]\n}\n"),
        ["E0702"]
    );
}

#[test]
fn copy_field_of_an_indexed_element_reads() {
    assert_eq!(
        codes(&format!("{PS}fn f(ps: &List<P>) i64 = ps[0].y\n")),
        NONE
    );
    assert_eq!(codes(&format!("{PS}fn f(s: &S) i64 = s.ps[0].y\n")), NONE);
    assert_eq!(
        codes(&format!("{PS}fn f(ps: &List<P>) String = ps[0].name\n")),
        ["E0702"]
    );
    assert_eq!(
        codes(&format!("{PS}fn f(s: &S) String = s.ps[0].name\n")),
        ["E0702"]
    );
    // Element type unknown: still strict.
    assert_eq!(
        codes("fn f() {\n    for xs in todo() {\n        let a = xs[0].y\n    }\n}\n"),
        ["E0702"]
    );
}

#[test]
fn std_collection_methods_read_unless_consuming() {
    for (m, recv) in [
        ("trim()", "String"),
        ("split(\",\")", "String"),
        ("startsWith(\"a\")", "String"),
        ("find(\"a\")", "String"),
        ("endsWith(\"a\")", "String"),
        ("any((x) => x > 1)", "List<i64>"),
        ("containsKey(1)", "Map<i64, i64>"),
    ] {
        assert_eq!(
            codes(&format!(
                "fn f(s: {recv}) {recv} {{\n    let t = s.{m}\n    s\n}}\n"
            )),
            NONE,
            "{m}"
        );
    }
    for m in ["intoIter()", "drain()"] {
        assert_eq!(
            codes(&format!(
                "fn f(s: List<User>) List<User> {{\n    let t = s.{m}\n    s\n}}\n"
            )),
            ["E0701"],
            "{m}"
        );
    }
    // Through a struct field's written type.
    assert_eq!(
        codes(&format!(
            "{PS}fn f(s: S) S {{\n    let t = s.names.isEmpty()\n    let u = s.items.any((x) => x > 1)\n    s\n}}\n"
        )),
        NONE
    );
    // A method name std does not know still moves a std receiver.
    assert_eq!(
        codes("fn f(s: String) String {\n    let t = s.frob()\n    s\n}\n"),
        ["E0701"]
    );
    // A user type keeps strict method lookup.
    assert_eq!(
        codes("fn f(u: User) {\n    let t = u.trim()\n    take(u)\n}\n"),
        ["E0701"]
    );
}

#[test]
fn std_receiver_typed_through_a_function_return() {
    let g = "fn g() String = \"a\".toString()\n";
    assert_eq!(
        codes(&format!(
            "{g}fn f() String {{\n    let s = g()\n    let t = s.trim()\n    s\n}}\n"
        )),
        NONE
    );
    assert_eq!(
        codes(&format!(
            "{g}fn f() String {{\n    let s = g()\n    let t = s\n    s\n}}\n"
        )),
        ["E0701"]
    );
}

#[test]
fn package_types_named_like_std_stay_strict() {
    let string = "struct String {\n    v: i64\n}\nimpl String {\n    fn trim(self: String) i64 = self.v\n}\nfn mkstr() String = String { v: 1 }\n";
    assert_e0701(codes(&format!(
        "{string}fn f(s: String) String {{\n    let t = s.trim()\n    s\n}}\n"
    )));
    assert_e0701(codes(&format!(
        "{string}fn f() String {{\n    let s: String = mkstr()\n    let t = s.trim()\n    s\n}}\n"
    )));
    let list = "struct List<T> {\n    v: T\n}\nimpl List {\n    fn find(self: List<i64>) i64 = self.v\n}\nfn mklist() List<i64> = List { v: 1 }\n";
    assert_e0701(codes(&format!(
        "{list}fn f(xs: List<i64>) List<i64> {{\n    let t = xs.find()\n    xs\n}}\n"
    )));
    assert_e0701(codes(&format!(
        "{list}fn f() List<i64> {{\n    let xs: List<i64> = mklist()\n    let t = xs.find()\n    xs\n}}\n"
    )));
    let data = "struct Data {\n    n: i64\n}\nstruct String {\n    buf: Data\n}\nimpl String {\n    fn get(self) Data = self.buf\n    fn clone(self) Data = self.buf\n}\nfn use(s: String) {}\n";
    for m in ["get", "clone"] {
        assert_e0701(codes(&format!(
            "{data}fn f(s: String) {{\n    let a = s.{m}()\n    use(s)\n}}\n"
        )));
    }
    // A generic parameter named like a std type is not std either.
    assert_e0701(codes(
        "fn f<String>(s: String) String {\n    let t = s.trim()\n    s\n}\n",
    ));
}

/// A shadowed std name must retain the user method's move semantics.
#[track_caller]
fn assert_e0701(got: Vec<&'static str>) {
    assert_eq!(got, ["E0701"]);
}

#[test]
fn package_list_reached_through_fields_and_indexing_stays_strict() {
    let list = "struct List {\n    n: String\n}\nimpl List {\n    fn find(self, s: str) i64 = 1\n    fn trim(self) i64 = 1\n}\nstruct Bag {\n    l: List\n}\n";
    for f in [
        "fn a1(bs: &[]Bag) i64 = bs[0].l.find(\"a\")\n",
        "fn a3(ls: &[]List) i64 = ls[0].trim()\n",
        "fn a7(b: &Bag) i64 = b.l.trim()\n",
    ] {
        assert!(codes(&format!("{list}{f}")).contains(&"E0702"), "{f}");
    }
}

#[test]
fn generic_bound_mentioning_a_std_name_is_not_a_shadow() {
    assert_eq!(
        codes("fn f<T: Eq<String>>(bs: &[]String, x: T) i64 = bs[0].trim().len()\n"),
        NONE
    );
}

#[test]
fn unknown_receivers_move_even_for_std_names() {
    for method in ["len", "clone", "get", "trim"] {
        assert_eq!(
            codes(&format!(
                "fn f() {{\n    let x = (mk(), mk())\n    let y = x.{method}()\n    let z = x\n}}\n"
            )),
            ["E0701"],
            "{method}"
        );
    }
}

#[test]
fn named_missing_methods_move_except_implicit_clone() {
    for method in ["len", "get", "trim"] {
        assert_eq!(
            codes(&format!(
                "fn f(x: User) {{\n    let y = x.{method}()\n    take(x)\n}}\n"
            )),
            ["E0701"],
            "{method}"
        );
    }
    assert_eq!(
        codes("fn f(x: User) {\n    let y = x.clone()\n    take(x)\n}\n"),
        NONE
    );
    assert_eq!(
        codes(
            "impl User {\n    fn clone(self) User = self\n}\nfn f(x: User) {\n    let y = x.clone()\n    take(x)\n}\n"
        ),
        ["E0701"]
    );
}

#[test]
fn generic_clone_stays_strict_even_with_same_named_struct() {
    let f = "fn f<T>(x: T) {\n    let y = x.clone()\n    let z = x\n}\n";
    assert_eq!(codes(f), ["E0701"]);
    assert_eq!(
        codes(&format!(
            "struct T {{ n: i64 }}\nimpl T {{\n    fn clone(self: &Self) i64 = 1\n}}\n{f}"
        )),
        ["E0701"]
    );
}

#[test]
fn a_break_in_a_loop_header_takes_its_moves_to_the_outer_loop() {
    for header in [
        "while (if b { take(u)\n break } else { false }) { }",
        "while let Some(x) = (if b { take(u)\n break } else { Some(1) }) { break }",
        "while (match b { true => { take(u)\n break }, false => false }) { }",
        "for i in 0..(if b { take(u)\n break } else { 1 }) { }",
    ] {
        let f = |inner: &str, after: &str| {
            codes(&format!(
                "fn f(u: User, b: bool) {{\n    loop {{\n        {header}\n        {inner}\n        return\n    }}\n    {after}\n}}\n"
            ))
        };
        assert_eq!(f("", "take(u)"), ["E0701"], "{header}");
        assert_eq!(f("take(u)", ""), NONE, "{header}");
    }
}

#[test]
fn a_break_in_a_loop_header_ends_the_scope_of_a_pattern() {
    let f = |used: &str| {
        codes(&format!(
            "fn some() Option<User> = Some(mk())\nfn f() {{\n    let u = mk()\n    var y = &u\n    loop {{\n        while (if let Some(x) = some() {{ y = &x\n            break }} else {{ false }}) {{ }}\n        return\n    }}\n    show({used})\n}}\n"
        ))
    };
    assert_eq!(f("y"), ["E0707"]);
    assert_eq!(f("&u"), NONE);
}

#[test]
fn a_break_in_a_loop_header_gives_a_mutable_reference() {
    for header in [
        "while (if b { break @ } else { false }) { }",
        "while let Some(x) = (if b { break @ } else { Some(1) }) { return }",
        "for i in 0..(if b { break @ } else { 1 }) { }",
    ] {
        let f = |value: &str| {
            let header = header.replace('@', value);
            codes(&format!(
                "fn f(a: &mut User, c: &User, b: bool) {{\n    let x: &mut User = loop {{\n        {header}\n        break a\n    }}\n}}\n"
            ))
        };
        assert_eq!(f("c"), ["E0401"], "{header}");
        assert_eq!(f("a"), NONE, "{header}");
    }
}

/// The text around a jump: a borrow of `t` is in `keep` when the jump leaves
/// the scope of `t`.
fn leaves(jump: &str, owner: &str, kept: &str, (before, top, after): (&str, &str, &str)) -> String {
    let body = owner.replace('@', &format!("keep = {kept}\n{jump}\nkeep = &o"));
    format!(
        "error E {{ A }}\nfn some() Option<User> = Some(mk())\nfn fail() E!i64 = error.A\nfn c() bool = true\nfn f() E!i64 {{\n    let o = mk()\n    var keep = &o\n    {before}\n    while c() {{\n        {top}\n        {body}\n    }}\n    {after}\n    1\n}}\n"
    )
}

#[test]
fn a_borrow_does_not_outlive_its_scope_through_a_jump() {
    let after = ("", "", "show(keep)");
    let top = ("", "show(keep)", "");
    let deferred = ("defer show(keep)", "", "");
    for (jump, used) in [
        ("if c() { break }", after),
        ("if c() { continue }", after),
        ("if c() { continue }", top),
        ("match c() { true => { break }, false => { } }", after),
        ("let q = fail() catch { break }", after),
        ("let q = fail() catch e => break", after),
        ("while (if c() { break } else { false }) { }", after),
        ("for i in 0..2 { if c() { break } }\n{ { break } }", after),
        ("if c() { break }", deferred),
        ("if c() { return 2 }", deferred),
        ("if c() { return error.A }", deferred),
        ("let q = try fail()", deferred),
    ] {
        for owner in [
            "let t = mk()\n@",
            "if c() { let t = mk()\nif c() { @ } }",
            "if let Some(t) = some() { @ }",
            "match some() { Some(t) => { @ }, None => { } }",
        ] {
            let src = leaves(jump, owner, "&t", used);
            assert_eq!(codes(&src), ["E0707"], "{src}");
            for right in [
                leaves(jump, owner, "&o", used),
                leaves(jump, owner, "&t", ("", "", "show(&o)")),
                leaves(jump, owner, "&t", ("", "", "keep = &o\nshow(keep)")),
            ] {
                assert_eq!(codes(&right), NONE, "{right}");
            }
        }
    }
    for jump in ["break", "continue"] {
        let f = |kept: &str| {
            codes(&format!(
                "fn some() Option<User> = Some(mk())\nfn f(b: bool) {{\n    let o = mk()\n    var keep = &o\n    while let Some(t) = some() {{\n        keep = {kept}\n        if b {{ {jump} }}\n        keep = &o\n    }}\n    show(keep)\n}}\n"
            ))
        };
        assert_eq!(f("&t"), ["E0707"], "{jump}");
        assert_eq!(f("&o"), NONE, "{jump}");
    }
    let moved = "fn f() User = loop {\n    let t = mk()\n    break t\n}\n";
    assert_eq!(codes(moved), NONE);
}

#[test]
fn an_errdefer_runs_before_the_bindings_of_its_block_end() {
    let f = |outer: &str, inner: &str| {
        codes(&format!(
            "error E {{ A }}\nfn f(b: bool) E!i64 {{\n    let o = mk()\n    var keep = &o\n    {outer}\n    {{\n        let t = mk()\n        keep = &t\n        {inner}\n        if b {{ return error.A }}\n        keep = &o\n    }}\n    1\n}}\n"
        ))
    };
    assert_eq!(f("", "errdefer show(keep)"), NONE);
    assert_eq!(f("errdefer show(keep)", ""), ["E0707"]);
}

#[test]
fn an_errdefer_is_checked_at_every_return() {
    let code = codes(
        "error E { A }\nfn fail() E!i64 = error.A\nfn f(b: bool) E!i64 {\n    let u = mk()\n    errdefer show(&u)\n    take(u)\n    if b { return 1 }\n    fail()\n}\n",
    );
    assert_eq!(code, ["E0701"]);
}

#[test]
fn the_fallback_of_a_catch_moves() {
    for catch in ["catch { take(u)\n1 }", "catch e => { take(u)\n1 }"] {
        let f = |after: &str| {
            codes(&format!(
                "error E {{ A }}\nfn fail() E!i64 = error.A\nfn f(u: User) {{\n    let n = fail() {catch}\n    {after}\n}}\n"
            ))
        };
        assert_eq!(f("take(u)"), ["E0701"], "{catch}");
        assert_eq!(f("print(\"${n}\")"), NONE, "{catch}");
    }
    // A bare name as the fallback is no binder: it is moved.
    let code = codes(
        "error E { A }\nfn load() E!User = error.A\nfn f(d: User) {\n    let x = load() catch d\n    take(x)\n    take(d)\n}\n",
    );
    assert_eq!(code, ["E0701"]);
}

#[test]
fn an_index_of_unknown_type_is_accepted_in_a_plain_catch_fallback() {
    let f = |fallback: &str| {
        codes(&format!(
            "error E {{ A }}\nstruct P {{ n: i64 }}\n\
             impl Index for P {{ fn index(self: &P, i: i64) i64 = 1 }}\n\
             fn num() E!i64 = error.A\nfn text(a: &str) E!&str = a\n\
             fn pair() (i64, bool) = (1, true)\nfn two() E!(i64, bool) = pair()\n\
             fn eat(s: String) i64 = 1\n\
             fn f(a: &str, p: P, names: List<String>) {{\n    let x = {fallback}\n}}\n"
        ))
    };
    for right in [
        "text(a) catch a[0..1]",
        "text(a) catch { a[0..1] }",
        "text(a) catch (text(a) catch e => a[0..1])",
        "num() catch a[0..1].len()",
        "num() catch { let s = names[0..1]\n1 }",
        "num() catch p[0]",
        "two() catch [pair()][0]",
    ] {
        assert_eq!(f(right), NONE, "{right}");
    }
    assert_eq!(f("num() catch eat(names[0])"), ["E0702"]);
    // The exception ends with the fallback.
    assert_eq!(f("(num() catch 1, eat(names[0]))"), ["E0702"]);
    assert_eq!(f("(num() catch 1, a[0..1])"), ["E0702"]);
}

#[test]
fn a_block_before_the_body_is_not_the_body() {
    let f = |body: &str| codes(&format!("fn f(c: bool) {{\n    let a = mk()\n{body}\n}}\n"));
    assert_eq!(f("    for i in { 0..2 } { take(a) }"), ["E0701"]);
    assert_eq!(f("    for i in { 0..2 } { show(&a) }\n    take(a)"), NONE);
    assert_eq!(
        f("    if { c } { } else { take(a) }\n    take(a)"),
        ["E0701"]
    );
    assert_eq!(f("    if { c } { take(a) } else { take(a) }"), NONE);
    let g = |body: &str| codes(&format!("fn f() {{\n    var v = [1]\n{body}\n}}\n"));
    assert_eq!(g("    for x in { v.iter() } { v.push(2) }"), ["E0709"]);
    assert_eq!(
        g("    for x in { v.iter() } { print(\"${x}\") }\n    v.push(2)"),
        NONE
    );
}
