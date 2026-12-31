//! Borrow checking (spec §7.2–§7.5): one failing and one passing program
//! per case.

use crate::check_source;

fn codes(src: &str) -> Vec<&'static str> {
    check_source(&format!("{PRELUDE}{src}"))
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

/// Codes for a function body.
fn body(src: &str) -> Vec<&'static str> {
    codes(&format!("fn f() {{\n{src}\n}}\n"))
}

const PRELUDE: &str = "struct User {
    name: String
    age: i64 = 0
}
impl User {
    fn rename(self: &mut User, n: String) {}
    fn greet(self: &User) {}
    fn nameRef(self: &User) &str = self.name
}
fn mk() User = User { name: \"a\".toString() }
fn take(u: User) {}
fn show(u: &User) {}
fn bump(u: &mut User) {}
fn use(n: i64) {}
fn ints() List<i64> = todo()
fn users() List<User> = todo()
fn useRef(n: &i64) {}
";

const NONE: [&str; 0] = [];

// ---- §7.4 shared vs exclusive ----

#[test]
fn mutate_while_shared_borrow_live() {
    assert_eq!(
        body("    var v = ints()\n    let r = &v\n    v.push(1)\n    print(r.len())"),
        ["E0709"]
    );
    assert_eq!(
        body("    var v = ints()\n    let r = &v\n    print(r.len())\n    v.push(1)"),
        NONE
    );
}

#[test]
fn borrow_ends_at_last_use() {
    assert_eq!(
        body("    var w = [1, 2, 3]\n    let first = &w[0]\n    print(first)\n    w.push(4)"),
        NONE
    );
    assert_eq!(
        body("    var w = [1, 2, 3]\n    let first = &w[0]\n    w.push(4)\n    print(first)"),
        ["E0709"]
    );
}

#[test]
fn shared_borrow_while_mut_borrow_live() {
    assert_eq!(
        body(
            "    var u = mk()\n    let m = &mut u\n    let n2 = &u\n    m.rename(\"x\".toString())"
        ),
        ["E0708"]
    );
    assert_eq!(
        body(
            "    var u = mk()\n    let m = &mut u\n    m.rename(\"x\".toString())\n    let n2 = &u\n    show(n2)"
        ),
        NONE
    );
}

#[test]
fn two_mut_borrows() {
    assert_eq!(
        body("    var u = mk()\n    let a = &mut u\n    let b = &mut u\n    bump(b)\n    bump(a)"),
        ["E0708"]
    );
    assert_eq!(
        body("    var u = mk()\n    let a = &mut u\n    bump(a)\n    let b = &mut u\n    bump(b)"),
        NONE
    );
}

#[test]
fn mut_borrow_while_shared_live() {
    assert_eq!(
        body("    var u = mk()\n    let a = &u\n    bump(&mut u)\n    show(a)"),
        ["E0709"]
    );
    assert_eq!(
        body("    var u = mk()\n    let a = &u\n    let b = &u\n    show(a)\n    show(b)"),
        NONE
    );
}

#[test]
fn read_while_mut_borrow_live() {
    assert_eq!(
        body("    var n = 1\n    let r = &mut n\n    use(n)\n    useRef(r)"),
        ["E0708"]
    );
    assert_eq!(
        body("    var n = 1\n    let r = &mut n\n    useRef(r)\n    use(n)"),
        NONE
    );
}

#[test]
fn disjoint_fields() {
    assert_eq!(
        body(
            "    var u = mk()\n    let a = &mut u.name\n    let b = &u.age\n    print(a)\n    print(b)"
        ),
        NONE
    );
    assert_eq!(
        body(
            "    var u = mk()\n    let a = &mut u.name\n    let b = &u\n    print(a)\n    print(b)"
        ),
        ["E0708"]
    );
}

#[test]
fn index_projections_overlap() {
    assert_eq!(
        body(
            "    var v = [1, 2]\n    let a = &mut v[0]\n    let b = &v[1]\n    print(a)\n    print(b)"
        ),
        ["E0708"]
    );
}

#[test]
fn indexing_through_shared_list_alias_keeps_the_loan() {
    let setup =
        "    var xs = [1, 2]\n    let r = &xs\n    let alias = r\n    let item = &alias[0]\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    useRef(item)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    useRef(item)\n    xs.push(3)")),
        NONE
    );
}

// ---- moving or assigning the owner while borrowed ----

#[test]
fn move_while_borrowed() {
    assert_eq!(
        body("    let u = mk()\n    let r = &u\n    take(u)\n    show(r)"),
        ["E0709"]
    );
    assert_eq!(
        body("    let u = mk()\n    let r = &u\n    show(r)\n    take(u)"),
        NONE
    );
}

#[test]
fn assign_while_borrowed() {
    assert_eq!(
        body("    var n = 1\n    let r = &n\n    n = 2\n    useRef(r)"),
        ["E0709"]
    );
    assert_eq!(
        body("    var n = 1\n    let r = &n\n    useRef(r)\n    n = 2"),
        NONE
    );
    assert_eq!(
        body("    var u = mk()\n    let r = &u\n    u.age = 3\n    show(r)"),
        ["E0709"]
    );
}

#[test]
fn mutating_method_while_borrowed() {
    assert_eq!(
        body("    var u = mk()\n    let r = &u\n    u.rename(\"b\".toString())\n    show(r)"),
        ["E0709"]
    );
    assert_eq!(
        body("    var u = mk()\n    let r = &u\n    u.greet()\n    show(r)"),
        NONE
    );
}

// ---- issue #41: method results borrow their receiver ----

#[test]
fn get_result_borrows_receiver() {
    assert_eq!(
        body("    let xs = users()\n    let r = xs.get(0)\n    let ys = xs\n    print(r)"),
        ["E0709"]
    );
    assert_eq!(
        body("    let xs = users()\n    let r = xs.get(0)\n    print(r)\n    let ys = xs"),
        NONE
    );
}

#[test]
fn iter_result_borrows_receiver() {
    assert_eq!(
        body("    var xs = ints()\n    let it = xs.iter()\n    xs.push(1)\n    print(it.count())"),
        ["E0709"]
    );
    assert_eq!(
        body("    var xs = ints()\n    let it = xs.iter()\n    print(it.count())\n    xs.push(1)"),
        NONE
    );
}

#[test]
fn get_mut_and_iter_mut_borrow_exclusively() {
    assert_eq!(
        body("    var xs = ints()\n    let r = xs.getMut(0)\n    print(xs.len())\n    print(r)"),
        ["E0708"]
    );
    assert_eq!(
        body(
            "    var xs = ints()\n    let it = xs.iterMut()\n    let n = xs.len()\n    print(it.count())"
        ),
        ["E0708"]
    );
    assert_eq!(
        body("    var xs = ints()\n    let r = xs.getMut(0)\n    print(r)\n    print(xs.len())"),
        NONE
    );
}

#[test]
fn adapter_keeps_the_borrow() {
    assert_eq!(
        body(
            "    var xs = ints()\n    let it = xs.iter().map(x => x + 1)\n    xs.push(1)\n    print(it.count())"
        ),
        ["E0709"]
    );
}

#[test]
fn user_method_returning_a_borrow() {
    assert_eq!(
        body(
            "    var u = mk()\n    let n = u.nameRef()\n    u.rename(\"b\".toString())\n    print(n)"
        ),
        ["E0709"]
    );
    assert_eq!(
        body(
            "    var u = mk()\n    let n = u.nameRef()\n    print(n)\n    u.rename(\"b\".toString())"
        ),
        NONE
    );
}

#[test]
fn owned_results_do_not_borrow() {
    assert_eq!(
        body("    var xs = ints()\n    let n = xs.len()\n    xs.push(1)\n    print(n)"),
        NONE
    );
}

#[test]
fn inferred_map_receiver_preserves_result_loans() {
    let setup = "fn makeMap() Map<i64, i64> = todo()\nfn f() {\n var xs = makeMap()\n let keys = xs.keys()\n";
    let mutation = "xs.insert(1, 2)";
    assert_eq!(
        codes(&format!("{setup} {mutation}\n print(keys)\n}}\n")),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!("{setup} print(keys)\n {mutation}\n}}\n")),
        NONE
    );
    let owned = setup.replace("xs.keys()", "xs.containsKey(1)");
    assert_eq!(
        codes(&format!("{owned} {mutation}\n print(keys)\n}}\n")),
        NONE
    );
}

#[test]
fn written_iterator_return_keeps_source_loan_through_adapter_aliases() {
    let setup = "fn makeIter(xs: &List<i64>) Iter<&i64> = xs.iter()\nfn f() {\n var xs = [1, 2]\n let it = makeIter(&xs)\n let alias = it\n";
    for adapter in ["map(x => x)", "filter(x => true)"] {
        let setup = format!(
            "{setup} let adapted = alias.{adapter}\n let saved = adapted\n print(alias.count())\n"
        );
        assert_eq!(
            codes(&format!("{setup} xs.push(3)\n print(saved.count())\n}}\n")),
            ["E0709"],
            "{adapter}"
        );
        assert_eq!(
            codes(&format!("{setup} print(saved.count())\n xs.push(3)\n}}\n")),
            NONE,
            "{adapter}"
        );
        let chained =
            format!("{setup} let next = saved.filter(n => true)\n print(saved.count())\n");
        assert_eq!(
            codes(&format!("{chained} xs.push(3)\n print(next.count())\n}}\n")),
            ["E0709"],
            "{adapter}"
        );
        assert_eq!(
            codes(&format!("{chained} print(next.count())\n xs.push(3)\n}}\n")),
            NONE,
            "{adapter}"
        );
        assert_eq!(
            codes(&format!(
                "{chained} let count = next.count()\n xs.push(3)\n print(count)\n}}\n"
            )),
            NONE,
            "{adapter}"
        );
    }
}

#[test]
fn reordered_named_iterator_factories_preserve_source_loans() {
    let setup = "fn words(s: &String, tag: i64) Iter<&str> = s.lines()\nfn f(input: String) {\n var s = input\n let iter = words(tag: 0, s: &s)\n let alias = iter\n let result = alias.filter(x => true)\n print(alias.count())\n";
    assert_eq!(
        codes(&format!(
            "{setup} s.push(\"x\")\n print(result.count())\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} print(result.count())\n s.push(\"x\")\n}}\n"
        )),
        NONE
    );
}

#[test]
fn returned_borrow_ties_the_argument() {
    assert_eq!(
        codes(
            "fn firstOf(xs: []i64) &i64 = &xs[0]\nfn f() {\n    var v = [1, 2]\n    let r = firstOf(&v)\n    v.push(3)\n    print(r)\n}\n"
        ),
        ["E0709"]
    );
    assert_eq!(
        codes(
            "fn firstOf(xs: []i64) &i64 = &xs[0]\nfn f() {\n    var v = [1, 2]\n    let r = firstOf(&v)\n    print(r)\n    v.push(3)\n}\n"
        ),
        NONE
    );
}

#[test]
fn checked_named_shared_argument_preserves_the_return_loan() {
    let setup = "fn first(tag: i64, xs: &List<i64>) &i64 = &xs[0]\nfn f() {\n var xs = [1, 2]\n";
    for args in ["xs: &xs, tag: 0", "0, xs: &xs"] {
        let setup = format!("{setup} let result = first({args})\n");
        assert_eq!(
            codes(&format!("{setup} xs.push(3)\n print(result)\n}}\n")),
            ["E0709"],
            "{args}"
        );
        assert_eq!(
            codes(&format!("{setup} print(result)\n xs.push(3)\n}}\n")),
            NONE,
            "{args}"
        );
    }
}

#[test]
fn returned_reborrow_uses_the_named_parameter_slot() {
    let setup = "fn first(xs: &mut List<i64>, tag: i64) &i64 = &xs[0]\nfn f() {\n var xs = [1, 2]\n let holder = &mut xs\n";
    for call in [
        "first(holder, 0)",
        "first(xs: holder, tag: 0)",
        "first(tag: 0, xs: holder)",
    ] {
        let setup = format!("{setup} let result = {call}\n");
        assert_eq!(
            codes(&format!(
                "{setup} print(holder.len())\n print(result)\n}}\n"
            )),
            ["E0708"],
            "{call}"
        );
        assert_eq!(
            codes(&format!(
                "{setup} print(result)\n print(holder.len())\n}}\n"
            )),
            NONE,
            "{call}"
        );
    }
}

#[test]
fn named_return_reborrow_keeps_checked_slots_when_an_argument_warns() {
    let setup = "enum Tag { A, B }\nfn first(xs: &mut List<i64>, tag: i64) &i64 = &xs[0]\nfn f(tag: Tag) {\n var xs = [1, 2]\n let holder = &mut xs\n let result = first(tag: match tag { _ => 0, Tag.A => 1 }, xs: holder)\n";
    assert_eq!(
        codes(&format!(
            "{setup} print(holder.len())\n print(result)\n}}\n"
        )),
        ["W0502", "E0708"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} print(result)\n print(holder.len())\n}}\n"
        )),
        ["W0502"]
    );
    let invalid = setup.replace("match tag { _ => 0, Tag.A => 1 }", "true");
    assert_eq!(
        codes(&format!(
            "{invalid} print(holder.len())\n print(result)\n}}\n"
        )),
        ["E0401"]
    );
}

#[test]
fn copied_borrow_keeps_the_loan() {
    assert_eq!(
        body("    var v = [1]\n    let r = &v\n    let r2 = r\n    v.push(1)\n    print(r2)"),
        ["E0709"]
    );
}

#[test]
fn shared_struct_alias_copy_read_keeps_the_loan_until_use() {
    let setup = "    var v = mk()\n    let r = &v\n    let alias = r\n";
    assert_eq!(
        body(&format!("{setup}    v.age = 2\n    let n = alias.age")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!(
            "{setup}    let n = alias.age\n    v.age = 2\n    use(n)"
        )),
        NONE
    );
}

#[test]
fn shared_list_iteration_keeps_the_alias_loan() {
    let setup = "    var xs = [1, 2]\n    let r = &xs\n    let alias = r\n";
    assert_eq!(
        body(&format!(
            "{setup}    for n in alias {{\n        xs.push(n)\n    }}"
        )),
        ["E0709"]
    );
    assert_eq!(
        body(&format!(
            "{setup}    for n in alias {{\n        print(n)\n    }}\n    xs.push(3)"
        )),
        NONE
    );
}

#[test]
fn collection_extrema_keep_the_shared_alias_loan() {
    for method in ["min", "max"] {
        let setup = format!(
            "    var xs = [1, 2]\n    let shared = &xs\n    let alias = shared\n    let item = alias.iter().{method}()\n"
        );
        assert_eq!(
            body(&format!("{setup}    xs.push(3)\n    print(item!)")),
            ["E0709"],
            "{method}"
        );
        assert_eq!(
            body(&format!("{setup}    print(item!)\n    xs.push(3)")),
            NONE,
            "{method}"
        );
    }
}

#[test]
fn flat_map_result_keeps_the_shared_alias_loan() {
    let setup = "    var xs = [1, 2]\n    let r = &xs\n    let alias = r\n    let items = alias.iter().flatMap(n => [n])\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    print(items)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    print(items)\n    xs.push(3)")),
        NONE
    );
}

#[test]
fn reduce_callback_preserves_the_shared_iterator_loan() {
    let setup = "    var xs = [1, 2]\n    let r = &xs\n    let alias = r\n    let total = alias.iter().reduce((a, b) => a + b)\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    print(total)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    print(total)\n    xs.push(3)")),
        NONE
    );
}

#[test]
fn reduce_result_preserves_the_shared_iterator_loan_through_unwrap() {
    let setup = "    var xs = [1, 2]\n    let shared = &xs\n    let alias = shared\n    let total = alias.iter().reduce((a, b) => a + b)\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    use(total!)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    use(total!)\n    xs.push(3)")),
        NONE
    );
}

#[test]
fn grouped_callback_preserves_the_shared_iterator_loan() {
    let setup = "    var xs = [1, 2]\n    let alias = &xs\n    let total = alias.iter().reduce(((a, b) => a + b))\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    use(total!)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    use(total!)\n    xs.push(3)")),
        NONE
    );
}

#[test]
fn borrowed_fold_results_keep_input_and_capture_loans() {
    for fold in [
        "let xs = [s.trim()]\n let result: Option<&str> = xs.fold(callback: (a, x) => Some(x), init: None)",
        "let xs = [s.trim()]\n let result: Option<&str> = xs.fold(None, callback: (a, x) => Some(x), ...[])",
        "let xs = [s.trim()]\n let result: Option<&str> = xs.fold(None, (a, x) => Some(x))",
        "let xs = [s.trim()]\n let seed: Option<&str> = None\n let result = xs.fold(seed, (a, x) => Some(x))",
        "let view = s.trim()\n let result: Option<&str> = [1].fold(None, ((a, x) => Some(view)))",
        "let view = s.trim()\n let result: Option<Option<&str>> = [1].fold(None, (a, x) => Some(Some(view)))",
    ] {
        let setup = format!("fn f(input: String) {{\n var s = input\n {fold}\n");
        assert_eq!(
            codes(&format!("{setup} s.push(\"x\")\n print(result!)\n}}\n")),
            ["E0709"],
            "{fold}"
        );
        assert_eq!(
            codes(&format!("{setup} print(result!)\n s.push(\"x\")\n}}\n")),
            NONE,
            "{fold}"
        );
    }
}

#[test]
fn owned_fold_results_do_not_keep_input_or_capture_loans() {
    for args in [
        "None, (a, x) => Some(x.len() + view.len())",
        "callback: (a, x) => Some(x.len() + view.len()), init: None, ...[]",
    ] {
        let source = format!(
            r#"fn f(input: String, pattern: String) {{
                var s = input
                var p = pattern
                let xs = [s.trim()]
                let view = p.trim()
                let result: Option<i64> = xs.fold({args})
                s.push("x")
                p.push("x")
                use(result!)
            }}"#
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn filter_map_result_preserves_iterator_loans() {
    let setup = "    var xs = [1, 2]\n    let r = &xs\n    let alias = r\n    let items = alias.iter().filterMap(n => Some(n))\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    print(items)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    print(items)\n    xs.push(3)")),
        NONE
    );
    let setup = "    var offset = 1\n    let pick = (n: i64) => Some(n + offset)\n    let items = [1, 2].filterMap(pick)\n";
    assert_eq!(
        body(&format!("{setup}    offset = 2\n    print(items)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    print(items)\n    offset = 2")),
        NONE
    );
}

#[test]
fn filter_map_fallback_keeps_the_receiver_loan() {
    let setup =
        "    var xs = [1, 2]\n    let items = xs.iter().filterMap(callback: n => Some(true))\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    print(items)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    print(items)\n    xs.push(3)")),
        NONE
    );
}

#[test]
fn option_or_else_retains_the_receiver_loan() {
    let setup = "    var xs = [1, 2]\n    let item = xs.first().orElse(() => None)\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n    print(item)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!("{setup}    print(item)\n    xs.push(3)")),
        NONE
    );
}

#[test]
fn option_predicate_does_not_carry_the_or_else_callback_loan() {
    let setup = "    var n = 1\n    let fallback = () => Some(n)\n    let empty: Option<i64> = None\n    let item = empty.orElse(fallback)\n";
    assert_eq!(
        body(&format!("{setup}    n = 2\n    print(item.isSome())")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!(
            "{setup}    let present = item.isSome()\n    n = 2\n    print(present)"
        )),
        NONE
    );
}

#[test]
fn list_predicate_result_ends_receiver_and_callback_loans() {
    let setup = "    var xs = [1, 2]\n    var bound = 0\n    let r = &xs\n    let pick = (n: i64) => n > bound\n";
    for method in ["any", "all"] {
        assert_eq!(
            body(&format!(
                "{setup}    bound = 3\n    let hit = r.iter().{method}(pick)\n    print(hit)"
            )),
            ["E0709"]
        );
        assert_eq!(
            body(&format!(
                "{setup}    let hit = r.iter().{method}(pick)\n    xs.push(3)\n    bound = 3\n    print(hit)\n    print(hit)"
            )),
            NONE
        );
    }
}

#[test]
fn list_position_preserves_loans_until_the_call() {
    let setup = "    var xs = [1, 2]\n    var bound = 0\n    let r = &xs\n    let pick = (n: i64) => n > bound\n";
    let call = "    let hit = r.iter().position(pick)\n";
    for mutation in ["    xs.push(3)\n", "    bound = 3\n"] {
        assert_eq!(
            body(&format!("{setup}{mutation}{call}    print(hit!)")),
            ["E0709"]
        );
    }
    assert_eq!(
        body(&format!(
            "{setup}{call}    xs.push(3)\n    bound = 3\n    let index = hit!\n    print(index)\n    print(index)"
        )),
        NONE
    );
}

#[test]
fn collection_is_empty_keeps_the_receiver_loan_until_the_call() {
    for (ty, mutation) in [
        ("List<i64>", "xs.push(3)"),
        ("Map<String, i64>", "xs.insert(\"k\", 3)"),
    ] {
        let head =
            format!("fn f(input: {ty}) {{\n var xs: {ty} = input\n let r = &xs\n let alias = r\n");
        let call = " let empty = alias.isEmpty()\n";
        assert_eq!(
            codes(&format!("{head} {mutation}\n{call} print(empty)\n}}\n")),
            ["E0709"],
            "{ty}"
        );
        assert_eq!(
            codes(&format!(
                "{head}{call} {mutation}\n print(empty)\n print(empty)\n}}\n"
            )),
            NONE,
            "{ty}"
        );
    }
}

#[test]
fn map_contains_key_keeps_the_receiver_loan_until_the_call() {
    let head = "fn f(input: Map<i64, i64>) {\n var xs: Map<i64, i64> = input\n let r = &xs\n let alias = r\n";
    let call = " let contains = alias.containsKey(1)\n";
    assert_eq!(
        codes(&format!(
            "{head} xs.insert(1, 2)\n{call} print(contains)\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{head}{call} xs.insert(1, 2)\n print(contains)\n print(contains)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn list_contains_keeps_the_shared_receiver_loan_until_the_call() {
    let setup = "    var xs = [1, 2]\n    let r = &xs\n    let alias = r\n";
    let call = "    let present = alias.contains(1)\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n{call}    print(present)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!(
            "{setup}{call}    xs.push(3)\n    print(present)\n    print(present)"
        )),
        NONE
    );
}

#[test]
fn collection_is_empty_keeps_an_aliased_iterator_loan_until_the_call() {
    let setup = "    var xs = [1, 2]\n    let it = xs.iter()\n    let alias = it\n";
    let call = "    let empty = alias.isEmpty()\n";
    assert_eq!(
        body(&format!("{setup}    xs.push(3)\n{call}    print(empty)")),
        ["E0709"]
    );
    assert_eq!(
        body(&format!(
            "{setup}{call}    xs.push(3)\n    print(empty)\n    print(empty)"
        )),
        NONE
    );
}

#[test]
fn string_is_empty_keeps_a_string_view_loan_until_the_call() {
    let head = "fn view(s: &String) &str = todo()\nfn f(input: String) {\n var s = input\n let r = view(&s)\n";
    let call = " let empty = r.isEmpty()\n";
    assert_eq!(
        codes(&format!("{head} s.push(\"x\")\n{call} print(empty)\n}}\n")),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{head}{call} s.push(\"x\")\n print(empty)\n print(empty)\n print(s)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn string_len_preserves_the_view_loan_until_the_call() {
    let head = "fn view(s: &String) &str = todo()\nfn f(input: String) {\n var s = input\n let r = view(&s)\n";
    let call = " let length = r.len()\n";
    assert_eq!(
        codes(&format!("{head} s.push(\"x\")\n{call} use(length)\n}}\n")),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{head}{call} s.push(\"x\")\n use(length)\n use(length)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn inferred_shared_string_alias_preserves_owned_and_borrowed_result_loans() {
    let setup = "fn f(input: String) {\n var s = input\n let r = &s\n let alias = r\n";
    assert_eq!(
        codes(&format!(
            "{setup} s.push(\"x\")\n let n = (alias).len()\n use(n)\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} let n = (alias).len()\n s.push(\"x\")\n use(n)\n}}\n"
        )),
        NONE
    );
    assert_eq!(
        codes(&format!(
            "{setup} let text = (alias).asStr()\n s.push(\"x\")\n print(text)\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} let text = (alias).asStr()\n print(text)\n s.push(\"x\")\n}}\n"
        )),
        NONE
    );
}

#[test]
fn inline_shared_string_methods_distinguish_owned_and_borrowed_results() {
    let setup = "fn f(input: String) {\n var s = input\n";
    assert_eq!(
        codes(&format!(
            "{setup} let len = (&s).len()\n s.push(\"x\")\n use(len)\n use(len)\n}}\n"
        )),
        NONE
    );
    assert_eq!(
        codes(&format!(
            "{setup} let view = (&s).asStr()\n s.push(\"x\")\n print(view)\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} let view = (&s).asStr()\n print(view)\n s.push(\"x\")\n}}\n"
        )),
        NONE
    );
}

#[test]
fn to_string_retains_the_view_loan_until_the_call() {
    let head = "fn view(s: &String) &str = todo()\nfn save(s: String) {}\nfn f(input: String) {\n var s = input\n let r = view(&s)\n";
    let call = " let text = r.toString()\n";
    assert_eq!(
        codes(&format!("{head} s.push(\"x\")\n{call} save(text)\n}}\n")),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!("{head}{call} s.push(\"x\")\n save(text)\n}}\n")),
        NONE
    );
    assert_eq!(
        codes(&format!("{head}{call} save(text)\n save(text)\n}}\n")),
        ["E0701"]
    );
}

#[test]
fn string_boundary_predicates_keep_input_loans_until_the_call() {
    let setup = "fn view(s: &String) &str = todo()\nfn f(input: String, prefix: String) {\n var s = input\n var p = prefix\n let r = view(&s)\n let needle = view(&p)\n";
    for method in ["startsWith", "endsWith"] {
        let call = format!(" let hit = r.{method}(needle)\n");
        for mutation in [" s.push(\"x\")\n", " p.push(\"x\")\n"] {
            assert_eq!(
                codes(&format!("{setup}{mutation}{call} print(hit)\n}}\n")),
                ["E0709"]
            );
        }
        assert_eq!(
            codes(&format!(
                "{setup}{call} s.push(\"x\")\n p.push(\"x\")\n print(hit)\n print(hit)\n}}\n"
            )),
            NONE
        );
    }
}

#[test]
fn grouped_shared_string_predicates_keep_both_loans_until_the_call() {
    let setup = "fn f(input: String, pattern: String) {\n var s = input\n var p = pattern\n let r = &s\n let needle = &p\n";
    for method in ["startsWith", "endsWith"] {
        let call = format!(" let hit: bool = (r).{method}((needle))\n");
        for mutation in [" s.push(\"x\")\n", " p.push(\"x\")\n"] {
            assert_eq!(
                codes(&format!("{setup}{mutation}{call} print(hit)\n}}\n")),
                ["E0709"]
            );
        }
        assert_eq!(
            codes(&format!(
                "{setup}{call} s.push(\"x\")\n p.push(\"x\")\n print(hit)\n print(hit)\n}}\n"
            )),
            NONE
        );
    }
}

#[test]
fn string_case_conversion_retains_the_view_loan_until_the_call() {
    let setup = "fn view(s: &String) &str = todo()\nfn save(s: String) {}\nfn f(input: String) {\n var s = input\n let r = view(&s)\n";
    for method in ["toUpper", "toLower"] {
        let call = format!(" let text = r.{method}()\n");
        assert_eq!(
            codes(&format!("{setup} s.push(\"x\")\n{call} save(text)\n}}\n")),
            ["E0709"]
        );
        assert_eq!(
            codes(&format!("{setup}{call} s.push(\"x\")\n save(text)\n}}\n")),
            NONE
        );
        assert_eq!(
            codes(&format!("{setup}{call} save(text)\n save(text)\n}}\n")),
            ["E0701"]
        );
    }
}

#[test]
fn trim_retains_the_receiver_loan_until_the_result_is_last_used() {
    for receiver in ["s", "view(&s)"] {
        let setup = format!(
            "fn view(s: &String) &str = todo()\nfn f(input: String) {{\n var s = input\n let trimmed = {receiver}.trim()\n"
        );
        assert_eq!(
            codes(&format!("{setup} s.push(\"x\")\n print(trimmed)\n}}\n")),
            ["E0709"]
        );
        assert_eq!(
            codes(&format!("{setup} print(trimmed)\n s.push(\"x\")\n}}\n")),
            NONE
        );
    }
    assert_eq!(
        codes("fn f(s: String, other: &str) &str = s.trim()\n"),
        ["E0707"]
    );
}

#[test]
fn as_str_keeps_the_receiver_borrowed_until_last_use() {
    let setup = "fn f(input: String) {\n var s = input\n let text = s.asStr()\n";
    assert_eq!(
        codes(&format!("{setup} s.push(\"x\")\n print(text)\n}}\n")),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!("{setup} print(text)\n s.push(\"x\")\n}}\n")),
        NONE
    );
    assert_eq!(
        codes("fn f() {\n let text = \"x\".toString().asStr()\n print(text)\n}\n"),
        ["E0713"]
    );
}

#[test]
fn string_bytes_borrows_through_the_loop_but_the_byte_can_outlive_it() {
    let setup =
        "fn takeByte(b: u8) {}\nfn f(input: String) {\n var s = input\n var saved: u8 = 0\n";
    assert_eq!(
        codes(&format!(
            "{setup} for byte in s.bytes() {{ saved = byte\n s.push(\"x\") }}\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} for byte in s.bytes() {{ takeByte(byte)\n takeByte(byte)\n saved = byte }}\n s.push(\"x\")\n print(saved)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn string_lines_keep_the_source_borrowed_through_last_use() {
    let setup = "fn f(input: String) {\n var s = input\n var saved: &str = \"\"\n for line in s.lines() { saved = line }\n";
    assert_eq!(
        codes(&format!("{setup} s.push(\"x\")\n print(saved)\n}}\n")),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!("{setup} print(saved)\n s.push(\"x\")\n}}\n")),
        NONE
    );
}

#[test]
fn string_chars_borrows_through_the_loop_but_yields_owned_copies() {
    let setup = "fn useChar(c: char) {}\nfn f(input: String) {\n var s = input\n let alias = &s\n var saved: char = 'é'\n";
    assert_eq!(
        codes(&format!(
            "{setup} for c in (alias).chars() {{ saved = c\n s.push(\"x\") }}\n}}\n"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup} for c in (alias).chars() {{ useChar(c)\n useChar(c)\n saved = c }}\n s.push(\"x\")\n useChar(saved)\n}}\n"
        )),
        NONE
    );
}

#[test]
fn immutable_string_iterator_aliases_preserve_source_and_item_loans() {
    for (method, ty, init) in [
        ("bytes", "u8", "0"),
        ("chars", "char", "'é'"),
        ("lines", "&str", "\"\""),
        ("splitWhitespace", "&str", "\"\""),
    ] {
        let setup = format!(
            "fn takeItem(v: {ty}) {{}}\nfn f(input: String) {{\n var s = input\n var saved: {ty} = {init}\n let it = s.{method}()\n let alias = it\n"
        );
        assert_eq!(
            codes(&format!(
                "{setup} for v in (alias) {{ s.push(\"x\") }}\n}}\n"
            )),
            ["E0709"],
            "{method}"
        );
        let after_loop =
            format!("{setup} for v in (alias) {{ takeItem(v)\n takeItem(v)\n saved = v }}\n");
        let expected: &[&str] = if ty == "&str" {
            &["E0709"]
        } else {
            NONE.as_slice()
        };
        assert_eq!(
            codes(&format!(
                "{after_loop} s.push(\"x\")\n takeItem(saved)\n}}\n"
            )),
            expected,
            "{method}"
        );
        assert_eq!(
            codes(&format!(
                "{after_loop} takeItem(saved)\n s.push(\"x\")\n}}\n"
            )),
            NONE,
            "{method}"
        );
    }
    assert_eq!(
        codes(
            "fn f() {\n let it = \"x\".toString().chars()\n let alias = it\n for c in alias { print(c) }\n}\n"
        ),
        ["E0713", "E0713"]
    );
}

#[test]
fn enumerate_index_does_not_extend_the_iterators_source_loan() {
    let setup = "fn f() {\n var xs = [1, 2]\n let shared = &xs\n var saved: i64 = 0\n";
    assert_eq!(
        codes(&format!(
            "{setup} for (i, _) in shared.iter().enumerate() {{ xs.push(3) }}\n}}\n"
        )),
        ["E0709"]
    );
    for (pattern, iterable) in [
        ("(i, _)", "shared.iter().enumerate()"),
        ("(i, item)", "shared.iter().enumerate()"),
        ("(i, _)", "((shared.iter().enumerate()))"),
    ] {
        assert_eq!(
            codes(&format!(
                "{setup} for {pattern} in {iterable} {{ use(i)\n use(i)\n saved = i }}\n xs.push(3)\n use(saved)\n}}\n"
            )),
            NONE,
            "{pattern}"
        );
    }
}

#[test]
fn unsupported_enumerate_arguments_keep_the_index_source_loan() {
    let setup =
        "fn f() {\n var xs = [1, 2]\n let shared = &xs\n let start = [0]\n var saved: i64 = 0\n";
    for args in ["0", "start: 0", "...start"] {
        let loop_head =
            format!("{setup} for (i, _) in shared.iter().enumerate({args}) {{ saved = i }}\n");
        assert_eq!(
            codes(&format!("{loop_head} xs.push(3)\n use(saved)\n}}\n")),
            ["E0709"],
            "{args}"
        );
        assert_eq!(
            codes(&format!("{loop_head} use(saved)\n xs.push(3)\n}}\n")),
            NONE,
            "{args}"
        );
    }
}

#[test]
fn enumerate_element_keeps_its_borrowed_source() {
    for iterable in ["xs.iter().enumerate()", "((xs.iter().enumerate()))"] {
        let setup = format!(
            "fn f(input: String) {{\n var s = input\n let xs = [s.trim()]\n var saved: &str = \"\"\n for (_, item) in {iterable} {{ saved = item }}\n"
        );
        assert_eq!(
            codes(&format!("{setup} s.push(\"x\")\n print(saved)\n}}\n")),
            ["E0709"]
        );
        assert_eq!(
            codes(&format!("{setup} print(saved)\n s.push(\"x\")\n}}\n")),
            NONE
        );
    }
}

#[test]
fn inherent_method_result_preserves_shared_receiver_loans() {
    let setup = "struct P { n: i64 }\nstruct Q { n: i64 }\nimpl P {\n fn read(self: &Self) &str = \"view\"\n fn view(self: &Self) &Self = self\n}\nimpl Q { fn read(self: &Self) bool = true }\nfn see(s: &str) {}\nfn f(var p: P) {\n";
    for (binding, receiver) in [
        ("", "p"),
        ("", "((&p))"),
        ("let shared = &p\n let alias = (shared)\n", "alias"),
        ("let shared = p.view()\n let alias = (shared)\n", "alias"),
    ] {
        let setup = format!("{setup} {binding} let view = {receiver}.read()\n");
        assert_eq!(
            codes(&format!("{setup} p.n = 2\n see(view)\n}}\n")),
            ["E0709"],
            "{receiver}"
        );
        assert_eq!(codes(&format!("{setup} see(view)\n p.n = 2\n}}\n")), NONE);
    }
    let owned = "struct P { n: i64 }\nstruct Q { n: i64 }\nimpl P { fn read(self: &Self) bool = true }\nimpl Q { fn read(self: &Self) &str = \"view\" }\nfn f(var p: P) bool {\n let result = ((&p)).read()\n p.n = 2\n result\n}\n";
    assert_eq!(codes(owned), NONE);
}

#[test]
fn explicit_user_clone_preserves_result_loans() {
    let setup = "struct P { n: i64 }\nimpl P { fn clone(self: &P) &i64 = &self.n }\nfn see(n: &i64) {}\nfn f(var p: P) {\n";
    for receiver in ["p", "((&p))"] {
        let setup = format!("{setup} let result = {receiver}.clone()\n");
        assert_eq!(
            codes(&format!("{setup} p.n = 2\n see(result)\n}}\n")),
            ["E0709"],
            "{receiver}"
        );
        assert_eq!(codes(&format!("{setup} see(result)\n p.n = 2\n}}\n")), NONE);
    }
    assert_eq!(
        codes(
            "struct P { n: i64 }\nstruct Q { n: i64 }\nimpl P { fn clone(self: &P) bool = true }\nimpl Q { fn clone(self: &Q) &i64 = &self.n }\nfn f(var p: P) bool {\n let result = (&p).clone()\n p.n = 2\n result\n}\n"
        ),
        NONE
    );
}

#[test]
fn shared_list_rebinding_preserves_old_and_new_source_loans() {
    let setup = "fn see(xs: &List<i64>) {}\nfn f(var r: &List<i64>) {\n var old = [1]\n var new = [2]\n r = &old\n let saved = r\n r = &new\n";
    for mutation in ["old.push(3)", "new.push(3)"] {
        assert_eq!(
            codes(&format!("{setup} {mutation}\n see(saved)\n see(r)\n}}\n")),
            ["E0709"],
            "{mutation}"
        );
    }
    assert_eq!(
        codes(&format!(
            "{setup} see(saved)\n old.push(3)\n see(r)\n new.push(3)\n}}\n"
        )),
        NONE
    );
    assert_eq!(
        codes(
            "fn see(xs: &List<i64>) {}\nfn f(var r: &List<i64>) {\n {\n let short = [1]\n r = &short\n }\n see(r)\n}\n"
        ),
        ["E0707"]
    );
}

// ---- branches and loops ----

#[test]
fn borrow_in_branches() {
    assert_eq!(
        body(
            "    var a = 1\n    var b = 2\n    let r = if true { (&a) } else { (&b) }\n    b = 3\n    useRef(r)"
        ),
        ["E0709"]
    );
    // A use in the other branch does not follow the mutation.
    assert_eq!(
        body(
            "    var v = [1]\n    let r = &v\n    if true {\n        v.push(1)\n    } else {\n        print(r)\n    }"
        ),
        NONE
    );
    assert_eq!(
        body(
            "    var v = [1]\n    let r = &v\n    if true {\n        v.push(1)\n    }\n    print(r)"
        ),
        ["E0709"]
    );
}

#[test]
fn borrow_in_match_arms() {
    assert_eq!(
        body(
            "    var v = [1]\n    let r = &v\n    match 1 {\n        1 => v.push(1)\n        _ => print(r)\n    }"
        ),
        NONE
    );
}

#[test]
fn borrow_used_on_next_iteration() {
    assert_eq!(
        body(
            "    var v = [1]\n    let r = &v\n    loop {\n        print(r)\n        v.push(1)\n    }"
        ),
        ["E0709"]
    );
    assert_eq!(
        body(
            "    var v = [1]\n    loop {\n        let r = &v\n        print(r)\n        v.push(1)\n    }"
        ),
        NONE
    );
}

#[test]
fn mutate_collection_while_iterating() {
    assert_eq!(
        body("    var xs = [1, 2]\n    for x in xs.iter() {\n        xs.push(1)\n    }"),
        ["E0709"]
    );
    assert_eq!(
        body("    var xs = [1, 2]\n    for x in &xs {\n        xs.push(1)\n    }"),
        ["E0709"]
    );
    assert_eq!(
        body(
            "    var xs = [1, 2]\n    for x in xs.iter() {\n        print(x)\n    }\n    xs.push(1)"
        ),
        NONE
    );
}

#[test]
fn if_let_binding_borrows() {
    assert_eq!(
        body(
            "    var xs = ints()\n    if let Some(n) = xs.get(0) {\n        xs.push(1)\n        print(n)\n    }"
        ),
        ["E0709"]
    );
    assert_eq!(
        body(
            "    var xs = ints()\n    if let Some(n) = xs.get(0) {\n        print(n)\n        xs.push(1)\n    }"
        ),
        NONE
    );
}

#[test]
fn option_pattern_list_lookup_keeps_a_shared_loan_through_last_use() {
    let setup =
        "fn f(xs: &mut List<User>) {\n let first = xs.first()\n if let Some(item) = first {\n";
    for (body, expected) in [
        ("show(item)\n xs.push(mk())", NONE.as_slice()),
        ("xs.push(mk())\n show(item)", &["E0709"]),
        ("bump(item)", &["E0301"]),
        ("take(item)", &["E0702"]),
    ] {
        assert_eq!(codes(&format!("{setup}{body}\n}}\n}}")), expected, "{body}");
    }
}

#[test]
fn checked_set_lookups_preserve_shared_loans_and_copy_evidence() {
    for lookup in ["first()", "last()"] {
        for scope in [
            format!("let item = alias.{lookup}!\n ACTION"),
            format!("let found = alias.{lookup}\n let item = found.unwrap()\n ACTION"),
            format!("if let Some(item) = alias.{lookup} {{ ACTION }}"),
        ] {
            for (action, expected) in [
                ("show(item)\n xs.clear()", NONE.as_slice()),
                ("xs.clear()\n show(item)", &["E0709"]),
                ("alias.clear()\n show(item)", &["E0709"]),
                ("bump(item)", &["E0301"]),
                ("take(item)", &["E0702"]),
            ] {
                let source = format!(
                    "fn f(xs: &mut Set<User>) {{\n let alias = xs\n{}\n}}",
                    scope.replace("ACTION", action)
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
            let copied = format!(
                "fn f(xs: &mut Set<i64>) {{\n let alias = xs\n{}\n}}",
                scope.replace("ACTION", "alias.clear()\n xs.clear()\n use(item)")
            );
            assert_eq!(codes(&copied), NONE, "{copied}");
        }
        for (setup, action, expected) in [
            ("", "show(item)\n show(item)", NONE.as_slice()),
            ("", "take(item)", &["E0702"]),
            ("let alias = xs", "print(xs)\n show(item)", &["E0701"]),
        ] {
            let receiver = if setup.is_empty() { "xs" } else { "alias" };
            let source = format!(
                "fn f(xs: Set<User>) {{\n {setup}\n let item = {receiver}.{lookup}!\n {action}\n}}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
        for (action, expected) in [
            ("xs.clear()\n show(item)", &["E0709"][..]),
            ("show(item)\n xs.clear()", NONE.as_slice()),
        ] {
            let source = format!(
                "fn f(input: Set<User>) {{\n var xs = input\n let item = xs.{lookup}!\n {action}\n}}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_option_unwraps_preserve_reference_payload_loans() {
    for (reference, usage, conflict) in [("&", "show", "E0709"), ("&mut ", "bump", "E0708")] {
        for (expr, setup) in [
            (format!("borrow({reference}u)!"), String::new()),
            (
                "alias.unwrap()".into(),
                format!("let o = borrow({reference}u)\n let alias = o\n"),
            ),
            (
                "alias!".into(),
                format!("let o = borrow({reference}u)\n let alias = o\n"),
            ),
            (
                "alias!".into(),
                format!("let o = Some({reference}u)\n let alias = o\n"),
            ),
        ] {
            let prefix = format!(
                "fn borrow(value: {reference}User) Option<{reference}User> = Some(value)\nfn f() {{\n var u = mk()\n {setup}"
            );
            for (body, expected) in [
                (
                    format!("let item = {expr}\n {usage}(item)\n u.age = 3"),
                    NONE.as_slice(),
                ),
                (
                    format!("let item = {expr}\n u.age = 3\n {usage}(item)"),
                    &[conflict],
                ),
                (format!("take({expr})"), &["E0702"]),
            ] {
                let source = format!("{prefix}{body}\n}}");
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
    let setup = "fn f(o: Option<&mut User>) { let item = o!\n let child: &mut User = item\n";
    assert_eq!(
        codes(&format!("{setup} show(item)\n bump(child)\n}}")),
        ["E0708"]
    );
    assert_eq!(
        codes(&format!("{setup} bump(child)\n show(item)\n}}")),
        NONE
    );
    for extract in ["wrap(mk())!", "wrap(mk()).unwrap()"] {
        assert_eq!(
            codes(&format!(
                "fn wrap<T>(x: T) Option<T> = Some(x)\nfn f() {{ take({extract}) }}"
            )),
            NONE
        );
    }
}

#[test]
fn checked_list_copy_payloads_end_the_lookup_loan() {
    for lookup in ["first()", "last()", "get(0)"] {
        for body in [
            format!("let n = xs.{lookup}!\n xs.push(1)\n use(n)"),
            format!("let n = xs.{lookup}.unwrap()\n xs.push(1)\n use(n)"),
            format!("match xs.{lookup} {{ Some(n) => {{ xs.push(1)\n use(n) }}, _ => {{}} }}"),
            format!("if let Some(n) = xs.{lookup} {{ xs.push(1)\n use(n) }}"),
        ] {
            assert_eq!(
                codes(&format!("fn f(xs: &mut List<i64>) {{\n{body}\n}}")),
                NONE,
                "{body}"
            );
        }
    }
    for (body, expected) in [
        ("xs.push(1)\n useRef(n)", &["E0708"][..]),
        ("useRef(n)\n xs.push(1)", NONE.as_slice()),
    ] {
        for binding in [
            format!("if let Some(n) = xs.getMut(0) {{ {body} }}"),
            format!("let n = xs.getMut(0)!\n {body}"),
            format!("let n = xs.getMut(0).unwrap()\n {body}"),
        ] {
            assert_eq!(
                codes(&format!("fn f(xs: &mut List<i64>) {{\n {binding}\n}}")),
                expected,
                "{binding}"
            );
        }
    }
}

#[test]
fn checked_list_exclusive_scalar_payloads_can_be_read_by_value() {
    for (ty, value, consume, wrong) in [
        ("i64", "1", "use", "bool"),
        ("bool", "true", "truth", "i64"),
    ] {
        for (setup, receiver) in [("", "xs"), ("let alias = (xs)\n", "alias")] {
            for extract in [
                format!("{receiver}.getMut(0)!"),
                format!("{receiver}.getMut(0).unwrap()"),
            ] {
                for (result, body, expected) in [
                    ("", format!("{consume}({extract})"), NONE.as_slice()),
                    (ty, extract.clone(), NONE.as_slice()),
                    (wrong, extract.clone(), &["E0401"]),
                    (
                        "",
                        format!(
                            "let n = ({extract})\n let copied: {ty} = n\n xs.push({value})\n {consume}(copied)"
                        ),
                        NONE.as_slice(),
                    ),
                    (
                        "",
                        format!("let n = {extract}\n xs.push({value})\n {consume}(n)"),
                        &["E0708"],
                    ),
                ] {
                    let source = format!(
                        "fn truth(n: bool) {{}}\nfn f(xs: &mut List<{ty}>) {result} {{\n {setup}{body}\n}}"
                    );
                    assert_eq!(codes(&source), expected, "{source}");
                }
            }
            for (result, body, expected) in [
                (
                    "",
                    format!("if let Some(n) = {receiver}.getMut(0) {{ {consume}(n) }}"),
                    NONE.as_slice(),
                ),
                (
                    "",
                    format!(
                        "if let Some(n) = {receiver}.getMut(0) {{ xs.push({value})\n {consume}(n) }}"
                    ),
                    &["E0708"],
                ),
                (
                    ty,
                    format!("match {receiver}.getMut(0) {{ Some(n) => n, None => {value} }}"),
                    NONE.as_slice(),
                ),
                (
                    wrong,
                    format!("match {receiver}.getMut(0) {{ Some(n) => n, None => {value} }}"),
                    &["E0401"],
                ),
            ] {
                let source = format!(
                    "fn truth(n: bool) {{}}\nfn f(xs: &mut List<{ty}>) {result} {{\n {setup}{body}\n}}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_scalar_payloads_copy_in_print_and_generic_calls() {
    for (ty, value) in [("i64", "1"), ("bool", "true")] {
        for test_body in [
            "if let Some(k) = xs.getMut(0) { print(k) }".to_string(),
            "if let Some(k) = xs.getMut(0) { let n = id(k)\n xs.push(VALUE)\n print(n) }"
                .replace("VALUE", value),
            format!(
                "if let Some(k) = xs.getMut(0) {{ let child: &mut {ty} = k\n let n: {ty} = id(child)\n xs.push({value})\n print(n) }}"
            ),
            "match xs.getMut(0) { Some(k) => print(k), _ => {} }".to_string(),
            "print(xs.getMut(0)!)".to_string(),
            "print(xs.getMut(0).unwrap())".to_string(),
            "let k = xs.getMut(0).unwrap()\n take(k)".to_string(),
            format!("let k: &mut {ty} = xs.getMut(0)!\n take(k)"),
        ] {
            let expected = if test_body.contains("take(k)") {
                &["E0401"][..]
            } else {
                NONE.as_slice()
            };
            let source =
                format!("fn id<T>(x: T) T = x\nfn f(xs: &mut List<{ty}>) {{\n{test_body}\n}}");
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
    assert_eq!(
        codes("fn f(xs: &mut List<User>) { if let Some(k) = xs.getMut(0) { take(k) } }"),
        ["E0702"]
    );
}

#[test]
fn checked_noncopy_payload_reborrows_keep_parent_loans_through_last_use() {
    for (setup, close) in [
        ("fn f(xs: &mut List<User>) { let u = xs.getMut(0)!\n", "}"),
        (
            "fn f(xs: &mut List<User>) { let u = xs.getMut(0).unwrap()\n",
            "}",
        ),
        (
            "fn f(xs: &mut List<User>) { if let Some(u) = xs.getMut(0) {\n",
            "}}",
        ),
        (
            "fn f(input: List<(User, i64)>) { var xs = input\n if let (u, _) = xs.getMut(0)! {\n",
            "}}",
        ),
        (
            "fn f(input: Map<i64, (User, i64)>) { var xs = input\n if let (u, _) = xs.getMut(0)! {\n",
            "}}",
        ),
        (
            "fn f(xs: &mut Map<i64, (User, i64)>) { if let (u, _) = xs.getMut(0)! {\n",
            "}}",
        ),
    ] {
        for (body, expected) in [
            (
                "let a: &mut User = u\n let b: &mut User = u\n bump(a)\n bump(b)",
                &["E0708"][..],
            ),
            ("let a = u\n let b = u\n bump(a)\n bump(b)", &["E0708"]),
            ("let a: &mut User = u\n show(u)\n bump(a)", &["E0708"]),
            ("let a = u\n u.age = 1\n bump(a)", &["E0708"]),
            (
                "let a: &mut User = u\n let b = a\n show(u)\n bump(b)",
                &["E0708"],
            ),
            (
                "let a: &mut User = u\n let b = &mut a\n bump(a)\n bump(b)",
                &["E0708"],
            ),
            (
                "let a: &mut User = u\n bump(a)\n let b = u\n bump(b)\n show(u)",
                NONE.as_slice(),
            ),
            (
                "let a: &mut User = u\n let b = &mut a\n bump(b)\n bump(a)\n show(u)",
                NONE.as_slice(),
            ),
            ("bump(u)\n bump(u)\n show(u)", NONE.as_slice()),
            ("take(u)", &["E0702"]),
        ] {
            let source = format!("{setup}{body}\n{close}");
            assert_eq!(codes(&source), expected, "{source}");
        }
    }

    for (body, expected) in [
        ("xs.clear()\n bump(a)", &["E0708"][..]),
        ("bump(a)\n xs.clear()", NONE.as_slice()),
    ] {
        let source = format!(
            "fn f(xs: &mut List<User>) {{
                let alias = xs
                let u = alias.getMut(0)!
                let a: &mut User = u
                {body}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }

    for (body, expected) in [
        ("show(pair.0)\n bump(a)", &["E0708"][..]),
        ("show(pair.1)\n bump(a)\n show(pair.0)", NONE.as_slice()),
    ] {
        let source = format!(
            "fn f(xs: &mut List<(User, User)>) {{
                let pair = xs.getMut(0)!
                let a: &mut User = pair.0
                {body}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_scalar_payload_reborrows_restrict_the_parent_until_last_use() {
    for initializer in ["xs.getMut(0)!", "xs.getMut(0).unwrap()"] {
        for (scope, expected) in [
            (
                "let a: &mut i64 = k\n let b: &mut i64 = k\n touch(a)\n touch(b)",
                &["E0708"][..],
            ),
            ("let a: &mut i64 = k\n print(k)\n touch(a)", &["E0708"]),
            ("let a = k\n let b = k\n touch(a)\n touch(b)", &["E0708"]),
            (
                "let a: &mut i64 = k\n let b = a\n print(k)\n touch(b)",
                &["E0708"],
            ),
            (
                "let a: &mut i64 = k\n let b = &mut a\n print(a)\n touch(b)",
                &["E0708"],
            ),
            ("let a: &mut i64 = k\n xs.push(1)\n touch(a)", &["E0708"]),
            ("let a: &mut bool = k", &["E0401"]),
            ("let a: &mut i64 = &k", &["E0401"]),
            ("let a: &mut i64 = k\n touch(a)\n print(k)", NONE.as_slice()),
            (
                "let a: &mut i64 = k\n touch(a)\n let b: &mut i64 = k\n touch(b)",
                NONE.as_slice(),
            ),
            (
                "let a: &mut i64 = k\n let b = &mut a\n touch(b)\n touch(a)\n print(k)",
                NONE.as_slice(),
            ),
            (
                "touch(k)\n touch(k)\n let n: i64 = k\n xs.push(1)\n print(n)",
                NONE.as_slice(),
            ),
        ] {
            let setup = "fn touch(n: &mut i64) {}\nfn f(xs: &mut List<i64>)";
            let source = format!("{setup} {{\n let k = {initializer}\n {scope}\n}}");
            assert_eq!(codes(&source), expected, "{source}");
            let source =
                format!("{setup} {{\n if let Some(k) = xs.getMut(0) {{\n {scope}\n }}\n}}");
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_scalar_reads_preserve_exclusive_reference_controls() {
    for (src, expected) in [
        (
            "var n = 1\n let r = &mut n\n use(r)\n n = 2",
            NONE.as_slice(),
        ),
        ("var n = 1\n let r = &mut n\n n = 2\n use(r)", &["E0708"]),
        (
            "var n = 1\n let r = &mut n\n let copied: bool = r",
            &["E0401"],
        ),
        (
            "var n = 1\n let r = &mut n\n let alias = r\n n = 2\n useRef(alias)",
            &["E0708"],
        ),
        (
            "var xs = [1]\n for n in xs.iterMut() { use(n)\n use(n) }",
            NONE.as_slice(),
        ),
        (
            "var xs = [1]\n let it = xs.iterMut()\n if let Some(n) = it.next() { let alias = n\n useRef(alias)\n useRef(n) }",
            &["E0701"],
        ),
    ] {
        assert_eq!(body(src), expected, "{src}");
    }
    assert_eq!(
        codes(
            "fn touch(n: &mut i64) {}
             fn f(xs: &mut List<i64>) i64 {
                 let n = xs.getMut(0)!
                 touch(n)
                 let copied: i64 = n
                 xs.push(3)
                 copied
             }"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(xs: &mut List<User>) { if let Some(item) = xs.getMut(0) { item.age = 2\n show(item) } }"
        ),
        NONE
    );
}

#[test]
fn checked_list_payloads_keep_loans_through_receiver_aliases() {
    for (lookup, conflict) in [
        ("first()", "E0709"),
        ("last()", "E0709"),
        ("get(0)", "E0709"),
        ("getMut(0)", "E0708"),
    ] {
        for receiver in ["xs", "alias", "sibling"] {
            for (before, after, expected) in [
                (
                    format!("{receiver}.push(mk())"),
                    String::new(),
                    vec![conflict],
                ),
                (String::new(), format!("{receiver}.push(mk())"), vec![]),
            ] {
                let source = format!(
                    "fn f(xs: &mut List<User>) {{\n let alias = xs\n let sibling = alias\n if let Some(item) = sibling.{lookup} {{\n {before}\n show(item)\n {after}\n }}\n}}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_list_payloads_preserve_lookup_access() {
    for (lookup, expected) in [("get(0)", &["E0301"][..]), ("getMut(0)", NONE.as_slice())] {
        for body in [
            format!("if let Some(item) = xs.{lookup} {{ bump(item) }}"),
            format!("let item = xs.{lookup}!\n bump(item)"),
            format!("let item = xs.{lookup}.unwrap()\n bump(item)"),
        ] {
            assert_eq!(
                codes(&format!("fn f(xs: &mut List<User>) {{ {body} }}")),
                expected,
                "{body}"
            );
        }
    }
    assert_eq!(
        codes("fn f(xs: &List<User>) { if let Some(item) = xs.getMut(0) {} }"),
        ["E0301"]
    );
}

#[test]
fn option_pattern_exclusive_iterator_payload_keeps_its_loan() {
    let setup =
        "var xs = users()\n let cursor = xs.iterMut()\n if let Some(item) = cursor.next() {\n";
    for (body_src, expected) in [
        ("bump(item)\n xs.push(mk())", NONE.as_slice()),
        ("xs.push(mk())\n bump(item)", &["E0708"]),
    ] {
        assert_eq!(
            body(&format!("{setup}{body_src}\n}}")),
            expected,
            "{body_src}"
        );
    }
}

#[test]
fn if_let_payload_loan_is_used_only_in_success_branch() {
    assert_eq!(
        body(
            "    var xs = ints()\n    let n = 0\n    if let Some(n) = xs.get(0) {\n        print(n)\n    } else {\n        xs.push(1)\n        print(n)\n    }\n    xs.push(n)"
        ),
        NONE
    );
}

#[test]
fn if_let_payload_loan_expires_only_on_the_success_path() {
    let branches = "    let original = 0
    var saved = &original
    if let Some(payload) = Some(1) {
        saved = &payload
    } else {
        useRef(saved)
    }";
    assert_eq!(body(branches), NONE);
    assert_eq!(body(&format!("{branches}\n    useRef(saved)")), ["E0707"]);
    assert_eq!(
        body(&format!(
            "{branches}\n    saved = &original\n    useRef(saved)"
        )),
        NONE
    );
}

#[test]
fn if_let_payload_loan_expires_on_loop_exits() {
    for exit in ["break", "continue"] {
        let source = format!(
            "    let original = 0
    var saved = &original
    while true {{
        if let Some(payload) = Some(1) {{
            saved = &payload
            {exit}
        }}
        break
    }}
    useRef(saved)"
        );
        assert_eq!(body(&source), ["E0707"], "{exit}");
    }
}

#[test]
fn option_patterns_keep_the_scrutinee_loan_through_the_payload() {
    for (statements, expected) in [
        ("print(value)\n xs.push(1)", NONE.as_slice()),
        ("xs.push(1)\n print(value)", &["E0709"]),
    ] {
        for branch in [
            format!("if let Some(value) = value {{ {statements} }}"),
            format!("match value {{ Some(value) => {{ {statements} }}, None => {{}} }}"),
        ] {
            assert_eq!(
                body(&format!(
                    "    var xs = ints()\n    let value = xs.get(0)\n    {branch}"
                )),
                expected,
                "{branch}",
            );
        }
    }
}

#[test]
fn borrowed_option_match_copy_field_reads() {
    for amp in ["&", "&mut "] {
        let matching = format!(
            "var value: Option<User> = Some(mk())\nmatch {amp}value {{
                Some(item) => {{ let age: i64 = item.age }},
                None => {{}}
            }}"
        );
        assert_eq!(body(&matching), NONE, "{amp}");
        let inferred = matching.replace(
            "let age: i64 = item.age",
            "let age = item.age\n let first: i64 = age\n let second: i64 = age",
        );
        assert_eq!(body(&inferred), NONE, "{amp}");
        assert_eq!(
            body(&matching.replace("age: i64", "age: bool")),
            ["E0401"],
            "{amp}"
        );
        assert_eq!(
            codes(&format!(
                "struct LocalShadow {{ age: bool }}\nfn shadow() {{\n{}\n}}",
                matching.replace(
                    "let age: i64 = item.age",
                    "let item = LocalShadow { age: true }\n let age: bool = item.age"
                )
            )),
            NONE,
            "{amp}"
        );

        let overlapping = matching.replace(
            "let age: i64 = item.age",
            "value = None\n let age: i64 = item.age",
        );
        assert_eq!(
            body(&overlapping),
            [if amp == "&" { "E0709" } else { "E0708" }],
            "{amp}"
        );
        let after_read = matching.replace(
            "let age: i64 = item.age",
            "let age: i64 = item.age\n value = None",
        );
        assert_eq!(body(&after_read), NONE, "{amp}");

        let src = format!("{PRELUDE}\nfn f() {{\n{matching}\n}}");
        let offset = src.rfind("item.age").unwrap();
        let result = option_match_type_at(src, offset + "item.".len());
        assert_eq!(
            result.found,
            Some((offset..offset + "item.age".len(), "i64".into()))
        );
    }
}

#[test]
fn borrowed_option_match_copy_field_fallbacks() {
    for (setup, scrutinee, pattern, read, field) in [
        (
            "var reference = &value",
            "reference",
            "Some(item)",
            "item.age",
            "age",
        ),
        (
            "let reference: &Option<User> = todo()",
            "reference",
            "Some(item)",
            "item.age",
            "age",
        ),
        (
            "let reference: &Option<User> = &mut value",
            "reference",
            "Some(item)",
            "item.age",
            "age",
        ),
        (
            "let reference: Option<User> = &value",
            "&reference",
            "Some(item)",
            "item.age",
            "age",
        ),
        ("", "&value", "Option.Some(item)", "item.age", "age"),
        ("", "&value", "Some(item) | Some(item)", "item.age", "age"),
        ("let Some = 0", "&value", "Some(item)", "item.age", "age"),
        ("", "&value", "Some(item)", "&(item.age)", "age"),
        ("", "&value", "Some(item)", "(item.age).toString()", "age"),
        ("", "&mut value", "Some(item)", "item.age = 0", "age"),
        ("", "&value", "Some(item)", "item.name", "name"),
    ] {
        let src = format!(
            "{PRELUDE}\nfn f() {{
                var value: Option<User> = Some(mk())
                {setup}
                match {scrutinee} {{ {pattern} => {{ {read} }}, None => {{}} }}
            }}"
        );
        let start = src.rfind(&format!("item.{field}")).unwrap();
        let end = start + "item.".len() + field.len();
        let result = option_match_type_at(src, start + "item.".len());
        assert!(
            !result.found.is_some_and(|(at, _)| at == (start..end)),
            "{setup} / {scrutinee} / {pattern} / {read}"
        );
    }
}

#[test]
fn borrowed_option_match_locals_keep_mode_and_source_loan() {
    for (setup, scrutinee, exclusive, conflict) in [
        ("", "&value", false, "E0709"),
        ("", "&mut value", true, "E0708"),
        ("let r: &Option<User> = &value", "r", false, "E0709"),
        ("let r = &value", "(r)", false, "E0709"),
        ("let r: &mut Option<User> = &mut value", "r", true, "E0708"),
        ("let r = &mut value", "&r", false, "E0708"),
        ("let r = &mut value", "&mut r", true, "E0708"),
    ] {
        let program = |arm: &str| {
            format!(
                "var value: Option<User> = Some(mk())
{setup}
match {scrutinee} {{
                Some(item) => {{ {arm} }},
                _ => {{ value = None }}
            }}
value = None"
            )
        };
        let read = "let age = item.age
use(age)
use(age)";
        assert_eq!(body(&program(read)), NONE, "{scrutinee} / {setup}");
        assert_eq!(
            body(&program("let age: bool = item.age")),
            ["E0401"],
            "{scrutinee} / {setup}"
        );
        assert_eq!(
            body(&program(&format!(
                "value = None
{read}"
            ))),
            [conflict]
        );
        assert_eq!(
            body(&program(&format!(
                "{read}
value = None"
            ))),
            NONE
        );
        for op in [
            "item.age = 2",
            "let write = &mut item.age",
            "bump(item)",
            "item.rename(\"x\".toString())",
            "let alias = item
bump(alias)",
            "var alias = item
alias.age = 2",
            "var alias = item
bump(alias)",
        ] {
            let found = body(&program(op));
            if exclusive {
                assert_eq!(found, NONE, "{setup} / {scrutinee} / {op}");
            } else {
                assert_eq!(found, ["E0301"], "{setup} / {scrutinee} / {op}");
            }
        }
        assert_eq!(body(&program("let name = item.name")), ["E0702"]);
        assert_eq!(
            body(&program(
                "let item = mk()
let age: bool = item.age"
            )),
            ["E0401"]
        );
    }
}

#[test]
fn while_let_borrowed_option_keeps_access_and_source() {
    for (setup, scrutinee, mutable, conflict) in [
        ("", "&value", false, "E0709"),
        ("", "&mut value", true, "E0708"),
        ("let r: &Option<User> = &value", "(r)", false, "E0709"),
        ("let r = &mut value", "r", true, "E0708"),
        ("let r = &mut value", "&r", false, "E0708"),
    ] {
        let program = |inside: &str| {
            format!(
                "var value: Option<User> = Some(mk())
                 {setup}
                 while let Some(value) = {scrutinee} {{ {inside} }}
                 value = None"
            )
        };
        assert_eq!(body(&program("let n: i64 = value.age\nuse(n)")), NONE);
        assert_eq!(body(&program("let n: bool = value.age")), ["E0401"]);
        assert_eq!(
            body(&program("let alias = value\nbump(alias)")),
            if mutable { &NONE[..] } else { &["E0301"][..] },
            "{scrutinee}"
        );
        assert_eq!(body(&program("let name = value.name")), ["E0702"]);

        let program = |inside: &str| {
            format!(
                "var value: Option<User> = Some(mk())
                 {setup}
                 while let Some(item) = {scrutinee} {{ {inside} }}"
            )
        };
        assert_eq!(
            body(&program("value = None\nshow(item)\nbreak")),
            [conflict]
        );
        assert_eq!(body(&program("show(item)\nvalue = None\nbreak")), NONE);
    }
}

#[test]
fn option_payload_string_receivers_borrow_the_field() {
    for (params, setup, source) in [
        ("", "var value: Option<User> = Some(mk())", "&value"),
        ("", "var value: Option<User> = Some(mk())", "&mut value"),
        ("opt: Option<&User>", "", "opt"),
        ("", "let user = mk()", "pick(&user)"),
    ] {
        for (read, expected) in [
            ("let name: String = item.name.clone()", &NONE[..]),
            ("let len: i64 = (item.name).len()", &NONE[..]),
            ("let name = item.name", &["E0702"][..]),
        ] {
            for branch in [
                format!("match {source} {{ Some(item) => {{ {read} }}, None => {{}} }}"),
                format!("if let Some(item) = {source} {{ {read} }}"),
                format!("while let Some(item) = {source} {{ {read}\nbreak }}"),
            ] {
                assert_eq!(
                    codes(&format!(
                        "fn pick(user: &User) Option<&User> = Some(user)
                         struct Other {{ name: bool }}
                         impl Other {{
                             fn clone(self) Other = self
                             fn len(self) i64 = 0
                         }}
                         fn f({params}) {{ {setup}\n{branch} }}"
                    )),
                    expected,
                    "{branch}",
                );
            }
        }
    }
    assert_eq!(
        codes(
            "struct Label { text: String }
             impl Label { fn len(self) i64 = 0 }
             struct Message { name: Label }
             fn f(opt: Option<&Message>) {
                 while let Some(item) = opt {
                     let n = item.name.len()
                     break
                 }
             }"
        ),
        ["E0702"]
    );
}

#[test]
fn iterator_next_keeps_the_cursor_available() {
    for (params, init) in [
        ("xs: List<i64>", "xs.iter()"),
        ("xs: List<i64>", "xs.intoIter()"),
        ("text: String", "text.chars()"),
        ("text: String", "text.chars().peekable()"),
        ("xs: List<i64>", "xs.iter().peekable()"),
        ("input: Iter<i64>", "input"),
    ] {
        for binding in ["let", "var"] {
            for statement in [
                "while let Some(x) = it.next() {}",
                "while let Some(x) = it.next() { continue }",
                "match it.next() { Some(x) => {}, None => {} }",
                "if let Some(x) = it.next() {}",
            ] {
                let source = format!(
                    "fn f({params}) {{
                        {binding} it = {init}
                        {statement}
                        {statement}
                    }}"
                );
                assert_eq!(codes(&source), NONE, "{source}");
            }
        }
    }

    for (setup, call) in [
        ("let it = ints().intoIter()", "it.peekable()"),
        (
            r#"let it = Cursor { name: "cursor".toString() }"#,
            "it.next()",
        ),
        (
            r#"var it = "a".chars()
             it = Cursor { name: "cursor".toString() }"#,
            "it.next()",
        ),
    ] {
        let source = format!(
            r#"struct Cursor {{ name: String }}
             impl Cursor {{ fn next(self) Option<i64> = Some(1) }}
             fn f() {{ {setup}
                 let _ = {call}
                 while let Some(x) = it.next() {{ break }}
             }}"#
        );
        assert_eq!(codes(&source), ["E0701"], "{source}");
    }

    for (last_use, expected) in [
        (
            "xs = users()
show(saved)",
            &["E0709"][..],
        ),
        (
            "show(saved)
xs = users()",
            &NONE[..],
        ),
    ] {
        let source = format!(
            "var xs = users()
             let it = xs.iter()
             let other = mk()
             var saved = &other
             while let Some(x) = it.next() {{
                 saved = x
                 continue
             }}
             {last_use}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn rebindable_option_holder_still_moves_on_match() {
    for prefix in ["&", "&mut "] {
        let source = format!(
            "var user = mk()
             var opt = Some({prefix}user)
             while let Some(item) = opt {{ continue }}"
        );
        assert_eq!(body(&source), ["E0701"], "{source}");
    }
}

#[test]
fn option_payload_field_methods_use_the_resolved_receiver() {
    for (params, setup, source, mutable) in [
        ("", "var w: Option<Wrap> = Some(wrap())", "&w", false),
        ("", "var w: Option<Wrap> = Some(wrap())", "&mut w", true),
        ("opt: Option<&Wrap>", "", "opt", false),
        ("opt: Option<&mut Wrap>", "", "opt", true),
    ] {
        for (action, expected) in [
            ("item.u.greet()", &NONE[..]),
            (
                "let view: &str = (item.u).nameRef()
print(view)",
                &NONE[..],
            ),
            ("let n: i64 = item.u.name.len()", &NONE[..]),
            (
                r#"item.u.rename("new".toString())"#,
                if mutable { &NONE[..] } else { &["E0301"][..] },
            ),
            ("item.u.consume()", &["E0702"][..]),
            ("let name = item.u.name", &["E0702"][..]),
        ] {
            for branch in [
                format!("match {source} {{ Some(item) => {{ {action} }}, None => {{}} }}"),
                format!("if let Some(item) = {source} {{ {action} }}"),
                format!(
                    "while let Some(item) = {source} {{ {action}
break }}"
                ),
            ] {
                let program = format!(
                    "struct Wrap {{ u: User }}
                     struct Other {{ name: bool }}
                     impl Other {{
                         fn greet(self) {{}}
                         fn nameRef(self) bool = false
                         fn len(self) bool = false
                     }}
                     impl User {{ fn consume(self) {{}} }}
                     fn wrap() Wrap = Wrap {{ u: mk() }}
                     fn f({params}) {{ {setup}
{branch} }}"
                );
                assert_eq!(codes(&program), expected, "{program}");
            }
        }
    }
}

#[test]
fn option_payload_field_method_results_keep_the_source_loan() {
    for (last_use, expected) in [
        ("w = None\nprint(saved)", &["E0709"][..]),
        ("print(saved)\nw = None", &NONE[..]),
    ] {
        let source = format!(
            r#"struct Wrap {{ u: User }}
               fn f() {{
                   var w: Option<Wrap> = Some(Wrap {{ u: mk() }})
                   var saved = "initial"
                   while let Some(item) = &w {{
                       saved = item.u.nameRef()
                       break
                   }}
                   {last_use}
               }}"#
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn while_let_fallback_patterns_keep_source_loans() {
    for (setup, pattern, read) in [
        (
            "var value: Option<User> = Some(mk())",
            "Option.Some(item)",
            "show(item)",
        ),
        (
            "var value: Option<Option<User>> = Some(Some(mk()))",
            "Some(Some(item))",
            "show(item)",
        ),
        (
            "var value: Option<User> = Some(mk())",
            "Some({ name: item, .. })",
            "print(item)",
        ),
    ] {
        for edge in ["break", "continue"] {
            for (statements, expected) in [
                (format!("value = None\n{read}"), &["E0709"][..]),
                (format!("{read}\nvalue = None"), &NONE[..]),
            ] {
                assert_eq!(
                    body(&format!(
                        "{setup}\nwhile let {pattern} = &value {{ {statements}\n{edge} }}"
                    )),
                    expected,
                    "{pattern} / {statements} / {edge}",
                );
            }
        }
    }
    assert_eq!(
        codes(
            "fn f(external: &User) &User {
                let user = mk()
                var opt = Some(&user)
                while let Some(item) = opt { return item }
                panic(\"empty\")
            }"
        ),
        ["E0707"]
    );
}

#[test]
fn while_let_reference_options_read_shared_holders_and_move_exclusive_holders() {
    for (ty, use_item, repeated) in [
        ("&User", "show(item)", &NONE[..]),
        ("&mut User", "bump(item)", &["E0701"][..]),
    ] {
        let program = |setup: &str, param: &str, edge: &str| {
            codes(&format!(
                "fn f({param}) {{
                    {setup}
                    while let Some(item) = alias {{
                        {use_item}
                        {edge}
                    }}
                }}"
            ))
        };
        let local = format!(
            "var user = mk()\nlet opt: Option<{ty}> = Some({ty_prefix}user)\nlet alias = opt",
            ty_prefix = if ty == "&User" { "&" } else { "&mut " }
        );
        for (setup, param) in [
            (&local[..], ""),
            ("let alias = opt", &format!("opt: Option<{ty}>")),
        ] {
            assert_eq!(program(setup, param, "break"), NONE);
            assert_eq!(program(setup, param, "continue"), repeated);
            assert_eq!(program(setup, param, ""), repeated);
        }
    }
}

#[test]
fn while_let_call_loans_follow_condition_and_last_use() {
    for (edge, expected) in [
        ("break", &NONE[..]),
        ("return", &NONE[..]),
        ("continue", &["E0709"][..]),
        ("", &["E0709"][..]),
    ] {
        assert_eq!(
            codes(&format!(
                "fn pick(user: &User) Option<&User> = Some(user)
                 fn f() {{
                     var user = mk()
                     let holder = &user
                     while let Some(holder) = pick(holder) {{
                         show(holder)
                         user = mk()
                         {edge}
                     }}
                 }}"
            )),
            expected,
            "{edge}"
        );
    }
    assert_eq!(
        codes(
            "fn pick(user: &mut User) Option<&mut User> = Some(user)
             fn f() {
                 var user = mk()
                 while let Some(item) = pick(&mut user) {
                     bump(item)
                     user = mk()
                     continue
                 }
             }"
        ),
        NONE
    );
}

#[test]
fn while_let_payload_escapes_follow_the_referent() {
    for (tail, expected) in [
        ("show(saved)\nvalue = None", &NONE[..]),
        ("value = None\nshow(saved)", &["E0709"][..]),
    ] {
        assert_eq!(
            body(&format!(
                "var value: Option<User> = Some(mk())
                 let other = mk()
                 var saved: &User = &other
                 while let Some(item) = &value {{
                     let alias = item
                     saved = alias
                     break
                 }}
                 {tail}"
            )),
            expected
        );
    }
    for (setup, scrutinee, expected) in [
        ("", "external", &NONE[..]),
        ("let user = mk()", "&user", &["E0707"][..]),
    ] {
        assert_eq!(
            codes(&format!(
                "fn pick(user: &User) Option<&User> = Some(user)
                 fn f(external: &User) &User {{
                     {setup}
                     while let Some(item) = pick({scrutinee}) {{ return item }}
                     panic(\"None\")
                 }}"
            )),
            expected
        );
    }
    for edge in ["", "continue", "break"] {
        assert_eq!(
            codes(&format!(
                "fn step() Option<i64> = Some(1)
                 fn f() {{
                     let other = mk()
                     var saved: &User = &other
                     while let Some(n) = step() {{
                         let value: Option<User> = Some(mk())
                         while let Some(item) = &value {{
                             saved = item
                             break
                         }}
                         {edge}
                     }}
                     show(saved)
                 }}"
            )),
            ["E0707"],
            "{edge}"
        );
    }
}

#[test]
fn while_let_unsupported_reference_patterns_keep_fallback() {
    for (setup, pattern, scrutinee) in [
        ("let opt = Some(&user)", "Option.Some(item)", "opt"),
        ("var opt = Some(&user)", "Some(item)", "opt"),
        ("let opt = Some(Some(&user))", "Some(Some(item))", "opt"),
    ] {
        assert_eq!(
            body(&format!(
                "let user = mk()
                 {setup}
                 while let {pattern} = {scrutinee} {{
                     let n: bool = item.age
                     break
                 }}"
            )),
            NONE,
            "{pattern} / {setup}"
        );
    }
}

#[test]
fn borrowed_option_match_var_alias_access_follows_reassignment_and_joins() {
    for (initial, change, expected) in [
        ("item", "alias = &item", &["E0301"][..]),
        ("&item", "alias = item", &NONE[..]),
        ("item", "alias = &other", &["E0301"][..]),
        ("&item", "alias = &mut other", &NONE[..]),
        ("item", "if flag { alias = &item }", &["E0301"][..]),
        ("item", "if flag {} else { alias = &item }", &["E0301"][..]),
        ("item", "if flag { alias = &mut other }", &NONE[..]),
        ("item", "alias = pick(&mut other)", &NONE[..]),
        ("item", "alias = (pick(u: &mut other))", &NONE[..]),
        ("item", "if flag { alias = pick(&mut other) }", &NONE[..]),
        ("item", "alias = other.me()", &NONE[..]),
        ("item", "alias = other.with(1)", &NONE[..]),
        ("item", "alias = other.with(n: 1)", &NONE[..]),
        ("item", "alias = other.me().me()", &NONE[..]),
        ("item", "alias = (other.me()).with(1)", &NONE[..]),
        ("item", "alias = other.tp()", &NONE[..]),
        ("item", "alias = other.with(false)", &NONE[..]),
        ("item", "alias = other.with()", &NONE[..]),
        ("item", "alias = other.with(1, 2)", &NONE[..]),
        ("item", "alias = other.with(wrong: 1)", &NONE[..]),
        ("item", "alias = other.with(opaque.me())", &NONE[..]),
        (
            "item",
            "let fixed = mk()
alias = fixed.me().me()",
            &["E0301"][..],
        ),
        ("item", "alias = other.me().view()", &["E0301"][..]),
        ("item", "alias = other.view().me()", &["E0301", "E0301"][..]),
        ("item", "alias = other.ambiguous()", &NONE[..]),
        (
            "item",
            "if flag { alias = other.tp() } else { alias = other.me().view() }",
            &["E0301"][..],
        ),
        ("item", "if flag { alias = (other.me()) }", &NONE[..]),
        ("item", "alias = other.view()", &["E0301"][..]),
        ("item", "alias = other.readOnly()", &["E0301"][..]),
        (
            "item",
            "if flag { alias = other.me() } else { alias = other.view() }",
            &["E0301"][..],
        ),
        ("item", "alias = opaque.me()", &NONE[..]),
        (
            "item",
            "let shared = &other\nalias = shared.me()",
            &["E0301", "E0301"][..],
        ),
        (
            "item",
            "var view = ViewUser { age: 0 }\nalias = view.me()",
            &["E0301"][..],
        ),
        ("item", "alias = other.me(1)", &NONE[..]),
        ("item", "alias = inspect(&mut other)", &["E0301"][..]),
        (
            "item",
            "if flag { alias = inspect(&mut other) }",
            &["E0301"][..],
        ),
        (
            "item",
            "alias = pick(&mut other)\nalias = &alias",
            &["E0301"][..],
        ),
        (
            "item",
            "var alias: &User = item\nalias = pick(&mut other)",
            &["E0301"][..],
        ),
        (
            "item",
            "let pick = inspect\nalias = pick(&mut other)",
            &["E0301"][..],
        ),
        (
            "&item",
            "if flag { alias = item } else { alias = &mut other }",
            &NONE[..],
        ),
        (
            "&item",
            "if flag { return } else { alias = item }",
            &NONE[..],
        ),
    ] {
        for use_alias in ["alias.age = 2", "bump(alias)"] {
            let program = format!(
                "fn pick(u: &mut User) &mut User = u
                fn inspect(u: &mut User) &User = &u
                impl User {{
                    fn me(self: &mut User) &mut User = self
                    fn with(self: &mut Self, n: i64) &mut Self = self
                    fn view(self: &mut User) &User = &self
                    fn readOnly(self: &User) &User = self
                }}
                trait Pick {{ fn tp(self: &mut Self) &mut Self }}
                impl Pick for User {{ fn tp(self: &mut Self) &mut Self = self }}
                trait First {{ fn ambiguous(self: &mut Self) &mut Self }}
                trait Second {{ fn ambiguous(self: &mut Self) &mut Self }}
                impl First for User {{ fn ambiguous(self: &mut Self) &mut Self = self }}
                impl Second for User {{ fn ambiguous(self: &mut Self) &mut Self = self }}
                struct ViewUser {{ age: i64 }}
                impl ViewUser {{ fn me(self: &Self) &Self = self }}
                fn exercise<T>(flag: bool, var opaque: T) {{
                    var value: Option<User> = Some(mk())
                    var other = mk()
                    match &mut value {{
                        Some(item) => {{
                            var alias = {initial}
                            {change}
                            {use_alias}
                        }},
                        None => {{}}
                    }}
                }}"
            );
            assert_eq!(
                codes(&program),
                expected,
                "{initial} / {change} / {use_alias}"
            );
        }
    }
}

#[test]
fn borrowed_option_match_unresolved_reassignment_checks_shared_sources() {
    for (borrow, setup, change, expected) in [
        ("&mut", "", "alias = other.gen(1)", &NONE[..]),
        (
            "&mut",
            "let get = () => &mut other",
            "alias = get()",
            &NONE[..],
        ),
        (
            "&mut",
            "let get = () => &other",
            "alias = get()",
            &["E0301"][..],
        ),
        ("&mut", "", "alias = id(item)", &NONE[..]),
        ("&", "", "alias = id(item)", &["E0301"][..]),
        ("&mut", "", "alias = f(item)", &NONE[..]),
        ("&", "", "alias = f(item)", &["E0301"][..]),
        (
            "&mut",
            "let shared = &item",
            "alias = id(shared)",
            &["E0301"][..],
        ),
        (
            "&mut",
            "let shared = &item",
            "alias = f(shared)",
            &["E0301"][..],
        ),
        (
            "&mut",
            "let shared = &item",
            "alias = shared.gen(1)",
            &["E0301", "E0301"][..],
        ),
        (
            "&mut",
            "let shared = &item\nlet get = () => shared",
            "alias = get()",
            &["E0301"][..],
        ),
        ("&mut", "", "if flag { alias = f(item) }", &NONE[..]),
        (
            "&mut",
            "",
            "if flag { alias = f(item) } else { alias = &other }",
            &["E0301"][..],
        ),
        ("&mut", "", "alias = f(id(item))", &NONE[..]),
        ("&", "", "alias = f(id(item))", &["E0301"][..]),
        ("&", "", "alias = own(item)", &NONE[..]),
        (
            "&mut",
            "",
            "alias = if flag { let shared = &item\nshared } else { item }",
            &["E0301"][..],
        ),
        (
            "&mut",
            "let get = () => inspect(&mut other)",
            "alias = get()",
            &["E0301"][..],
        ),
        (
            "&mut",
            "let other_ref = &other",
            "alias = inspect(other_ref)",
            &["E0301"][..],
        ),
    ] {
        for action in ["alias.age = 2", "bump(alias)"] {
            let src = format!(
                "fn id<T>(x: T) T = x
                fn inspect(x: &User) &User = x
                fn own(x: &User) User = mk()
                impl User {{ fn gen<T>(self: &mut User, x: T) &mut User = self }}
                fn exercise(flag: bool, f: fn(&User) &mut User) {{
                    var value: Option<User> = Some(mk())
                    var other = mk()
                    match {borrow} value {{
                        Some(item) => {{
                            var alias = item
                            {setup}
                            {change}
                            {action}
                        }},
                        None => {{}}
                    }}
                }}"
            );
            assert_eq!(
                codes(&src),
                expected,
                "{borrow} / {setup} / {change} / {action}: {:?}",
                check_source(&format!("{PRELUDE}{src}")).diagnostics
            );
        }
    }
}

#[test]
fn borrowed_option_match_generic_concrete_reference_results_use_exclusive_source() {
    for (call, before, after, expected) in [
        ("u.gen(&k)", "", "", &NONE[..]),
        ("u.gen(() => k + 1)", "", "", &NONE[..]),
        ("u.gen(() => k)", "", "", &NONE[..]),
        ("u.gen(get)", "", "", &NONE[..]),
        ("u.gen(&u)", "", "", &NONE[..]),
        ("u.gen(&k).me()", "", "", &NONE[..]),
        ("gpick(&mut other, &k)", "", "", &NONE[..]),
        ("gpick(x: &k, u: &mut other)", "", "", &NONE[..]),
        ("gpick(&mut other, &k)", "k = 2", "", &["E0709"][..]),
        ("u.gen(&k)", "", "k = 2", &NONE[..]),
        ("u.gen(&k)", "u.age = 3", "", &["E0708"][..]),
        ("u.gen(&k)", "", "u.age = 3", &NONE[..]),
        ("gpick(&mut other, &k)", "other.age = 3", "", &["E0708"][..]),
        ("gpick(&mut other, &k)", "", "other.age = 3", &NONE[..]),
        ("u.dependent(&k)", "", "", &["E0301"][..]),
        ("dependent(&mut u, &k)", "", "", &["E0301"][..]),
        ("gpick(&u, &k)", "", "", &["E0401", "E0301"][..]),
        ("u.gen(&k)", "if flag { alias = &item }", "", &["E0301"][..]),
        (
            "u.gen(&k)",
            "if flag { let local = 2\nalias = other.gen(&local) }",
            "",
            &["E0707"][..],
        ),
        ("unknown(get)", "", "", &["E0301"][..]),
    ] {
        for action in ["alias.age = 2", "bump(alias)"] {
            let src = format!(
                "fn gpick<T>(u: &mut User, x: T) &mut User = u
                fn dependent<T>(u: &mut User, x: T) &mut T = todo()
                impl User {{
                    fn gen<T>(self: &mut User, x: T) &mut User = self
                    fn me(self: &mut User) &mut User = self
                    fn dependent<T>(self: &mut User, x: T) &mut T = todo()
                }}
                fn exercise(flag: bool, unknown: fn(fn() i64) &mut User) {{
                    var value: Option<User> = Some(mk())
                    var u = mk()
                    var other = mk()
                    var k = 1
                    let get = () => k
                    match &mut value {{
                        Some(item) => {{
                            var alias = item
                            alias = {call}
                            {before}
                            {action}
                            {after}
                        }},
                        None => {{}}
                    }}
                }}"
            );
            assert_eq!(
                codes(&src),
                expected,
                "{call} / {before} / {action} / {after}"
            );
        }
    }
}

#[test]
fn borrowed_option_match_generic_reference_results_keep_checked_payload_access() {
    for (borrow, expected) in [("&", &["E0301"][..]), ("&mut", &NONE[..])] {
        for (setup, input) in [
            ("", "item"),
            ("let input = item", "input"),
            (
                "var input = &mut alternate\nif flag { input = item }",
                "input",
            ),
        ] {
            for call in [
                format!("gpick(&mut other, {input})"),
                format!("gpick(x: {input}, u: &mut other)"),
                format!("other.gen({input})"),
            ] {
                for result in [
                    format!("let alias = {call}"),
                    format!("var alias = &mut spare\nif flag {{ alias = {call} }}"),
                ] {
                    for (ret, function_result, method_result) in
                        [("T", "x", "x"), ("&mut User", "u", "self")]
                    {
                        for action in ["alias.age = 2", "bump(alias)"] {
                            let src = format!(
                                "fn gpick<T>(u: &mut User, x: T) {ret} = {function_result}
                            impl User {{ fn gen<T>(self: &mut User, x: T) {ret} = {method_result} }}
                            fn exercise(flag: bool) {{
                                var value: Option<User> = Some(mk())
                                var other = mk()
                                var alternate = mk()
                                var spare = mk()
                                match {borrow} value {{
                                    Some(item) => {{
                                        {setup}
                                        {result}
                                        {action}
                                    }},
                                    None => {{}}
                                }}
                            }}"
                            );
                            assert_eq!(
                                codes(&src),
                                expected,
                                "{ret} / {borrow} / {setup} / {result} / {action}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn mixed_reference_parameters_still_have_no_single_return_source() {
    assert_eq!(
        codes("fn pick(u: &mut User, k: &i64) &mut User = u"),
        ["E0706"]
    );
}

#[test]
fn borrowed_option_match_indirect_results_keep_loans() {
    for (change, before, after, expected) in [
        ("alias = f(&mut other)", "other.age = 3", "", &["E0708"][..]),
        ("alias = f(&mut other)", "", "other.age = 3", &NONE[..]),
        (
            "let get = () => &mut other\nalias = get()",
            "other.age = 3",
            "",
            &["E0708"][..],
        ),
        (
            "let get = () => &mut other\nalias = get()",
            "",
            "other.age = 3",
            &NONE[..],
        ),
        (
            "if flag { var local = mk()\nalias = f(&mut local) }",
            "",
            "",
            &["E0707"][..],
        ),
    ] {
        let src = format!(
            "fn exercise(flag: bool, f: fn(&mut User) &mut User) {{
                var value: Option<User> = Some(mk())
                var other = mk()
                match &mut value {{
                    Some(item) => {{
                        var alias = item
                        {change}
                        {before}
                        bump(alias)
                        {after}
                    }},
                    None => {{}}
                }}
            }}"
        );
        assert_eq!(codes(&src), expected, "{change} / {before} / {after}");
    }
}

#[test]
fn borrowed_option_match_unresolved_access_still_checks_conflicts() {
    let src = "fn id<T>(x: T) T = x
        fn exercise() {
            var value: Option<User> = Some(mk())
            match &mut value {
                Some(item) => {
                    var alias = item
                    alias = id(item)
                    let read = &alias.age
                    bump(alias)
                    useRef(read)
                },
                None => {}
            }
        }";
    assert_eq!(codes(src), ["E0709"]);
}

#[test]
fn borrowed_option_match_captured_reassignment_checks_new_value() {
    for (input, expected) in [("item", &NONE[..]), ("&item", &["E0301"][..])] {
        let src = format!(
            "fn id<T>(x: T) T = x
             fn exercise() {{
                 var value: Option<User> = Some(mk())
                 match &mut value {{
                     Some(item) => {{
                         var alias = item
                         let write = () => {{
                             alias = id({input})
                             alias.age = 2
                         }}
                         write()
                     }},
                     None => {{}}
                 }}
             }}"
        );
        assert_eq!(codes(&src), expected, "{input}");
    }
}

#[test]
fn borrowed_option_match_call_reassignment_keeps_source_loans() {
    let program = |write: &str, change: &str| {
        format!(
            "fn pick(u: &mut User) &mut User = u
            impl User {{
                fn me(self: &mut Self) &mut Self = self
                fn with(self: &mut Self, n: i64) &mut Self = self
            }}
            trait Pick {{ fn tp(self: &mut Self) &mut Self }}
            impl Pick for User {{ fn tp(self: &mut Self) &mut Self = self }}
            fn exercise(flag: bool) {{
                var value: Option<User> = Some(mk())
                var other = mk()
                match &mut value {{
                    Some(item) => {{
                        var alias = item
                        {change}
                        {write}
                        bump(alias)
                    }},
                    None => {{}}
                }}
            }}"
        )
    };
    let conditional = "if flag { alias = pick(&mut other) }";
    for change in ["alias = pick(&mut other)", conditional] {
        assert_eq!(codes(&program("other.age = 3", change)), ["E0708"]);
    }
    assert_eq!(codes(&program("value = None", conditional)), ["E0708"]);
    let conditional = "if flag { alias = other.me() }";
    for change in [
        "alias = other.me()",
        "alias = other.with(1)",
        "alias = other.me().me()",
        "alias = other.tp()",
        conditional,
    ] {
        assert_eq!(codes(&program("", change)), NONE);
        assert_eq!(codes(&program("other.age = 3", change)), ["E0708"]);
    }
    assert_eq!(codes(&program("value = None", conditional)), ["E0708"]);
    assert_eq!(
        codes(&program(
            "",
            "if flag {\nvar local = mk()\nalias = local.me().me()\n}"
        )),
        ["E0707"]
    );
    assert_eq!(
        codes(&program("", "alias = other.me().me()").replace(
            "bump(alias)",
            "bump(alias)
other.age = 3"
        )),
        NONE
    );

    // Even when the declaration has too many borrow sources (§7.3), keep
    // both loans at the call site so a later use cannot outlive either one.
    let with_arg = program(
        "source.age = 3",
        "var source = mk()
alias = other.withRef(&mut source)",
    )
    .replace(
        "fn with(self: &mut Self, n: i64) &mut Self = self",
        "fn withRef(self: &mut Self, u: &mut User) &mut Self = self",
    );
    assert_eq!(codes(&with_arg), ["E0706", "E0708"]);
}

#[test]
fn borrowed_option_match_assignment_access_joins_across_arms() {
    for (scrutinee, expected) in [("&value", &["E0301"][..]), ("&mut value", &NONE[..])] {
        for use_alias in ["alias.age = 2", "bump(alias)"] {
            assert_eq!(
                body(&format!(
                    "var value: Option<User> = Some(mk())
                    var other = mk()
                    var alias = &mut other
                    match {scrutinee} {{
                        Some(item) => {{ alias = item }},
                        None => {{}}
                    }}
                    {use_alias}"
                )),
                expected,
                "{scrutinee} / {use_alias}"
            );
        }
    }
}

#[test]
fn borrowed_option_match_reborrows_respect_last_use() {
    for (before, after, expected) in [
        ("bump(item)", "", &["E0709"][..]),
        ("", "bump(item)", &NONE[..]),
    ] {
        let src = format!(
            "var value: Option<User> = Some(mk())
             match &mut value {{
                 Some(item) => {{
                     let age = &item.age
                     {before}
                     useRef(age)
                     {after}
                 }},
                 _ => {{}}
             }}"
        );
        assert_eq!(body(&src), expected, "{before} / {after}");
    }

    for (before, after, expected) in [
        ("later = &item.age", "", &NONE[..]),
        (
            "",
            "later = &item.age\nuseRef(later)\nlater = &other",
            &NONE[..],
        ),
    ] {
        let src = format!(
            "let value: Option<User> = Some(mk())
             let other = 0
             var later: &i64 = &other
             match &value {{ Some(item) => {{ {before}\n{after} }}, _ => {{}} }}
             useRef(later)"
        );
        assert_eq!(body(&src), expected, "{before} / {after}");
    }
}

#[test]
fn borrowed_option_match_arm_loans_join_only_via_outer_holders() {
    for (alternate, expected) in [("", &["E0709"][..]), ("later = &other", &NONE[..])] {
        let src = format!(
            "var value: Option<User> = Some(mk())
             let other = mk()
             var later: &User = &other
             match &value {{
                 Some(item) => {{ later = item
 {alternate} }},
                 None => {{}}
             }}
             value = None
             show(later)"
        );
        assert_eq!(body(&src), expected, "{alternate}");
    }
}

#[test]
fn option_reference_payload_reads_and_access() {
    for if_let in [false, true] {
        for (annotation, borrow, shared, conflict) in [
            (": Option<&User>", "&", true, "E0709"),
            (": Option<&User>", "&mut ", true, "E0708"),
            (": Option<&mut User>", "&mut ", false, "E0708"),
            ("", "&", true, "E0709"),
            ("", "&mut ", false, "E0708"),
        ] {
            let program = |arm: &str| {
                let head = format!("var user = mk()\nlet opt{annotation} = (Some({borrow}user))");
                let branch = if if_let {
                    format!("if let Some(item) = (opt) {{ {arm} }} else {{ user = mk() }}")
                } else {
                    format!(
                        "match (opt) {{ Some(item) => {{ {arm} }}, None => {{ user = mk() }} }}"
                    )
                };
                format!("{head}\n{branch}\nuser = mk()")
            };
            let read = "let alias = item\nlet age = alias.age\nuse(age)\nuse(age)";
            assert_eq!(body(&program(read)), NONE, "{if_let} {annotation} {borrow}");
            assert_eq!(
                body(&program("let age: bool = (item).age")),
                ["E0401"],
                "{if_let} {annotation} {borrow}"
            );
            assert_eq!(
                body(&program("let alias = item\nuser = mk()\nuse(alias.age)")),
                [conflict],
                "{if_let} {annotation} {borrow}"
            );
            assert_eq!(body(&program(&format!("{read}\nuser = mk()"))), NONE);
            for op in [
                "item.age = 2",
                "let write = &mut item.age",
                "bump(item)",
                "item.rename(\"x\".toString())",
                "let alias = item\nbump(alias)",
                "var alias = item\nalias.age = 2",
            ] {
                let expected = if shared { &["E0301"][..] } else { &NONE[..] };
                assert_eq!(
                    body(&program(op)),
                    expected,
                    "{if_let} {annotation} {borrow} {op}"
                );
            }
            assert_eq!(
                body(&program("let age = &item.age\nbump(item)\nuseRef(age)")),
                if shared {
                    &["E0301", "E0709"][..]
                } else {
                    &["E0709"][..]
                }
            );
            assert_eq!(body(&program("let name = item.name")), ["E0702"]);
            assert_eq!(
                body(&program("let item = mk()\nlet age: bool = item.age")),
                ["E0401"]
            );
        }
    }
}

#[test]
fn option_reference_payload_scopes_and_escapes() {
    for if_let in [false, true] {
        let branch = |arm: &str, failure: &str| {
            if if_let {
                format!("if let Some(item) = opt {{ {arm} }} else {{ {failure} }}")
            } else {
                format!("match opt {{ Some(item) => {{ {arm} }}, None => {{ {failure} }} }}")
            }
        };
        for annotation in ["", ": Option<&User>"] {
            let setup =
                format!("let item = true\nvar user = mk()\nlet opt{annotation} = Some(&user)");
            let shadow = branch("let age: i64 = item.age", "let flag: bool = item");
            assert_eq!(
                body(&format!("{setup}\n{shadow}\nlet flag: bool = item")),
                NONE
            );
            let returning = branch("return item", "");
            assert_eq!(
                codes(&format!(
                    "fn f(other: &User) &User {{ {setup}\n{returning}\nother }}"
                )),
                ["E0707"]
            );
            let reborrow = branch("later = &item.age", "");
            let field_setup =
                format!("let other = 0\nvar later: &i64 = &other\n{setup}\n{reborrow}");
            assert_eq!(body(&format!("{field_setup}\nuseRef(later)")), NONE);
            assert_eq!(
                body(&format!("{field_setup}\nuser = mk()\nuseRef(later)")),
                ["E0709"]
            );
            let transfer = branch("later = item", "");
            assert_eq!(
                body(&format!(
                    "let other = mk()\nvar later: &User = &other\n{setup}\n{transfer}\nuser = mk()\nshow(later)"
                )),
                ["E0709"]
            );
        }
    }
}

#[test]
fn written_option_reference_payload_does_not_make_the_holder_mutable() {
    for written in ["&", "&mut "] {
        assert_eq!(
            body(&format!(
                "var user = mk()\nlet opt: Option<{written}User> = Some(&mut user)\nlet r = &mut opt"
            )),
            ["E0301"]
        );
    }
}

#[test]
fn written_option_reference_payload_moves_the_exclusive_option() {
    for pattern in [
        "match opt { Some(item) => { bump(item) }, None => {} }",
        "if let Some(item) = opt { bump(item) }",
    ] {
        assert_eq!(
            body(&format!(
                "var user = mk()\nlet opt: Option<&mut User> = Some(&mut user)\n{pattern}\n{pattern}"
            )),
            ["E0701"]
        );
    }
}

#[test]
fn inferred_option_reference_patterns_move_only_exclusive_payloads() {
    for if_let in [false, true] {
        for (borrow, use_item, expected) in [
            ("&", "show(item)", &NONE[..]),
            ("&mut ", "bump(item)", &["E0701"][..]),
        ] {
            let pattern = if if_let {
                format!("if let Some(item) = opt {{ {use_item} }}")
            } else {
                format!("match opt {{ Some(item) => {{ {use_item} }}, None => {{}} }}")
            };
            for annotation in [String::new(), format!(": Option<{borrow}User>")] {
                let setup = format!("var user = mk()\nlet opt{annotation} = Some({borrow}user)");
                assert_eq!(
                    body(&format!("{setup}\n{pattern}\n{pattern}")),
                    expected,
                    "{if_let} {borrow} {annotation}"
                );
                if borrow == "&" {
                    assert_eq!(
                        body(&format!("{setup}\n{pattern}\nuser = mk()\n{pattern}")),
                        ["E0709"],
                        "{if_let} {borrow} {annotation}"
                    );
                }
            }
        }
    }
}

#[test]
fn option_reference_parameters_check_pattern_access_and_moves() {
    for if_let in [false, true] {
        let branch = |body: &str| {
            if if_let {
                format!("if let Some(item) = (opt) {{ {body} }}")
            } else {
                format!("match (opt) {{ Some(item) => {{ {body} }}, None => {{}} }}")
            }
        };
        for (reference, write_errors) in [("&", &["E0301"][..]), ("&mut ", &NONE[..])] {
            let check =
                |body: &str| codes(&format!("fn f(opt: Option<{reference}User>) {{ {body} }}"));
            for op in [
                "item.age = 1",
                "let r = &mut item.age",
                "bump(item)",
                "item.rename(\"name\".toString())",
                "let alias = item\nbump(alias)",
                "var alias = item\nalias.age = 1",
            ] {
                assert_eq!(
                    check(&branch(op)),
                    write_errors,
                    "{if_let} {reference} {op}"
                );
            }
            assert_eq!(
                check(&branch("let alias = item\nlet age: bool = alias.age")),
                ["E0401"]
            );
            assert_eq!(check(&branch("let name = item.name")), ["E0702"]);
            let read = branch("let alias = item\nuse(alias.age)");
            assert_eq!(
                check(&format!("let b: bool = opt.isSome()\n{read}\n{read}")),
                if reference == "&" {
                    &NONE[..]
                } else {
                    &["E0701"][..]
                }
            );
            assert_eq!(check("let n: i64 = opt.isSome()"), ["E0401"]);
            assert_eq!(
                check("match opt { Some(item) => { show(item) } }"),
                ["E0501"]
            );
            assert_eq!(check("let r = &mut opt"), ["E0301"]);
        }
        let op = branch("let age = &item.age\nbump(item)\nuseRef(age)");
        assert_eq!(
            codes(&format!("fn f(opt: Option<&mut User>) {{ {op} }}")),
            ["E0709"]
        );
        let returning = branch("return item");
        assert_eq!(
            codes(&format!(
                "fn f(opt: Option<&User>) &User {{ {returning}\npanic(\"None\") }}"
            )),
            NONE
        );
        let caller = format!(
            "fn get(opt: Option<&User>) &User {{ {returning}\npanic(\"None\") }}
             fn f() {{
                 var user = mk()
                 let item = get(Some(&user))
                 user = mk()
                 show(item)
             }}"
        );
        assert_eq!(codes(&caller), ["E0709"]);
    }
}

#[test]
fn option_reference_parameters_keep_unproven_patterns_on_fallback() {
    for (params, setup, scrutinee, pattern) in [
        (
            "opt: Option<&User>",
            "var alias = opt",
            "alias",
            "Some(item)",
        ),
        (
            "opt: Option<&User>",
            "let opt = todo()",
            "opt",
            "Some(item)",
        ),
        ("opt: Option<&User>", "let Some = 1", "opt", "Some(item)"),
        ("opt: Option<&User>", "", "opt", "Option.Some(item)"),
        ("opt: Option<&User>", "", "opt", "Some(item) | Some(item)"),
        ("opt: Option<&User>", "", "&opt", "Some(item)"),
        ("var opt: Option<&User>", "", "opt", "Some(item)"),
    ] {
        let src = format!(
            "{PRELUDE}\nfn f({params}) {{
                {setup}
                match {scrutinee} {{ {pattern} => {{ let age = item.age }}, _ => {{}} }}
            }}"
        );
        let start = src.rfind("item.age").unwrap();
        let result = option_match_type_at(src, start + "item.".len());
        assert!(
            !result.found.is_some_and(|(at, _)| at.start == start),
            "{params} / {setup} / {scrutinee} / {pattern}"
        );
    }
}

#[test]
fn inferred_option_reference_holder_is_an_owned_value() {
    for borrow in ["&", "&mut "] {
        let setup = format!("var user = mk()\nlet opt = Some({borrow}user)");
        assert_eq!(body(&format!("{setup}\nshow(opt)")), ["E0401", "E0712"]);
        assert_eq!(body(&format!("{setup}\nlet r = &mut opt")), ["E0301"]);
    }
}

#[test]
fn option_reference_payload_respects_a_shadowed_prelude_enum() {
    for annotation in ["", ": Option<&User>"] {
        let src = format!(
            "{PRELUDE}\nenum Option<T> {{ Some(value: T), None }}
             fn f() {{
                let user = mk()
                let opt{annotation} = Some(&user)
                match opt {{ Some(item) => {{ let n = item.age }}, None => {{}} }}
             }}"
        );
        let start = src.rfind("item.age").unwrap();
        let result = option_match_type_at(src, start + "item.".len());
        assert!(!result.found.is_some_and(|(at, _)| at.start == start));
    }
}

#[test]
fn option_reference_payload_unproven_sources_keep_fallback() {
    for annotation in ["", ": Option<&User>"] {
        let setup = format!("let opt{annotation} = Some(&user)");
        for (setup, pattern, scrutinee) in [
            (format!("let opt{annotation} = todo()"), "Some(item)", "opt"),
            (
                format!("var opt{annotation} = Some(&user)"),
                "Some(item)",
                "opt",
            ),
            (setup.clone(), "Option.Some(item)", "opt"),
            (setup.clone(), "Some(item) | Some(item)", "opt"),
            (format!("{setup}\nlet Some = 1"), "Some(item)", "opt"),
            (format!("{setup}\nlet opt = todo()"), "Some(item)", "opt"),
            (setup.clone(), "Some(item)", "&opt"),
            (format!("{setup}\nvar alias = opt"), "Some(item)", "alias"),
            (
                format!("let Some = |value: &User| todo()\n{setup}"),
                "Some(item)",
                "opt",
            ),
            (
                format!("let r = &user\nlet opt{annotation} = Some(r)"),
                "Some(item)",
                "opt",
            ),
        ] {
            let src = format!(
                "{PRELUDE}\nfn f() {{
                    let user = mk()
                    {setup}
                    match {scrutinee} {{ {pattern} => {{ let age = item.age }}, _ => {{}} }}
                }}"
            );
            let start = src.rfind("item.age").unwrap();
            let result = option_match_type_at(src, start + "item.".len());
            assert!(
                !result
                    .found
                    .is_some_and(|(at, _)| at == (start..start + "item.age".len())),
                "{setup} / {scrutinee} / {pattern}"
            );
        }
    }
}

fn option_match_type_at(src: String, offset: usize) -> crate::TypeAt {
    crate::type_at(
        &[crate::ModuleSource {
            path: String::new(),
            package: String::new(),
            name: String::new(),
            src,
        }],
        0,
        offset,
    )
}

#[test]
fn lambda_use_while_mut_borrowed() {
    assert_eq!(
        codes(
            "fn apply(g: fn() i64) i64 = g()\nfn f() {\n    var n = 1\n    let r = &mut n\n    let k = apply(() => n)\n    useRef(r)\n}\n"
        ),
        ["E0708"]
    );
    assert_eq!(
        codes(
            "fn apply(g: fn() i64) i64 = g()\nfn f() {\n    var n = 1\n    let r = &mut n\n    useRef(r)\n    let k = apply(() => n)\n}\n"
        ),
        NONE
    );
}

// ---- §7.3, §7.5: borrows outliving their owner ----

fn check_projected_return_access(declaration: &str, value: &str, alias_bodies: [&str; 2]) {
    for (source, result, expected) in [
        ("&", "&mut ", &["E0401"][..]),
        ("&", "&", &NONE[..]),
        ("&mut ", "&mut ", &NONE[..]),
        ("&mut ", "&", &NONE[..]),
    ] {
        for body in [
            "= VALUE",
            "{ VALUE }",
            "{ return VALUE }",
            "= if flag { VALUE } else { panic(\"unreachable\") }",
            "{ return match flag { true => VALUE, false => panic(\"unreachable\") } }",
        ]
        .into_iter()
        .chain(alias_bodies)
        {
            let input = declaration
                .replace("SOURCE", source)
                .replace("RESULT", result)
                .replace("BODY", &body.replace("VALUE", value));
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
}

#[test]
fn return_field_projection_preserves_source_access() {
    check_projected_return_access(
        "struct Outer { inner: User }\nfn f(u: SOURCEOuter, flag: bool) RESULTUser BODY",
        "u.inner",
        [
            "{ let alias = (u)\n alias.inner }",
            "{ let alias = if flag { u } else { u }\n return alias.inner }",
        ],
    );
    check_projected_return_access(
        "struct Outer { inner: User }\nimpl Outer { fn f(self: SOURCESelf, flag: bool) RESULTUser BODY }",
        "self.inner",
        [
            "{ let alias = (self)\n alias.inner }",
            "{ let alias = if flag { self } else { self }\n return alias.inner }",
        ],
    );
}

#[test]
fn return_index_projection_preserves_source_access() {
    for (declaration, value, alias) in [
        (
            "fn f(xs: SOURCEList<i64>, flag: bool) RESULTi64 BODY",
            "xs[0]",
            "alias[0]",
        ),
        (
            "struct Outer { inner: User }\nfn f(xs: SOURCEList<Outer>, flag: bool) RESULTUser BODY",
            "xs[0].inner",
            "alias[0].inner",
        ),
        (
            "fn f(xs: SOURCEMap<i64, User>, flag: bool) RESULTUser BODY",
            "xs[0]",
            "alias[0]",
        ),
        (
            "struct Outer { items: List<Map<i64, User>> }\nfn f(xs: SOURCEOuter, flag: bool) RESULTUser BODY",
            "xs.items[0][1]",
            "alias.items[0][1]",
        ),
    ] {
        check_projected_return_access(
            declaration,
            value,
            [
                &format!("{{ let alias = (xs)\n {alias} }}"),
                &format!("{{ let alias = if flag {{ xs }} else {{ xs }}\n return {alias} }}"),
            ],
        );
    }
}

#[test]
fn index_projection_preserves_value_reads_and_escape_checks() {
    assert_eq!(
        codes("fn read(xs: &List<i64>) i64 { let n: i64 = xs[0]\n n }"),
        NONE
    );
    assert_eq!(
        codes("fn read(xs: &Map<i64, i64>) i64 { let n: i64 = xs[0]\n n }"),
        NONE
    );
    assert_eq!(
        codes("fn read(xs: &List<i64>, ys: &List<i64>) &i64 = xs[0]"),
        ["E0706"]
    );
    assert_eq!(
        codes("fn read(xs: &List<i64>) &i64 { let local = [1]\n return &local[0] }"),
        ["E0707"]
    );
}

#[test]
fn return_index_projection_join_keeps_shared_arm() {
    for (shared_arm, expected) in [("(&xs)[0]", &["E0401"][..]), ("xs[0]", &NONE[..])] {
        let input = format!(
            "fn f(xs: &mut List<i64>, flag: bool) &mut i64 {{
                return if flag {{ xs[0] }} else {{ {shared_arm} }}
            }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn option_unwrap_access_at_reference_arguments() {
    for unwrap in ["opt.unwrap()", "opt!"] {
        let setup = format!("var user = mk()\nlet opt = Some(&mut user)\nlet item = {unwrap}");
        assert_eq!(
            body(&format!(
                "{setup}\nlet age = &item.age\nbump(item)\nuseRef(age)"
            )),
            ["E0709"]
        );
        assert_eq!(
            codes(&format!(
                "fn f(other: &User) &User {{ {setup}\nlet alias = item\nreturn alias }}"
            )),
            ["E0707"]
        );
        for (reference, expected) in [("&", &["E0301"][..]), ("&mut ", &NONE[..])] {
            for call in [
                "bump(ARG)",
                "bump(u: ARG)",
                "sink.accept(item: ARG)",
                "callback(ARG)",
            ] {
                for (parameter, holder) in
                    [("opt", ""), ("input", "let first = input\nlet opt = first")]
                {
                    for (setup, value) in [
                        (String::new(), format!("({unwrap})")),
                        (format!("let a = ({unwrap})\nlet b = a"), "b".into()),
                    ] {
                        let argument = call.replace("ARG", &value);
                        let input = format!(
                            "struct Sink {{ n: i64 }}
                             impl Sink {{ fn accept(self: &Sink, item: &mut User) {{}} }}
                             fn f({parameter}: Option<{reference}User>, sink: &Sink,
                                  callback: fn(&mut User)) {{ {holder}\n{setup}\n{argument} }}"
                        );
                        assert_eq!(codes(&input), expected, "{input}");
                    }
                }
            }
            let input = format!("fn f(opt: Option<{reference}User>) {{ show({unwrap}) }}");
            assert_eq!(codes(&input), NONE, "{input}");
            for (annotation, source, conflict) in [
                (
                    "",
                    reference,
                    if reference == "&" { "E0709" } else { "E0708" },
                ),
                (": Option<&User>", "&mut ", "E0708"),
            ] {
                let setup = format!(
                    "var user = mk()\nlet input{annotation} = Some({source}user)
                     let opt = input\nlet first = ({unwrap})\nlet alias = first"
                );
                assert_eq!(
                    body(&format!("{setup}\nuser = mk()\nshow(alias)")),
                    [conflict],
                    "{setup}"
                );
                assert_eq!(
                    body(&format!("{setup}\nshow(alias)\nuser = mk()")),
                    NONE,
                    "{setup}"
                );
                if !annotation.is_empty() {
                    let input = format!("{setup}\nbump(alias)");
                    assert_eq!(body(&input), ["E0301"], "{input}");
                }
            }
        }
    }
}

#[test]
fn option_call_reference_arguments_preserve_access() {
    for (mode, expected) in [("&", &["E0301"][..]), ("&mut ", &NONE[..])] {
        let signature = format!("fn someRef(s: {mode}User) Option<{mode}User> = Some(s)");
        for accessor in ["!", ".unwrap()"] {
            for argument in ["someRef(s)", "(someRef(s: s))"] {
                let value = format!("{argument}{accessor}");
                let input = format!("{signature}\nfn f(s: {mode}User) {{ bump({value}) }}");
                assert_eq!(codes(&input), expected, "{input}");
                let input = format!(
                    "{signature}\nfn f(s: {mode}User) {{
                        let opt = someRef(s)
                        let alias = opt
                        let item = alias{accessor}
                        let last = item
                        CALL
                    }}"
                );
                assert_eq!(codes(&input.replace("CALL", "show(last)")), NONE, "{input}");
                assert_eq!(
                    codes(&input.replace("CALL", "bump(last)")),
                    expected,
                    "{input}"
                );
            }
        }
    }
}

#[test]
fn option_call_reference_patterns_keep_source_loans_through_aliases() {
    for (mode, mutable_arg, conflict) in [
        ("&", &["E0301"][..], "E0709"),
        ("&mut ", &NONE[..], "E0708"),
    ] {
        for (source, borrow) in [
            ("someRef(flag: true, s: BORROW)", format!("{mode}user")),
            ("someRef(BORROW, true)", "reference".into()),
        ] {
            let source = source.replace("BORROW", &borrow);
            let setup = format!(
                "fn someRef(s: {mode}User, flag: bool) Option<{mode}User> = Some(s)
                 fn f() {{
                     var user = mk()
                     let reference = {mode}user
                     let opt = {source}
                     let alias = opt"
            );
            for (operation, expected) in [
                ("bump(item)", mutable_arg),
                ("let n: i64 = item.age\nshow(item)\nuser = mk()", &NONE[..]),
                ("let n: bool = item.age", &["E0401"][..]),
                (
                    "let alias = item\nuser = mk()\nshow(alias)",
                    &[conflict][..],
                ),
            ] {
                for branch in [
                    format!("if let Some(item) = alias {{ {operation} }}"),
                    format!("match alias {{ Some(item) => {{ {operation} }}, None => {{}} }}"),
                ] {
                    let input = format!("{setup}\n{branch}\n}}");
                    assert_eq!(codes(&input), expected, "{input}");
                }
            }
        }
    }
}

#[test]
fn direct_option_call_patterns_preserve_payload_access_and_loans() {
    for (mode, mutable_arg, conflict) in [
        ("&", &["E0301"][..], "E0709"),
        ("&mut ", &NONE[..], "E0708"),
    ] {
        let signature =
            format!("fn someRef(s: {mode}User, flag: bool) Option<{mode}User> = Some(s)");
        for (source, live_conflict) in [
            (
                format!("someRef({mode}user, true)"),
                std::slice::from_ref(&conflict),
            ),
            (
                "(someRef(flag: true, s: reference))".into(),
                std::slice::from_ref(&conflict),
            ),
            ("someRef(external, true)".into(), &NONE[..]),
        ] {
            for (operation, expected) in [
                ("bump(item)", mutable_arg),
                ("let n: bool = item.age", &["E0401"][..]),
                ("show(item)\nuser = mk()", &NONE[..]),
                ("let alias = item\nuser = mk()\nshow(alias)", live_conflict),
            ] {
                for branch in [
                    format!("if let Some(item) = {source} {{ {operation} }}"),
                    format!("match {source} {{ Some(item) => {{ {operation} }}, None => {{}} }}"),
                ] {
                    let input = format!(
                        "{signature}\nfn f(external: {mode}User) {{
                            var user = mk()
                            let reference = {mode}user
                            {branch}
                            user = mk()
                        }}"
                    );
                    assert_eq!(codes(&input), expected, "{input}");
                }
            }
        }
    }
}

#[test]
fn direct_option_call_pattern_escapes_distinguish_local_and_external_sources() {
    for (source, expected) in [("&user", &["E0707"][..]), ("external", &NONE[..])] {
        for branch in [
            format!("if let Some(item) = someRef({source}) {{ return item }}"),
            format!("match someRef({source}) {{ Some(item) => {{ return item }}, None => {{}} }}"),
            format!("return match someRef({source}) {{ Some(item) => item, None => external }}"),
        ] {
            let input = format!(
                "fn someRef(s: &User) Option<&User> = Some(s)
                 fn f(external: &User) &User {{
                     let user = mk()
                     {branch}
                     external
                 }}"
            );
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
}

#[test]
fn direct_option_call_pattern_binding_shadows_only_in_the_success_branch() {
    for branch in [
        "if let Some(item) = someRef(item) { bump(item) } else { bump(item) }",
        "match someRef(item) { Some(item) => { bump(item) }, None => { bump(item) } }",
    ] {
        let input = format!(
            "fn someRef(s: &User) Option<&User> = Some(s)
             fn f(item: &mut User) {{
                 {branch}
                 bump(item)
             }}"
        );
        assert_eq!(codes(&input), ["E0301"], "{input}");
    }
}

#[test]
fn direct_option_call_patterns_keep_shadowing_and_unsupported_fallback() {
    for (header, source, expected) in [
        (
            "fn f(s: &mut User, someRef: fn(&mut User) Option<&mut User>)",
            "someRef(s)",
            &["E0712"][..],
        ),
        ("fn f(s: &mut User)", "genericRef(s)", &NONE[..]),
        ("fn f()", "someRef(&mk())", &NONE[..]),
    ] {
        for branch in [
            format!("if let Some(item) = {source} {{ bump(item) }}"),
            format!("match {source} {{ Some(item) => {{ bump(item) }}, None => {{}} }}"),
        ] {
            let input = format!(
                "fn someRef(s: &User) Option<&User> = Some(s)
                 fn genericRef<T>(s: &T) Option<&T> = Some(s)
                 {header} {{ {branch} }}"
            );
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
}

const MATCH_REBORROW_PRELUDE: &str = "struct Wrapper { u: User }
fn wrap() Wrapper = Wrapper { u: mk() }
fn someRef(s: &User) Option<&User> = Some(s)
fn someWrap(s: &Wrapper) Option<&Wrapper> = Some(s)
fn someMut(s: &mut Wrapper) Option<&mut Wrapper> = Some(s)
fn idr(s: &User) &User = s
fn uOf(s: &Wrapper) &User = &s.u
";

#[test]
fn reference_holder_scope_preserves_match_and_block_loans() {
    for (init, owner, access, last, conflict) in [
        (
            "match someRef(&user) { Some(i) => idr(i), None => &other }",
            "mk()",
            "user = mk()",
            "show(r)",
            "E0709",
        ),
        (
            "match someWrap(&user) { Some(i) => uOf(i), None => &other }",
            "wrap()",
            "user = wrap()",
            "show(r)",
            "E0709",
        ),
        (
            "match someWrap(&user) { Some(i) => &i.u, None => &other }",
            "wrap()",
            "user = wrap()",
            "show(r)",
            "E0709",
        ),
        (
            r#"match someMut(&mut user) { Some(i) => &mut i.u, None => panic("absent") }"#,
            "wrap()",
            "show(&user.u)",
            "bump(r)",
            "E0708",
        ),
        (
            "{ let t = &user\n (&t.u) }",
            "wrap()",
            "user = wrap()",
            "show(r)",
            "E0709",
        ),
        (
            "{ let t = idr(&user)\n idr(t) }",
            "mk()",
            "user = mk()",
            "show(r)",
            "E0709",
        ),
    ] {
        let setup = format!(
            "{MATCH_REBORROW_PRELUDE}fn f() {{
                var user = {owner}
                let other = mk()
                let r = {init}
"
        );
        assert_eq!(codes(&format!("{setup}{last}\n}}")), NONE, "{init}");
        assert_eq!(
            codes(&format!("{setup}{access}\n{last}\n}}")),
            [conflict],
            "{init}"
        );
        assert_eq!(
            codes(&format!("{setup}{last}\n{access}\n}}")),
            NONE,
            "{init}"
        );
    }
}

#[test]
fn reference_holder_scope_preserves_loans_through_if_let_and_loop_exits() {
    for selection in [
        "if let Some(i) = someWrap(&user) { saved = uOf(i) }",
        "saved = if let Some(i) = someWrap(&user) { uOf(i) } else { (&other) }",
        "loop {
            if let Some(i) = someWrap(&user) { saved = uOf(i) }
            break
        }",
        "loop {
            match someWrap(&user) {
                Some(i) => { saved = (&i.u) }
                None => {}
            }
            break
        }",
    ] {
        let setup = format!(
            "{MATCH_REBORROW_PRELUDE}fn f() {{
                var user = wrap()
                let other = mk()
                var saved = &other
                {selection}
"
        );
        for (tail, expected) in [
            ("show(saved)", &NONE[..]),
            ("user = wrap()\nshow(saved)", &["E0709"][..]),
            ("show(saved)\nuser = wrap()", &NONE[..]),
        ] {
            assert_eq!(
                codes(&format!("{setup}{tail}\n}}")),
                expected,
                "{selection}"
            );
        }
    }
}

#[test]
fn reference_holder_scope_tracks_whole_owned_containers() {
    for (container, use_ref) in [
        ("Some(external)", "saved.isSome()"),
        ("[external]", "show(&saved[0])"),
        ("someRef(external)", "saved.isSome()"),
    ] {
        for (body, expected) in [
            (
                format!("{{ let local = {container}\n saved = &local\n {use_ref} }}"),
                &NONE[..],
            ),
            (
                format!("{{ let local = {container}\n saved = &local }}\n{use_ref}"),
                &["E0707"][..],
            ),
        ] {
            let input = format!(
                "{MATCH_REBORROW_PRELUDE}fn f(external: &User) {{
                    let initial = {container}
                    var saved = &initial
                    {body}
                }}"
            );
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
}

#[test]
fn reference_holder_scope_tracks_container_results() {
    for (initial, result, last_use) in [
        (
            "Some(&u)",
            "if true { Some(&u) } else { None }",
            "saved.isSome()",
        ),
        ("Some(&u)", "{ Some(&u) }", "saved.isSome()"),
        ("Some(&u)", "match 1 { _ => Some(&u) }", "saved.isSome()"),
        ("[o]", "if true { [o] } else { [o] }", "show(&saved[0])"),
        ("[o]", "{ [o] }", "show(&saved[0])"),
        ("[o]", "match 1 { _ => [o] }", "show(&saved[0])"),
        ("Some(&u)", "Some(1).map(x => &u)", "saved.isSome()"),
    ] {
        let setup = format!(
            "fn f(o: &User) {{
                let u = mk()
                let init = {initial}
                var saved = &init
                {{
                    let h = {result}
                    saved = &h
"
        );
        assert_eq!(
            codes(&format!("{setup}{last_use}\n}}\n}}")),
            NONE,
            "{result}"
        );
        assert_eq!(
            codes(&format!("{setup}}}\n{last_use}\n}}")),
            ["E0707"],
            "{result}"
        );
    }
}

#[test]
fn reference_holder_scope_keeps_owned_container_borrows_until_last_use() {
    for (initial, access, last, conflict) in [
        ("[&user]", "local = [&user]", "show(&saved[0])", "E0709"),
        (
            "Some(&user)",
            "local = Some(&user)",
            "saved.isSome()",
            "E0709",
        ),
        ("[&user]", "local.len()", "show(&saved[0])", "E0708"),
        ("Some(&user)", "local.isSome()", "saved.isSome()", "E0708"),
    ] {
        let borrow = if conflict == "E0708" { "&mut " } else { "&" };
        let setup = format!("let user = mk()\nvar local = {initial}\nlet saved = {borrow}local");
        assert_eq!(
            body(&format!("{setup}\n{access}\n{last}")),
            [conflict],
            "{setup}"
        );
        assert_eq!(body(&format!("{setup}\n{last}\n{access}")), NONE, "{setup}");
    }
}

#[test]
fn reference_holder_scope_distinguishes_destructured_tuple_elements() {
    for (setup, binding, expected) in [
        ("", "a", &NONE[..]),
        ("let p = (first, second)", "a", &NONE[..]),
        ("let p = (first, mk())", "a", &NONE[..]),
        ("let p = (first, mk())", "b", &["E0707"][..]),
        (
            "let local = mk()\n let p = (&local, second)",
            "a",
            &["E0707"][..],
        ),
    ] {
        let input = format!(
            "fn showS(s: &String) {{}}
            fn f(p: (&User, &User), first: &User, second: &User) {{
                let r = {{ {setup}
                    let (a, b) = p
                    (&{binding}.name) }}
                showS(r)
            }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn reference_holder_scope_preserves_tuple_provenance() {
    let prelude = "fn showS(s: &String) {}\nfn pair(u: &User) (&User, User) = (u, mk())";
    for (setup, init) in [
        ("", "{ let (a, b) = pair(o)\n (&a.name) }"),
        ("", "match (o, mk()) { (a, b) => &a.name }"),
        (
            "",
            "if let Some((a, b)) = Some((o, mk())) { (&a.name) } else { (&fallback.name) }",
        ),
        ("var p = (o, mk())", "{ let (a, b) = p\n (&a.name) }"),
        ("", "{ let (a, b) = tuple\n (&a.name) }"),
        ("", "{ let ((a, b), c) = ((o, mk()), mk())\n (&a.name) }"),
        ("", "{ let (c, (a, b)) = (mk(), (o, mk()))\n (&a.name) }"),
    ] {
        for (field, expected) in [("a", &NONE[..]), ("b", &["E0707"][..])] {
            let init = init.replace("&a.name", &format!("&{field}.name"));
            let source = format!(
                "{prelude}
                 fn f(o: &User, fallback: &User, var tuple: (&User, User)) {{
                     {setup}
                     let r = {init}
                     showS(r)
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn reference_holder_scope_retains_local_tuple_referents() {
    let setup = "fn showS(s: &String) {}
        fn pair(u: &User) (&User, User) = (u, mk())
        fn f() {
            var local = mk()
            let r = { let (a, b) = pair(&local)
                (&a.name) }
";
    for (tail, expected) in [
        ("local = mk()\n showS(r)", &["E0709"][..]),
        ("showS(r)\n local = mk()", &NONE[..]),
    ] {
        assert_eq!(codes(&format!("{setup}{tail}\n}}")), expected);
    }
    assert_eq!(
        codes(
            "fn showS(s: &String) {}
             fn f() {
                 let r = { let local = mk()
                     let ((a, b), c) = ((&local, mk()), mk())
                     (&a.name) }
                 showS(r)
             }"
        ),
        ["E0707"]
    );
}

#[test]
fn reference_holder_scope_preserves_map_lookup_provenance() {
    for (map, setup, expected) in [
        ("&Map<String, User>", "", &NONE[..]),
        ("Map<String, User>", "let local = m", &["E0707"][..]),
    ] {
        let receiver = if setup.is_empty() { "m" } else { "local" };
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f(m: {map}, k: String) {{
                 let r = {{ {setup}
                     let t = {receiver}.get(k)!
                     (&t.name) }}
                 showS(r)
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    assert_eq!(
        codes(
            "fn f(m: &Map<String, User>, k: String) {
                 let r = { let t = m.get(k)
                     (&t) }
                 r.isSome()
             }"
        ),
        ["E0707"]
    );
}

#[test]
fn reference_holder_scope_distinguishes_borrowed_and_owned_list_items() {
    for (list, setup, item, expected) in [
        ("&List<User>", "", "x", &NONE[..]),
        ("&List<User>", "let t = x", "t", &NONE[..]),
        ("List<User>", "let t = x", "t", &["E0707"][..]),
    ] {
        let input = format!(
            "fn showS(s: &String) {{}}
            fn f(xs: {list}) {{
                for x in xs {{
                    let r = {{ {setup}
                        (&{item}.name) }}
                    showS(r)
                }}
            }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn reference_holder_scope_retains_shared_list_owner_through_item_alias() {
    for (init, expected) in [
        ("let xs = users()\n let items = &xs", &["E0707"][..]),
        ("let items = external", &NONE[..]),
    ] {
        let input = format!(
            "{MATCH_REBORROW_PRELUDE}fn f(external: &List<User>, user: &User) {{
                var saved = user
                {{
                    {init}
                    for x in items {{
                        saved = {{ let t = x
                            idr(t) }}
                        show(saved)
                    }}
                }}
                show(saved)
            }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn reference_holder_scope_accepts_iterator_item_aliases() {
    for (method, identity, last) in [("iter", "idr", "show"), ("iterMut", "idm", "bump")] {
        let input = format!(
            "{MATCH_REBORROW_PRELUDE}fn idm(s: &mut User) &mut User = s
            fn f() {{
                var a = users()
                for x in a.{method}() {{
                    let r = {{ let t = x
                        {identity}(t) }}
                    {last}(r)
                }}
                a = users()
            }}"
        );
        assert_eq!(codes(&input), NONE, "{input}");
    }
}

#[test]
fn reference_holder_scope_accepts_unwrap_aliases() {
    for (setup, init) in [
        ("", "someRef(&user)!"),
        ("", "someRef(&user).unwrap()"),
        ("let opt = someRef(&user)", "(opt!)"),
        ("let opt = Some(&user)", "opt!"),
    ] {
        let start = format!(
            "{MATCH_REBORROW_PRELUDE}fn f() {{
                var user = mk()
                {setup}
                let r = {{ let t = {init}
                    idr(t) }}
"
        );
        for (tail, expected) in [
            ("show(r)", &NONE[..]),
            ("user = mk()\nshow(r)", &["E0709"][..]),
            ("show(r)\nuser = mk()", &NONE[..]),
        ] {
            assert_eq!(codes(&format!("{start}{tail}\n}}")), expected, "{init}");
        }
    }
}

#[test]
fn reference_holder_scope_checks_iterator_and_unwrap_referents() {
    let input = format!(
        "{MATCH_REBORROW_PRELUDE}fn f(external: &User) {{
            var saved = external
            {{
                let a = users()
                for x in a.iter() {{
                    saved = {{ let t = x
                        idr(t) }}
                    show(saved)
                }}
            }}
            show(saved)
        }}"
    );
    assert_eq!(codes(&input), ["E0707"], "{input}");

    let input = format!(
        "{MATCH_REBORROW_PRELUDE}fn f() {{
            let r = {{
                let user = mk()
                let t = someRef(&user)!
                idr(t)
            }}
            show(r)
        }}"
    );
    assert_eq!(codes(&input), ["E0707"], "{input}");
}

#[test]
fn reference_holder_scope_rejects_owned_loop_item_aliases() {
    for iterable in ["[Some(&user)]", "user.iter()"] {
        let input = format!(
            "impl User {{ fn iter(self: &User) List<Option<User>> = todo() }}
            fn f() {{
                let user = mk()
                for item in {iterable} {{
                    let r = {{ let t = item
                        (&t) }}
                    r.isSome()
                }}
            }}"
        );
        assert_eq!(codes(&input), ["E0707"], "{input}");
    }
}

#[test]
fn reference_holder_scope_still_rejects_owned_referents() {
    for init in [
        "{ let local = wrap()\n (&local.u) }",
        "{ let local = (mk(), &other)\n (&local.0) }",
        "match Some(wrap()) { Some(i) => &i.u, None => &other }",
        "if let Some(i) = Some(wrap()) { (&i.u) } else { (&other) }",
    ] {
        let input = format!(
            "{MATCH_REBORROW_PRELUDE}fn f() {{
                let other = mk()
                let r = {init}
                show(r)
            }}"
        );
        assert_eq!(codes(&input), ["E0707"], "{input}");
    }
}

#[test]
fn reference_holder_scope_checks_the_referent_on_return() {
    for (setup, source, expected) in [
        ("", "external", &NONE[..]),
        ("let local = mk()", "&local", &["E0707"][..]),
    ] {
        let input = format!(
            "{MATCH_REBORROW_PRELUDE}fn f(external: &User) &User {{
                {setup}
                let r = match someRef({source}) {{ Some(i) => idr(i), None => external }}
                r
            }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn option_match_result_keeps_reference_loans_through_aliases() {
    let signature = "fn pick(s: &User) Option<&User> = Some(s)";
    for (setup, scrutinee) in [
        ("", "pick(&user)"),
        ("let opt = pick(&user)\nlet holder = opt", "holder"),
        ("let opt = Some(&user)\nlet holder = opt", "holder"),
    ] {
        for other in [r#"panic("absent")"#, "&other"] {
            for payload in ["item", "{ let alias = item\n alias }"] {
                let matched =
                    format!("match {scrutinee} {{ Some(item) => {payload}, None => {other} }}");
                for (mutation, expected) in [
                    ("user = mk()\nshow(alias)", &["E0709"][..]),
                    ("show(alias)\nuser = mk()", &NONE[..]),
                ] {
                    let input = format!(
                        "{signature}\nfn f() {{
                            var user = mk()
                            let other = mk()
                            {setup}
                            let r = ({matched})
                            let alias = r
                            {mutation}
                        }}"
                    );
                    assert_eq!(codes(&input), expected, "{input}");
                }
            }
        }
    }
    for (mutation, expected) in [
        ("user = mk()\nshow(r)", &["E0709"][..]),
        ("show(r)\nuser = mk()", &NONE[..]),
    ] {
        let input = format!(
            "{signature}\nfn f() {{ var user = mk()\n let r = pick(&user)!\n {mutation} }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn option_match_result_joins_live_sources_and_keeps_access() {
    let signature = "fn pick(s: &mut User) Option<&mut User> = Some(s)";
    for (alternative, owner, expected) in [
        ("&mut other", "user", &["E0708"][..]),
        ("&mut other", "other", &["E0708"][..]),
        (r#"panic("absent")"#, "user", &["E0708"][..]),
        ("&other", "user", &["E0708", "E0301"][..]),
    ] {
        let input = format!(
            "{signature}\nfn f() {{
                var user = mk()
                var other = mk()
                let r = match pick(&mut user) {{ Some(item) => item, None => {alternative} }}
                show(&{owner})
                bump(r)
            }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn option_match_result_returns_distinguish_local_and_external_sources() {
    let signature = "fn pick(s: &User) Option<&User> = Some(s)";
    for (source, expected) in [("&user", &["E0707"][..]), ("external", &NONE[..])] {
        for alternative in ["external", r#"panic("absent")"#] {
            let input = format!(
                "{signature}\nfn f(external: &User) &User {{
                    let user = mk()
                    let r = match pick({source}) {{ Some(item) => item, None => {alternative} }}
                    let alias = r
                    alias
                }}"
            );
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
}

#[test]
fn option_match_result_reassignment_joins_arm_loans_before_leaving_scope() {
    let setup = r#"fn pick(s: &User) Option<&User> = Some(s)
fn f(external: &User, flag: bool) {
    var user = mk()
    var other = mk()
    var r = external
    r = if flag {
        match pick(&user) { Some(user) => user, None => &other }
    } else {
        external
    }
    let alias = r
"#;
    for owner in ["user", "other"] {
        assert_eq!(
            codes(&format!("{setup} {owner} = mk()\n show(alias)\n}}")),
            ["E0709"]
        );
        assert_eq!(
            codes(&format!("{setup} show(alias)\n {owner} = mk()\n}}")),
            NONE
        );
    }
}

#[test]
fn match_result_cannot_outlive_an_arm_local() {
    let input = r#"fn pick(s: &User) Option<&User> = Some(s)
fn f(external: &User) {
    let r = match pick(external) {
        Some(item) => item,
        None => {
            let local = mk()
            let borrow = &local
            borrow
        }
    }
    let alias = r
    show(alias)
}"#;
    assert_eq!(codes(input), ["E0707"]);
}

#[test]
fn ordinary_match_result_joins_reference_loans() {
    let setup = "var user = mk()\nvar other = mk()\n
        let r = match true { true => &user, false => &other }\n";
    for owner in ["user", "other"] {
        assert_eq!(body(&format!("{setup}{owner} = mk()\nshow(r)")), ["E0709"]);
        assert_eq!(body(&format!("{setup}show(r)\n{owner} = mk()")), NONE);
    }
}

#[test]
fn option_call_reference_unwraps_keep_source_loans_and_check_escapes() {
    let signature = "fn someRef(s: &User) Option<&User> = Some(s)";
    for accessor in ["!", ".unwrap()"] {
        for (setup, receiver) in [
            ("", "someRef(&user)"),
            ("let option = someRef(&user)\nlet alias = option", "alias"),
        ] {
            let body = format!("{setup}\nlet item = {receiver}{accessor}\nlet last = item");
            for (order, expected) in [
                ("user = mk()\nshow(last)", &["E0709"][..]),
                ("show(last)\nuser = mk()", &NONE[..]),
            ] {
                let input = format!("{signature}\nfn f() {{ var user = mk()\n{body}\n{order} }}");
                assert_eq!(codes(&input), expected, "{input}");
            }
            let input = format!(
                "{signature}\nfn f(other: &User) &User {{ let user = mk()\n{body}\nlast }}"
            );
            assert_eq!(codes(&input), ["E0707"], "{input}");
        }
        let input = format!("{signature}\nfn f(s: &User) &User = someRef(s){accessor}");
        assert_eq!(codes(&input), NONE, "{input}");
        let input = format!("{signature}\nfn f(s: &User) &mut User = someRef(s){accessor}");
        assert_eq!(codes(&input), ["E0401"], "{input}");
    }
    for (owner, expected) in [("s", &NONE[..]), ("&user", &["E0707"][..])] {
        let input = format!(
            "{signature}\nfn f(s: &User) &User {{
                 let user = mk()
                 let opt = someRef({owner})
                 if let Some(item) = opt {{ return item }}
                 s
             }}"
        );
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn written_shared_option_call_holder_keeps_exclusive_source_loan() {
    let signature = "fn someRef(s: &mut User) Option<&mut User> = Some(s)";
    let setup = format!(
        "{signature}\nfn f() {{
        var user = mk()
        let opt: Option<&User> = someRef(&mut user)
        let alias = opt"
    );
    for (action, expected) in [
        ("bump(alias!)", &["E0301"][..]),
        ("if let Some(item) = alias { bump(item) }", &["E0301"][..]),
        ("user = mk()\nshow(alias.unwrap())", &["E0708"][..]),
        ("show(alias!)\nuser = mk()", &NONE[..]),
    ] {
        let input = format!("{setup}\n{action}\n}}");
        assert_eq!(codes(&input), expected, "{input}");
    }
}

#[test]
fn shadowed_option_call_uses_the_local_callable() {
    for accessor in ["!", ".unwrap()"] {
        let input = format!(
            "fn someRef(s: &User) Option<&User> = Some(s)
             fn f(s: &mut User, someRef: fn(&mut User) Option<&mut User>) {{
                  bump(someRef(s){accessor})
             }}"
        );
        assert_eq!(codes(&input), NONE, "{input}");
    }
}

#[test]
fn option_holder_alias_preserves_pattern_access_and_loans() {
    for if_let in [false, true] {
        let branch = |arm: &str| {
            if if_let {
                format!("if let Some(item) = (opt) {{ {arm} }}")
            } else {
                format!("match (opt) {{ Some(item) => {{ {arm} }}, None => {{}} }}")
            }
        };
        let aliases = "let first = (input)\nlet opt = first";
        let arm = branch("item.age = 1");
        for (source, alias, expected) in [
            ("&mut ", "&", &["E0301"][..]),
            ("&", "&mut ", &["E0401"][..]),
            ("&mut ", "&mut ", &NONE[..]),
        ] {
            let input = format!(
                "fn f(input: Option<{source}User>) {{
                    let first: Option<{alias}User> = input
                    let opt = first
                    {arm}
                }}"
            );
            assert_eq!(codes(&input), expected, "{input}");
        }
        for (reference, expected) in [("&", &["E0301"][..]), ("&mut ", &NONE[..])] {
            for operation in ["item.age = 1", "let alias = item\nbump(alias)"] {
                let arm = branch(operation);
                let input = format!("fn f(input: Option<{reference}User>) {{ {aliases}\n{arm} }}");
                assert_eq!(codes(&input), expected, "{input}");
            }
            let arm = branch("let n: i64 = item.age\nshow(item)");
            let input =
                format!("fn f(input: Option<{reference}User>) {{ {aliases}\n{arm}\n{arm} }}");
            assert_eq!(
                codes(&input),
                if reference == "&" {
                    &NONE[..]
                } else {
                    &["E0701"][..]
                },
                "{input}"
            );
        }
        let setup = format!("let item = true\nvar user = mk()\nlet input = Some(&user)\n{aliases}");
        for (arm, expected) in [
            ("item.age = 1", &["E0301"][..]),
            ("let alias = item\nuser = mk()\nshow(alias)", &["E0709"][..]),
            ("let n: i64 = item.age\nshow(item)\nuser = mk()", &NONE[..]),
        ] {
            let arm = branch(arm);
            assert_eq!(
                body(&format!(
                    "{setup}\n{arm}\nlet flag: bool = item\nuser = mk()"
                )),
                expected,
                "{arm}"
            );
        }
        let arm = branch("return item");
        assert_eq!(
            codes(&format!(
                "fn f(other: &User) &User {{ {setup}\n{arm}\nother }}"
            )),
            ["E0707"]
        );
    }
}

#[test]
fn return_option_unwrap_preserves_payload_access() {
    for value in ["o.unwrap()", "o!"] {
        check_projected_return_access(
            "fn f(o: Option<SOURCEUser>, flag: bool) RESULTUser BODY",
            value,
            [
                "{ let alias = (VALUE)\n alias }",
                "{ let alias = (VALUE)\n return alias }",
            ],
        );
        for (source, expected) in [("&", &["E0401"][..]), ("&mut ", &NONE[..])] {
            let input = format!(
                "fn f(input: Option<{source}User>) &mut User {{ let o = input\n {value} }}"
            );
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
}

#[test]
fn return_reference_preserves_source_access() {
    for (source, result, expected) in [
        ("&", "&mut ", &["E0401"][..]),
        ("&", "&", &NONE[..]),
        ("&mut ", "&mut ", &NONE[..]),
        ("&mut ", "&", &NONE[..]),
    ] {
        for body in [
            "= u",
            "{ return u }",
            "{ let alias = u\nalias }",
            "{ let alias = u\nreturn alias }",
            "= if flag { u } else { u }",
            "{ return if flag { u } else { u } }",
            "{ let alias = if flag { u } else { u }\nreturn alias }",
        ] {
            let input = format!("fn f(u: {source}User, flag: bool) {result}User {body}");
            assert_eq!(codes(&input), expected, "{input}");
        }
        for body in [
            "= match opt { Some(item) => item, None => panic(\"None\") }",
            "{ if let Some(item) = opt { let alias = item\nreturn alias }\npanic(\"None\") }",
            "{ let alias = match opt { Some(item) => item, None => panic(\"None\") }\nalias }",
        ] {
            let input = format!("fn f(opt: Option<{source}User>) {result}User {body}");
            assert_eq!(codes(&input), expected, "{input}");
        }
    }
    assert_eq!(
        codes(
            "fn f(u: &mut User, flag: bool) &mut User {
            let alias = if flag { u } else { (&u) }
            alias
        }"
        ),
        ["E0401"]
    );
    assert_eq!(
        codes("impl User { fn view(self: &User) &mut User = self }"),
        ["E0401"]
    );
    assert_eq!(
        codes("impl User { fn view(self: &mut User) &mut User = self }"),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(u: &mut User) &mut User {
            let view = () => { return (&u) }
            u
        }"
        ),
        NONE
    );
}

#[test]
fn return_borrow_of_local() {
    assert_eq!(
        codes("fn bad() &User {\n    let u = mk()\n    (&u)\n}\n"),
        ["E0706", "E0707"]
    );
    assert_eq!(
        codes("fn bad(x: &i64) &User {\n    let u = mk()\n    return &u\n}\n"),
        ["E0707"]
    );
    assert_eq!(
        codes("fn bad(x: &mut User) &mut User { var u = mk()\nreturn &mut u }"),
        ["E0707"]
    );
    assert_eq!(
        codes("fn bad(x: &i64) &i64 {\n    let v = [1]\n    v.get(0)!\n}\n"),
        ["E0707"]
    );
    assert_eq!(codes("fn nameOf(u: &User) &str = u.nameRef()\n"), NONE);
    assert_eq!(codes("fn firstOf(xs: []i64) &i64 = &xs[0]\n"), NONE);
}

#[test]
fn return_borrow_of_owned_param() {
    assert_eq!(
        codes("fn bad(u: User, x: &i64) &String = &u.name\n"),
        ["E0707"]
    );
}

#[test]
fn borrow_stored_in_longer_lived_binding() {
    assert_eq!(
        body(
            "    var a = 1\n    var r = &a\n    {\n        let b = 2\n        r = &b\n    }\n    useRef(r)"
        ),
        ["E0707"]
    );
    assert_eq!(
        body(
            "    var a = 1\n    var r = &a\n    {\n        let b = 2\n        r = &b\n        useRef(r)\n    }"
        ),
        NONE
    );
}

#[test]
fn borrow_of_temporary() {
    assert_eq!(body("    let r = &mk()\n    show(r)"), ["E0713"]);
    assert_eq!(body("    show(&mk())"), NONE);
    assert_eq!(body("    let n = mk().nameRef()\n    print(n)"), ["E0713"]);
    assert_eq!(
        body("    let u = mk()\n    let n = u.nameRef()\n    print(n)"),
        NONE
    );
    assert_eq!(
        codes("fn f() {\n    let it = ints().iter()\n    print(it.count())\n}\n"),
        ["E0713"]
    );
    assert_eq!(
        codes("fn f() {\n    for x in ints().iter() {\n        print(x)\n    }\n}\n"),
        NONE
    );
}

// ---- §7.3 E0706 ----

#[test]
fn returned_borrow_needs_one_borrow_param() {
    assert_eq!(codes("fn longer(a: &str, b: &str) &str = a\n"), ["E0706"]);
    assert_eq!(codes("fn t() []fn(i32) i32 = [x => x]\n"), ["E0706"]);
    assert_eq!(codes("fn make() &str = \"lit\"\n"), NONE);
    assert_eq!(
        codes("fn make(n: i64) &str = if n > 0 { \"a\" } else { \"b\" }\n"),
        NONE
    );
    assert_eq!(codes("fn first(self: &User) &str = self.name\n"), NONE);
    assert_eq!(
        codes("fn f(xs: &List<i64>, p: fn(&i64) bool) Iter<&i64> = xs.iter().filter(p)\n"),
        ["E0706"]
    );
    assert_eq!(
        codes("fn evens(xs: &List<i64>) Iter<&i64> = xs.iter().filter(x => x % 2 == 0)\n"),
        NONE
    );
}

// ---- §7.6 E0705 ----

#[test]
fn returned_lambda_may_not_borrow_locals() {
    assert_eq!(
        codes(
            "fn bad2(xs: &List<i64>) Iter<&i64> {\n    let y = 5\n    xs.iter().map(z => &y)\n}\n"
        ),
        ["E0705"]
    );
    assert_eq!(
        codes(
            "fn bad(xs: &List<i64>, names: List<String>) Iter<&i64> {\n    let banned = &names\n    xs.iter().filter(x => banned.len() > 0)\n}\n"
        ),
        ["E0705"]
    );
    assert_eq!(
        codes(
            "fn multiples(xs: &List<i64>) Iter<&i64> {\n    let k = 2\n    xs.iter().filter(x => x % k == 0)\n}\n"
        ),
        NONE
    );
    assert_eq!(
        codes("fn makeAdder(n: i64) escaping fn(i64) i64 = x => x + n\n"),
        NONE
    );
}

#[test]
fn lambda_passed_to_escaping_param() {
    assert_eq!(
        codes(
            "fn keep(g: escaping fn() i64) {}\nfn f() {\n    let n = 1\n    let r = &n\n    keep(() => r.abs())\n}\n"
        ),
        ["E0705"]
    );
    assert_eq!(
        codes("fn keep(g: escaping fn() i64) {}\nfn f() {\n    let n = 1\n    keep(() => n)\n}\n"),
        NONE
    );
}

#[test]
fn local_lambda_may_borrow() {
    assert_eq!(
        body(
            "    let limit = 18\n    let users = users()\n    let adults = users.iter().filter(u => u.age >= limit)\n    print(adults.count())"
        ),
        NONE
    );
}

// ---- §7.2 E0712, `&mut` of a `let`, E0703 elements ----

#[test]
fn borrow_param_needs_explicit_borrow() {
    assert_eq!(body("    let u = mk()\n    show(u)"), ["E0712"]);
    assert_eq!(body("    let u = mk()\n    show(&u)"), NONE);
    assert_eq!(body("    var u = mk()\n    bump(u)"), ["E0712"]);
    assert_eq!(codes("fn g(u: &User) {\n    show(u)\n}\n"), NONE);
}

#[test]
fn borrow_param_fix_inserts_amp() {
    let src = format!("{PRELUDE}fn f() {{\n    var u = mk()\n    bump(u)\n}}\n");
    let r = check_source(&src);
    let d = &r.diagnostics[0];
    let fixed = mobius_diagnostics::apply_fix(&src, &d.fixes[0]);
    assert!(fixed.contains("bump(&mut u)"));
    assert!(check_source(&fixed).diagnostics.is_empty());
}

#[test]
fn mut_borrow_needs_var() {
    assert_eq!(body("    let u = mk()\n    bump(&mut u)"), ["E0301"]);
    assert_eq!(body("    var u = mk()\n    bump(&mut u)"), NONE);
}

#[test]
fn borrow_in_collection_element() {
    assert_eq!(body("    let xs: List<&User> = todo()"), ["E0703"]);
    assert_eq!(codes("fn g(m: Map<String, &str>) {}\n"), ["E0703"]);
    assert_eq!(body("    let xs = users()"), NONE);
}

#[test]
fn messages_name_the_borrow() {
    let src = format!(
        "{PRELUDE}fn f() {{\n    var v = ints()\n    let r = &v\n    v.push(1)\n    print(r.len())\n}}\n"
    );
    let r = check_source(&src);
    let d = &r.diagnostics[0];
    assert_eq!(
        d.message,
        "cannot assign to or mutate `v` while `v` is borrowed"
    );
    assert_eq!(d.labels.len(), 2);
}

#[test]
fn borrow_conflict_labels_earliest_reachable_use() {
    for (borrow, uses, code) in [
        ("&mut s", "b.clear()\n    b.clear()\n    a.clear()", "E0708"),
        (
            "&s",
            "print(b.len())\n    print(a.len())\n    print(b.len())",
            "E0709",
        ),
    ] {
        let src = format!(
            "fn f() {{\n    var s = \"a\".toString()\n    let a = {borrow}\n    let b = a\n    s.clear()\n    {uses}\n}}\n"
        );
        let conflict = src.find("s.clear()").unwrap();
        let first_use = src.find("b.").unwrap();
        for _ in 0..32 {
            let result = check_source(&src);
            let [diagnostic] = result.diagnostics.as_slice() else {
                panic!("expected one diagnostic, got {:?}", result.diagnostics);
            };
            assert_eq!(diagnostic.code, code);
            assert_eq!(diagnostic.span, conflict..conflict + 1);
            let witness = &diagnostic.labels[1];
            assert_eq!(witness.message, "borrow used later here");
            assert_eq!(witness.span, first_use..first_use + 1);
        }
    }
}

#[test]
fn borrow_conflict_omits_unproven_later_use() {
    for (setup, flow, code, origin, conflict) in [
        (
            "var s = \"a\".toString()\nlet a = &mut s\nlet b = a",
            "loop { b.clear()\ns.clear()\nbreak }\na.clear()",
            "E0708",
            "let a = &mut s",
            "s.clear()",
        ),
        (
            "var owner = mk()\nlet other = mk()\nvar holder = &owner\nlet alias = holder",
            "while flag { show(holder)\nowner.age = 1\nholder = &other }\nshow(alias)",
            "E0709",
            "var holder = &owner",
            "owner.age = 1",
        ),
        (
            "var owner = mk()\nlet other = mk()\nvar holder = &owner\nlet alias = holder",
            "if flag { owner.age = 1\nholder = &other }\nshow(holder)\nshow(alias)",
            "E0709",
            "var holder = &owner",
            "owner.age = 1",
        ),
        (
            "var owner = mk()\nlet other = mk()\nvar holder = &owner\nlet alias = holder",
            "owner.age = 1\nholder = &other\nshow(holder)\nshow(alias)",
            "E0709",
            "var holder = &owner",
            "owner.age = 1",
        ),
        (
            "var owner = mk()\nlet other = mk()\nvar holder = &owner",
            "owner.age = 1\nholder = &other\nshow(holder)",
            "E0709",
            "var holder = &owner",
            "owner.age = 1",
        ),
        (
            "var owner = mk()\nlet holder = &owner",
            "while flag { show(holder)\nowner.age = 1\nshow(holder) }",
            "E0709",
            "let holder = &owner",
            "owner.age = 1",
        ),
    ] {
        let src = format!("{PRELUDE}fn f(flag: bool) {{\n{setup}\n{flow}\n}}\n");
        let result = check_source(&src);
        let [diagnostic] = result.diagnostics.as_slice() else {
            panic!("expected one diagnostic, got {:?}", result.diagnostics);
        };
        assert_eq!(diagnostic.code, code);
        assert_eq!(diagnostic.span.start, src.find(conflict).unwrap());
        let [label] = diagnostic.labels.as_slice() else {
            panic!(
                "expected only the borrow origin, got {:?}",
                diagnostic.labels
            );
        };
        let start = src.find(origin).unwrap();
        assert_eq!(label.span, start..start + origin.len());
    }
}

// ---- reborrows through a holder ----

#[test]
fn mut_reborrow_of_field_borrows_the_holder() {
    assert_eq!(
        body(
            "    var u = mk()\n    let r = &mut u\n    let r2 = &mut r.age\n    bump(r)\n    print(r2)"
        ),
        ["E0708"]
    );
    assert_eq!(
        body(
            "    var u = mk()\n    let r = &mut u\n    let r2 = &mut r.age\n    print(r2)\n    bump(r)"
        ),
        NONE
    );
}

#[test]
fn shared_reborrow_through_mut_blocks_writes() {
    assert_eq!(
        body(
            "    var u = mk()\n    let r = &mut u\n    let r2 = &r.age\n    r.age = 3\n    print(r2)"
        ),
        ["E0709"]
    );
    assert_eq!(
        body(
            "    var u = mk()\n    let r = &mut u\n    let r2 = &r.age\n    print(r2)\n    r.age = 3"
        ),
        NONE
    );
}

#[test]
fn reborrow_passed_to_a_call() {
    let pick = "fn pick(u: &mut User) &mut User = u\n";
    assert_eq!(
        codes(&format!(
            "{pick}fn f() {{\n    var u = mk()\n    let r = &mut u\n    let r2 = pick(r)\n    bump(r)\n    bump(r2)\n}}\n"
        )),
        ["E0708"]
    );
    assert_eq!(
        codes(&format!(
            "{pick}fn f() {{\n    var u = mk()\n    let r = &mut u\n    let r2 = pick(r)\n    bump(r2)\n    bump(r)\n}}\n"
        )),
        NONE
    );
}

// ---- lambdas held in locals ----

#[test]
fn local_lambda_borrows_its_captures() {
    assert_eq!(
        body("    var u = mk()\n    let g = () => u.age\n    u.age = 2\n    use(g())"),
        ["E0709"]
    );
    assert_eq!(
        body("    var u = mk()\n    let g = () => u.age\n    use(g())\n    u.age = 2"),
        NONE
    );
    assert_eq!(
        body("    var n = 1\n    let g = () => { n += 1 }\n    use(n)\n    g()"),
        ["E0708"]
    );
}

// ---- borrows in list literals, payloads and consts ----

#[test]
fn list_literal_of_borrows() {
    assert_eq!(
        codes("fn g(x: &i64) []&i64 {\n    let a = 1\n    let xs = [&a]\n    xs\n}\n"),
        ["E0707"]
    );
    assert_eq!(
        body(
            "    var xs = [&1]\n    {\n        let a = 1\n        xs = [&a]\n    }\n    print(xs)"
        ),
        ["E0707"]
    );
    assert_eq!(
        body("    let a = 1\n    let xs = [&a]\n    print(xs)"),
        NONE
    );
}

#[test]
fn payload_of_a_borrow() {
    assert_eq!(
        body(
            "    let b = 2\n    var o = Some(&b)\n    {\n        let a = 1\n        o = Some(&a)\n    }\n    print(o)"
        ),
        ["E0707"]
    );
}

#[test]
fn const_may_not_hold_a_borrow() {
    assert_eq!(codes("const N: i64 = 1\nconst R: &i64 = &N\n"), ["E0703"]);
    assert_eq!(codes("const S: &str = \"x\"\n"), NONE);
}

#[test]
fn mutating_method_needs_var() {
    assert_eq!(body("    let xs = ints()\n    xs.push(1)"), ["E0301"]);
    assert_eq!(body("    var xs = ints()\n    xs.push(1)"), NONE);
    assert_eq!(
        body("    let u = mk()\n    u.rename(\"b\".toString())"),
        ["E0301"]
    );
    assert_eq!(body("    let u = mk()\n    u.greet()"), NONE);
}

#[test]
fn mutating_std_methods_borrow_not_move() {
    assert_eq!(body("    let ys = ints()\n    ys.sort()"), ["E0301"]);
    assert_eq!(
        body("    var ys = ints()\n    ys.sort()\n    ys.clear()\n    let n = ys.len()"),
        NONE
    );
    assert_eq!(
        body("    var ys = ints()\n    let r = &ys\n    ys.clear()\n    print(r.len())"),
        ["E0709"]
    );
}

#[test]
fn escaping_fn_elements_are_owned() {
    assert_eq!(codes("fn g(fs: List<escaping fn(i32) i32>) {}\n"), NONE);
}

#[test]
fn split_retains_both_input_loans_until_iterator_last_use() {
    for separator in ["&sep", "view"] {
        let setup = format!(
            "fn f(input: String, pattern: String) {{
 var s = input
 var sep = pattern
 let view = sep.asStr()
 let it = s.split({separator})
 let alias = it
"
        );
        for owner in ["s", "sep"] {
            assert_eq!(
                codes(&format!(
                    "{setup} for part in alias {{ {owner}.push(\"x\") }}
}}
"
                )),
                ["E0709"]
            );
            for adapter in ["filter(x => true)", "map(x => x)"] {
                let adapted = format!(
                    "{setup} let result = alias.{adapter}
 let saved = result
"
                );
                assert_eq!(
                    codes(&format!(
                        "{adapted} {owner}.push(\"x\")
 print(saved.count())
}}
"
                    )),
                    ["E0709"]
                );
                assert_eq!(
                    codes(&format!(
                        "{adapted} print(saved.count())
 {owner}.push(\"x\")
}}
"
                    )),
                    NONE
                );
            }
        }
    }
}

#[test]
fn split_items_retain_only_the_receiver_loan() {
    for (receiver, separator) in [("s", "&sep"), ("s", "&s"), ("shared", "shared")] {
        for adapter in ["", ".filter(x => true)"] {
            let setup = format!(
                "fn f(input: String, pattern: String) {{
 var s = input
 var sep = pattern
 var saved: &str = \"\"
 let shared = &s
 let it = {receiver}.split({separator}){adapter}
 let alias = it
 for part in alias {{ saved = part }}
 sep.push(\"x\")
"
            );
            assert_eq!(
                codes(&format!(
                    "{setup} s.push(\"x\")
 print(saved)
}}
"
                )),
                ["E0709"],
                "{setup}"
            );
            assert_eq!(
                codes(&format!(
                    "{setup} print(saved)
 s.push(\"x\")
}}
"
                )),
                NONE,
                "{setup}"
            );
        }
    }
}

#[test]
fn split_iterator_cannot_escape_a_local_separator() {
    assert_eq!(
        codes(
            "fn f(s: &str) Iter<&str> {
 let sep = \",\".toString()
 s.split(&sep)
}
"
        ),
        ["E0707"]
    );
    assert_eq!(
        codes(
            "fn f(s: &str, sep: &str) Iter<&str> = s.split(sep)
"
        ),
        ["E0706"]
    );
    assert_eq!(
        codes(
            "fn f(s: &str) Iter<&str> = s.split(\",\")
"
        ),
        NONE
    );
}

#[test]
fn composed_split_uses_the_outer_input_roles() {
    let setup = r#"fn view(it: Iter<&str>) &str = todo()
fn f(input: String, pattern: String, other: String) {
 var s = input
 var sep = pattern
 var saved: &str = ""
"#;
    for (split, expected) in [
        (r#"view(s.split(&sep)).split(",")"#, &["E0709"][..]),
        ("other.split(view(s.split(&sep)))", &NONE),
    ] {
        let source = format!(
            "{setup} let it = {split}\n for part in it {{ saved = part }}\n sep.push(\"x\")\n print(saved)\n}}\n"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }

    let escape = r#"fn view(it: Iter<&str>) &str = todo()
fn f(s: &str) Iter<&str> {
 let sep = ",".toString()
 s.split(view(s.split(&sep)))
}
"#;
    assert_eq!(codes(escape), ["E0707"]);
    let aliased_escape = escape.replace(
        " s.split(view(s.split(&sep)))",
        " let iterator = s.split(view(s.split(&sep)))\n let alias = iterator\n alias",
    );
    assert_eq!(codes(&aliased_escape), ["E0707"]);
}

#[test]
fn split_filter_capture_does_not_follow_the_saved_item() {
    let setup = r#"fn f(s: String, input: String) {
 var marker = input
 let capture = marker.asStr()
 let predicate = (part: &str) => part.len() == capture.len()
 let it = s.split(",").filter(predicate)
 let alias = it
 var saved: &str = ""
"#;
    let iteration = " for part in alias { saved = part }\n";
    assert_eq!(
        codes(&format!(
            "{setup} marker.push(\"x\")\n{iteration} print(saved)\n}}"
        )),
        ["E0709"]
    );
    assert_eq!(
        codes(&format!(
            "{setup}{iteration} marker.push(\"x\")\n print(saved)\n}}"
        )),
        NONE
    );
}

#[test]
fn grouped_inline_split_retains_loans_with_an_unrelated_user_method() {
    let user_method = r#"struct Splitter { value: String }
impl Splitter {
    fn split(self: &Splitter, sep: &String) i64 = 0
}
"#;
    let setup = format!(
        "{user_method}{}",
        r#"fn f(input: String, pattern: String) {
    var s = input
    var sep = pattern
    let it = ((&s)).split(&sep)
"#
    );
    for owner in ["s", "sep"] {
        assert_eq!(
            codes(&format!(
                "{setup} {owner}.push(\"x\")\n print(it.count())\n}}\n"
            )),
            ["E0709"],
            "{owner} before last use"
        );
        assert_eq!(
            codes(&format!(
                "{setup} print(it.count())\n {owner}.push(\"x\")\n}}\n"
            )),
            NONE,
            "{owner} after last use"
        );
    }

    let user_call = format!(
        "{user_method}{}",
        r#"fn f(input: String, pattern: String) {
    var splitter = Splitter { value: input }
    var sep = pattern
    let result = splitter.split(&sep)
    sep.push("x")
    splitter.value.push("x")
    print(result)
}
"#
    );
    assert_eq!(codes(&user_call), NONE);
}

#[test]
fn var_list_parameter_inference_preserves_call_source_loans() {
    let keep = r#"fn keep(var xs: &List<i64>) &List<i64> {
    let filtered = xs.filter(x => x > 0)
    xs
}
"#;
    let setup = format!(
        "{keep}fn f(var r: &List<i64>) {{\n var old = [1]\n var new = [2]\n r = &old\n let saved = r\n r = &new\n let current = keep(r)\n"
    );
    for owner in ["old", "new"] {
        assert_eq!(
            codes(&format!(
                "{setup} {owner}.push(3)\n print(saved)\n print(current)\n}}"
            )),
            ["E0709"],
            "{owner}"
        );
    }
    assert_eq!(
        codes(&format!(
            "{setup} print(saved)\n old.push(3)\n print(current)\n new.push(3)\n}}"
        )),
        NONE
    );
    assert_eq!(
        codes(&format!(
            "{keep}fn escape(xs: &List<i64>) &List<i64> {{\n let local = [1]\n keep(&local)\n}}"
        )),
        ["E0707"]
    );
}

#[test]
fn reference_holder_scope_preserves_standard_extraction_provenance() {
    let prelude = "fn showS(s: &String) {}
        fn idr(x: &User) &User = x
        struct Wrapper { u: User }";
    for init in [
        "a.iter().next()!",
        "a.first().or(Some(u))!",
        "Some(u).filter(x => true)!",
        "o.unwrapOr(u)",
        "a.find(x => true)!",
        "a.last().map(x => x)!",
        "Some(u).map(x => x)!",
        "a.iter().filter(x => true).skip(1).rev().take(2).next()!",
        "a.iter().filter(x => true).find(x => true)!",
        "a.iter().map(x => { x }).skip(1).next()!",
        "a.first().map(x => { x })!",
        "Some(w).map(x => (&x.u))!",
        "Some(u).map(x => v)!",
        "Some(u).map(x => idr(x))!",
    ] {
        let source = format!(
            "{prelude}
            fn f(a: &List<User>, u: &User, o: Option<&User>, w: &Wrapper, v: &User) {{
                let r = {{ let t = {init}
                    (&t.name) }}
                showS(r)
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn reference_holder_scope_checks_reassigned_tuple_elements() {
    for annotation in ["", ": (&User, User)"] {
        for (initial, assignment, binding, invalid) in [
            ("(o, mk())", "", "a", false),
            ("(o, mk())", "p = (other, mk())", "a", false),
            ("(o, mk())", "if flag { p = (other, mk()) }", "a", false),
            ("(o, mk())", "p.0 = other", "a", false),
            ("(o, mk())", "if flag { p.0 = other }", "a", false),
            (
                "(o, mk())",
                "let write = () => { p.0 = other }\n write()",
                "a",
                false,
            ),
            (
                "(o, mk())",
                "let write = () => { p = (other, mk()) }\n write()",
                "a",
                false,
            ),
            ("(o, mk())", "p = (mk(), mk())", "a", true),
            ("(o, mk())", "if flag { p = (mk(), mk()) }", "a", true),
            ("(o, mk())", "p.0 = mk()", "a", true),
            ("(o, mk())", "if flag { p.0 = mk() }", "a", true),
            (
                "(o, mk())",
                "let write = () => { p.0 = mk() }\n write()",
                "a",
                true,
            ),
            (
                "(o, mk())",
                "let write = () => { p = (mk(), mk()) }\n write()",
                "a",
                true,
            ),
            ("(mk(), mk())", "p = (o, mk())", "a", true),
            ("(mk(), mk())", "if flag { p = (o, mk()) }", "a", true),
            ("(o, mk())", "", "b", true),
            ("(o, mk())", "p = (other, mk())", "b", true),
        ] {
            let source = format!(
                "fn showS(s: &String) {{}}
                 fn f(o: &User, other: &User, flag: bool) {{
                    var p{annotation} = {initial}
                    {assignment}
                    let r = {{ let (a, b) = p
                        (&{binding}.name) }}
                    showS(r)
                 }}"
            );
            let found = codes(&source);
            if invalid && assignment.contains("=>") {
                assert!(found.contains(&"E0401"), "{source}: {found:?}");
            } else if invalid {
                assert!(
                    found.contains(&"E0401") || found.contains(&"E0707"),
                    "{source}: {found:?}"
                );
            } else {
                assert_eq!(found, NONE, "{source}");
            }
        }
    }
}

#[test]
fn reference_holder_scope_retains_local_standard_extraction_loans() {
    for (setup, init, owner) in [
        ("let a = &xs", "a.iter().next()!", "xs"),
        ("let a = &xs", "a.iter().chain(a.iter()).next()!", "xs"),
        ("let a = &xs", "a.iter().stepBy(2).next()!", "xs"),
        ("let a = &xs", "a.iter().peekable().next()!", "xs"),
        ("let a = &xs", "a.iter().nth(0)!", "xs"),
        (
            "let a = &xs",
            "a.iter().takeWhile(x => true).skipWhile(x => false).nth(0)!",
            "xs",
        ),
        (
            "let a = &xs",
            "a.iter().filterMap(x => Some(x)).next()!",
            "xs",
        ),
        ("let a = &xs", "a.iter().flatMap(x => [x]).next()!", "xs"),
        ("let a = &xs", "a.iter().map(x => idr(x)).next()!", "xs"),
        (
            "let a = &xs",
            "a.iter().filter(x => true).skip(1).rev().take(2).next()!",
            "xs",
        ),
        (
            "let a = &xs",
            "a.iter().filter(x => true).find(x => true)!",
            "xs",
        ),
        ("let a = &xs", "a.first().map(x => { x })!", "xs"),
        ("let a = &xs", "a.first().map(x => idr(x))!", "xs"),
        (
            "let a = &xs\n let v = &user",
            "a.first().map(x => v)!",
            "user",
        ),
        (
            "let a = &xs
 let u = &user",
            "a.first().or(Some(u))!",
            "user",
        ),
        ("let u = &user", "Some(u).filter(x => true)!", "user"),
        (
            "let u = &user
 let o: Option<&User> = None",
            "o.unwrapOr(u)",
            "user",
        ),
        ("let a = &xs", "a.find(x => true)!", "xs"),
        ("let a = &xs", "a.last().map(x => x)!", "xs"),
        ("let u = &user", "Some(u).map(x => x)!", "user"),
    ] {
        let prelude = "fn showS(s: &String) {}\n fn idr(x: &User) &User = x";
        let locals = "var xs = users()
 var user = mk()";
        let reborrow = format!(
            "let t = {init}
 (&t.name)"
        );
        let change = if owner == "xs" {
            "xs = users()"
        } else {
            "user = mk()"
        };
        for (tail, expected) in [
            (
                format!(
                    "{change}
 showS(r)"
                ),
                &["E0709"][..],
            ),
            (
                format!(
                    "showS(r)
 {change}"
                ),
                &NONE[..],
            ),
        ] {
            let source = format!(
                "{prelude}
 fn f() {{
                    {locals}
                    {setup}
                    let r = {{ {reborrow} }}
                    {tail}
                }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
        let source = format!(
            "{prelude}
 fn f() {{
                let r = {{ {locals}
                    {setup}
                    {reborrow} }}
                showS(r)
            }}"
        );
        let expected = if init.contains(".or(") {
            &["E0707", "E0707"][..]
        } else {
            &["E0707"][..]
        };
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn reference_holder_scope_still_rejects_owned_extraction_results() {
    for init in [
        "a.last().map(x => mk())!",
        "a.first().map(x => { let x = mk()\n x })!",
        "a.iter().map(x => mk()).filter(x => true).next()!",
        "a.iter().cloned().find(x => true)!",
        "a.iter().cloned().chain(a.iter().cloned()).next()!",
        "a.iter().cloned().stepBy(2).next()!",
        "a.iter().cloned().peekable().next()!",
        "a.iter().cloned().nth(0)!",
        "Some(u).map(x => mk())!",
        "Some(mk()).map(x => x)!",
        "Some(mk()).filter(x => true)!",
        "Some(mk()).or(Some(mk()))!",
        "Some(mk()).unwrapOr(mk())",
        "users().find(x => true)!",
    ] {
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f(a: &List<User>, u: &User) {{
                let r = {{ let t = {init}
                    (&t.name) }}
                showS(r)
             }}"
        );
        assert_eq!(codes(&source), ["E0707"], "{source}");
    }
}

#[test]
fn reference_holder_scope_tracks_callback_field_referents() {
    for (payload, expected) in [("(&wrapper)", &NONE[..]), ("wrapper", &["E0707"][..])] {
        let source = format!(
            "struct Wrapper {{ u: User }}
             fn showS(s: &String) {{}}
             fn f(wrapper: Wrapper) {{
                let r = {{ let t = Some({payload}).map(x => (&x.u))!
                    (&t.name) }}
                showS(r)
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    for (tail, expected) in [
        ("wrapper = wrap()\n showS(r)", &["E0709"][..]),
        ("showS(r)\n wrapper = wrap()", &NONE[..]),
    ] {
        let source = format!(
            "struct Wrapper {{ u: User }}
             fn wrap() Wrapper = todo()
             fn showS(s: &String) {{}}
             fn f() {{
                var wrapper = wrap()
                let r = {{ let t = Some(&wrapper).map(x => (&x.u))!
                    (&t.name) }}
                {tail}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn reference_holder_scope_keeps_loans_written_to_tuple_fields() {
    for (tail, expected) in [
        ("owner = mk()\n showS(r)", &["E0709"][..]),
        ("showS(r)\n owner = mk()", &NONE[..]),
    ] {
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f(o: &User) {{
                var owner = mk()
                var p = (o, mk())
                p.0 = &owner
                let r = {{ let (a, b) = p
                    (&a.name) }}
                {tail}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn reference_holder_scope_requires_standard_receiver_for_extraction() {
    assert_eq!(
        codes(
            "fn showS(s: &String) {}
             struct Iter<T> { value: T }
             impl Iter {
                 fn next(self: &Iter<&User>) Option<User> = Some(mk())
             }
             fn f(it: &Iter<&User>) {
                 let r = { let t = it.next()!
                     (&t.name) }
                 showS(r)
             }"
        ),
        // The declared `Iter` is a generic struct, so `Iter<&User>` is E0703.
        ["E0703", "E0703", "E0707"]
    );
    assert_eq!(
        codes(
            "struct Other { value: i64 }
             impl Other {
                 fn next(self: &Other) i64 = self.value
                 fn map(self: &Other) i64 = self.value
             }
             fn showS(s: &String) {}
             fn f(a: &List<User>) {
                 let r = { let t = a.iter().next().map(x => x)!
                     (&t.name) }
                 showS(r)
             }"
        ),
        NONE
    );
}

#[test]
fn chained_reference_items_keep_both_source_loans() {
    for (owner, other) in [("left", "right"), ("right", "left")] {
        for (tail, expected) in [
            (format!("{owner} = users()\n showS(r)"), &["E0709"][..]),
            (format!("showS(r)\n {owner} = users()"), &NONE[..]),
        ] {
            let source = format!(
                "fn showS(s: &String) {{}}
                 fn f() {{
                     var {owner} = users()
                     var {other} = users()
                     let r = {{ let t = left.iter().chain(right.iter()).next()!
                         (&t.name) }}
                     {tail}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn captured_tuple_writes_preserve_storage_and_loans() {
    for (assignment, invalid) in [
        (
            "let write = () => { p = (if true { mk() } else { mk() }, mk()) }\n write()",
            true,
        ),
        ("let write = () => { p.0 = id(mk()) }\n write()", true),
        ("p.0 = id(other)", false),
        ("let write = () => { p.0 = id(other) }\n write()", false),
        (
            "let write = () => { p = (if flag { o } else { other }, mk()) }\n write()",
            false,
        ),
    ] {
        let source = format!(
            "fn id<T>(x: T) T = x
             fn showS(s: &String) {{}}
             fn f(o: &User, other: &User, flag: bool) {{
                 var p = (o, mk())
                 {assignment}
                 let r = {{ let (a, b) = p
                     (&a.name) }}
                 showS(r)
             }}"
        );
        let found = codes(&source);
        if invalid {
            assert!(
                found.contains(&"E0401") || found.contains(&"E0707"),
                "{source}: {found:?}"
            );
        } else {
            assert_eq!(found, NONE, "{source}");
        }
    }

    for (owner, inner, tail, expected) in [
        ("", "var owner = mk()", "showS(r)", &["E0707"][..]),
        (
            "var owner = mk()",
            "",
            "owner = mk()\n showS(r)",
            &["E0709"][..],
        ),
        ("var owner = mk()", "", "showS(r)\n owner = mk()", &NONE[..]),
    ] {
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f(o: &User) {{
                 {owner}
                 var p = (o, mk())
                 let r = {{
                     {inner}
                     let write = () => {{ p.0 = &owner }}
                     write()
                     let (a, b) = p
                     (&a.name)
                 }}
                 {tail}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    for (call, expected) in [("write()", &["E0707"][..]), ("", &NONE[..])] {
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f(o: &User, flag: bool) {{
                 var p = (o, mk())
                 {{
                     let write = () => {{
                         let owner = mk()
                         if flag {{ p.0 = &owner }}
                     }}
                     {call}
                 }}
                 let r = {{ let (a, b) = p
                     (&a.name) }}
                 showS(r)
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn iterator_adapters_preserve_item_shape_and_ignore_shadowed_methods() {
    for (init, pattern) in [
        ("a.iter().enumerate().next()!", "(_, t)"),
        ("a.iter().zip(a.iter()).next()!", "(t, _)"),
    ] {
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f(a: &List<User>) {{
                 let r = {{ let {pattern} = {init}
                     (&t.name) }}
                 showS(r)
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
    for (method, args, params) in [
        ("chain", "it", ", other: &Iter<&User>"),
        ("peekable", "", ""),
        ("stepBy", "2", ", step: i64"),
        ("nth", "0", ", index: i64"),
    ] {
        let source = format!(
            "struct Iter<T> {{ value: T }}
             impl Iter {{
                 fn {method}(self: &Iter<&User>{params}) Option<User> = Some(mk())
             }}
             fn showS(s: &String) {{}}
             fn f(it: &Iter<&User>) {{
                 let r = {{ let t = it.{method}({args})!
                     (&t.name) }}
                 showS(r)
             }}"
        );
        // The declared `Iter` is a generic struct: each `Iter<&User>` is E0703.
        let mut expected = vec!["E0703"; source.matches("Iter<&User>").count()];
        expected.push("E0707");
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn iterator_map_item_loans_follow_the_callback_result() {
    for (owner, expected) in [("xs", &NONE[..]), ("user", &["E0709"][..])] {
        let source = format!(
            "fn showS(s: &String) {{}}
             fn f() {{
                 var xs = users()
                 var user = mk()
                 let v = &user
                 let r = {{ let t = xs.iter().map(x => v).peekable().next()!
                     (&t.name) }}
                 {owner} = {}
                 showS(r)
             }}",
            if owner == "xs" { "users()" } else { "mk()" }
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn shared_iterator_items_copy_across_pattern_forms() {
    let reads = "show(x)
                 show(x)
                 var alias = x
                 alias.greet()
                 alias.greet()
                 for n in [1, 2] { show(alias) }
                 show(x)";
    for branch in [
        format!("while let Some(x) = it.next() {{ {reads} }}"),
        format!("if let Some(x) = it.next() {{ {reads} }}"),
        format!("match it.next() {{ Some(x) => {{ {reads} }}, None => {{}} }}"),
        format!("for x in it {{ {reads} }}"),
    ] {
        assert_eq!(
            body(&format!(
                "let xs = users()
let it = xs.iter()
{branch}"
            )),
            NONE,
            "{branch}"
        );
    }
    for iter in ["xs.intoIter()", "xs.iterMut()"] {
        let source = format!(
            "var xs = users()
            let it = {iter}
            while let Some(x) = it.next() {{
                let alias = x
                x.greet()
                alias.greet()
            }}"
        );
        assert_eq!(body(&source), ["E0701"], "{source}");
    }
    assert_eq!(
        body(
            "var xs = users()
        let it = xs.iterMut()
        while let Some(x) = it.next() { bump(x) }"
        ),
        NONE
    );
    assert_eq!(
        body(
            "let xs = users()
        let it = xs.iter()
        while let Some(x) = it.next() { bump(x) }"
        ),
        ["E0301"]
    );
}

#[test]
fn resolved_iterator_cursors_advance_through_locals_and_tuples() {
    for (params, init) in [
        ("s: String", "s.lines()"),
        ("s: String", "s.splitWhitespace()"),
        ("s: String", "s.bytes()"),
        ("xs: List<i64>", "xs.windows(2)"),
        ("xs: List<i64>", "xs.chunks(2)"),
        ("xs: &List<i64>", "xs.windows(2).peekable()"),
    ] {
        let source = format!(
            "fn f({params}) {{
            let it = {init}
            while let Some(x) = it.next() {{}}
            while let Some(x) = it.next() {{}}
        }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
    assert_eq!(
        codes(
            "fn byte(x: u8) {}
        fn f(var s: String) {
            let it = s.bytes()
            if let Some(x) = it.next() {
                s = \"new\".toString()
                byte(x)
                byte(x)
            }
        }"
        ),
        NONE
    );
    for (tail, expected) in [
        (
            "show(saved)
xs.push(mk())",
            &NONE[..],
        ),
        (
            "xs.push(mk())
show(saved)",
            &["E0709"][..],
        ),
    ] {
        let source = format!(
            "var xs = users()
            let t = (xs.iter(), 0)
            let other = mk()
            var saved = &other
            while let Some(x) = t.0.next() {{ show(x)
saved = x }}
            {tail}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn while_let_backedge_preserves_reassigned_iterator_item_loans() {
    for (tail, expected) in [
        (
            "ys.push(mk())
show(saved)",
            &["E0709"][..],
        ),
        (
            "show(saved)
ys.push(mk())",
            &NONE[..],
        ),
    ] {
        let source = format!(
            "fn f(rebind: bool) {{
            let xs = users()
            var ys = users()
            let other = mk()
            var saved = &other
            var it = xs.iter()
            while let Some(x) = it.next() {{
                saved = x
                if rebind {{ it = ys.iter() }}
            }}
            {tail}
        }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn borrowed_option_payload_resolves_projected_enum_methods() {
    for (action, expected) in [
        (
            "let present: bool = item.o.isSome()
item.c.isRed()",
            &NONE[..],
        ),
        ("let copy: Option<String> = item.o.clone()", &NONE[..]),
        ("let name = item.o.unwrap()", &["E0702"][..]),
        ("item.c.consume()", &["E0702"][..]),
        ("item.c.reset()", &["E0301"][..]),
    ] {
        for branch in [
            format!(
                "while let Some(item) = opt {{ {action}
break }}"
            ),
            format!("if let Some(item) = opt {{ {action} }}"),
            format!("match opt {{ Some(item) => {{ {action} }}, None => {{}} }}"),
        ] {
            let source = format!(
                "enum Color {{ Red, Blue(value: String) }}
                impl Color {{
                    fn isRed(self: &Self) bool = true
                    fn consume(self) {{}}
                    fn reset(self: &mut Self) {{}}
                }}
                struct Item {{ o: Option<String>, c: Color }}
                fn f(opt: Option<&Item>) {{ {branch} }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn iterator_item_projected_receivers() {
    for action in [
        "let n: i64 = x.name.len()
         let name: String = x.name.clone()
         let tags = x.tags.iter()
         tags.count()
         let o: Option<String> = x.note.clone()",
        "let name = x.name",
    ] {
        let expected = if action.starts_with("let n:") {
            &NONE[..]
        } else {
            &["E0702"][..]
        };
        for (params, setup, branch) in [
            (
                "",
                "let xs = entries()\nlet it = xs.iter()",
                format!("let x = it.next()!\n{action}"),
            ),
            (
                "",
                "let xs = entries()\nlet it = xs.iter()",
                format!("let x = it.next().unwrap()\n{action}"),
            ),
            (
                "",
                "let xs = entries()\nlet it = xs.iter()",
                format!("while let Some(x) = it.next() {{ {action} }}"),
            ),
            (
                "",
                "let xs = entries()\nlet it = xs.iter()",
                format!("if let Some(x) = it.next() {{ {action} }}"),
            ),
            (
                "",
                "let xs = entries()\nlet it = xs.iter()",
                format!("match it.next() {{ Some(x) => {{ {action} }}, None => {{}} }}"),
            ),
            (
                "it: Iter<&Entry>",
                "",
                format!("for x in it {{ {action} }}"),
            ),
        ] {
            let source = format!(
                "struct Entry {{ name: String, tags: List<String>, note: Option<String> }}
                 fn entries() List<Entry> = todo()
                 fn f({params}) {{
                     {setup}
                     {branch}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn iterator_item_reference_calls_reborrow() {
    for (iter, actions, expected) in [
        (
            "iterMut",
            "x.greet()\nx.greet()\nx.rename(\"n\".toString())\nx.rename(\"m\".toString())\nbump(x)\nbump(x)",
            &NONE[..],
        ),
        ("iter", "x.rename(\"n\".toString())", &["E0301"][..]),
        (
            "iterMut",
            "let alias = x\nx.greet()\nalias.greet()",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "var xs = users()
             let it = xs.{iter}()
             while let Some(x) = it.next() {{ {actions} }}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn written_iterator_primitive_shadowing_preserves_moves() {
    for (decl, generic, expected) in [
        ("", "", &NONE[..]),
        ("struct u8 { name: String }", "", &["E0701"][..]),
        ("", "<u8>", &["E0701"][..]),
    ] {
        let source = format!(
            "{decl}
             fn f{generic}(it: Iter<u8>) {{
                 for x in it {{
                     let a = x
                     let b = x
                 }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn while_let_backedge_propagates_iterator_loans_across_bindings() {
    for transfer in [
        "a = b\nb = ys.iter()",
        "match rebind { true => { a = b\nb = ys.iter() }, false => {} }",
    ] {
        for (tail, expected) in [
            ("ys.push(mk())\nshow(saved)", &["E0709"][..]),
            ("show(saved)\nys.push(mk())", &NONE[..]),
        ] {
            let source = format!(
                "fn f(rebind: bool) {{
                    let xs = users()
                    var ys = users()
                    let other = mk()
                    var saved = &other
                    var a = xs.iter()
                    var b = xs.iter()
                    while let Some(x) = a.next() {{
                        saved = x
                        {transfer}
                    }}
                    {tail}
                }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn loop_match_backedge_propagates_conditionally_reassigned_iterator_loans() {
    for (tail, expected) in [
        ("ys.push(mk())\nshow(saved)", &["E0709"][..]),
        ("show(saved)\nys.push(mk())", &NONE[..]),
    ] {
        let source = format!(
            "fn f(rebind: bool) {{
                let xs = users()
                var ys = users()
                let other = mk()
                var saved = &other
                var a = xs.iter()
                var b = xs.iter()
                loop {{
                    match a.next() {{
                        Some(x) => {{
                            saved = x
                            if rebind {{ a = b
                                b = ys.iter() }}
                        }},
                        None => break,
                    }}
                }}
                {tail}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn iterator_adapter_tuple_receivers() {
    for (action, expected) in [
        (
            "let n: i64 = x.name.len()
let a = i
let b = i",
            &NONE[..],
        ),
        ("let name = x.name", &["E0702"][..]),
    ] {
        for branch in [
            format!("while let Some((i, x)) = it.next() {{ {action} }}"),
            format!("if let Some((i, x)) = it.next() {{ {action} }}"),
            format!("match it.next() {{ Some((i, x)) => {{ {action} }}, None => {{}} }}"),
            format!("for (i, x) in it {{ {action} }}"),
            format!(
                "let (i, x) = it.next()!
{action}"
            ),
            format!(
                "let (i, x) = it.next().unwrap()
{action}"
            ),
        ] {
            let source = format!(
                "let xs = users()
                 let it = xs.iter().enumerate()
                 {branch}"
            );
            assert_eq!(body(&source), expected, "{source}");
        }
    }
}

#[test]
fn iterator_adapters_preserve_reference_receivers() {
    for adapter in [
        "filter(u => true)",
        "peekable()",
        "chain(ys.iter())",
        "skip(1)",
        "take(2)",
        "rev()",
        "stepBy(2)",
        "takeWhile(u => true)",
        "skipWhile(u => false)",
        "inspect(u => {})",
    ] {
        for (action, expected) in [
            (
                "let n: i64 = x.name.len()
show(x)
show(x)",
                &NONE[..],
            ),
            ("let name = x.name", &["E0702"][..]),
            ("x.rename(\"n\".toString())", &["E0301"][..]),
        ] {
            let source = format!(
                "let xs = users()
                 let ys = users()
                 let it = xs.iter().{adapter}
                 let pending = it.next()
                 if let Some(x) = pending {{ {action} }}"
            );
            assert_eq!(body(&source), expected, "{source}");
        }
    }
}

#[test]
fn nested_zip_slots_keep_their_declarations_and_access() {
    for (actions, expected) in [
        (
            "let n: i64 = x.name.len()
             let flag: bool = y.flag
             show(x)
             show(x)
             bump(x)
             bump(x)
             x.rename(\"n\".toString())",
            &NONE[..],
        ),
        (
            "let alias = x
x.greet()
alias.greet()",
            &["E0701"][..],
        ),
        ("let name = x.name", &["E0702"][..]),
    ] {
        let source = format!(
            "struct Other {{ flag: bool }}
             fn others() List<Other> = todo()
             fn f() {{
                 var xs = users()
                 let ys = others()
                 let it = xs.iterMut().take(2).enumerate().zip(ys.iter()).peekable()
                 while let Some(((_, x), y)) = it.next() {{ {actions} }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn adapted_items_keep_source_loans_through_last_use() {
    for (iter, pat, live) in [
        (
            "xs.iter().chain(ys.iter()).enumerate()",
            "(_, x)",
            "show(x)",
        ),
        (
            "xs.iter().zip(ys.iter())",
            "(x, y)",
            "show(x)
show(y)",
        ),
    ] {
        for owner in ["xs", "ys"] {
            for (tail, expected) in [
                (
                    format!(
                        "{live}
{owner}.push(mk())"
                    ),
                    &NONE[..],
                ),
                (
                    format!(
                        "{owner}.push(mk())
{live}"
                    ),
                    &["E0709"][..],
                ),
            ] {
                let source = format!(
                    "var xs = users()
                     var ys = users()
                     let it = {iter}.peekable()
                     let {pat} = it.next().unwrap()
                     {tail}"
                );
                assert_eq!(body(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn iterator_owned_slots_follow_copy_and_move_rules() {
    for (decl, item, tail, expected) in [
        (
            "distinct UserId = u64",
            "UserId",
            "let a = x
let b = x",
            &NONE[..],
        ),
        (
            "",
            "u8",
            "let a = x
let b = x",
            &NONE[..],
        ),
        (
            "",
            "User",
            "let a = x
let b = x",
            &["E0701"][..],
        ),
        (
            "struct u8 { v: String }",
            "u8",
            "let a = x
let b = x",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "{decl}
             fn f(it: Iter<{item}>) {{
                 while let Some((i, x)) = it.skip(1).enumerate().next() {{
                     let a = i
                     let b = i
                     {tail}
                     break
                 }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    for (adapter, action, expected) in [
        ("cloned()", "let name: String = x.name", &NONE[..]),
        (
            "cloned()",
            "let a = x
let b = x",
            &["E0701"][..],
        ),
        ("map(x => mk())", "let name = x.name", &NONE[..]),
        (
            "map(x => mk())",
            "let a = x
let b = x",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "var xs = users()
             let it = xs.iter().{adapter}.enumerate()
             let (_, x) = it.next()!
             xs.push(mk())
             {action}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn zip_item_loans_survive_incomplete_item_types() {
    for (rhs, prefix, adapter, conflict, code) in [
        ("ys.iter().map(n => n)", "", "", "ys.push(2)", "E0709"),
        (
            "ys.iter().map(n => n)",
            "",
            ".take(1)",
            "ys.push(2)",
            "E0709",
        ),
        (
            "rhs",
            "var rhs = ints().intoIter()\nrhs = ys.iter().map(n => n)",
            "",
            "ys.push(2)",
            "E0709",
        ),
        (
            "rhs",
            "var rhs = ys.iter().copied()\nif flag { rhs = ys.iter().map(n => n) }",
            ".take(1)",
            "ys.push(2)",
            "E0709",
        ),
        ("ys.iterMut().map(n => n)", "", "", "use(ys.len())", "E0708"),
        ("ys.iter().copied()", "", "", "ys.push(2)", ""),
        ("ys.iter().copied()", "", "", "xs.push(mk())", ""),
        ("ys.iter().map(n => 1)", "", "", "xs.push(mk())", ""),
    ] {
        for conflict_first in [true, false] {
            let last_use = "let sum = n + 1";
            let tail = if conflict_first {
                format!("{conflict}\n{last_use}")
            } else {
                format!("{last_use}\n{conflict}")
            };
            let source = format!(
                "fn f(flag: bool) {{
                     var xs = users()
                     var ys = ints()
                     {prefix}
                     let (u, n) = xs.iter().zip({rhs}){adapter}.next()!
                     {tail}
                 }}"
            );
            let expected = if conflict_first && !code.is_empty() {
                vec![code]
            } else {
                vec![]
            };
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn borrowed_parameters_cannot_supply_owned_non_copy_values() {
    for (parameter, expected, diagnostic) in [
        ("&User", "User", &["E0702"][..]),
        ("&mut User", "User", &["E0702"][..]),
        ("&User", "&User", &NONE[..]),
        ("&mut User", "&mut User", &NONE[..]),
        ("User", "User", &NONE[..]),
        ("i64", "i64", &NONE[..]),
    ] {
        for expr in ["x", "(x)", "alias"] {
            let setup = if expr == "alias" {
                "let alias = x\n"
            } else {
                ""
            };
            for (ret, action) in [
                ("", format!("accept({expr})")),
                ("", format!("accept(value: {expr})")),
                ("", format!("let item: {expected} = {expr}")),
                ("", format!("var item: {expected} = {expr}")),
                (expected, format!("return {expr}")),
                (expected, expr.to_owned()),
            ] {
                let source = format!(
                    "fn accept(value: {expected}) {{}}\n fn f(x: {parameter}) {ret} {{ {setup}{action} }}"
                );
                assert_eq!(codes(&source), diagnostic, "{source}");
            }
        }
    }
}

#[test]
fn exclusive_scalar_borrows_do_not_satisfy_slice_destinations() {
    for scalar in ["i64", "bool", "f64", "char", "Uid"] {
        for (result, body) in [
            ("", "accept(x)".into()),
            ("", format!("let y: []{scalar} = x")),
            ("return", "return x".into()),
            ("return", "x".into()),
        ] {
            let result = if result.is_empty() {
                String::new()
            } else {
                format!("[]{scalar}")
            };
            let source = format!(
                "distinct Uid = i64
                 fn accept(x: []{scalar}) {{}}
                 fn f(x: &mut {scalar}) {result} {{ {body} }}"
            );
            assert_eq!(codes(&source), ["E0401"], "{source}");
        }
    }
}

#[test]
fn borrowed_option_with_slice_item_still_reports_owned_use() {
    let source = "fn accept(x: Option<[]i64>) {}
                  fn f(xs: Iter<&Option<[]i64>>) {
                      for x in xs { accept(x) }
                  }";
    assert_eq!(codes(source), ["E0702"]);
}

#[test]
fn borrowed_fixed_arrays_keep_existing_diagnostics() {
    for element in ["i64", "f32"] {
        let ty = format!("[2]{element}");
        for (result, body) in [
            ("", "accept(x)".into()),
            ("", format!("let y: {ty} = x")),
            (ty.as_str(), "x".into()),
        ] {
            let source = format!("fn accept(x: {ty}) {{}}\nfn f(x: &{ty}) {result} {{ {body} }}");
            assert_eq!(codes(&source), NONE, "{source}");
        }
    }

    for (source, expected) in [
        (
            "fn f(xs: &List<[2]String>) [2]String = xs.first()!",
            &["E0702"][..],
        ),
        (
            "fn has<T>(x: [3]T, y: T) bool = true
             fn f(x: &[3]i64, n: i64) bool = has(x, n)",
            &NONE[..],
        ),
        (
            "fn accept(x: Option<[2]i64>) {}
             fn f(xs: &List<Option<[2]i64>>) { for x in xs.iter() { accept(x) } }",
            &["E0702"][..],
        ),
        (
            "fn f32() {}
             fn accept(x: [2]f32) {}
             fn f(x: &[2]f32) { accept(x) }",
            &NONE[..],
        ),
        (
            "fn accept(x: [2]&mut User) {}
             fn f(t: &([2]&mut User, i64)) {
                 accept(t.0)
                 accept(t.0)
             }",
            &["E0702", "E0702"][..],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn unresolved_array_elements_do_not_suppress_borrowed_item_moves() {
    for (element, declaration) in [
        ("Names", "type Names = [2]String"),
        ("Pair", "type Pair = (User, i64)"),
        ("Values", "type Values = List<String>"),
        ("Choice", "type Choice = Option<(User, i64)>"),
        ("Mapping", "type Mapping = Map<i64, String>"),
        ("Labels", "type Labels = Set<String>"),
        ("Set<String>", ""),
        ("Option<(User, i64)>", ""),
        ("Option<Set<String>>", ""),
        ("Arena<User>", ""),
        ("Inbox<User>", ""),
        ("Secret<String>", ""),
        ("[3]Secret<String>", ""),
        ("(Secret<String>, i64)", ""),
    ] {
        for body in [
            "xs.first()!",
            "xs.last()!",
            "xs.get(0)!",
            "for x in xs { return x }\ntodo()",
            "if let Some(x) = xs.first() { return x }\ntodo()",
        ] {
            let source =
                format!("{declaration}\nfn f(xs: &List<[2]{element}>) [2]{element} {{ {body} }}");
            assert_eq!(codes(&source), ["E0702"], "{source}");
        }
    }
}

#[test]
fn dyn_array_tuple_fields_cannot_move_through_a_borrow() {
    for body in ["accept(t.0)", "let owned: [2]dyn Tr = t.0"] {
        let source = format!(
            "trait Tr {{ fn f(self) }}
             fn accept(x: [2]dyn Tr) {{}}
             fn f(t: &([2]dyn Tr, i64)) {{ {body} }}"
        );
        assert_eq!(codes(&source), ["E0702"], "{source}");
    }
}

#[test]
fn generic_value_parameters_accept_array_items() {
    for receiver in ["List<[3]i64>", "&List<[3]i64>", "&mut List<[3]i64>"] {
        for (pattern, iterable) in [
            ("x", "xs"),
            ("x", "xs.iter()"),
            ("(_, x)", "xs.iter().enumerate()"),
        ] {
            for action in ["let z = gen(x)", "let y = x\nlet z = gen(y)"] {
                let source = format!(
                    "fn gen<T>(x: T) T {{ return x }}
                     fn f(xs: {receiver}) {{ for {pattern} in {iterable} {{ {action} }} }}"
                );
                assert_eq!(codes(&source), NONE, "{source}");
            }
        }
    }
}

#[test]
fn exclusive_list_parameter_iterators_preserve_existing_valid_uses() {
    for method in ["iter", "iterMut"] {
        for action in ["gr(t)", "let u: &T = t"] {
            let source = format!(
                "fn gr<T>(x: &T) {{}}
                 fn f<T>(xs: &mut List<T>) {{ for t in xs.{method}() {{ {action} }} }}"
            );
            assert_eq!(codes(&source), NONE, "{source}");
        }
        for source in [
            format!(
                "fn gr<T>(x: &T) {{}}
                 fn f(xs: &mut List<i64>) {{ for t in xs.{method}() {{ gr(t) }} }}"
            ),
            format!(
                "fn f(xs: &mut List<String>) {{ for y in xs.{method}() {{ let z: &str = y }} }}"
            ),
        ] {
            assert_eq!(codes(&source), NONE, "{source}");
        }
    }
    for source in [
        "fn f(xs: &mut List<User>) Option<&User> = xs.iter().find(x => true)",
        "fn f(xs: &mut List<User>) Option<&User> = xs.iter().last()",
        "fn f(xs: &mut List<Option<User>>) {
             for x in xs.iterMut() { if let Some(u) = x { u.name = \"a\".toString() } }
         }",
        "fn accept(x: []i64) {}
         fn f(xs: &mut List<(List<i64>, i64)>) {
             for (x, _) in xs.iter() { accept(x) }
         }",
        "struct Row { pos: [3]i64 }
         fn accept(x: [3]i64) {}
         fn f(xs: &mut List<Row>) { xs.iter().forEach(x => accept(x.pos)) }",
    ] {
        assert_eq!(codes(source), NONE, "{source}");
    }
}

#[test]
fn inherent_borrowed_self_cannot_supply_owned_values() {
    for (receiver, diagnostic) in [
        ("&User", &["E0702"][..]),
        ("&mut User", &["E0702"][..]),
        ("User", &NONE[..]),
    ] {
        for (ret, action) in [
            ("", "take(self)"),
            ("", "let value: User = self"),
            ("User", "self"),
        ] {
            let source = format!("impl User {{ fn f(self: {receiver}) {ret} {{ {action} }} }}");
            assert_eq!(codes(&source), diagnostic, "{source}");
        }
    }
}

#[test]
fn borrowed_list_parameter_iterators_preserve_item_access() {
    for (receiver, method, reborrow) in [
        ("&List<User>", "iter", "show(x)"),
        ("&mut List<User>", "iter", "show(x)"),
        ("&mut List<User>", "iterMut", "bump(x)"),
    ] {
        for (ret, action, tail, diagnostic) in [
            ("", "take(x)", "", &["E0702"][..]),
            ("", "let value: User = x", "", &["E0702"][..]),
            ("User", "return x", "panic(\"empty\")", &["E0702"][..]),
            ("", reborrow, "", &NONE[..]),
        ] {
            let diagnostic = if receiver.starts_with("&mut") {
                &NONE[..]
            } else {
                diagnostic
            };
            for (pattern, adapter) in [("x", ""), ("(_, x)", ".enumerate()")] {
                let source = format!(
                    "fn f(xs: {receiver}) {ret} {{
                        for {pattern} in xs.{method}(){adapter} {{ {action} }}
                        {tail}
                    }}"
                );
                assert_eq!(codes(&source), diagnostic, "{source}");
            }
            let source = format!(
                "fn f(xs: {receiver}) {ret} {{
                    let it = xs.{method}()
                    let x = it.next()!
                    {action}
                }}"
            );
            assert_eq!(codes(&source), diagnostic, "{source}");
        }
    }
}

#[test]
fn owned_use_checks_preserve_reference_parameters() {
    assert_eq!(codes("fn f(var u: &User) { take(u) }"), ["E0702"]);
    assert_eq!(
        codes(
            "fn read(xs: []i64) {}
               fn f(xs: &List<i64>) {
                   let call = read
                   read(xs)
                   call(xs)
               }"
        ),
        NONE
    );
}

#[test]
fn resolved_method_arguments_respect_owned_parameters() {
    for (parameter, expected, diagnostic) in [
        ("&User", "User", &["E0702"][..]),
        ("&mut User", "User", &["E0702"][..]),
        ("&User", "&User", &NONE[..]),
        ("User", "User", &NONE[..]),
    ] {
        let source = format!(
            "struct Acceptor {{}}\n
             impl Acceptor {{ fn accept(self: &Acceptor, value: {expected}) {{}} }}\n
             fn f(a: &Acceptor, u: {parameter}) {{ a.accept(value: u) }}"
        );
        assert_eq!(codes(&source), diagnostic, "{source}");
    }
}

#[test]
fn for_reference_items_keep_their_element_types() {
    let simple = [
        ("var xs = users()", "User"),
        ("var xs = [\"abc\".toString()]", "String"),
    ]
    .into_iter()
    .flat_map(|(setup, ty)| {
        [
            ("xs.iter()", "x"),
            ("xs.iter().enumerate()", "(_, x)"),
            ("xs.iter().filter(u => true)", "x"),
            ("xs.iterMut()", "x"),
            ("xs.iterMut().enumerate()", "(_, x)"),
            ("&xs", "x"),
            ("&mut xs", "x"),
        ]
        .map(|(iterable, pattern)| (setup, iterable, pattern, ty))
    });
    let structs = [
        ("let xs = users()", "xs.iter()", "{age: x, ..}", "i64"),
        (
            "let xs = users()",
            "xs.iter().enumerate()",
            "(_, {age: x, ..})",
            "i64",
        ),
        ("let xs = users()", "&xs", "{age: x, ..}", "i64"),
    ];
    for (setup, iterable, pattern, ty) in simple.chain(structs) {
        let (wrong, owned_transfer) = if pattern.contains('{') {
            ("bool", &NONE[..])
        } else {
            ("i64", &["E0702"][..])
        };
        for (expected_ty, expected) in [(wrong, &["E0401"][..]), (ty, owned_transfer)] {
            for (action, tail) in [
                ("accept(x)".to_owned(), ""),
                (format!("let item: {expected_ty} = x"), ""),
                ("return x".into(), "\npanic(\"empty\")"),
            ] {
                let ret = if tail.is_empty() { "" } else { expected_ty };
                let source = format!(
                    "fn accept(x: {expected_ty}) {{}}
                     fn f() {ret} {{
                         {setup}
                         for {pattern} in {iterable} {{ {action} }}{tail}
                     }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn iterator_tuple_copy_fields_can_be_read_twice() {
    assert_eq!(
        codes(
            "fn f(it: Iter<(&User, i64)>) {
                let p = it.next()!
                use(p.1)
                use(p.1)
            }"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f(it: Iter<(&User, User)>) {
                let p = it.next()!
                take(p.1)
                take(p.1)
            }"
        ),
        ["E0701"]
    );
}

#[test]
fn checked_local_patterns_borrowed_tuple_fields() {
    for (item, action, expected) in [
        ("i64", "use(p.1)\nuse(p.1)", &NONE[..]),
        ("User", "take(p.1)", &["E0702"][..]),
    ] {
        for setup in [
            format!("fn f(pair: &(bool, {item})) {{ let p = pair"),
            format!("fn f(pair: (bool, {item})) {{ let p = &pair"),
            format!("fn f(it: Iter<&(bool, {item})>) {{ let p = it.next()!"),
        ] {
            let src = format!("{setup}\n{action}\n}}");
            assert_eq!(codes(&src), expected, "{src}");
        }
    }
}

#[test]
fn checked_local_patterns_struct_iterator_fields() {
    for (pattern, expected) in [
        ("{ age, .. }", &NONE[..]),
        ("{ age }", &["E0503"][..]),
        ("{ missing: age, .. }", &["E0308"][..]),
    ] {
        for body in [
            format!("let {pattern} = it.next()!\nuse(age)"),
            format!("let item = it.next().unwrap()\nlet {pattern} = item\nuse(age)"),
            format!("for {pattern} in it {{ use(age) }}"),
        ] {
            for item in ["User", "&User"] {
                let src = format!("fn f(it: Iter<{item}>) {{ {body} }}");
                assert_eq!(codes(&src), expected, "{src}");
            }
        }
    }
}

#[test]
fn checked_local_patterns_resolve_receivers_before_shadowing() {
    for (item, use_receiver, expected) in [
        (
            "String",
            "print(alias.len())\nprint(alias.len())",
            &NONE[..],
        ),
        (
            "Fake",
            "print(alias.len())\nprint(alias.len())",
            &["E0701"][..],
        ),
    ] {
        for (param, setup) in [
            (
                format!("pair: ({item}, i64)"),
                "let (pair, _) = pair".to_owned(),
            ),
            (
                format!("pair: {item}"),
                "let (pair, _) = (pair, 1)".to_owned(),
            ),
            (
                format!("pair: ({item}, i64)"),
                "let alias = pair\nlet (pair, _) = alias".to_owned(),
            ),
            (
                format!("pair: ({item}, i64)"),
                "let ((pair, _), _) = (pair, true)".to_owned(),
            ),
            (
                "pair: Holder".into(),
                "let { field: pair, .. } = pair".to_owned(),
            ),
        ] {
            let src = format!(
                "struct Fake {{ value: i64 }}
                 impl Fake {{ fn len(self: Fake) i64 = 0 }}
                 struct Holder {{ field: {item}, other: i64 }}
                 fn f({param}) {{
                     {{
                         {setup}
                         let alias = pair
                         {use_receiver}
                     }}
                 }}"
            );
            assert_eq!(codes(&src), expected, "{src}");
        }
    }
}

#[test]
fn checked_local_patterns_keep_reference_access_and_source_loans() {
    for (tail, expected) in [
        ("show(alias)\nu = mk()", &NONE[..]),
        ("u = mk()\nshow(alias)", &["E0709"][..]),
        ("alias.rename(\"new\".toString())", &["E0301"][..]),
        ("let moved = alias.name", &["E0702"][..]),
    ] {
        let src = format!(
            "var u = mk()
                           let pair = (&u, true)
                           let (r, _) = pair
                           let alias = r
                           {tail}"
        );
        assert_eq!(body(&src), expected, "{src}");
    }
    for (tail, expected) in [
        ("let used: bool = alias.isEmpty()\nxs.push(1)", &NONE[..]),
        (
            "xs.push(1)\nlet used: bool = alias.isEmpty()",
            &["E0709"][..],
        ),
    ] {
        let src = format!(
            "var xs = ints()
                           let r = &xs
                           let (alias, _) = (r, true)
                           {tail}"
        );
        assert_eq!(body(&src), expected, "{src}");
    }
    for (item, expected) in [("User", &NONE[..]), ("&User", &["E0702"][..])] {
        let src = format!(
            "fn f(it: Iter<{item}>) {{
            let {{ name, .. }} = it.next()!
            print(name.len())
        }}"
        );
        assert_eq!(codes(&src), expected, "{src}");
    }
}

#[test]
fn checked_local_patterns_borrowed_struct_projections() {
    for borrow in ["&", "&mut "] {
        for (pattern, expected) in [("(a, n)", &["E0702"][..]), ("(_, n)", &NONE[..])] {
            for body in [
                format!("fn f(w: {borrow}W) {{ let {pattern} = w.t\nuse(n) }}"),
                format!("fn f(w: {borrow}W) {{ let alias = w\nlet {pattern} = alias.t\nuse(n) }}"),
                format!(
                    "impl W {{ fn f(self: {borrow}Self) {{ let {pattern} = self.t\nuse(n) }} }}"
                ),
            ] {
                let source = format!("struct W {{ t: (User, i64) }}\n{body}");
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
        for (pattern, expected) in [
            ("((a, n), { name, .. })", &["E0702", "E0702"][..]),
            ("((_, n), { age, .. })", &NONE[..]),
        ] {
            let source = format!(
                "struct W {{ t: ((User, i64), User) }}
                 fn f(w: {borrow}W) {{ let {pattern} = w.t\nuse(n) }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_local_patterns_require_copy_evidence_for_borrowed_slots() {
    for (item, pattern, expected) in [
        ("(bool, i64)", "(a, _)", &NONE[..]),
        ("(User, i64)", "(a, _)", &["E0702"][..]),
        ("Set<i64>", "(a, _)", &["E0702"][..]),
        ("Set<i64>", "(_, _)", &NONE[..]),
    ] {
        let source = format!(
            "struct W {{ t: ({item}, i64) }}
             fn f(w: &mut W) {{ let {pattern} = w.t }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_local_patterns_require_struct_inputs() {
    for (ty, expected) in [
        ("i64", &["E0401"][..]),
        ("(i64, bool)", &["E0401"][..]),
        ("User", &NONE[..]),
    ] {
        for body in [
            format!("fn f(x: {ty}) {{ let {{ age, .. }} = x }}"),
            format!("fn f(it: Iter<{ty}>) {{ for {{ age, .. }} in it {{}} }}"),
        ] {
            assert_eq!(codes(&body), expected, "{body}");
        }
    }
}

#[test]
fn checked_local_patterns_borrowed_iterator_tuple_reference_fields() {
    for binding in ["let a = p.1", "let (_, a) = p"] {
        for (slot, use_slot, expected) in [
            ("&User", "use(a.age)\nuse(a.age)", &NONE[..]),
            ("&User", "let name = a.name", &["E0702"][..]),
            ("&mut User", "", &["E0702"][..]),
        ] {
            let source = format!(
                "fn f(it: Iter<&(bool, {slot})>) {{
                    let p = it.next()!
                    {binding}
                    {use_slot}
                }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_for_borrowed_tuple_slots() {
    for iter in ["iter", "iterMut"] {
        for (pattern, operation, expected) in [
            ("(u, n)", "show(u)\nuse(n)", &NONE[..]),
            ("(u, n)", "u.greet()", &NONE[..]),
            ("(u, n)", "", &NONE[..]),
            ("(u, n)", "use(n)", &NONE[..]),
            ("(_, n)", "use(n)", &NONE[..]),
            ("({ age, .. }, _)", "use(age)", &NONE[..]),
            ("({ name, .. }, _)", "", &["E0702"][..]),
            ("(u, _)", "let name = u.name", &["E0702"][..]),
            ("(u, _)", "u.consume()", &["E0702"][..]),
            ("(u, _)", "take(u)", &["E0702"][..]),
            ("(u, _)", "let alias = u\ntake(alias)", &["E0702"][..]),
            ("(u, _)", "let owned: User = u", &["E0702"][..]),
            (
                "(u, _)",
                "bump(u)",
                if iter == "iter" {
                    &["E0301"][..]
                } else {
                    &NONE[..]
                },
            ),
            (
                "(u, _)",
                "xs.clear()\nshow(u)",
                if iter == "iter" {
                    &["E0709"][..]
                } else {
                    &["E0708"][..]
                },
            ),
        ] {
            let source = format!(
                "impl User {{ fn consume(self: User) {{}} }}
                fn f(input: List<(User, i64)>) {{
                    var xs = input
                    for {pattern} in xs.{iter}() {{ {operation} }}
                }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_for_borrowed_tuple_reference_slots_keep_access() {
    for (outer, slot, expected) in [
        ("&", "&User", &["E0301"][..]),
        ("&mut ", "&User", &["E0301"][..]),
        ("&", "&mut User", &["E0301"][..]),
        ("&mut ", "&mut User", &NONE[..]),
    ] {
        let source = format!(
            "fn f(it: Iter<{outer}({slot}, i64)>) {{
                for (u, _) in it {{ show(u)\nbump(u) }}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_for_borrowed_tuple_slot_loans_outlive_the_cursor() {
    for (tail, expected) in [
        ("show(saved)\nxs.clear()", &NONE[..]),
        ("xs.clear()\nshow(saved)", &["E0709"][..]),
    ] {
        let source = format!(
            "fn f(input: List<(User, i64)>, fallback: &User) {{
                var xs = input
                var saved = fallback
                for (u, _) in xs.iter() {{ saved = u
                    break }}
                {tail}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_for_borrowed_tuple_slot_types_and_fallback() {
    for iter in ["iter", "iterMut"] {
        for (operation, expected) in [
            ("let size: i64 = s.len()\nuse(n)", &NONE[..]),
            ("let wrong: bool = s.len()", &["E0401"][..]),
            ("takeString(s)", &["E0702"][..]),
        ] {
            let source = format!(
                "fn takeString(s: String) {{}}
                 fn f(input: List<(String, i64)>) {{
                    var xs = input
                    for (s, n) in xs.{iter}() {{ {operation} }}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }

        for source in [
            format!("var xs = []\nxs.push((1, 2))\nfor (a, n) in xs.{iter}() {{ use(a)\nuse(n) }}"),
            format!("var xs = singleton((1, 2))\nfor (_, n) in xs.{iter}() {{ use(n) }}"),
        ] {
            assert_eq!(
                codes(&format!(
                    "fn singleton<T>(x: T) List<T> = [x]\nfn f() {{ {source} }}"
                )),
                NONE,
                "{source}"
            );
        }
    }
}

#[test]
fn checked_for_tuple_patterns_preserve_other_iterator_forms() {
    for (setup, pattern, action, expected) in [
        (
            "xs.iter().enumerate()",
            "(i, (u, n))",
            "use(i)\nshow(u)\nuse(n)",
            &NONE[..],
        ),
        (
            "xs.iter().zip(users().intoIter())",
            "((u, n), owned)",
            "show(u)\nuse(n)\ntake(owned)",
            &NONE[..],
        ),
        ("xs.intoIter()", "(u, n)", "take(u)\nuse(n)", &NONE[..]),
        ("xs", "(u, n)", "take(u)\nuse(n)", &NONE[..]),
    ] {
        let source =
            format!("fn f(xs: List<(User, i64)>) {{ for {pattern} in {setup} {{ {action} }} }}");
        assert_eq!(codes(&source), expected, "{source}");
    }

    for branch in ["if", "while"] {
        for iter in ["iter", "iterMut"] {
            let source = format!(
                "fn f(input: List<(User, i64)>) {{
                    var xs = input
                    let it = xs.{iter}()
                    {branch} let Some((u, n)) = it.next() {{ show(u)\nuse(n) }}
                }}"
            );
            assert_eq!(codes(&source), NONE, "{source}");
        }
    }
}

#[test]
fn checked_local_patterns_list_iterator_tuple_slots() {
    for (slot, read, expected) in [
        ("i64", "use(p.0)", &NONE[..]),
        ("User", "take(p.0)", &["E0702"][..]),
    ] {
        for iter in ["iter", "iterMut"] {
            for body in [
                format!("let (_, n) = xs.{iter}().next()!\nuse(n)"),
                format!("let cursor = xs.{iter}()\nlet (_, n) = cursor.next()!\nuse(n)"),
                format!("let p = xs.{iter}().next().unwrap()\nlet p = p\nuse(p.1)"),
                format!("for p in xs.{iter}() {{ use(p.1) }}"),
                format!("let (a, n) = xs.{iter}().next()!\nuse(n)"),
                format!("let p = xs.{iter}().next()!\n{read}\nuse(p.1)"),
                format!("for p in xs.{iter}() {{ {read}\nuse(p.1) }}"),
            ] {
                let expected = if body.contains("(a, n)") || body.contains(read) {
                    expected
                } else {
                    &NONE
                };
                let source =
                    format!("fn f(input: List<({slot}, i64)>) {{ var xs = input\n{body} }}");
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
    assert_eq!(
        body("let xs = [(1, 2), (3, 4)]\nlet (a, n) = xs.iter().next()!\nuse(a)\nuse(n)"),
        NONE,
    );
    let source = "fn f(xs: List<(i64, i64)>) {
        let (_, n) = xs.iter().next()!
        let wrong: bool = n
        for p in xs.iter() { let wrong: bool = p.1 }
    }";
    assert_eq!(codes(source), ["E0401", "E0401"]);
}

#[test]
fn checked_local_patterns_nested_borrowed_fields() {
    for borrow in ["&", "&mut "] {
        for (operation, expected) in [
            ("let (_, n) = BASE.v.t\nuse(n)", &NONE[..]),
            ("let (a, n) = BASE.v.t\nuse(n)", &["E0702"][..]),
            ("use(BASE.v.t.1)", &NONE[..]),
            ("take(BASE.v.t.0)", &["E0702"][..]),
            ("let { age, .. } = BASE.u\nuse(age)", &NONE[..]),
            ("let { age, .. } = BASE.v.u\nuse(age)", &NONE[..]),
            ("let { name, age } = BASE.v.u\nuse(age)", &["E0702"][..]),
            ("let u = BASE.v.u", &["E0702"][..]),
            (
                "let { age, .. } = BASE.v.u\nlet wrong: bool = age",
                &["E0401"][..],
            ),
            ("let wrong: bool = BASE.v.t.1", &["E0401"][..]),
        ] {
            for (head, base) in [
                (format!("fn f(w: {borrow}W) {{"), "w"),
                (format!("fn f(w: {borrow}W) {{ let alias = w\n"), "alias"),
                (format!("impl W {{ fn f(self: {borrow}Self) {{"), "self"),
            ] {
                let source = format!(
                    "struct V {{ t: (User, i64), u: User }}
                     struct W {{ v: V, u: User }}
                     {head}{} }} {}",
                    operation.replace("BASE", base),
                    if base == "self" { "}" } else { "" },
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_local_patterns_copy_iterator_tuple_slots_without_extending_loans() {
    for iter in ["iter", "iterMut"] {
        let source = format!(
            "fn f(input: List<(i64, i64)>) {{
                var xs = input
                let (a, n) = xs.{iter}().next()!
                xs.push((1, 2))
                use(a)
                use(n)
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn checked_generic_list_tuple_results_substitute_inferred_arguments() {
    for iter in ["iter", "iterMut"] {
        for (value, action, expected) in [
            ("mk()", "show(u)\nuse(n)", &NONE[..]),
            ("mk()", "take(u)", &["E0702"][..]),
            ("1", "use(u)\nuse(n)", &NONE[..]),
            ("1", "let wrong: bool = u", &["E0401"][..]),
        ] {
            for body in [
                format!("for (u, n) in xs.{iter}() {{ {action} }}"),
                format!("let p = xs.{iter}().next().unwrap()\nlet u = p.0\nlet n = p.1\n{action}"),
            ] {
                let source = format!(
                    "fn pairOf<T>(value: T) List<(T, i64)> = [(value, 0)]
                     fn f() {{ var xs = pairOf({value})\n{body} }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
        let source = format!(
            "fn pairOf<T>(value: T) List<(T, i64)> = [(value, 0)]
             fn f() {{
                 var xs = pairOf(mk())
                 let (u, n) = xs.{iter}().next().unwrap()
                 use(n)
             }}"
        );
        assert_eq!(codes(&source), ["E0702"], "{source}");
        let source = format!(
            "fn unknownPair<T>() List<(T, i64)> = todo()
             fn f() {{
                 var xs = unknownPair()
                 for (_, n) in xs.{iter}() {{ let fallback: bool = n }}
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn checked_borrowed_tuple_views_follow_owned_use_contexts() {
    for iter in ["iter", "iterMut"] {
        for (operation, control) in [
            ("out.push(u)", "out.push(mk())"),
            ("let w = Wrap { u: u }", "let w = Wrap { u: mk() }"),
            ("let w = Wrap { u }", "let u = mk()\nlet w = Wrap { u }"),
            ("let pair = (u, n)", "let pair = (mk(), n)"),
            ("let list = [u]", "let list = [mk()]"),
            ("let opt = Some(u)", "let opt = Some(mk())"),
            ("let value = Value.One(u)", "let value = Value.One(mk())"),
            ("owned = u", "owned = mk()"),
            ("identity(u)", "identity(mk())"),
            ("take((if true { u } else { mk() }))", "take(mk())"),
            (
                "let callback = take\ncallback(u)",
                "let callback = take\ncallback(mk())",
            ),
            (
                "let callback = take\ncallback(u)",
                "let callback = show\nlet callback = callback\ncallback(u)",
            ),
            (
                "match u { { name, .. } => {} }",
                "match u { { age, .. } => { use(age) } }",
            ),
            (
                "let alias = u\nout.push(alias)",
                "let alias = u\nshow(alias)",
            ),
        ] {
            for (operation, expected) in [(operation, &["E0702"][..]), (control, &NONE[..])] {
                let source = format!(
                    "struct Wrap {{ u: User }}
                     enum Value {{ One(u: User) }}
                     fn identity<T>(value: T) T = value
                     fn f(input: List<(User, i64)>) {{
                         var xs = input
                         var out = users()
                         var owned = mk()
                         for (u, n) in xs.{iter}() {{ {operation} }}
                     }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_borrowed_nested_tuple_views_follow_owned_use_contexts() {
    for iter in ["iter", "iterMut"] {
        for view in ["slot", "p.0"] {
            let pattern = if view == "slot" { "(slot, _)" } else { "p" };
            for (operation, expected) in [
                (format!("takePair({view})"), &["E0702"][..]),
                (
                    format!("match {view} {{ (u, _) => {{ show(u) }} }}"),
                    &NONE[..],
                ),
                (format!("showPair({view})"), &NONE[..]),
                (format!("let alias = {view}\nshowPair(alias)"), &NONE[..]),
                (format!("showPair(&{view})"), &NONE[..]),
            ] {
                let source = format!(
                    "fn takePair(p: (User, i64)) {{}}
                     fn showPair(p: &(User, i64)) {{}}
                     fn f(input: List<((User, i64), i64)>) {{
                         var xs = input
                         for {pattern} in xs.{iter}() {{ {operation} }}
                     }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_tuple_view_projections_keep_iterator_access_and_last_use() {
    for (iter, conflict, mutation) in [
        ("iter", "E0709", &["E0301"][..]),
        ("iterMut", "E0708", &NONE[..]),
    ] {
        for (action, expected) in [
            ("bump(p.0)", mutation),
            ("let alias = p.0\nshow(alias)\nxs.clear()", &NONE[..]),
            ("let alias = p.0\nxs.clear()\nshow(alias)", &[conflict][..]),
        ] {
            let source = format!(
                "fn f(input: List<(User, i64)>) {{
                     var xs = input
                     let p = xs.{iter}().next().unwrap()
                     {action}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_borrowed_tuple_match_patterns() {
    for (access, iter, mutation) in [
        ("&", "iter", &["E0301"][..]),
        ("&mut ", "iterMut", &NONE[..]),
    ] {
        for (setup, scrutinee) in [
            (String::new(), "p".to_string()),
            (String::new(), "ps[0]".to_string()),
            (
                format!("let it = xs.{iter}()"),
                "it.next().unwrap()".to_string(),
            ),
            (format!("let it = xs.{iter}()"), "it.next()!".to_string()),
        ] {
            for (pattern, action, expected) in [
                ("((u, n), _)", "show(u)\nu.greet()\nuse(n)", &NONE[..]),
                ("((_, n), _)", "use(n)", &NONE[..]),
                ("_", "", &NONE[..]),
                ("((u, _), _)", "take(u)", &["E0702"][..]),
                ("((u, _), _)", "let name = u.name", &["E0702"][..]),
                ("((u, _), _)", "bump(u)", mutation),
                ("((u, _), _)", "let copy: User = u", &["E0702"][..]),
                ("((_, n), _)", "let wrong: bool = n", &["E0401"][..]),
                ("(({ name, .. }, _), _)", "", &["E0702"][..]),
                ("(({ age, .. }, _), _)", "use(age)", &NONE[..]),
            ] {
                for statement in [
                    format!("match {scrutinee} {{ {pattern} => {{ {action} }} }}"),
                    format!("if let {pattern} = {scrutinee} {{ {action} }}"),
                    format!("while let {pattern} = {scrutinee} {{ {action}\nbreak }}"),
                ] {
                    let source = format!(
                        "fn f(p: {access}((User, i64), bool), ps: {access}List<((User, i64), bool)>,
                              input: List<((User, i64), bool)>) {{
                            var xs = input
                            {setup}
                            {statement}
                        }}"
                    );
                    assert_eq!(codes(&source), expected, "{source}");
                }
            }
        }
    }
}

#[test]
fn checked_borrowed_tuple_match_loans_follow_slots() {
    for (iter, conflict) in [("iter", "E0709"), ("iterMut", "E0708")] {
        for (pattern, action, expected) in [
            ("(_, n)", "xs.clear()\nuse(n)", &NONE[..]),
            ("(u, _)", "show(u)\nxs.clear()", &NONE[..]),
            (
                "(u, _)",
                "let alias = u\nxs.clear()\nshow(alias)",
                &[conflict][..],
            ),
        ] {
            for statement in [
                format!("match xs.{iter}().next().unwrap() {{ {pattern} => {{ {action} }} }}"),
                format!("if let {pattern} = xs.{iter}().next()! {{ {action} }}"),
                format!("while let Some({pattern}) = xs.{iter}().next() {{ {action}\nbreak }}"),
                format!("if let {pattern} = ps[0] {{ {action} }}"),
            ] {
                let borrow = if iter == "iter" { "&" } else { "&mut " };
                let source = format!(
                    "fn f(input: List<(User, i64)>) {{
                        var xs = input
                        let ps = {borrow}xs
                        {statement}
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
        let source = format!(
            "fn f(input: List<(i64, i64)>) {{
                var xs = input
                if let Some((a, n)) = xs.{iter}().next() {{ xs.clear()\nuse(a)\nuse(n) }}
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn checked_index_borrow_tuple_patterns() {
    for (access, mutation, conflict) in [
        ("&", &["E0301"][..], "E0709"),
        ("&mut ", &NONE[..], "E0708"),
    ] {
        for (first, pattern, action, expected) in [
            ("i64", "(a, n)", "xs.clear()\nuse(a)\nuse(n)", &NONE[..]),
            ("i64", "(a, _)", "let wrong: bool = a", &["E0401"][..]),
            ("User", "(u, n)", "show(u)\nuse(n)", &NONE[..]),
            ("User", "(u, _)", "take(u)", &["E0702"][..]),
            ("User", "(u, _)", "bump(u)", mutation),
            ("User", "(_, n)", "xs.clear()\nuse(n)", &NONE[..]),
            (
                "User",
                "(u, _)",
                "let view = u\nxs.clear()\nshow(view)",
                &[conflict][..],
            ),
        ] {
            for statement in [
                format!("match r {{ {pattern} => {{ {action} }} }}"),
                format!("if let {pattern} = alias {{ {action} }}"),
                format!("while let {pattern} = alias {{ {action}\nbreak }}"),
            ] {
                let source = format!(
                    "fn f(input: List<({first}, i64)>) {{
                        var xs = input
                        let r = {access}xs[0]
                        let alias = r
                        {statement}
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
        let source = format!(
            "fn f(input: List<((User, i64), bool)>) {{
                var xs = input
                let r: {access}((User, i64), bool) = {access}xs[0]
                if let ((u, n), _) = r {{ show(u)\nuse(n) }}
                let ((u, n), _) = r
            }}"
        );
        assert_eq!(codes(&source), ["E0702"], "{source}");
    }
}

#[test]
fn checked_map_value_lookup_loans_follow_aliases_through_extraction() {
    for (method, observe, conflict) in [("get", "show", "E0709"), ("getMut", "bump", "E0708")] {
        for extraction in [
            format!("let item = alias.{method}(key)!\n ACTION"),
            format!("let option = alias.{method}(key)\n let item = option.unwrap()\n ACTION"),
            format!("if let Some(item) = alias.{method}(key) {{ ACTION }}"),
        ] {
            for (body, expected) in [
                (format!("{observe}(item)\n map.clear()"), NONE.as_slice()),
                (format!("map.clear()\n {observe}(item)"), &[conflict]),
                (format!("alias.clear()\n {observe}(item)"), &[conflict]),
                ("take(item)".to_string(), &["E0702"]),
            ] {
                for alias in [
                    "let alias = map",
                    "var alias = map",
                    "let intermediate: &mut Map<String, User> = map\n let alias = intermediate",
                ] {
                    let source = format!(
                        "fn f(map: &mut Map<String, User>, key: String) {{\n {alias}\n {}\n}}",
                        extraction.replace("ACTION", &body)
                    );
                    assert_eq!(codes(&source), expected, "{source}");
                }
            }
        }
    }
    for (receiver, extraction, expected) in [
        (
            "&mut",
            "if let Some(item) = map.get(0) { bump(item) }",
            &["E0301"][..],
        ),
        ("&", "let item = map.getMut(0)!", &["E0301"]),
        (
            "&mut",
            "if let Some(item) = map.getMut(0) { item.age = 2\n show(item) }",
            NONE.as_slice(),
        ),
    ] {
        let source = format!("fn f(map: {receiver} Map<i64, User>) {{ {extraction} }}");
        assert_eq!(codes(&source), expected, "{source}");
    }
    assert_eq!(
        codes(
            "fn f(map: &mut Map<i64, User>) {\n let shared: &Map<i64, User> = map\n let alias = shared\n let item = alias.getMut(0)!\n}"
        ),
        ["E0301"]
    );
}

#[test]
fn checked_map_value_lookup_scalar_copies_release_only_shared_loans() {
    for (extraction, expected) in [
        (
            "let item = map.get(0)!\n map.clear()\n use(item)",
            NONE.as_slice(),
        ),
        (
            "let item = map.get(0).unwrap()\n map.clear()\n use(item)",
            NONE.as_slice(),
        ),
        (
            "if let Some(item) = map.get(0) { map.clear()\n use(item) }",
            NONE.as_slice(),
        ),
        (
            "let item = map.getMut(0).unwrap()\n map.clear()\n use(item)",
            &["E0708"],
        ),
        (
            "let item = map.getMut(0)!\n let copy: i64 = item\n map.clear()\n use(copy)",
            NONE.as_slice(),
        ),
    ] {
        let source = format!("fn f(map: &mut Map<i64, i64>) {{ {extraction} }}");
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_map_lookup_tuple_patterns() {
    for (method, mutation, conflict) in [
        ("get", &["E0301"][..], "E0709"),
        ("getMut", &NONE[..], "E0708"),
    ] {
        for (first, pattern, action, expected) in [
            ("i64", "(a, n)", "xs.clear()\nuse(a)\nuse(n)", &NONE[..]),
            ("i64", "(a, _)", "let wrong: bool = a", &["E0401"][..]),
            ("User", "(u, n)", "show(u)\nuse(n)", &NONE[..]),
            ("User", "(u, _)", "take(u)", &["E0702"][..]),
            ("User", "(u, _)", "bump(u)", mutation),
            ("User", "(_, n)", "xs.clear()\nuse(n)", &NONE[..]),
            (
                "User",
                "(u, _)",
                "let view = u\nxs.clear()\nshow(view)",
                &[conflict][..],
            ),
        ] {
            for (setup, statement) in [
                (
                    "".to_string(),
                    format!("match xs.{method}(k)! {{ {pattern} => {{ {action} }} }}"),
                ),
                (
                    format!("let found = xs.{method}(k)"),
                    format!("if let {pattern} = found.unwrap() {{ {action} }}"),
                ),
                (
                    "".to_string(),
                    format!("while let Some({pattern}) = xs.{method}(k) {{ {action}\nbreak }}"),
                ),
            ] {
                let source = format!(
                    "fn f(input: Map<i64, ({first}, i64)>, k: i64) {{
                        var xs = input
                        {setup}
                        {statement}
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
        let source = format!(
            "fn f(input: Map<i64, ((User, i64), bool)>, k: i64) {{
                var xs = input
                let entry = xs.{method}(k)!
                let alias = entry
                match alias {{ ((u, n), _) => {{ show(u)\nuse(n) }} }}
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn checked_map_lookup_tuple_patterns_use_substituted_types() {
    for (value, ty, expected) in [("1", "i64", &NONE[..]), ("mk()", "User", &["E0702"][..])] {
        let source = format!(
            "fn pairs<T>(value: T) Map<i64, (T, i64)> = todo()
             fn f() {{
                 if let (a, n) = pairs({value}).get(0)! {{ use(n)\nlet owned: {ty} = a }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    for (access, method, action) in [("&", "get", "show(u)"), ("&mut ", "getMut", "bump(u)")] {
        let source = format!(
            "fn f(xs: {access}Map<i64, (User, i64)>) {{
                match xs.{method}(0)! {{ (u, n) => {{ {action}\nuse(n) }} }}
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }

    assert_eq!(
        codes(
            "fn f(xs: &Map<i64, (User, i64)>) {
            match xs.getMut(0)! { (_, _) => {} }
        }"
        ),
        ["E0301"]
    );
}

#[test]
fn checked_tuple_patterns_keep_unresolved_iterator_fallback() {
    for iter in ["iter", "iterMut"] {
        for statement in [
            format!(
                "match singleton((1, 2)).{iter}().next()! {{ (a, n) => {{ use(a)\nuse(n) }} }}"
            ),
            format!("if let (a, n) = xs.{iter}().next().unwrap() {{ use(a)\nuse(n) }}"),
            format!("while let Some((a, n)) = xs.{iter}().next() {{ use(a)\nuse(n)\nbreak }}"),
        ] {
            let source = format!(
                "fn singleton<T>(x: T) List<T> = [x]
                 fn f() {{
                     var xs = singleton((1, 2))
                     {statement}
                 }}"
            );
            assert_eq!(codes(&source), NONE, "{source}");
        }
        let source = format!(
            "fn singleton<T>(x: T) List<T> = [x]
             fn f() {{
                 var xs = singleton((1, 2))
                 if let (_, n) = xs.{iter}().next()! {{ xs.clear()\nuse(n) }}
             }}"
        );
        let conflict = if iter == "iter" { "E0709" } else { "E0708" };
        assert_eq!(codes(&source), [conflict], "{source}");

        let source = format!(
            "fn f<T>(input: List<(T, i64)>, flag: bool) {{
                var xs = input
                if let (a, n) = xs.{iter}().next()! {{ use(n)\nif flag {{ print(a) }} }}
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn checked_local_patterns_copy_list_lookup_tuple_slots() {
    for lookup in ["first()", "get(0)", "last()", "getMut(0)"] {
        for unwrap in ["!", ".unwrap()"] {
            let access = if lookup == "getMut(0)" { "&mut " } else { "&" };
            for (first, pat, tail, expected) in [
                ("1", "(a, _)", "xs.clear()\nlet n: i64 = a", &NONE[..]),
                ("1", "(a, _)", "let wrong: bool = a", &["E0401"][..]),
                ("mk()", "(_, n)", "xs.clear()\nuse(n)", &NONE[..]),
                ("mk()", "(u, _)", "take(u)", &["E0702"][..]),
            ] {
                for (setup, item) in [
                    (String::new(), format!("xs.{lookup}{unwrap}")),
                    (
                        format!("let r = {access}xs\nlet alias = r"),
                        format!("alias.{lookup}{unwrap}"),
                    ),
                    (
                        format!("let result = xs.{lookup}\nlet alias = result"),
                        format!("alias{unwrap}"),
                    ),
                    (
                        format!("let item = xs.{lookup}{unwrap}"),
                        "item".to_string(),
                    ),
                ] {
                    let source = format!(
                        "fn pairs<T>(value: T) List<(T, i64)> = [(value, 0)]
                         fn f() {{
                             var xs = pairs({first})
                             {setup}
                             let {pat} = {item}
                             {tail}
                         }}"
                    );
                    assert_eq!(codes(&source), expected, "{source}");
                }
            }
        }
    }
}

#[test]
fn checked_list_tuple_lookup_patterns_keep_access_and_loans() {
    for (access, lookup, mutation, conflict) in [
        ("&", "first()", &["E0301"][..], "E0709"),
        ("&", "get(0)", &["E0301"][..], "E0709"),
        ("&", "last()", &["E0301"][..], "E0709"),
        ("&mut ", "getMut(0)", &NONE[..], "E0708"),
    ] {
        for (action, expected) in [
            ("show(u)\nuse(n)", &NONE[..]),
            ("bump(u)", mutation),
            ("take(u)", &["E0702"][..]),
            ("xs.clear()\nshow(u)", &[conflict][..]),
        ] {
            for statement in [
                format!("match alias.{lookup}! {{ (u, n) => {{ {action} }} }}"),
                format!("if let (u, n) = alias.{lookup}.unwrap() {{ {action} }}"),
                format!("while let Some((u, n)) = alias.{lookup} {{ {action}\nbreak }}"),
            ] {
                let source = format!(
                    "fn f(input: List<(User, i64)>) {{
                        var xs = input
                        let r = {access}xs
                        let alias = r
                        {statement}
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn unchecked_local_tuple_lookup_patterns_still_require_copy_evidence() {
    for source in [
        "fn f(xs: List<(i64, i64)>) { let (a, _) = xs.get(true)! }",
        "fn singleton<T>(x: T) List<T> = [x]
         fn f() { let (a, _) = singleton((1, 2)).first()! }",
        "struct List<T> { value: i64 }
         impl<T> List<T> { fn first(self: &List<T>) &i64 = &self.value }
         fn f(xs: List<(i64, i64)>) { let (a, _) = xs.first() }",
    ] {
        assert_eq!(codes(source), ["E0702"], "{source}");
    }
}

#[test]
fn unchecked_borrowed_tuple_patterns_keep_source_loans() {
    for (init, scrutinee) in [
        ("var xs = input", "xs.get(true)!"),
        ("var xs = []\nxs.push((1, 2))\nlet r = &xs[0]", "r"),
    ] {
        for (action, expected) in [
            ("use(a)\nuse(n)\nxs.clear()", &NONE[..]),
            ("xs.clear()\nuse(a)\nuse(n)", &["E0709"][..]),
        ] {
            for statement in [
                format!("match {scrutinee} {{ (a, n) => {{ {action} }} }}"),
                format!("if let (a, n) = {scrutinee} {{ {action} }}"),
                format!("while let (a, n) = {scrutinee} {{ {action}\nbreak }}"),
            ] {
                let source = format!(
                    "fn f(input: List<(i64, i64)>) {{
                        {init}
                        {statement}
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_tuple_match_owned_and_unresolved_controls() {
    for (pattern, action, expected) in [
        ("(u, _)", "take(u)", &NONE[..]),
        ("(u, _)", "take(u)\ntake(u)", &["E0701"][..]),
    ] {
        for statement in [
            format!("match p {{ {pattern} => {{ {action} }} }}"),
            format!("if let {pattern} = p {{ {action} }}"),
        ] {
            let source = format!("fn f(p: (User, i64)) {{ {statement} }}");
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
    assert_eq!(
        codes("fn f(p: &(User, i64)) { let (u, n) = p\nshow(u)\nuse(n) }"),
        ["E0702"]
    );
    assert_eq!(codes("fn f<T>(p: &T) { match p { (u, _) => {} } }"), NONE);
    for (value, ty, expected) in [("1", "i64", &NONE[..]), ("mk()", "User", &["E0702"][..])] {
        let source = format!(
            "fn pairs<T>(x: T) List<(T, i64)> = [(x, 0)]
             fn f() {{
                 if let (a, n) = pairs({value}).iter().next()! {{ use(n)\nlet owned: {ty} = a }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_tuple_views_reborrow_for_local_lambda_parameters() {
    for (setup, action, expected) in [
        (
            "let callback = (x: &User) => show(x)",
            "callback(u)",
            &NONE[..],
        ),
        (
            "let callback = (x: &User) => show(x)\nlet alias = callback",
            "alias(u)",
            &NONE[..],
        ),
        (
            "let callback = (x: User) => take(x)",
            "callback(u)",
            &["E0702"][..],
        ),
        (
            "let callback: fn(&User) void = (x: &User) => show(x)",
            "callback(u)",
            &NONE[..],
        ),
        ("let callback = show", "callback(u)", &NONE[..]),
        (
            "let callback = (x: &User) => mk()",
            "let result = callback(u)\ntake(result)",
            &NONE[..],
        ),
        (
            "let callback: fn(&User) &User = (x: &User) => x",
            "show(callback(u))",
            &NONE[..],
        ),
    ] {
        let source = format!(
            "fn f(input: List<(User, i64)>, cb: fn(&User) void) {{
                {setup}
                for (u, _) in input.iter() {{ cb(u)\n{action} }}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_tuple_lambda_owned_and_reference_result_loans() {
    for (callback, tail, expected) in [
        ("(x: &User) => mk()", "xs.clear()\ntake(result)", &NONE[..]),
        ("(x: &User) => x", "show(result)\nxs.clear()", &NONE[..]),
        (
            "(x: &User) => x",
            "xs.clear()\nshow(result)",
            &["E0709"][..],
        ),
    ] {
        let source = format!(
            "fn f(input: List<(User, i64)>) {{
                var xs = input
                let callback = {callback}
                match xs.iter().next()! {{
                    (u, _) => {{
                        let result = callback(u)
                        {tail}
                    }}
                }}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_tuple_match_reference_slots_and_loop_backedges() {
    for (outer, slot, expected) in [
        ("&", "&User", &["E0301"][..]),
        ("&mut ", "&User", &["E0301"][..]),
        ("&", "&mut User", &["E0301"][..]),
        ("&mut ", "&mut User", &NONE[..]),
    ] {
        let source = format!(
            "fn f(it: Iter<{outer}({slot}, i64)>) {{
                while let Some((u, n)) = it.next() {{ show(u)\nuse(n)\nbump(u) }}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_borrowed_nested_copy_tuple_match_releases_loan() {
    let source = "fn f(input: List<((i64, bool), User)>) {
        var xs = input
        match xs.iter().next()! {
            (pair, _) => {
                xs.clear()
                use(pair.0)
            }
        }
    }";
    assert_eq!(codes(source), NONE);
}

#[test]
fn checked_tuple_view_reborrows_for_contextually_typed_lambda() {
    for (signature, body, use_result, expected) in [
        ("fn(&User) void", "show(x)", "alias(u)", &NONE[..]),
        ("fn(User) void", "take(x)", "alias(u)", &["E0702"][..]),
        (
            "fn(&User) User",
            "mk()",
            "let result = alias(u)\nxs.clear()\ntake(result)",
            &NONE[..],
        ),
        (
            "fn(&User) &User",
            "x",
            "let result = alias(u)\nshow(result)\nxs.clear()",
            &NONE[..],
        ),
        (
            "fn(&User) &User",
            "x",
            "let result = alias(u)\nxs.clear()\nshow(result)",
            &["E0709"][..],
        ),
    ] {
        for source_view in [
            format!("match xs.iter().next()! {{ (u, _) => {{ {use_result} }} }}"),
            format!("let pair = xs.iter().next()!\nlet u = pair.0\n{use_result}"),
        ] {
            let source = format!(
                "fn f(input: List<(User, i64)>) {{
                    var xs = input
                    let callback: {signature} = (x) => {body}
                    let alias = callback
                    {source_view}
                }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_tuple_callback_parameter_preserves_borrowed_projection() {
    for (access, expected) in [("&", &["E0301"][..]), ("&mut ", &NONE[..])] {
        let source = format!(
            "fn f(it: Iter<{access}(User, i64)>) {{
                let callback: fn({access}(User, i64)) void = pair => {{
                    let u = pair.0
                    show(u)
                    bump(u)
                }}
                let alias = callback
                alias(it.next()!)
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn borrowed_tuple_lambda_patterns_preserve_slot_access_and_loans() {
    for (adapter, tail, expected) in [
        (
            "iter().filter(pred: (((u,n)) => u.name.len() > 0 && n == 0))",
            "",
            &NONE[..],
        ),
        (
            "iter().filter(pred: ((u,_)) => { take(u)\ntrue })",
            "",
            &["E0702"][..],
        ),
        (
            "iter().filter(((u,n)) => u.name.len() > 0 && n == 0)",
            "print(it.count())",
            &NONE[..],
        ),
        (
            "iter().map(((u,n)) => n)",
            "let result = it.next()!\nxs.clear()\nuse(result)",
            &NONE[..],
        ),
        (
            "iter().map(((_,n)) => n)",
            "let result = it.next()!\nxs.clear()\nuse(result)",
            &NONE[..],
        ),
        (
            "iter().map(((u,n)) => u.nameRef())",
            "let result = it.next()!\nprint(result)\nxs.clear()",
            &NONE[..],
        ),
        (
            "iter().map(((u,n)) => u.nameRef())",
            "let result = it.next()!\nxs.clear()\nprint(result)",
            &["E0709"][..],
        ),
        ("iter().inspect(((u,_)) => bump(u))", "", &["E0301"][..]),
        ("iterMut().inspect(((u,_)) => bump(u))", "", &NONE[..]),
        ("iter().inspect(((u,_)) => take(u))", "", &["E0702"][..]),
        ("intoIter().inspect(((u,_)) => take(u))", "", &NONE[..]),
        ("iter().inspect((({name, ..},_)) => ())", "", &["E0702"][..]),
        ("intoIter().inspect((({name, ..},_)) => ())", "", &NONE[..]),
    ] {
        let source = format!(
            "fn f(input: List<(User, i64)>) {{
                var xs = input
                let it = xs.{adapter}
                {tail}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn unresolved_fold_slots_keep_result_type_without_retaining_input_loans() {
    for (args, expected) in [
        ("init: seed, callback: (a,x) => a", &["E0709"][..]),
        ("wrong: seed, callback: (a,x) => a", NONE.as_slice()),
        (
            "init: seed, callback: (a,x) => a, ...opaque",
            NONE.as_slice(),
        ),
    ] {
        let source = format!(
            r#"fn f(input: String, opaque: List<i64>) {{
                var s = input
                let seed = s.trim()
                let result: &str = [1].fold({args})
                s.push("x")
                print(result)
            }}"#
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_iterator_extraction_rejects_owned_referent_moves() {
    for access in ["&", "&mut "] {
        for extraction in [
            "take(it.next().unwrap())",
            "let x = it.next().unwrap()\ntake(x)",
            "let x = it.next()!\ntake(x)",
            "if let Some(x) = it.next() { take(x) }",
            "let x = it.rev().next().unwrap()\ntake(x)",
            "let option = it.next()\nlet alias = option\ntake(alias.unwrap())",
        ] {
            let source = format!("fn f(it: Iter<{access}User>) {{ {extraction} }}");
            assert_eq!(codes(&source), ["E0702"], "{source}");
        }
    }
}

#[test]
fn checked_iterator_extraction_preserves_access_and_last_use() {
    for (binding, aliases) in [
        ("let x = it.next()!", ""),
        ("let x = it.next().unwrap()", ""),
        (
            "let x = option.unwrap()",
            "let result = it.next()\nlet option = result",
        ),
        ("if let Some(x) = option", "let option = it.next()"),
    ] {
        for (iter, action, expected) in [
            ("iter", "xs.push(mk())\nshow(x)", &["E0709"][..]),
            ("iter", "show(x)\nxs.push(mk())", &NONE[..]),
            ("iter", "x.age = 1", &["E0301"][..]),
            ("iterMut", "xs.push(mk())\nbump(x)", &["E0708"][..]),
            (
                "iterMut",
                "x.age = 1\nbump(x)\nbump(x)\nxs.push(mk())",
                &NONE[..],
            ),
            (
                "iterMut",
                "let moved = x\nshow(x)\nshow(moved)",
                &["E0701"][..],
            ),
        ] {
            let rest = if binding.starts_with("if") {
                format!("{binding} {{ {action} }}")
            } else {
                format!("{binding}\n{action}")
            };
            let source = format!("var xs = users()\nlet it = xs.{iter}()\n{aliases}\n{rest}");
            assert_eq!(body(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_iterator_extraction_distinguishes_owned_items_and_scalar_reads() {
    for extraction in ["it.next()!", "it.next().unwrap()"] {
        let source = format!(
            "var xs = ints()
             let it = xs.iterMut()
             let item = {extraction}
             let number: i64 = item
             let second: i64 = item
             xs.push(number + second)"
        );
        assert_eq!(body(&source), NONE, "{source}");
        let source = format!(
            "var xs = ints()
             let it = xs.iterMut()
             let number: i64 = {extraction}
             xs.push(number)"
        );
        assert_eq!(body(&source), NONE, "{source}");
        let source = format!("fn f(it: Iter<User>) {{ let x = {extraction}\ntake(x)\ntake(x) }}");
        assert_eq!(codes(&source), ["E0701"], "{source}");
        let source = format!("fn f(it: Iter<&i64>) {{ let wrong: bool = {extraction} }}");
        assert_eq!(codes(&source), ["E0401"], "{source}");
    }
    assert_eq!(
        codes("fn f(it: Iter<&mut User>) User = it.next().unwrap()"),
        ["E0702"]
    );
    assert_eq!(
        codes("fn f(it: Iter<&User>) { bump(it.next().unwrap()) }"),
        ["E0301"]
    );
    assert_eq!(
        codes("fn f(it: Iter<&mut User>) { bump(it.next().unwrap()) }"),
        NONE
    );
    assert_eq!(
        codes(
            "impl User { fn consume(self: User) {} }
             fn f(it: Iter<&mut User>) { it.next().unwrap().consume() }"
        ),
        ["E0702"]
    );
}

#[test]
fn checked_for_items_reject_owned_transfer_and_preserve_reborrows() {
    for (iterable, pattern) in [
        ("xs.iter()", "u"),
        ("xs.iter().rev()", "u"),
        ("cursor", "u"),
        ("xs.iter().enumerate().enumerate()", "(_, (_, u))"),
        ("&xs", "u"),
    ] {
        for (action, expected) in [
            ("take(u)", &["E0702"][..]),
            ("let alias = u\ntake(alias)", &["E0702"][..]),
            ("let alias = u\nshow(alias)\nshow(u)", &NONE[..]),
            ("bump(u)", &["E0301"][..]),
        ] {
            let source = format!(
                "let xs = users()\nlet cursor = xs.iter()\nfor {pattern} in {iterable} {{ {action} }}"
            );
            assert_eq!(body(&source), expected, "{source}");
        }
    }
    for (iterable, action, expected) in [
        ("xs.iterMut()", "bump(u)\nbump(u)", &NONE[..]),
        (
            "xs.iterMut()",
            "let alias = u\nshow(u)\nshow(alias)",
            &["E0701"][..],
        ),
        ("xs.iterMut()", "take(u)", &["E0702"][..]),
        ("&mut xs", "bump(u)\nbump(u)", &NONE[..]),
        ("&mut xs", "take(u)", &["E0702"][..]),
        ("xs", "take(u)", &NONE[..]),
        ("xs.intoIter()", "take(u)", &NONE[..]),
        ("xs.intoIter()", "take(u)\ntake(u)", &["E0701"][..]),
    ] {
        let source = format!("var xs = users()\nfor u in {iterable} {{ {action} }}");
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_for_item_loans_and_scope() {
    for (tail, expected) in [
        ("show(saved)\nxs.clear()", &NONE[..]),
        ("xs.clear()\nshow(saved)", &["E0709"][..]),
    ] {
        let source = format!(
            "fn f(fallback: &User) {{
                var xs = users()
                var saved = fallback
                for u in xs.iter() {{ let alias = u
                    saved = alias
                    break }}
                {tail}
            }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    assert_eq!(
        body(
            "var xs = users()\nlet u = 0\nfor (n, u) in xs.iter().enumerate() { use(n)\nshow(u) }\nxs.clear()\nuse(u)"
        ),
        NONE
    );
}

#[test]
fn checked_filter_map_reference_results_reject_owned_transfer() {
    for (producer, action, expected) in [
        ("iter", "take(it.next().unwrap())", &["E0702"][..]),
        ("iterMut", "take(it.next()!)", &["E0702"][..]),
        ("iter", "bump(it.next().unwrap())", &["E0301"][..]),
        (
            "iterMut",
            "let v = it.next().unwrap()\nbump(v)\nbump(v)",
            &NONE[..],
        ),
        (
            "iterMut",
            "let v = it.next()!\nlet alias = v\nshow(v)\nshow(alias)",
            &["E0701"][..],
        ),
        ("iter", "for v in it { take(v) }", &["E0702"][..]),
        ("iterMut", "for v in it { bump(v) }", &NONE[..]),
        (
            "iter",
            "let v = it.next()!\nxs.clear()\nshow(v)",
            &["E0709"][..],
        ),
        (
            "iterMut",
            "let v = it.next().unwrap()\nxs.clear()\nbump(v)",
            &["E0708"][..],
        ),
        (
            "iterMut",
            "let v = it.next().unwrap()\nbump(v)\nxs.clear()",
            &NONE[..],
        ),
    ] {
        let source = format!(
            "var xs = users()
             let cursor = xs.{producer}()
             let mapped = cursor.filterMap((x => {{ let alias = x
                 Some(alias) }}))
             let it = mapped.rev()
             {action}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_filter_map_owned_results_do_not_keep_item_loans() {
    for (result, action, expected) in [
        ("mk()", "xs.clear()\ntake(v)", &NONE[..]),
        ("mk()", "take(v)\ntake(v)", &["E0701"][..]),
        ("x.age", "xs.clear()\nuse(v)\nuse(v)", &NONE[..]),
    ] {
        let source = format!(
            "var xs = users()
             let it = xs.iter().filterMap(x => Some({result}))
             let v = it.next().unwrap()
             {action}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_filter_map_payload_retains_the_callback_source() {
    for (actions, expected) in [
        ("xs.clear()\nshow(v)\nowner.age = 1", &NONE[..]),
        ("owner.age = 1\nshow(v)", &["E0709"][..]),
    ] {
        let source = format!(
            "var xs = users()
             var owner = mk()
             let captured = &owner
             let it = xs.iter().filterMap(x => Some(captured))
             let v = it.next().unwrap()
             {actions}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_scalar_loop_assignment_copies_into_owned_binding() {
    let results = ["iter", "iterMut"].map(|iter| {
        let source = format!(
            "var xs = [1]
             var saved = 0
             for n in xs.{iter}() {{ saved = n }}
             xs.push(2)
             use(saved)"
        );
        body(&source)
    });
    assert_eq!(results, [Vec::<&str>::new(), Vec::new()]);
}

#[test]
fn checked_scalar_loop_assignment_alias_and_active_cursor() {
    for (iter, conflict) in [("iter", "E0709"), ("iterMut", "E0708")] {
        for (inside, expected) in [("", &NONE[..]), ("xs.push(2)", &[conflict][..])] {
            let source = format!(
                "var xs = [1]
                 var saved: i64 = 0
                 let n = 3
                 for n in xs.{iter}() {{
                     let alias = n
                     saved = (alias)
                     use(alias)
                     {inside}
                 }}
                 xs.push(3)
                 use(saved)
                 use(n)"
            );
            assert_eq!(body(&source), expected, "{source}");
        }
    }
    assert_eq!(
        body(
            "var xs = users()\nvar saved = 0\nfor row in xs.iterMut() { saved = row.age }\nxs.clear()\nuse(saved)"
        ),
        NONE
    );
}

#[test]
fn checked_scalar_loop_assignment_preserves_reference_and_unresolved_destinations() {
    for (iter, reference, conflict) in [
        ("iter", "&seed", "E0709"),
        ("iterMut", "&mut seed", "E0708"),
    ] {
        for (use_first, expected) in [(true, &NONE[..]), (false, &[conflict][..])] {
            let tail = if use_first {
                "useRef(saved)\nxs.push(2)"
            } else {
                "xs.push(2)\nuseRef(saved)"
            };
            let source = format!(
                "var xs = [1]
                 var seed = 0
                 var saved = {reference}
                 for n in xs.{iter}() {{ saved = n }}
                 {tail}"
            );
            assert_eq!(body(&source), expected, "{source}");
        }
    }
    assert_eq!(
        body(
            "var xs = [1]\nvar saved = 0.opaque()\nfor n in xs.iter() { saved = n }\nxs.push(2)\nuse(saved)"
        ),
        ["E0709", "E0713"]
    );
    assert_eq!(
        body(
            "var xs = users()\nlet seed = mk()\nvar saved = &seed\nfor item in xs.iter() { saved = item }\nxs.clear()\nshow(saved)"
        ),
        ["E0709"]
    );
    assert_eq!(
        body(
            "var xs = users()\nvar saved = mk()\nfor item in xs.intoIter() { saved = item\ntake(item) }\ntake(saved)"
        ),
        ["E0701"]
    );
}

#[test]
fn checked_flat_map_inner_iterator_rejects_owned_transfer() {
    for (result, action, expected) in [
        (
            "borrowed.iter()",
            "take(it.next().unwrap())",
            &["E0702"][..],
        ),
        ("borrowed.iter()", "bump(it.next()!)", &["E0301"][..]),
        (
            "borrowed.iter()",
            "for item in it { take(item) }",
            &["E0702"][..],
        ),
        (
            "borrowed.iter()",
            "for item in it { show(item) }",
            &NONE[..],
        ),
        (
            "{ let alias = borrowed.iter()\n alias }",
            "let item = it.next()!\ninner.clear()\nshow(item)",
            &["E0709"][..],
        ),
        (
            "{ let alias = borrowed.iter()\n alias }",
            "let item = it.next().unwrap()\nouter.clear()\nshow(item)\ninner.clear()",
            &NONE[..],
        ),
        (
            "[mk()]",
            "let item = it.next().unwrap()\nouter.clear()\ntake(item)",
            &NONE[..],
        ),
        (
            "[mk()]",
            "let item = it.next().unwrap()\ntake(item)\ntake(item)",
            &["E0701"][..],
        ),
        (
            "[1]",
            "let value = it.next()!\nouter.clear()\nuse(value)\nuse(value)",
            &NONE[..],
        ),
    ] {
        let source = format!(
            "var outer = ints()
             var inner = users()
             let borrowed = &inner
             let mapped = outer.iter().flatMap((n => {result}))
             let it = mapped.rev()
             {action}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_flat_map_scope_rejects_inner_cursor_borrowing_a_callback_local() {
    assert_eq!(
        body(
            "let outer = ints()\nlet it = outer.iter().flatMap(n => { let inner = users()\ninner.iter() })\nshow(it.next()!)"
        ),
        ["E0707"]
    );
}

#[test]
fn flat_map_list_with_reference_elements_keeps_the_existing_source_loan() {
    for (action, expected) in [
        ("xs.clear()\nshow(item)", &["E0709"][..]),
        ("show(item)\nxs.clear()", &NONE[..]),
    ] {
        let source = format!(
            "var xs = users()
             let alias = &xs
             let item = alias.iter().flatMap(x => [x]).next()!
             {action}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_borrowed_option_cannot_supply_an_owned_payload() {
    for (setup, scrutinee, conflict) in [
        ("", "&value", "E0709"),
        (
            "let reference: &Option<User> = &value\nlet option_alias = reference",
            "option_alias",
            "E0709",
        ),
        ("", "&mut value", "E0708"),
        (
            "let reference: &mut Option<User> = &mut value",
            "reference",
            "E0708",
        ),
    ] {
        for (form, close) in [
            (
                format!("match {scrutinee} {{ Some(item) => {{"),
                "}, None => {} }",
            ),
            (format!("if let Some(item) = {scrutinee} {{"), "}"),
            (
                format!("while let Some(item) = {scrutinee} {{"),
                "\nbreak }",
            ),
        ] {
            for (action, expected) in [
                ("take(item)", &["E0702"][..]),
                ("let alias = item\ntake(alias)", &["E0702"][..]),
                ("let alias = item\nshow(alias)", &NONE[..]),
                (
                    "value = None\nlet alias = item\nshow(alias)",
                    &[conflict][..],
                ),
                ("let alias = item\nshow(alias)\nvalue = None", &NONE[..]),
            ] {
                let source = format!(
                    "var value: Option<User> = Some(mk())
                     let item = 0
                     {setup}
                     {form} {action} {close}
                     use(item)"
                );
                assert_eq!(body(&source), expected, "{source}");
            }
        }
    }
    assert_eq!(
        body(
            "let value: Option<User> = Some(mk())\nmatch value { Some(item) => take(item), None => {} }"
        ),
        NONE
    );
    assert_eq!(
        body(
            "let owner = mk()\nlet value: Option<&User> = Some(&owner)\nmatch value { Some(item) => show(item), None => {} }"
        ),
        NONE
    );
}

#[test]
fn checked_rebound_map_payload_loans_use_the_current_source() {
    for (reference, method, conflict) in [("&", "get", "E0709"), ("&mut ", "getMut", "E0708")] {
        for (extract, before, after, expected) in [
            (
                format!("let item = chosen.{method}(0)!"),
                "old.clear()",
                "current.clear()",
                &NONE[..],
            ),
            (
                format!("let item = chosen.{method}(0).unwrap()"),
                "current.clear()",
                "",
                &[conflict][..],
            ),
            (
                format!("let item = chosen.{method}(0).unwrap()"),
                "",
                "current.clear()",
                &NONE[..],
            ),
        ] {
            let source = format!(
                "fn f(a: Map<i64, User>, b: Map<i64, User>) {{
                     var old = a
                     var current = b
                     var chosen: {reference}Map<i64, User> = {reference}old
                     chosen = {reference}current
                     {extract}
                     {before}
                     show(item)
                     {after}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
        let source = format!(
            "fn f(a: Map<i64, User>, b: Map<i64, User>) {{
                 var old = a
                 var current = b
                 var chosen: {reference}Map<i64, User> = {reference}old
                 chosen = {reference}current
                 if let Some(item) = chosen.{method}(0) {{
                     current.clear()
                     show(item)
                 }}
             }}"
        );
        assert_eq!(codes(&source), [conflict], "{source}");
    }
}

#[test]
fn checked_rebound_map_copy_and_exclusive_access() {
    let source = "fn f(a: Map<i8, i64>, b: Map<i8, i64>) {
        var old = a
        var current = b
        var chosen: &mut Map<i8, i64> = &mut old
        chosen = &mut current
        let n = chosen.get(127)!
        current.clear()
        use(n)
    }";
    assert_eq!(codes(source), NONE);
    let source = "fn f(a: Map<i8, User>, b: Map<i8, User>) {
        var old = a
        var current = b
        var chosen: &mut Map<i8, User> = &mut old
        chosen = &mut current
        let item = chosen.getMut(127).unwrap()
        item.age = 1
        bump(item)
        current.clear()
    }";
    assert_eq!(codes(source), NONE);
}

#[test]
fn checked_rebound_map_tuple_keeps_the_current_source_loan() {
    let source = |before: &str, after: &str| {
        format!(
            "fn f(a: Map<i8, (User, i64)>, b: Map<i8, (User, i64)>) {{
             var old = a
             var current = b
             var chosen: &mut Map<i8, (User, i64)> = &mut old
             chosen = &mut current
             if let Some((item, count)) = chosen.getMut(127) {{
                 {before}
                 bump(item)
                 use(count)
                 {after}
             }}
         }}"
        )
    };
    assert_eq!(codes(&source("old.clear()", "current.clear()")), NONE);
    assert_eq!(codes(&source("current.clear()", "")), ["E0708"]);
}

#[test]
fn checked_map_stable_borrow_still_keeps_its_original_source() {
    for (inside, expected) in [
        ("original.clear()\nshow(item)", &["E0709"][..]),
        ("show(item)\noriginal.clear()", &NONE[..]),
    ] {
        let source = format!(
            "fn f(input: Map<i64, User>) {{
                 var original = input
                 let stable = &original
                 let alias = stable
                 let item = alias.get(0).unwrap()
                 {inside}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_option_reference_parameter_rejects_owned_transfer() {
    for access in ["&", "&mut "] {
        for (start, end) in [
            ("match opt { Some(item) => {", "}, _ => {} }"),
            ("if let Some(item) = opt {", "}"),
            ("while let Some(item) = opt {", "\nbreak }"),
        ] {
            for (action, expected) in [
                ("take(item)", &["E0702"][..]),
                ("let alias = item\ntake(alias)", &["E0702"][..]),
                (
                    "let alias = item\nlet n: i64 = alias.age\nuse(n)",
                    &NONE[..],
                ),
                (
                    "bump(item)",
                    if access == "&" {
                        &["E0301"][..]
                    } else {
                        &NONE[..]
                    },
                ),
            ] {
                let source = format!(
                    "fn f(opt: {access}Option<User>) {{
                        let item = 1
                        {start} {action} {end}
                        use(item)
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_option_reference_parameter_anchors_payload_last_use_to_the_holder() {
    for (scrutinee, conflict, use_payload) in [
        ("opt", "E0708", "bump(item)"),
        ("&opt", "E0709", "show(item)"),
        ("&mut opt", "E0708", "bump(item)"),
    ] {
        for (before, after, expected) in [
            ("write(opt)", "", &[conflict][..]),
            ("", "write(opt)", &NONE[..]),
        ] {
            let source = format!(
                "fn write(opt: &mut Option<User>) {{}}
                 fn f(opt: &mut Option<User>) {{
                     if let Some(item) = {scrutinee} {{
                         {before}
                         {use_payload}
                         {after}
                     }}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
    assert_eq!(
        codes(
            "fn read(opt: &Option<User>) {}\nfn f(opt: &mut Option<User>) { let moved = opt\n read(opt)\nread(moved) }"
        ),
        ["E0701"]
    );
    assert_eq!(
        codes(
            "fn f(opt: &Option<User>) { let alias = opt\nif let Some(item) = alias { take(item) } }"
        ),
        ["E0702"]
    );
    for (first, conflict, use_first) in [
        ("opt", "E0708", "bump(first)"),
        ("&opt", "E0709", "show(first)"),
    ] {
        let source = format!(
            "fn f(opt: &mut Option<User>) {{
                 if let Some(first) = {first} {{
                     if let Some(second) = opt {{ bump(second) }}
                     {use_first}
                 }}
             }}"
        );
        assert_eq!(codes(&source), [conflict], "{source}");
    }
}

#[test]
fn checked_filter_map_option_join_cannot_supply_owned_payload() {
    for (producer, yes, no, action, expected) in [
        (
            "iter",
            "Some(x)",
            "None",
            "take(it.next().unwrap())",
            &["E0702"][..],
        ),
        (
            "iter",
            "None",
            "Some(x)",
            "for item in it { take(item) }",
            &["E0702"][..],
        ),
        (
            "iter",
            "Some(x)",
            "Some(x)",
            "bump(it.next()!)",
            &["E0301"][..],
        ),
        (
            "iterMut",
            "Some(x)",
            "None",
            "let item = it.next()!\nbump(item)\nbump(item)",
            &NONE[..],
        ),
        (
            "iterMut",
            "None",
            "Some(x)",
            "take(it.next()!)",
            &["E0702"][..],
        ),
        (
            "iterMut",
            "Some(x)",
            "Some(x)",
            "for item in it { bump(item) }",
            &NONE[..],
        ),
        (
            "iter",
            "Some(x)",
            "None",
            "let item = it.next().unwrap()\nxs.clear()\nshow(item)",
            &["E0709"][..],
        ),
        (
            "iterMut",
            "None",
            "Some(x)",
            "let item = it.next().unwrap()\nxs.clear()\nbump(item)",
            &["E0708"][..],
        ),
        (
            "iterMut",
            "Some(x)",
            "None",
            "let item = it.next().unwrap()\nbump(item)\nxs.clear()",
            &NONE[..],
        ),
        (
            "iter",
            "Some(x.age)",
            "None",
            "let item = it.next().unwrap()\nxs.clear()\nuse(item)\nuse(item)",
            &NONE[..],
        ),
        (
            "iter",
            "None",
            "Some(mk())",
            "let item = it.next().unwrap()\nxs.clear()\ntake(item)",
            &NONE[..],
        ),
        (
            "iter",
            "Some(mk())",
            "None",
            "let item = it.next().unwrap()\ntake(item)\ntake(item)",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "var xs = users()
             let it = xs.{producer}().filterMap(x => if x.age == 0 {{ {yes} }} else {{ {no} }})
             {action}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn checked_filter_map_option_join_retains_branch_sources() {
    for (actions, expected) in [
        ("xs.clear()\nshow(item)", &["E0709"][..]),
        ("owner.age = 2\nshow(item)", &["E0709"][..]),
        ("show(item)\nxs.clear()\nowner.age = 2", &NONE[..]),
    ] {
        let source = format!(
            "var xs = users()
             var owner = mk()
             let captured = &owner
             let it = xs.iter().filterMap(x => if x.age == 0 {{ Some(x) }} else {{ Some(captured) }})
             let item = it.next().unwrap()
             {actions}"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
    assert_eq!(
        body(
            "let xs = ints()\nlet it = xs.iter().filterMap(x => if true { let local = mk()\nSome(&local) } else { None })\nshow(it.next()!)"
        ),
        ["E0707"]
    );
}

#[test]
fn checked_for_struct_patterns_require_copyable_borrowed_fields() {
    for (pattern, iterable, action, expected) in [
        ("{name: x, ..}", "xs.iter()", "print(x)", &["E0702"][..]),
        ("{name: x, ..}", "xs.iterMut()", "", &["E0702"][..]),
        ("{name: x, ..}", "&xs", "", &["E0702"][..]),
        ("{name: x, ..}", "&mut xs", "", &["E0702"][..]),
        (
            "(_, {name: x, ..})",
            "xs.iter().enumerate()",
            "",
            &["E0702"][..],
        ),
        ("{age: x, ..}", "xs.iter()", "use(x)\nuse(x)", &NONE[..]),
        ("{age: x, ..}", "xs.iterMut()", "use(x)", &NONE[..]),
        ("{name: x, ..}", "xs.intoIter()", "takeName(x)", &NONE[..]),
        (
            "{name: x, ..}",
            "xs",
            "takeName(x)\ntakeName(x)",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "fn takeName(name: String) {{}}
             fn f() {{
                 var xs = users()
                 for {pattern} in {iterable} {{ {action} }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_for_struct_copies_keep_loop_scope_and_cursor_loans() {
    for (iterable, inside, expected) in [
        ("xs.iter()", "", &NONE[..]),
        ("xs.iterMut()", "", &NONE[..]),
        ("xs.iter()", "xs.clear()", &["E0709"][..]),
        ("xs.iterMut()", "xs.clear()", &["E0708"][..]),
    ] {
        let source = format!(
            "var xs = users()
             let x = 0
             var saved = x
             for {{age: x, ..}} in {iterable} {{ saved = x
                 {inside}
             }}
             xs.clear()
             use(x)
             use(saved)"
        );
        assert_eq!(body(&source), expected, "{source}");
    }
}

#[test]
fn borrowed_loop_struct_fields_can_be_explicitly_borrowed_from_the_item() {
    for (iterable, body, expected) in [
        (
            "xs.iter()",
            "let name = &user.name\nshowName(name)",
            &NONE[..],
        ),
        (
            "xs.iterMut()",
            "let name = &user.name\nshowName(name)",
            &NONE[..],
        ),
        (
            "xs.iter()",
            "let name = &user.name\nxs.clear()\nshowName(name)",
            &["E0709"][..],
        ),
    ] {
        let source = format!(
            "fn showName(name: &String) {{}}
             fn f() {{
                 var xs = users()
                 for user in {iterable} {{ {body} }}
                 xs.clear()
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn borrowed_loop_nested_struct_field_patterns_bind_values() {
    for (pattern, action, expected) in [
        (
            "{person: {name: name, ..}, ..}",
            "print(name)",
            &["E0702"][..],
        ),
        ("{person: {age: age, ..}, ..}", "use(age)", &NONE[..]),
        ("{person: {name: _, ..}, ..}", "", &NONE[..]),
    ] {
        let source = format!(
            "struct Entry {{ person: User }}
             fn f(entries: List<Entry>) {{
                 for {pattern} in entries.iter() {{ {action} }}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_string_view_keeps_exclusive_parameter_borrowed() {
    for method in ["asStr", "trim"] {
        for (setup, receiver) in [("", "s"), ("let alias = s", "alias")] {
            for (first, second, expected) in [
                ("{receiver}.push(\"x\")", "print(view)", &["E0709"][..]),
                ("print(view)", "{receiver}.push(\"x\")", &NONE[..]),
            ] {
                let first = first.replace("{receiver}", receiver);
                let second = second.replace("{receiver}", receiver);
                let source = format!(
                    "fn f(s: &mut String) {{
                         {setup}
                         let view = {receiver}.{method}()
                         {first}
                         {second}
                    }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
    assert_eq!(
        codes(
            "fn f(input: String) { var s = input\nlet alias = &mut s\nlet v = alias.asStr()\ns.push(\"x\")\nprint(v) }"
        ),
        ["E0708"]
    );
}

#[test]
fn checked_string_owned_and_scalar_results_release_source_loans() {
    for method in ["toUpper", "toLower", "toString", "len", "isEmpty"] {
        let source = format!(
            "fn f(s: &mut String) {{
                let output = s.trim().{method}()
                s.push(\"x\")
                print(output)
            }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
    assert_eq!(
        codes(
            "fn consumeText(s: String) {}\nfn f(s: &mut String) { let text = s.toUpper()\nconsumeText(text)\nconsumeText(text) }"
        ),
        ["E0701"]
    );
}

#[test]
fn checked_string_exclusive_aliases_reborrow_until_last_use() {
    for binding in ["let a", "var a", "let a: &mut String", "var a: &mut String"] {
        for (action, expected) in [
            ("a.push(\"x\")\na.push(\"y\")", &NONE[..]),
            ("a.clear()\na.clear()", &NONE[..]),
            ("a.push(\"x\")\nprint(a.len())", &NONE[..]),
            ("s.push(\"x\")", &NONE[..]),
            ("print(a.len())\ns.push(\"x\")", &NONE[..]),
            (
                "let view = a.asStr()\nprint(view)\ns.push(\"x\")",
                &NONE[..],
            ),
            ("s.push(\"x\")\na.clear()", &["E0708"][..]),
            ("print(s.len())\na.clear()", &["E0708"][..]),
            (
                "let view = a.asStr()\ns.push(\"x\")\nprint(view)",
                &["E0708"][..],
            ),
            (
                "let b = a\nb.push(\"x\")\nb.clear()\ns.push(\"x\")",
                &NONE[..],
            ),
            (
                "let b = a\nlet view = b.trim()\ns.clear()\nprint(view)",
                &["E0708"][..],
            ),
            (
                "let b = a\nlet view = b.trim()\na.clear()\nprint(view)",
                &["E0708"][..],
            ),
        ] {
            let source = format!("fn f(s: &mut String) {{\n {binding} = s\n {action}\n}}");
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_string_typed_exclusive_aliases_compose() {
    for (action, expected) in [
        ("a.clear()\nlet b = s\nb.clear()\ns.clear()", &NONE[..]),
        ("let b = s\nb.clear()\na.clear()", &["E0708"][..]),
        ("write(s)\nwrite(s)\ns.clear()", &NONE[..]),
    ] {
        let source = format!(
            "fn write(s: &mut String) {{ s.clear() }}\nfn f(s: &mut String) {{\n let a: &mut String = s\n {action}\n}}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    for (action, expected) in [
        ("b.push(\"x\")\na.clear()\ns.clear()", &NONE[..]),
        ("a.clear()\nb.push(\"x\")", &["E0708"][..]),
        ("s.clear()\nb.push(\"x\")", &["E0708"][..]),
    ] {
        for (parent, child) in [("a", "b: &mut String"), ("a: &mut String", "b")] {
            let source = format!(
                "fn f(s: &mut String) {{\n let {parent} = s\n let {child} = a\n {action}\n}}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_string_by_value_transfer_still_moves() {
    for binding in ["", "let a: &mut String = s\n"] {
        let value = if binding.is_empty() { "s" } else { "a" };
        let source = format!(
            "fn f(s: &mut String) {{\n {binding}let pair = ({value}, 0)\n {value}.clear()\n}}"
        );
        assert_eq!(codes(&source), ["E0701"], "{source}");
    }
}

#[test]
fn checked_string_typed_alias_requires_matching_access_type_and_stability() {
    for (params, body, expected) in [
        ("s: &String", "let a: &mut String = &mut s", &["E0301"][..]),
        ("s: &mut i64", "let a: &mut String = s", &["E0401"][..]),
        (
            "s: &mut String",
            "let a: &mut i64 = s\ns.clear()",
            &["E0401", "E0701"][..],
        ),
        (
            "s: &mut String, t: &mut String",
            "var a: &mut String = s\na = t\na.clear()\ns.clear()",
            &NONE[..],
        ),
        (
            "s: &mut String, t: &mut String",
            "var a: &mut String = s\na = t\na.clear()",
            &NONE[..],
        ),
    ] {
        let source = format!("fn f({params}) {{\n{body}\n}}");
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_string_shared_aliases_keep_shared_access_until_last_use() {
    for ty in ["String", "str"] {
        for (body, expected) in [
            ("s.clear()", &NONE[..]),
            ("print(a.len())\ns.clear()", &NONE[..]),
            ("print(s.len())\nprint(a.len())", &NONE[..]),
            ("s.clear()\nprint(a.len())", &["E0709"][..]),
            ("a.clear()", &["E0301"][..]),
            ("let b = a\ns.clear()\nprint(b.len())", &["E0709"][..]),
            ("let b = a\nprint(b.len())\ns.clear()", &NONE[..]),
        ] {
            // str does not have a standard clear method.
            if ty == "str" && body == "a.clear()" {
                continue;
            }
            let source = format!("fn f(s: &mut String) {{\nlet a: &{ty} = s\n{body}\n}}");
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_string_rebindings_use_current_sources() {
    for binding in ["var a = s", "var a: &mut String = s"] {
        for (body, expected) in [
            ("a = t\ns.clear()\na.clear()\nt.clear()", &NONE[..]),
            ("s.clear()\na = t\na.clear()", &NONE[..]),
            ("a = t\nt.clear()\na.clear()", &["E0708"][..]),
            ("a = t\na = s\nt.clear()\na.clear()\ns.clear()", &NONE[..]),
            ("a = t\na = s\ns.clear()\na.clear()", &["E0708"][..]),
            (
                "let replacement = t\na = replacement\na.clear()\nt.clear()",
                &NONE[..],
            ),
            (
                "let replacement = t\na = replacement\nt.clear()\na.clear()",
                &["E0708"][..],
            ),
            (
                "let old = a\na = t\na.clear()\nold.clear()\ns.clear()",
                &NONE[..],
            ),
            ("let old = a\na = t\ns.clear()\nold.clear()", &["E0708"][..]),
            (
                "if flag { a = t }\na.clear()\ns.clear()\nt.clear()",
                &NONE[..],
            ),
            ("if flag { a = t }\ns.clear()\na.clear()", &["E0708"][..]),
            ("if flag { a = t }\nt.clear()\na.clear()", &["E0708"][..]),
            (
                "a = if flag { t } else { s }\nt.clear()\na.clear()",
                &["E0708"][..],
            ),
            (
                "a = if flag { t } else { s }\na.clear()\ns.clear()\nt.clear()",
                &NONE[..],
            ),
            (
                "let set = () => { a = t }\nset()\na.clear()\ns.clear()\nt.clear()",
                &NONE[..],
            ),
            (
                "let set = () => { a = t }\nset()\nt.clear()\na.clear()",
                &["E0708"][..],
            ),
        ] {
            let source = format!(
                "fn f(s: &mut String, t: &mut String, flag: bool) {{\n{binding}\n{body}\n}}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_string_rebinding_parameters_and_reference_results() {
    let fallback = "fn get(s: &mut String) &mut String = s
        fn f(s: &mut String, t: &mut String, flag: bool) {
            var a = s
            a = if flag { t } else { get(s) }
            a.clear()
            t.clear()
            s.clear()
        }";
    assert_eq!(codes(fallback), NONE);
    for (end, expected) in [
        ("a.clear()\ns.clear()", &NONE[..]),
        ("s.clear()\na.clear()", &["E0708"][..]),
    ] {
        let source = format!(
            "fn f(s: &mut String) {{\nvar text = \"\".toString()\nvar a: &mut String = &mut text\na = s\n{end}\n}}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
    for (source, expected) in [
        (
            "fn f(var s: &mut String, t: &mut String) { s = t\ns.clear()\nt.clear() }",
            &NONE[..],
        ),
        (
            "fn f(var s: &mut String, t: &mut String) { s = t\nt.clear()\ns.clear() }",
            &["E0708"][..],
        ),
        (
            "fn f(s: &mut String) &str { let a: &str = s\na }",
            &NONE[..],
        ),
        (
            "fn f(s: &mut String) &str { let a: &str = s\ns.clear()\na }",
            &["E0709"][..],
        ),
        (
            "fn f(s: &mut List<i64>, t: &mut List<i64>) { var a: &mut List<i64> = s\na = t\ns.push(1)\na.push(2)\nt.push(3) }",
            &NONE[..],
        ),
    ] {
        assert_eq!(codes(source), expected, "{source}");
    }
}

#[test]
fn checked_string_holders_infer_the_pointee_from_an_ordinary_local_borrow() {
    for (binding, use_holder, use_source, expected) in [
        ("var h = &mut own", "", "", &NONE[..]),
        ("var h = &mut own", "h.push(\"pre\")", "", &NONE[..]),
        (
            "var h: &mut String = &mut own",
            "h.push(\"pre\")",
            "",
            &NONE[..],
        ),
        ("var h = &mut own", "", "s.push(\"early\")", &["E0708"][..]),
        ("var h = &mut own", "", "print(s.len())", &["E0708"][..]),
        (
            "var h = &own",
            "print(h.len())",
            "print(s.len())",
            &NONE[..],
        ),
        (
            "var h: &String = &own",
            "",
            "s.push(\"early\")",
            &["E0709"][..],
        ),
    ] {
        let action = if binding.contains("&mut") {
            "h.push(\"x\")"
        } else {
            "print(h.len())"
        };
        let source = format!(
            "fn f(s: &mut String) {{
                 var own = \"a\".toString()
                 {binding}
                 {use_holder}
                 h = s
                 own.push(\"y\")
                 {use_source}
                 {action}
                 s.push(\"z\")
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_string_holders_reborrow_local_replacements_and_keep_old_aliases() {
    for (body, expected) in [
        ("h = &mut own\ns.clear()\nh.clear()\nown.clear()", &NONE[..]),
        ("h = &mut own\nown.clear()\nh.clear()", &["E0708"][..]),
        (
            "if flag { h = &mut own } else { h = t }\nown.clear()\nh.clear()",
            &["E0708"][..],
        ),
        (
            "if flag { h = &mut own } else { h = t }\nt.clear()\nh.clear()",
            &["E0708"][..],
        ),
        (
            "let a: &mut String = h\nh = &mut own\nh.clear()\na.clear()\ns.clear()",
            &NONE[..],
        ),
        (
            "let a: &mut String = h\nh = &mut own\ns.clear()\na.clear()",
            &["E0708"][..],
        ),
        (
            "h = &mut own\nlet a = h\nlet tuple = (a, 0)\na.clear()",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "fn f(s: &mut String, t: &mut String, flag: bool) {{
                 var own = \"a\".toString()
                 var h = s
                 {body}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_string_opaque_replacements_keep_ordinary_alias_method_access() {
    for binding in ["var h = s", "var h: &mut String = s"] {
        for alias in [
            "let a = h",
            "let a: &mut String = h",
            "let nested = h\nlet a = nested",
        ] {
            let source = format!(
                "fn pick(x: &mut String) &mut String = x
                 fn f(s: &mut String, t: &mut String) {{
                     {binding}
                     h = pick(t)
                     {alias}
                     a.push(\"x\")
                     a.push(\"y\")
                 }}"
            );
            assert_eq!(codes(&source), NONE, "{source}");
        }
    }
}

#[test]
fn checked_string_holder_methods_survive_opaque_local_and_parameter_replacements() {
    for init in ["&mut own", "s"] {
        for binding in ["var h", "var h: &mut String"] {
            for replace in ["t", "pick(t)"] {
                for (alias, recv) in [
                    ("", "h"),
                    ("let a = h\n", "a"),
                    ("let a: &mut String = h\nlet b = a\n", "b"),
                ] {
                    let source = format!(
                        "fn pick(t: &mut String) &mut String = t
                         fn f(s: &mut String, t: &mut String) {{
                             var own = \"a\".toString()
                             {binding} = {init}
                             h = {replace}
                             {alias}{recv}.push(\"x\")
                             {recv}.push(\"y\")
                             print({recv}.len())
                             own.push(\"z\")
                             s.push(\"z\")
                             t.push(\"z\")
                         }}"
                    );
                    assert_eq!(codes(&source), NONE, "{source}");
                }
            }
        }
    }
}

#[test]
fn checked_string_compatible_opaque_replacements_preserve_call_and_old_alias_loans() {
    for (body, expected) in [
        (
            "h = pick(t)\nlet a = h\nt.clear()\na.push(\"x\")",
            &["E0708"][..],
        ),
        (
            "h = pick(t)\nlet a = h\na.push(\"x\")\nt.clear()",
            &NONE[..],
        ),
        (
            "own.clear()\nh.push(\"x\")\nh = pick(t)\nh.push(\"y\")",
            &["E0708"][..],
        ),
        (
            "h = pick(t)\nown.clear()\nlet a = h\na.push(\"x\")",
            &NONE[..],
        ),
        (
            "let old = h\nh = pick(t)\nh.push(\"x\")\nold.push(\"y\")\nown.clear()",
            &NONE[..],
        ),
        (
            "let old = h\nh = pick(t)\nown.clear()\nold.push(\"y\")",
            &["E0708"][..],
        ),
        (
            "h = pick(t)\nlet a = h\nlet moved = (a, 0)\na.push(\"x\")",
            &["E0701"][..],
        ),
    ] {
        let source = format!(
            "fn pick(t: &mut String) &mut String = t
             fn f(t: &mut String) {{
                 var own = \"a\".toString()
                 var h = &mut own
                 {body}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_string_alias_chains_reborrow_opaque_replacements_until_last_use() {
    for init in ["s", "&mut own"] {
        for holder in ["var h", "var h: &mut String"] {
            for replace in ["t", "pick(t)"] {
                for (actions, expected) in [
                    ("b.push(\"x\")\na.push(\"y\")\nt.push(\"z\")", &NONE[..]),
                    (
                        "let c = b\nc.clear()\nb.clear()\na.clear()\nh.clear()\nt.clear()",
                        &NONE[..],
                    ),
                    ("a.clear()\nb.clear()", &["E0708"][..]),
                    ("print(a.len())\nb.clear()", &["E0708"][..]),
                    ("t.clear()\nb.clear()", &["E0708"][..]),
                    ("let moved = (a, 0)\na.clear()", &["E0701"][..]),
                    ("let c = b\nlet moved = (c, 0)\nc.clear()", &["E0701"][..]),
                ] {
                    let source = format!(
                        "fn pick(t: &mut String) &mut String = t
                         fn f(s: &mut String, t: &mut String) {{
                             var own = \"a\".toString()
                             {holder} = {init}
                             h = {replace}
                             let a = h
                             let b = a
                             {actions}
                         }}"
                    );
                    assert_eq!(codes(&source), expected, "{source}");
                }
            }
        }
    }
}

#[test]
fn checked_string_nested_old_aliases_keep_the_original_call_loan() {
    for (before, after, expected) in [
        ("", "t.clear()", &NONE[..]),
        ("t.clear()", "", &["E0708"][..]),
    ] {
        let source = format!(
            "fn pick(t: &mut String) &mut String = t
             fn f(s: &mut String, t: &mut String) {{
                 var h = s
                 h = pick(t)
                 let a = h
                 let old = a
                 h = s
                 h.clear()
                 {before}
                 old.clear()
                 a.clear()
                 {after}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_string_boundary_predicates_read_exclusive_receivers_and_release_inputs() {
    for method in ["startsWith", "endsWith"] {
        let source = format!(
            "fn requireBool(v: bool) {{}}
             fn f(text: &mut String) {{
                 var pattern = \"abc\".toString()
                 let view = &pattern
                 let result = text.{method}(view)
                 pattern.clear()
                 text.clear()
                 requireBool(result)
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");

        let source = format!(
            "fn f(text: &mut String) i64 {{
                 let alias = text
                 alias.{method}(\"abc\")
             }}"
        );
        assert_eq!(codes(&source), ["E0401"], "{source}");
    }
}

#[test]
fn checked_collection_receiver_access_keeps_tuple_lookup_and_query_loans_distinct() {
    for (view, before, after, expected) in [
        (
            "let present = alias.containsKey(0)",
            "",
            "m.clear()\nprint(present)",
            &NONE[..],
        ),
        (
            "let present = alias.containsKey(0)",
            "m.clear()",
            "print(present)",
            &["E0708"][..],
        ),
        (
            "let (item, _) = alias.getMut(0)!",
            "",
            "show(item)\nm.clear()",
            &NONE[..],
        ),
        (
            "let (item, _) = alias.getMut(0)!",
            "",
            "m.clear()\nshow(item)",
            &["E0708"][..],
        ),
        (
            "let (item, _) = alias.getMut(0)!",
            "",
            "print(m.containsKey(0))\nshow(item)",
            &["E0708"][..],
        ),
    ] {
        let source = format!(
            "fn f(m: &mut Map<i64, (User, i64)>) {{
                 let alias = m
                 {before}
                 {view}
                 {after}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_collection_is_empty_reads_without_extending_exclusive_loans() {
    for param in ["Map<i64, User>", "List<User>"] {
        for (body, expected) in [
            (
                "let empty = alias.isEmpty()\nxs.clear()\nprint(empty)",
                &NONE[..],
            ),
            (
                "let item = alias.getMut(0)!\nlet empty = xs.isEmpty()\nshow(item)\nprint(empty)",
                &["E0708"][..],
            ),
            (
                "let item = alias.getMut(0)!\nshow(item)\nlet empty = xs.isEmpty()\nxs.clear()\nprint(empty)",
                &NONE[..],
            ),
        ] {
            let source = format!(
                "fn f(xs: &mut {param}) {{
                     let alias = xs
                     {body}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
}

#[test]
fn checked_map_views_keep_the_live_source_through_last_use() {
    for method in ["keys", "values"] {
        for (before, after, expected) in [
            ("xs.clear()", "", &["E0709"][..]),
            ("", "xs.clear()", &NONE[..]),
        ] {
            let source = format!(
                "fn f(xs: &mut Map<i64, i64>) {{
                     let alias = xs
                     let result = alias.{method}()
                     {before}
                     let empty = result.isEmpty()
                     {after}
                     print(empty)
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }

        for (reference, conflict) in [("&", "E0709"), ("&mut ", "E0708")] {
            for (before, after, expected) in [
                ("old.clear()", "", &NONE[..]),
                ("current.clear()", "", &[conflict][..]),
                ("", "current.clear()", &NONE[..]),
            ] {
                let source = format!(
                    "fn f(x: Map<i64, i64>, y: Map<i64, i64>) {{
                         var old = x
                         var current = y
                         var holder: {reference}Map<i64, i64> = {reference}old
                         holder = {reference}current
                         let result = holder.{method}()
                         {before}
                         print(result.isEmpty())
                         {after}
                     }}"
                );
                assert_eq!(codes(&source), expected, "{source}");
            }
        }
    }
}

#[test]
fn checked_option_predicates_read_owned_values_and_preserve_payload_moves() {
    for (parameter, binding) in [("x: Option<String>", ""), ("s: String", "let x = Some(s)")] {
        let prefix = format!(
            "fn f({parameter}) {{
                 {binding}
                 let some = x.isSome()
                 let none = x.isNone()
                 let payload = x.unwrap()
                 print(some)
                 print(none)
                 print(payload)"
        );
        assert_eq!(codes(&format!("{prefix}\n}}")), NONE);
        assert_eq!(
            codes(&format!("{prefix}\nprint(x.isSome())\n}}")),
            ["E0701"]
        );
    }
    for (inside, after, expected) in [
        ("print(x.isSome())", "", &["E0708"][..]),
        ("", "print(x.isSome())", &NONE[..]),
    ] {
        let source = format!(
            "fn f(x: &mut Option<User>) {{
                 if let Some(item) = x {{
                     {inside}
                     bump(item)
                 }}
                 {after}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_map_views_cannot_return_a_loan_of_a_local_map_as_a_list() {
    for method in ["keys", "values"] {
        for tail in [
            format!("m.{method}()"),
            format!("return m.{method}()"),
            format!("let view = m.{method}()\nlet alias: List<i64> = view\nalias"),
            format!("id(m.{method}())"),
            format!("make().{method}()"),
            format!("if flag {{ m.{method}() }} else {{ [1] }}"),
            format!("Some(m.{method}()).unwrapOr([1])"),
            format!("Some(m.{method}()).unwrapOrElse(() => [1])"),
            format!("Some(m.{method}()).unwrap()"),
            format!("Some(m.{method}())!"),
            format!("var view: List<i64> = [1]\nview = m.{method}()\nview"),
            format!("var view = [1]\nwhile flag {{ view = m.{method}() }}\nview"),
        ] {
            let source = format!(
                "fn id<T>(x: T) T = x
                 fn make() Map<i64, i64> = todo()
                 fn f(flag: bool) List<i64> {{
                     let m: Map<i64, i64> = todo()
                     {tail}
                 }}"
            );
            assert_eq!(codes(&source), ["E0707"], "{source}");
        }
        let source = format!(
            "fn consume(xs: List<i64>) {{}}
             fn f(input: Map<i64, i64>) {{
                 var m = input
                 let alias: List<i64> = m.{method}()
                 consume(alias)
                 m.clear()
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");

        let source = format!(
            "fn f(m: &mut Map<i64, i64>) {{
                 let view: List<i64> = m.{method}()
                 m.clear()
                 print(view.isEmpty())
             }}"
        );
        assert_eq!(codes(&source), ["E0709"], "{source}");

        let source = format!(
            "fn view(m: &Map<i64, i64>) List<i64> = m.{method}()
             fn f(input: Map<i64, i64>) {{
                 var m = input
                 let result = view(&m)
                 m.clear()
                 print(result.isEmpty())
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");
    }
}

#[test]
fn checked_map_view_derivations_retain_only_ordinary_loans() {
    for (item, result, expression) in [
        ("i64", "i64", "view.map(x => x + 1)"),
        ("String", "String", "view.map(x => \"a\".toString())"),
        ("i64", "Point", "view.map(x => Point { n: x })"),
        ("i64", "i64", "view.map(x => 1)"),
        ("Point", "i64", "view.map(p => p.n)"),
        ("i64", "(i64, i64)", "view.map(x => (x, x))"),
        ("i64", "Option<i64>", "view.map(x => Some(x))"),
        ("i64", "Kind", "view.map(x => Kind.B(x))"),
        ("i64", "List<i64>", "view.map(x => [x])"),
        ("List<i64>", "i64", "view.map(x => x.len())"),
        ("i64", "(i64, i64)", "view.flatMap(x => [(x, x)])"),
        ("i64", "(i64, i64)", "view.filterMap(x => Some((x, x)))"),
        ("i64", "List<i64>", "view.flatMap(x => [[x]])"),
        ("i64", "i64", "view.sorted()"),
        ("i64", "i64", "view.sortedBy((a, b) => a < b)"),
        ("i64", "i64", "view.reversed()"),
        ("i64", "i64", "view.dedup()"),
        ("i64", "i64", "view.filter(x => x > 0)"),
        ("i64", "i64", "view.filter(pred: x => x > 0)"),
        ("i64", "i64", "view.take(1)"),
        ("i64", "i64", "view.skip(1)"),
        ("i64", "i64", "view.takeWhile(x => x > 0)"),
        ("i64", "i64", "view.skipWhile(x => x > 0)"),
        ("i64", "i64", "view.rev()"),
        ("i64", "i64", "view.copied()"),
        ("i64", "List<i64>", "view.chunks(1)"),
        ("i64", "i64", "view.concat([1])"),
        ("i64", "i64", "view.flatMap(x => [x])"),
        ("i64", "i64", "view.filterMap(x => Some(x))"),
        ("i64", "i64", "view.cloned()"),
        ("i64", "i64", "[view.first()!]"),
        ("i64", "i64", "[view.last()!]"),
        ("i64", "i64", "[view.get(0)!]"),
        ("i64", "i64", "[view.max()!]"),
        ("i64", "i64", "[view.min()!]"),
        ("i64", "i64", "[view.min().unwrapOr(1)]"),
        ("i64", "i64", "[view.find(x => x > 0)!]"),
        ("i64", "i64", "[view.reduce((a, b) => a + b)!]"),
        ("i64", "i64", "[view.iter().next()!]"),
        ("i64", "i64", "view.clone()"),
        ("i64", "i64", "view.collect()"),
        ("i64", "i64", "view.toList()"),
    ] {
        let prefix = format!(
            "struct Point {{ n: i64 }}
             enum Kind {{ A, B(value: i64) }}
             fn f(input: Map<i64, {item}>) List<{result}> {{
                 var m = input
                 let view = m.values()"
        );
        let source = format!("{prefix}\n{expression}\n}}");
        assert_eq!(codes(&source), NONE, "{source}");

        let source = format!(
            "struct Point {{ n: i64 }}
             enum Kind {{ A, B(value: i64) }}
             fn f(m: &mut Map<i64, {item}>) {{
                 let view = m.values()
                 let result: List<{result}> = {expression}
                 m.clear()
                 print(result.isEmpty())
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");

        let source = format!(
            "{prefix}
                 let result: List<{result}> = {expression}
                 m.clear()
                 result
             }}"
        );
        assert_eq!(codes(&source), NONE, "{source}");

        let source = format!(
            "{prefix}
                 let result = {expression}
                 m.clear()
                 result
             }}"
        );
        let expected: &[&str] = match expression {
            "view.clone()" | "view.collect()" | "view.toList()" => &[],
            _ => &["E0709"],
        };
        assert_eq!(codes(&source), expected, "{source}");
    }

    for (last, expected) in [("derived", &NONE[..]), ("view", &["E0707"][..])] {
        let source = format!(
            "fn f(input: Map<i64, i64>) List<i64> {{
                 let m = input
                 let view = m.values()
                 let derived = view.map(x => x + 1)
                 {last}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_map_view_values_survive_callback_and_list_item_flows() {
    for (result, tail, expected) in [
        (
            "List<List<i64>>",
            "[1].map(x => m.values())",
            &["E0707"][..],
        ),
        (
            "List<List<i64>>",
            "[1].map(x => { let v = m.values()\nv }).skip(0)",
            &["E0707"][..],
        ),
        (
            "List<Option<List<i64>>>",
            "[1].map(x => Some(m.values()))",
            &["E0707"][..],
        ),
        (
            "List<List<i64>>",
            "[1].flatMap(x => [m.values()])",
            &["E0707"][..],
        ),
        (
            "List<List<i64>>",
            "[1].filterMap(x => Some(m.values()))",
            &["E0707"][..],
        ),
        (
            "List<List<i64>>",
            "[m.values()].map(x => x)",
            &["E0707"][..],
        ),
        (
            "List<List<i64>>",
            "[[1]].concat([m.values()])",
            &["E0707"][..],
        ),
        ("List<i64>", "[1].flatMap(x => m.values())", &NONE[..]),
        (
            "List<i64>",
            "let v = m.values()\n[1].map(x => v.len())",
            &NONE[..],
        ),
        (
            "List<i64>",
            "let empty: Option<List<i64>> = None\nempty.unwrapOrElse(() => m.values())",
            &["E0707"][..],
        ),
        ("List<i64>", "let v = [1, 2]\nv.skip(1)", &NONE[..]),
    ] {
        let source = format!(
            "fn f(m: Map<i64, i64>) {result} {{
                 let m = m
                 {tail}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }

    for (before, after, expected) in [
        ("m.clear()", "", &["E0709"][..]),
        ("", "m.clear()", &NONE[..]),
    ] {
        let source = format!(
            "fn f(m: &mut Map<i64, i64>) {{
                 let result: List<List<i64>> = [1].map(x => m.values())
                 {before}
                 print(result.isEmpty())
                 {after}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }

    assert_eq!(
        codes(
            "fn f(input: Map<i64, List<i64>>) List<i64> {
                 let m = input
                 m.values().first()!
             }"
        ),
        ["E0707"]
    );
    assert_eq!(
        codes(
            "struct Bag { n: i64 }
             impl Bag { fn skip(self: &Bag, n: i64) List<i64> = [self.n + n] }
             fn f(bag: Bag) List<i64> = bag.skip(1)"
        ),
        NONE
    );
    assert_eq!(
        codes(
            "fn f() {
                 var xs = [1]
                 let cursor = xs.iter()
                 xs.push(2)
                 print(cursor.next())
             }"
        ),
        ["E0709"]
    );
}

#[test]
fn checked_map_view_escapes_are_reported_at_the_enclosing_list_return() {
    for (result, tail, expected) in [
        (
            "List<i64>",
            "[1].flatMap(x => { return m.values() })",
            &NONE[..],
        ),
        ("List<i64>", "[1].flatMap(x => m.values())", &NONE[..]),
        (
            "List<i64>",
            "let g = () => { return m.values() }\n[g().len()]",
            &NONE[..],
        ),
        (
            "List<List<i64>>",
            "[1].map(x => { return [1].flatMap(y => { return m.values() }) })",
            &NONE[..],
        ),
        (
            "List<List<i64>>",
            "[1].map(x => { return m.values() })",
            &["E0707"][..],
        ),
        (
            "List<List<i64>>",
            "[1].map(x => m.values())",
            &["E0707"][..],
        ),
        (
            "List<List<List<i64>>>",
            "[1].map(x => { return [1].map(y => { return m.values() }) })",
            &["E0707"][..],
        ),
    ] {
        let source = format!(
            "fn f(input: Map<i64, i64>) {result} {{
                 let m = input
                 {tail}
             }}"
        );
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn checked_map_view_written_lists_keep_only_view_loans() {
    for (ty, setup, init, unrelated_write) in [
        ("List<List<i64>>", "", "[[1]].concat([m.values()])", ""),
        (
            "List<i64>",
            "let source = &m",
            "Some([1]).unwrapOrElse(() => source.values())",
            "",
        ),
        (
            "List<i64>",
            "var xs = [[1]]",
            "if flag { m.values() } else { xs.first()! }",
            "xs.push([2])",
        ),
    ] {
        for (before, after, expected) in [
            ("", "", &NONE[..]),
            ("m.clear()", "", &["E0709"][..]),
            ("", "m.clear()", &NONE[..]),
        ] {
            let source = format!(
                "fn f(input: Map<i64, i64>, flag: bool) {{
                     var m = input
                     {setup}
                     let result: {ty} = {init}
                     {unrelated_write}
                     {before}
                     print(result.isEmpty())
                     {after}
                 }}"
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
    assert_eq!(
        codes(
            "fn f(m: Map<i64, i64>) {
                 let result: List<i64> = Some([1]).unwrapOrElse(() => m.values())
                 print(result.isEmpty())
             }"
        ),
        NONE
    );
    for (setup, init, write, expected) in [
        ("", "m.values().map(x => x + 1)", "m.clear()", "E0709"),
        ("", "[[1]].concat([m.values()])", "", "E0713"),
        (
            "var xs = [[1]]",
            "if flag { m.values() } else { xs.first()! }",
            "xs.push([2])",
            "E0709",
        ),
    ] {
        let source = format!(
            "fn f(input: Map<i64, i64>, flag: bool) {{
                 var m = input
                 {setup}
                 let result = {init}
                 {write}
                 print(result.isEmpty())
             }}"
        );
        assert_eq!(codes(&source), [expected], "{source}");
    }
}

// ---- §4.9, §7.1 owned uses of borrowed values ----

/// Check each program and list every mismatch at once.
fn assert_programs(defs: &str, programs: &[(&str, &[&str])]) {
    let failures: Vec<_> = programs
        .iter()
        .map(|&(program, expected)| (program, expected, codes(&format!("{defs}{program}"))))
        .filter(|(_, expected, actual)| actual != expected)
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

const OWNERS: &str = "struct Row { val: User, n: i64 }
struct Num { n: i64, b: bool }
struct Pos { p: [3]i64, t: (i64, i64) }
struct Pair { t: (User, i64) }
enum Ev { Go(v: User), Num(n: i64), Stop }
enum Bad { Broken(u: User) }
trait Eat { fn eat(self) }
impl Eat for User { fn eat(self) {} }
impl User { fn consume(self) {}
  fn me(self: &User) &User = self }
impl Ev { fn go(self) {} }
fn pick(o: Option<&User>) Option<&User> = o
fn pickText(o: Option<&String>) Option<&String> = o
fn gshow<T>(x: &T) {}
fn gid<T>(x: &T) &T = x
fn takeText(s: String) {}
fn showText(s: &str) {}
fn takeRow(a: i64, val: User) {}
fn takeCopy(e: i64) {}
";

#[test]
fn borrowed_structs_are_checked_at_every_owning_place() {
    assert_owning_places("User", "");
}

#[test]
fn borrowed_strings_are_checked_at_every_owning_place() {
    assert_owning_places("String", "");
}

#[test]
fn borrowed_enums_are_checked_at_every_owning_place() {
    assert_owning_places("Kind", "");
}

#[test]
fn borrowed_type_parameters_are_checked_at_every_owning_place() {
    assert_owning_places("T", "<T>");
}

/// Give each borrowed source to each owning place, then a clone of it.
fn assert_owning_places(ty: &str, generics: &str) {
    let sources = [
        ("o: Option<&TY>", "if let Some(u) = o { ACT }", "u"),
        (
            "o: Option<&TY>",
            "match o { Some(u) => { ACT }, None => {} }",
            "u",
        ),
        ("o: Option<&TY>", "if let Some(u) = same(o) { ACT }", "u"),
        ("o: Option<&TY>", "let u = o!\nACT", "u"),
        ("o: &Option<TY>", "if let Some(u) = o { ACT }", "u"),
        ("u: &TY", "ACT", "u"),
        ("u: &TY", "ACT", "(u)"),
        ("u: &mut TY", "ACT", "u"),
        ("p: &TY", "let u = p\nACT", "u"),
        ("p: &TY", "var u = p\nACT", "u"),
        ("p: TY", "let u = &p\nACT", "u"),
        ("r: &Holder", "ACT", "r.val"),
        ("xs: &List<TY>", "for u in xs { ACT }", "u"),
        ("xs: &List<TY>", "for u in xs.iter() { ACT }", "u"),
        ("xs: &List<TY>", "if let Some(u) = xs.first() { ACT }", "u"),
        ("t: (TY, i64)", "let u = &t.0\nACT", "u"),
        ("t: &(TY, i64)", "let u = &t.0\nACT", "u"),
        ("h: Maybe", "if let Some(u) = &h.o { ACT }", "u"),
        ("h: &Maybe", "if let Some(u) = &h.o { ACT }", "u"),
        (
            "h: &Maybe",
            "match &h.o { Some(u) => { ACT }, None => {} }",
            "u",
        ),
        ("o: &Option<TY>", "ACT", "o.unwrapOr(todo())"),
        ("o: &Option<TY>", "let u = o.unwrapOr(todo())\nACT", "u"),
        ("o: Option<&TY>", "if let Some(u) = { o } { ACT }", "u"),
        (
            "o: Option<&TY>",
            "if let Some(u) = (if c { o } else { None }) { ACT }",
            "u",
        ),
        (
            "o: Option<&TY>",
            "match (match c { true => o, false => None }) { Some(u) => { ACT }, None => {} }",
            "u",
        ),
        ("o: Option<&TY>", "let u = { o }!\nACT", "u"),
        ("o: Option<&TY>", "let u = { o }.unwrap()\nACT", "u"),
        (
            "o: Option<&TY>",
            "if let Some(u) = same({ o }) { ACT }",
            "u",
        ),
        ("p: &TY", "ACT", "pass({ p })"),
        ("self: &Holder", "let u = &self.val\nACT", "u"),
        ("self: &Maybe", "if let Some(u) = &self.o { ACT }", "u"),
        ("self: &TY", "ACT", "self"),
        ("self: &TY", "let u = self\nACT", "u"),
    ];
    let places = [
        ("", "own(@)"),
        ("", "let z = @\nown(z)"),
        ("", "let z: TY = @"),
        ("", "let z = Holder { val: @, n: 1 }"),
        ("", "let val = @\nlet z = Holder { val, n: 1 }"),
        ("", "d.val = @"),
        ("", "l[0] = @"),
        ("", "l.push(@)"),
        ("", "let z: Option<TY> = Some(@)"),
        ("", "ownOption(Some(@))"),
        ("", "let z = Ev2.Go(@)"),
        ("", "let z: Ev2 = Go(v: @)"),
        ("", "let z: List<TY> = [@]"),
        ("", "ownList([@])"),
        ("", "let z: (TY, i64) = (@, 1)"),
        ("", "ownTuple((@, 1))"),
        ("", "let z = () => own(@)\nz()"),
        ("", "let z: fn() TY = () => @"),
        ("TY", "return @"),
        ("TY", "return if c { @ } else { todo() }"),
        ("TY", "return match c { true => @, false => todo() }"),
        ("TY", "return { @ }"),
    ];
    let holder = if generics.is_empty() {
        "struct Holder { val: TY, n: i64 }\nstruct Maybe { o: Option<TY> }\nenum Ev2 { Go(v: TY), Stop }\n"
    } else {
        ""
    };
    let defs = format!(
        "{holder}enum Kind {{ Named(name: String), Empty }}
             fn same{generics}(o: Option<&TY>) Option<&TY> = o
             fn pass{generics}(x: &TY) &TY = x
             fn own{generics}(x: TY) {{}}
             fn ownOption{generics}(x: Option<TY>) {{}}
             fn ownList{generics}(x: List<TY>) {{}}
             fn ownTuple{generics}(x: (TY, i64)) {{}}\n"
    );
    let state = if generics.is_empty() {
        ", var d: Holder"
    } else {
        ""
    };
    let mut missed = Vec::new();
    for (param, body, value) in sources {
        // `String` has no inherent impl here.
        if ty == "String" && param == "self: &TY" {
            continue;
        }
        // One source file per source: every place is a function of its own.
        let mut source = format!("{PRELUDE}{}", defs.replace("TY", ty));
        let mut functions = Vec::new();
        for (index, (ret, place)) in places.into_iter().enumerate() {
            let named = format!("{param} {place}");
            if !generics.is_empty()
                && ["Holder", "Maybe", "self", "Ev2", "d.val"]
                    .iter()
                    .any(|n| named.contains(n))
            {
                continue;
            }
            let tail = if ret.is_empty() { "" } else { "\ntodo()" };
            for cloned in [false, true] {
                let value = format!("{value}{}", if cloned { ".clone()" } else { "" });
                let body = body.replace("ACT", &place.replace('@', &value));
                let function = format!(
                    "fn f{index}{cloned}{generics}({param}, c: bool, var l: List<TY>{state}) {ret} {{\n{body}{tail}\n}}\n"
                );
                let function = match param.strip_prefix("self: &") {
                    Some(owner) => format!("impl {owner} {{ {function} }}\n"),
                    None => function,
                }
                .replace("TY", ty);
                let start = source.len();
                source.push_str(&function);
                functions.push((start..source.len(), cloned, function));
            }
        }
        let diagnostics = check_source(&source).diagnostics;
        let outside = diagnostics
            .iter()
            .filter(|d| d.span.start < functions[0].0.start)
            .count();
        assert_eq!(outside, 0, "{diagnostics:#?}");
        for (range, cloned, function) in functions {
            let found: Vec<_> = diagnostics
                .iter()
                .filter(|d| range.contains(&d.span.start))
                .map(|d| d.code)
                .collect();
            // A `&T` where a `T` is written is a mismatched type.
            let reported =
                found.contains(&"E0702") || (!generics.is_empty() && found.contains(&"E0401"));
            if (cloned && found.contains(&"E0702")) || (!cloned && !reported) {
                missed.push((function, found));
            }
        }
    }
    assert!(missed.is_empty(), "{ty}: {} {missed:#?}", missed.len());
}

#[test]
fn borrowed_values_reach_owning_places_through_other_forms() {
    const E: &[&str] = &["E0702"];
    assert_programs(
        OWNERS,
        &[
            ("fn f(u: &User) { let a = u\nlet b = a\ntake(b) }", E),
            (
                "fn f(u: &User, v: &User, c: bool) { let z = if c { u } else { v }\ntake(z) }",
                E,
            ),
            (
                "fn f(u: &User, v: &User, c: bool) { let z = match c { true => u, false => v }\nlet r = Row { val: z, n: 1 } }",
                E,
            ),
            (
                "fn f(u: &User) { let z = { u }\nlet r = Row { val: z, n: 1 } }",
                E,
            ),
            (
                "fn f(o: Option<&User>) { let p = o\nif let Some(u) = p { let r = Row { val: u, n: 1 } } }",
                E,
            ),
            (
                "fn f(o: Option<&User>) { while let Some(u) = o { take(u) } }",
                E,
            ),
            ("fn f(o: Option<&User>) { take(pick(o)!) }", E),
            ("fn f(o: Option<&String>) { takeText(pickText(o)!) }", E),
            (
                "fn f(o: Option<&User>) { let q = pick(o)\nif let Some(u) = q { take(u) } }",
                E,
            ),
            (
                "fn f(o: Option<&User>) { if let Some(u) = (o) { take((u)) } }",
                E,
            ),
            ("fn f(o: Option<&User>) { take(o.unwrap()) }", E),
            ("fn f(o: Option<&String>) { takeText(o.unwrap()) }", E),
            ("fn f(u: &User) { take(gid(u)) }", E),
            ("fn f(u: &User) { let r = Row { val: u.me(), n: 1 } }", E),
            ("fn f(u: &User) { let z = User { age: 2, ...u } }", E),
            (
                "fn f(o: Option<&User>) { if let Some(u) = o { let z = User { age: 2, ...u } } }",
                E,
            ),
            ("fn f(u: &User) { u.consume() }", E),
            (
                "fn f(o: Option<&User>) { if let Some(u) = o { u.consume() } }",
                E,
            ),
            ("fn f(xs: &List<User>) { for u in xs { u.consume() } }", E),
            ("fn f(u: &User) { u.eat() }", E),
            ("fn f(e: &Ev) { e.go() }", E),
            ("fn f<T: Eat>(t: &T) { t.eat() }", E),
            ("fn f(r: &mut Row, u: &User) { r.val = u }", E),
            ("fn f(xs: &mut List<User>, u: &User) { xs[0] = u }", E),
            ("fn f(xs: &mut List<User>, u: &User) { xs.push(u) }", E),
            ("fn f(u: &User) { var z = mk()\nz = u }", E),
            ("fn f(u: &User) { let p = Pair { t: (u, 1) } }", E),
            (
                "fn f(u: &User) { let p: Option<User> = if true { Some(u) } else { None } }",
                E,
            ),
            ("fn f(u: &User) { takeRow(val: u, a: 1) }", E),
            ("fn f(o: Option<User>, u: &User) User = o.unwrapOr(u)", E),
            ("fn f(u: &User) { let g: fn(&User) User = x => x }", E),
            (
                "fn f(u: &User) { let g: fn() User = () => { return u } }",
                E,
            ),
            (
                "fn f(t: &(User, i64)) { let r = Row { val: t.0, n: 1 } }",
                E,
            ),
            (
                "fn f(ps: &List<(User, i64)>) { for (u, n) in ps { let r = Row { val: u, n: 1 } } }",
                E,
            ),
            (
                "fn f(l: &List<User>) { let o: Option<List<User>> = Some(l) }",
                E,
            ),
            (
                "impl User { fn w(self: &User) Row = Row { val: self, n: 1 } }",
                E,
            ),
            ("impl User { fn w(self: &User) { self.consume() } }", E),
            (
                "impl User { fn w(self: &User) { let s = self\nlet r = Row { val: s, n: 1 } } }",
                E,
            ),
        ],
    );
}

#[test]
fn borrowed_payloads_can_be_cloned_into_owning_places() {
    // The clone reads its source, so the borrow can be used again.
    assert_programs(
        OWNERS,
        &[
            (
                "fn f(o: Option<&String>) {
                     if let Some(s) = o { takeText(s.clone())\ntakeText(s.clone())\nshowText(s) }
                 }",
                &[],
            ),
            (
                "fn f(o: Option<&String>) {
                     if let Some(s) = o { let g = () => takeText(s.clone())\ng() }
                 }",
                &[],
            ),
        ],
    );
}

#[test]
fn owned_use_checks_accept_copies_borrows_and_moves() {
    let controls = [
        "fn f(o: Option<&User>) { if let Some(u) = o { take(u.clone())\nlet r = Row { val: u.clone(), n: u.age }\nshow(u)\nu.greet() } }",
        "fn f(o: Option<&User>) Option<&User> { if let Some(u) = o { return Some(u) }\nNone }",
        "fn f(o: Option<&User>) &User { match o { Some(u) => u, None => todo() } }",
        "fn f(o: Option<&User>) { if let Some(u) = o { let z = u\nshow(z)\nlet w: &User = z\nshow(w) } }",
        "fn f(o: Option<User>) { if let Some(u) = o { take(u) } }",
        "fn f(o: Option<User>) Row { match o { Some(u) => Row { val: u, n: 1 }, None => todo() } }",
        "fn f(o: Option<&i64>) i64 { match o { Some(n) => n, None => 0 } }",
        "fn f(n: &i64) i64 { let r = Num { n, b: true }\nlet l: List<i64> = [n]\nlet t: (i64, i64) = (n, 1)\nreturn n }",
        "fn f(t: &(i64, i64)) (i64, i64) { let p = Pos { p: [1, 2, 3], t: t }\nlet o: Option<(i64, i64)> = Some(t)\nreturn t }",
        "fn f(p: &[3]i64) { let q = Pos { p: p, t: (1, 2) }\nvar r = Pos { p: [1, 2, 3], t: (1, 2) }\nr.p = p\nlet l: List<[3]i64> = [p] }",
        "fn f(xs: &List<[3]i64>) { for p in xs { let q = Pos { p: p, t: (1, 2) } } }",
        "fn f(xs: &List<i64>) { for n in xs { let r = Num { n, b: false } } }",
        "fn f(xs: List<User>) { for u in xs { let r = Row { val: u, n: 1 } } }",
        "fn f(xs: &List<User>) { for u in xs { show(u)\ntake(u.clone()) } }",
        "fn f(a: &User, b: &User) { var cur = a\ncur = b\nshow(cur) }",
        "fn f(a: &User, b: &User) { var best: Option<&User> = None\nbest = Some(a)\nbest = Some(b) }",
        "fn f(a: &User) { let l = [a]\nlet t = (a, 1)\nlet v: (&User, i64) = (a, 1) }",
        "fn f(a: &User) { gshow(a)\nlet z = gid(a)\nshow(z) }",
        "fn f<T>(a: &T) &T { gshow(a)\nreturn gid(a) }",
        "fn f<T>(a: T) T { let z = a\nreturn z }",
        "fn f(a: &User) { let g: fn(&User) &User = u => u\nlet h: fn(&User) User = u => u.clone() }",
        "fn f(xs: &List<User>) { let r = xs.iter().reduce((a, b) => a)\nlet q = xs.iter().reduce((a, b) => { return a }) }",
        "fn f(a: &User) &User = a.me()",
        "fn f(a: User) { a.consume() }",
        "fn f(a: User) { let b = User { age: 1, ...a }\nlet r = Row { val: b, n: 1 } }",
        "fn f(r: &mut Row, u: User) { r.val = u }",
        "fn f(xs: &mut List<User>, u: User) { xs.push(u) }",
        "fn f(o: &mut Option<User>) { if let Some(u) = o { bump(u)\nu.age = 3 } }",
        "fn f(o: Option<&User>, u: User) { if let Some(u) = o { show(u) }\ntake(u) }",
        "fn f(o: Option<&User>, w: User) { if let Some(u) = o { let u = w\ntake(u) } }",
        "fn f(e: &Ev) { match e { Go(v) => show(v), Num(n) => use(n), Stop => {} } }",
        "fn f(xs: &List<List<i64>>) { for x in xs { let n: []i64 = x } }",
    ];
    for control in controls {
        assert_eq!(codes(&format!("{OWNERS}{control}")), NONE, "{control}");
    }
    let invalid = "fn f(o: Option<&User>) { if let Some(u) = o { let r = Row { val: u, n: 1 } } }";
    assert_eq!(codes(&format!("{OWNERS}{invalid}")), ["E0702"]);
}

#[test]
fn an_option_read_through_another_expression_keeps_its_payload_borrowed() {
    assert_programs(
        OWNERS,
        &[
            (
                "fn f(o: Option<&User>) { if let Some(u) = { let p = o\np } { take(u) } }",
                &["E0702"],
            ),
            (
                "fn f(v: &User) { let q = { Some({ v }) }\nif let Some(u) = q { take(u) } }",
                &["E0702"],
            ),
            (
                "fn f(o: Option<&User>, c: bool) { let q = if c { None } else { pick(o) }\ntake(q!) }",
                &["E0702"],
            ),
            (
                "fn f(u: &User, v: &User, c: bool) { take(gid(if c { u } else { v })) }",
                &["E0702"],
            ),
            (
                "fn f(o: Option<&User>) { while let Some(u) = { pick(o) } { take(u)\nbreak } }",
                &["E0702"],
            ),
            (
                "fn f(o: Option<&User>) { if let Some(u) = { o } { take(u.clone())\nshow(u) } }",
                &[],
            ),
            // The inner `o` holds the borrow, the outer one is owned.
            (
                "fn f(o: Option<User>, w: Option<&User>) { let q = { let o = w\no }\nif let Some(u) = q { take(u) } }",
                &["E0702"],
            ),
        ],
    );
}

#[test]
fn a_shadowed_name_does_not_make_a_value_borrowed() {
    // The inner `o` is owned, the outer one is or holds a borrow.
    let mut programs = Vec::new();
    for (outer, inner, none, uses) in [
        (
            "o: Option<&User>",
            "w: Option<User>",
            "None",
            [
                "let q = @\nif let Some(u) = q { take(u) }",
                "let q = @\nmatch q { Some(u) => take(u), None => {} }",
                "if let Some(u) = (@) { take(u) }",
                "let q = @\ntake(q!)",
            ],
        ),
        (
            "o: &User",
            "w: User",
            "mk()",
            [
                "let q = @\ntake(q)",
                "let r = Row { val: @, n: 1 }",
                "let q: Option<User> = Some(@)",
                "var q = mk()\nq = @",
            ],
        ),
    ] {
        for value in [
            "{ let o = w\no }",
            "{ var o = w\no }",
            "{ let o = { let o = w\no }\no }",
            "if c { let o = w\no } else { NONE }",
            "if c { NONE } else { let o = w\no }",
            "match c { true => { let o = w\no }, false => NONE }",
            "match Some(w) { Some(o) => o, None => NONE }",
        ] {
            for place in uses {
                let body = place.replace('@', &value.replace("NONE", none));
                programs.push(format!("fn f({outer}, {inner}, c: bool) {{ {body} }}"));
            }
        }
    }
    assert_valid("", &programs);
}

/// Check programs that must have no diagnostics.
fn assert_valid(defs: &str, programs: &[String]) {
    let programs: Vec<_> = programs.iter().map(|p| (p.as_str(), &NONE[..])).collect();
    assert_programs(&format!("{OWNERS}{defs}"), &programs);
}

#[test]
fn borrows_from_lookups_can_replace_each_other() {
    let mut programs = Vec::new();
    for lookup in [
        "xs.first()",
        "xs.last()",
        "xs.get(0)",
        "xs.iter().find(u => u.age > 1)",
        "xs.iter().last()",
        "m.get(\"a\".toString())",
        "{ xs.first() }",
        "(if c { xs.first() } else { None })",
        "(match c { true => xs.get(1), false => None })",
    ] {
        for body in [
            "show(@.unwrapOr(d))",
            "let o = @\nlet p = o\nlet z = p.unwrapOr(d)\nshow(z)",
            "let o = @.orElse(() => Some(d))",
            "var o = @\no = Some(d)\nif let Some(u) = o { show(u) }",
            "var b = @!\nb = d\nshow(b)",
            "var b = @.unwrap()\nb = d\nshow(b)",
            "var b = @.expect(\"x\")\nb = d\nshow(b)",
            "var b = @.unwrapOr(d)\nb = d\nshow(b)",
            "if let Some(u) = @ { var b = u\nb = d\nshow(b) }",
        ] {
            let body = body.replace('@', lookup);
            programs.push(format!(
                "fn f(xs: List<User>, m: Map<String, User>, d: &User, c: bool) {{ {body} }}"
            ));
        }
    }
    for (init, step) in [
        ("xs.first()!", "if u.age > b.age { b = u }"),
        ("xs.first().unwrapOr(d)", "if u.age > b.age { b = u }"),
        ("o.unwrap()", "if u.age > b.age { b = u }"),
        ("p!", "if u.age > b.age { b = u }"),
        ("xs.first()", "b = Some(u)"),
        ("p", "b = Some(u)"),
    ] {
        for items in ["&xs", "xs.iter()", "xs.iter().filter(u => u.age > 0)"] {
            programs.push(format!(
                "fn f(xs: List<User>, d: &User, o: &Option<User>, p: Option<&User>) {{ var b = {init}\nfor u in {items} {{ {step} }} }}"
            ));
        }
    }
    for body in [
        "let r = xs.iter().fold(xs.first(), (a, b) => Some(b))",
        "let r = xs.iter().fold(d, (a, b) => { if a.age > b.age { return a }\nreturn b })",
        "let l = [xs.first()!, d]",
        "var l = [xs.first()!]\nl.push(d)\nl = [d]",
        "var t = (xs.first()!, 1)\nt = (d, 2)",
        "var o = Some(Some(xs.first()!))\no = Some(Some(d))",
    ] {
        programs.push(format!("fn f(xs: List<User>, d: &User) {{ {body} }}"));
    }
    assert_valid("", &programs);

    // A payload, item or binding that is known to be owned needs an owned value.
    for invalid in [
        "fn f(o: Option<User>, d: &User) { take(o.unwrapOr(d)) }",
        "fn f(d: &User) { var b = mk()\nb = d }",
        "fn f(xs: List<User>, d: &User) { var b = xs.first()!.clone()\nb = d }",
        "fn f(o: Option<User>, d: &User) { var p = o\np = Some(d) }",
        "fn f(d: &User) { var l = [mk()]\nl.push(d) }",
        "fn f(xs: List<User>, d: &User) { var l = xs.iter().filter(u => u.age > 1).toList()\nl.push(d) }",
    ] {
        assert_eq!(codes(&format!("{OWNERS}{invalid}")), ["E0702"], "{invalid}");
    }
}

#[test]
fn a_trait_for_a_reference_takes_the_reference() {
    let tag = "trait Tag { fn tag(self) i64 }\n";
    let by_reference = "impl Tag for &TY { fn tag(self) i64 = 1 }\n";
    let by_value = "impl Tag for TY { fn tag(self) i64 = 2 }\n";
    let uses = [
        "fn f(u: &TY) i64 = u.tag()",
        "fn f(xs: &List<TY>) { for u in xs { use(u.tag()) } }",
        "fn f(o: Option<&TY>) { if let Some(u) = o { use(u.tag()) } }",
        "impl TY { fn w(self: &TY) i64 = self.tag() }",
    ];
    for ty in ["User", "Ev"] {
        for impls in [
            by_reference.to_string(),
            format!("{by_reference}{by_value}"),
            format!("{by_value}{by_reference}"),
        ] {
            let defs = format!("{tag}{impls}").replace("TY", ty);
            assert_valid(&defs, &uses.map(|program| program.replace("TY", ty)));
        }
        let program = format!("{OWNERS}{tag}{by_value}{}", uses[0]).replace("TY", ty);
        assert_eq!(codes(&program), ["E0702"], "{program}");
    }
}

#[test]
fn a_bare_case_name_belongs_to_the_expected_enum() {
    for case in ["Some", "Ok", "None", "Error", "Put"] {
        let defs = format!("enum Msg {{ {case}(v: User), Other }}\n");
        assert_valid(
            &defs,
            &[
                format!("fn f(u: &User) {{ let z = {case}(u) }}"),
                format!("fn f(u: &User) {{ let l = [{case}(u)] }}"),
                "fn f(u: &User) Option<&User> { return Some(u) }".into(),
                "fn f(xs: List<User>) { var o = xs.first()\nfor u in &xs { o = Some(u) } }".into(),
                format!("fn f(u: &User) {{ let m: Msg = {case}(u.clone()) }}"),
            ],
        );
        for body in [
            format!("let m: Msg = {case}(u)"),
            format!("let m = Msg.{case}(u)"),
        ] {
            let program = format!("{OWNERS}{defs}fn f(u: &User) {{ {body} }}");
            assert_eq!(codes(&program), ["E0702"], "{program}");
        }
    }
    // Two enums share a case name, in either order.
    let shared = [
        "enum Aa { Put(v: User), No }\n",
        "enum Bb { Put(v: &str2), Yes }\n",
    ];
    let shared = shared.map(|def| def.replace("&str2", "Num"));
    for defs in [
        format!("{}{}", shared[0], shared[1]),
        format!("{}{}", shared[1], shared[0]),
    ] {
        let program = |body: &str| format!("{OWNERS}{defs}fn f(u: &User, n: &Num) {{ {body} }}");
        for (body, expected) in [
            ("let a: Aa = Put(u)", &["E0702"][..]),
            ("let b: Bb = Put(n)", &["E0702"]),
            (
                "let a: Aa = Put(u.clone())\nlet b: Bb = Put(n.clone())",
                &[],
            ),
            ("let l = [Put(u)]", &[]),
        ] {
            assert_eq!(codes(&program(body)), expected, "{defs}{body}");
        }
    }
    assert_programs(
        OWNERS,
        &[
            (
                "fn f(u: &User) { let z: Option<User> = Some((u)) }",
                &["E0702"],
            ),
            (
                "fn f(u: &User) { let z: Option<User> = Option.Some(u) }",
                &["E0702"],
            ),
            ("fn f(u: &User) { let z = Option.Some(u) }", &[]),
        ],
    );
}

#[test]
fn a_slice_inside_another_type_borrows_its_list() {
    let programs = [
        "fn g(o: Option<[]User>) {}\nfn f(xs: &List<User>) { g(Some(xs)) }",
        "fn f(xs: &List<User>) { let o: Option<[]User> = Some(xs) }",
        "fn f(xs: &List<User>) Option<[]User> = Some(xs)",
        "fn f(xs: &List<User>) Option<[]User> { return Some(xs) }",
        "fn f(xs: &List<User>, var o: Option<[]User>) { o = Some(xs) }",
        "fn f(xs: &List<User>) { let g: fn() []User = () => xs }",
        "fn f(xs: &List<User>, g: fn(Option<[]User>)) { g(Some(xs)) }",
        "impl Row { fn w(self: &Row, o: Option<[]User>) {} }
         fn f(xs: &List<User>, r: &Row) { r.w(Some(xs)) }",
    ];
    assert_valid("", &programs.map(String::from));
    let owned = "fn f(xs: &List<User>) { let o: Option<List<User>> = Some(xs) }";
    assert_eq!(codes(&format!("{OWNERS}{owned}")), ["E0702"]);
}

#[test]
fn arguments_inside_a_callback_are_checked() {
    assert_programs(
        OWNERS,
        &[
            (
                "fn f(o: Option<&User>, xs: List<i64>) { if let Some(u) = o { xs.iter().forEach(k => take(u)) } }",
                &["E0702"],
            ),
            (
                "fn f(o: Option<&User>, xs: List<i64>) { if let Some(u) = o { xs.iter().forEach(k => show(u)) } }",
                &[],
            ),
            (
                "fn f(u: &User, xs: List<i64>) { let r = xs.iter().map(k => u) }",
                &[],
            ),
            // One mistake, one error.
            (
                "fn f(o: Option<&User>) { let g: fn() User = () => o! }",
                &["E0702"],
            ),
        ],
    );
}

#[test]
fn an_owned_use_of_a_borrow_offers_a_clone() {
    for (program, value, fixed) in [
        (
            "fn f(o: Option<&User>) { if let Some(u) = o { take(u) } }",
            "u",
            Some("take(u.clone())"),
        ),
        (
            "fn f(s: &String) { takeText(s) }",
            "s",
            Some("takeText(s.clone())"),
        ),
        (
            "fn f(val: &User) { let r = Row { val, n: 1 } }",
            "val",
            Some("Row { val: val.clone(), n: 1 }"),
        ),
        (
            "fn f(o: Option<&User>) { take(o.unwrap()) }",
            "o.unwrap()",
            Some("take(o.unwrap().clone())"),
        ),
        (
            "fn f(u: &User) { u.consume() }",
            "u",
            Some("u.clone().consume()"),
        ),
        (
            "fn own<T>(x: Option<T>) {}\nfn f<T>(t: &T) { own(Some(t)) }",
            "t",
            None,
        ),
        (
            "struct Once { n: i64 }\nimpl Once { fn clone(self) Once = self }\nfn own(x: Once) {}\nfn f(x: &Once) { own(x) }",
            "x",
            None,
        ),
    ] {
        let source = format!("{PRELUDE}{OWNERS}{program}");
        let diagnostics = check_source(&source).diagnostics;
        let [d] = diagnostics.as_slice() else {
            panic!("{program}: {diagnostics:?}");
        };
        assert_eq!(d.code, "E0702");
        assert_eq!(
            d.message,
            format!("`{value}` is a borrow, but an owned value is needed here")
        );
        assert!(!d.notes.is_empty(), "{program}");
        assert_eq!(d.fixes.len(), usize::from(fixed.is_some()), "{program}");
        let Some(fixed) = fixed else { continue };
        let edit = &d.fixes[0].edits[0];
        let mut source = source.clone();
        source.replace_range(edit.span.clone(), &edit.replacement);
        assert!(source.contains(fixed), "{source}");
        assert!(check_source(&source).diagnostics.is_empty(), "{source}");
    }
}

// ---- §7.2 E0703 by storage position, aliases expanded ----

const STORED: &str = "enum W<T> { One(value: T) }
struct Box<T> { value: T }
type R = &i64
type RR = R
type Pair = (i64, R)
type Name = str
type Tup<T> = (T, &i64)
type Cb = escaping fn(&User) bool
";

#[test]
fn stored_borrows_are_reported() {
    for source in [
        "enum E { A(x: &i64) }",
        "enum E { A(x: str) }",
        "enum E { A(x: []i64) }",
        "enum E<T> { A(x: T, y: List<&T>) }",
        "enum E<T> { A(x: (T, &T)) }",
        "error E { A(x: &String) }",
        "enum E { A(x: R) }",
        "enum E { A(x: Option<RR>) }",
        "struct S { x: R }",
        "struct S { x: Pair }",
        "struct S { x: Name }",
        "struct S { x: Tup<i64> }",
        "type L = List<&i64>",
        "struct S<T> { x: RR }",
        "struct S { x: [2]R }",
        "fn g(x: List<R>) {}",
        "fn g(x: Set<Name>) {}",
        "fn g(x: Map<String, Pair>) {}",
        "fn g(x: Map<(i64, &i64), i64>) {}",
        "fn g() {\n    let x = W<R>.One(value: todo())\n}",
        "fn g(x: W<&i64>) {}",
        "fn g(x: Box<R>) {}",
        "fn g(x: &Box<(i64, str)>) {}",
        "fn g(y: &i64) Box<&i64> = todo()",
        "fn g(x: Option<W<&i64>>) {}",
        "type B = W<&i64>",
        "const C: R = todo()",
        "const C: (Name, Name) = todo()",
        "fn g() {\n    type L = &i64\n    let x: List<L> = todo()\n}",
    ] {
        assert_eq!(codes(&format!("{STORED}{source}\n")), ["E0703"], "{source}");
    }
}

#[test]
fn borrows_outside_storage_are_accepted() {
    for source in [
        "fn g(x: R, y: RR, z: Pair) {}",
        "fn g(x: &List<i64>, y: Option<&User>, z: (&User, i64)) {}",
        "fn g(x: &W<i64>, y: Box<String>, z: Iter<&User>) {}",
        "fn g(x: Option<R>) {}",
        "fn g<T>(x: W<T>, y: Box<T>) {}",
        "struct S { x: Box<i64>, z: Cb }",
        "struct S<R> { x: R, y: List<R> }",
        "enum E { A(x: fn(i64) i64) }",
        "enum E { A(x: escaping fn(&User) bool) }",
        "enum E { A(x: List<Cb>) }",
        "fn g(x: W<Cb>) {}",
        "const C: Name = \"a\"",
        "const C: &str = \"a\"",
    ] {
        assert_eq!(codes(&format!("{STORED}{source}\n")), NONE, "{source}");
    }
}

const GENERIC: &str = "enum W<T> { One(value: T), Two }
type L<T> = List<T>
type M<T> = L<(i64, T)>
type B<T> = W<T>
type Id<T> = T
type Ph<T> = i64
type Sig<T> = fn(W<T>)
type Tup<T> = (T, i64)
type R = &i64
type F = fn(&i64) bool
type S<T> = &str
";

#[test]
fn borrows_stored_by_generic_aliases_are_reported_once() {
    for source in [
        "fn g(x: L<&i64>) {}",
        "fn g(x: L<&String>) {}",
        "fn g(x: L<R>) {}",
        "fn g(x: M<&i64>) {}",
        "fn g(x: B<&i64>) {}",
        "fn g(x: L<fn(i64) i64>) {}",
        "fn g(x: Id<L<&i64>>) {}",
        "fn g(x: Sig<&i64>) {}",
        "enum E { A(x: Id<R>) }",
        "enum E { A(x: B<&i64>) }",
        "struct St { x: Tup<R> }",
        "type C = L<&i64>",
        "fn g() {\n    let x = B<&i64>.Two\n}",
        "const C = W<&i64>.Two",
        "const C: i64 = {\n    let x: W<&i64> = todo()\n    1\n}",
        "const C: W<&i64> = W<&i64>.Two",
        "fn g(x: W<List<&i64>>) {}",
        "fn g(x: W<W<&i64>>) {}",
        "fn g(x: List<fn(W<&i64>)>) {}",
        "fn g(x: List<escaping fn(W<&i64>)>) {}",
        "fn g(x: fn(W<&i64>)) {}",
        "enum E { A(x: fn(W<&i64>)) }",
        "fn g(x: List<fn(&i64) bool>) {}",
        "struct St { x: fn(&i64) bool }",
        "const C: F = todo()",
        "fn g() {\n    type X = &i64\n    {\n        let y: List<X> = todo()\n    }\n}",
    ] {
        assert_eq!(
            codes(&format!("{GENERIC}{source}\n")),
            ["E0703"],
            "{source}"
        );
    }
}

#[test]
fn unstored_borrows_and_fn_signatures_are_accepted() {
    for source in [
        "fn g(x: L<i64>, y: B<String>, z: Ph<&i64>) {}",
        "fn g(x: Id<&i64>, y: Tup<&i64>) {}",
        "fn g(x: List<Ph<&i64>>, y: W<Ph<R>>) {}",
        "enum E { A(x: Ph<&i64>) }",
        "enum E { A(x: fn(&i64) bool, y: F) }",
        "enum E { A(x: (i64, fn(i64) &i64)) }",
        "enum E { A(x: List<fn(&i64) bool>) }",
        "struct St { x: F, y: W<F> }",
        "fn g(x: W<fn(&i64) bool>, y: W<F>, z: B<F>) {}",
        "type G = W<fn(&i64) bool>",
        "const C: S<i64> = \"a\"",
    ] {
        assert_eq!(codes(&format!("{GENERIC}{source}\n")), NONE, "{source}");
    }
}

const DISCARD: &str = "struct W<T> { value: T }
type Ph<T> = i64
type A<T> = Ph<W<T>>
type AA<T> = A<List<T>>
type Fst<T, U> = T
type Sig<T> = fn(T)
type Via<T> = Id<Ph<T>>
type Id<T> = T
";

#[test]
fn arguments_an_alias_discards_are_accepted() {
    for source in [
        "fn g(x: A<&i64>, y: AA<&i64>, z: Via<&i64>) {}",
        "fn g(x: Ph<W<&i64>>, y: Ph<List<&i64>>, z: W<A<&i64>>) {}",
        "fn g(x: List<A<&i64>>, y: Fst<i64, W<&i64>>) {}",
        "struct S { x: Ph<&i64>, y: Ph<str>, z: Ph<[]i64> }",
        "struct S { x: A<&i64>, y: (Ph<&i64>, W<Ph<&i64>>) }",
        "struct S { x: Fst<i64, &i64>, y: Ph<fn(&i64)>, z: Id<Ph<&i64>> }",
        "enum E { P(x: A<&i64>, y: Ph<W<&i64>>) }",
        "type B = Ph<W<&i64>>",
        "const C: A<&i64> = 1",
        "fn g() {\n    type X = A<&i64>\n}",
    ] {
        assert_eq!(codes(&format!("{DISCARD}{source}\n")), NONE, "{source}");
    }
}

#[test]
fn borrows_an_alias_keeps_are_still_reported() {
    for source in [
        "struct S { x: Id<&i64> }",
        "struct S { x: Fst<&i64, i64> }",
        "struct S { x: Sig<&i64> }",
        "struct S { x: (Ph<&i64>, &i64) }",
        "struct S { x: W<Id<&i64>> }",
        "enum E { P(x: Via<i64>, y: Id<&i64>) }",
        "fn g(x: W<Fst<&i64, i64>>) {}",
        "fn g(x: Ph<i64>, y: W<&i64>) {}",
        "type K<T> = Id<W<T>>\nfn g(x: K<&i64>) {}",
        "type K<T, U> = Fst<List<U>, T>\nfn g(x: K<i64, &i64>) {}",
        "type K<T> = (Ph<T>, List<T>)\nfn g(x: K<&i64>) {}",
    ] {
        assert_eq!(
            codes(&format!("{DISCARD}{source}\n")),
            ["E0703"],
            "{source}"
        );
    }
    // An alias in a cycle has no expansion to discard anything from.
    for source in [
        "type C<T> = C<T>\nstruct S { x: C<&i64> }",
        "type C<T> = D<T>\ntype D<T> = C<T>\nstruct S { x: D<&i64> }",
        "type C<T> = C<i64>\nstruct S { x: C<&i64> }",
        "type C<T> = D<T>\ntype D<T> = C<i64>\nstruct S { x: C<&i64> }",
        "type C<T> = D<T>\ntype D<T> = C<i64>\nstruct S { x: D<&i64> }",
        "type C<T, U> = C<U, i64>\nstruct S { x: C<i64, &i64> }",
        "type C<T> = Ph<C<T>>\nstruct S { x: C<&i64> }",
        "type C<T> = C<i64>\ntype E<T> = C<i64>\nstruct S { x: E<&i64> }",
        "type C<T> = C<i64>\ntype E<T> = C<i64>\nstruct S { w: C<i64>, x: E<&i64> }",
    ] {
        assert_eq!(
            codes(&format!("{DISCARD}{source}\n")),
            ["E0314", "E0703"],
            "{source}"
        );
    }
}

#[test]
fn an_inner_declaration_hides_an_outer_local_alias() {
    let source = "fn g() {
    type X = &i64
    {
        struct X { n: i64 }
        let y: List<X> = todo()
    }
}
";
    assert!(!codes(source).contains(&"E0703"), "{:?}", codes(source));
}

#[test]
fn long_alias_chains_are_summarised_once() {
    let mut source = String::from("type A0 = i64\n");
    for i in 1..3000 {
        source.push_str(&format!(
            "type A{i} = A{}\nstruct S{i} {{ x: A{i} }}\n",
            i - 1
        ));
    }
    assert_eq!(codes(&source), NONE);
}

#[test]
fn a_wide_alias_is_summarised_once_per_change() {
    let wide = vec!["B"; 1000].join(", ");
    for (borrow, expected) in [("&i64", &["E0703"][..]), ("i64", &NONE[..])] {
        let source = format!("type B = {borrow}\ntype W = ({wide})\nstruct S {{ x: W }}\n");
        assert_eq!(codes(&source), expected, "{borrow}");
    }
}

// ---- §7.4 lending an exclusive reference ----

const LEND: &str = "struct Two { a: User, b: User }
enum Event { Count(n: i64), Added(u: User), Empty }
fn both(a: &mut User, b: &mut User) {}
fn mixed(a: &mut User, b: &User) {}
fn relay(u: &mut User) &mut User = u
fn view(u: &mut User) &User = u
fn pair(u: &mut User) (&mut User, i64) = (u, 1)
fn reset(e: &mut Event) {}
fn touch(n: &mut i64) {}
fn cond() bool = true
fn load() !i64 = 1
fn run(g: fn()) {}
";

/// Check each body in a function with exclusive references `r` and `q`.
fn lend_cases(cases: &[(&str, &[&str])]) {
    for (body, expected) in cases {
        let source =
            format!("{LEND}fn f(r: &mut User, q: &mut User, n: &mut i64) {{\n{body}\n}}\n");
        assert_eq!(codes(&source), *expected, "{body}");
    }
}

#[test]
fn lent_reference_is_locked_until_the_last_use_of_the_new_name() {
    for conflict in [
        "bump(r)",
        "show(r)",
        "print(r.age)",
        "r.age = 1",
        "r.age += 1",
        "r.greet()",
        "r.rename(\"x\".toString())",
        "let c = r",
        "let c = &r",
        "let c = &mut r",
        "let c = (r, 1)",
        "if cond() { r.age = 1 }",
        "if r.age == 1 {}",
        "{ let c = r\n bump(c) }",
        "let z = load() catch { r.age = 1\n 2 }",
        "let z = load() catch e => { r.age = 1\n 2 }",
        "run(() => { bump(r) })",
        "run(() => { run(() => { r.age = 1 }) })",
    ] {
        for lend in [
            "let a = r",
            "let a = (r)",
            "var a = r",
            "let a: &mut User = r",
            "var a: &mut User = r",
            "var a = q\n a = r",
            "var a: &mut User = q\n a = r",
            "let a = { r }",
            "let a = if cond() { r } else { q }",
            "let a = match 1 { 1 => r, _ => q }",
            "let a = loop { break r }",
            "let b = r\n let a = b",
            "let a = relay(r)",
            "let a = relay(relay(r))",
            "let (a, k) = (r, 1)",
            "let (a, k) = pair(r)",
            "let t = (r, 1)\n let a = t.0",
            "let a = Some(r)!",
            "let a = Some(r).unwrapOr(q)",
            "var a = q\n run(() => { a = r })",
        ] {
            lend_cases(&[
                (&format!("{lend}\n {conflict}\n a.age = 2"), &["E0708"]),
                (&format!("{lend}\n a.age = 2\n {conflict}"), &[]),
            ]);
        }
    }
}

#[test]
fn two_names_of_an_exclusive_reference_cannot_be_used_in_turn() {
    lend_cases(&[
        ("let a = r\n let b = r\n bump(a)\n bump(b)", &["E0708"]),
        ("let a = r\n let b = r\n bump(b)\n bump(a)", &["E0708"]),
        (
            "let a: &mut User = r\n let b: &mut User = r\n bump(b)\n bump(a)",
            &["E0708"],
        ),
        ("let a = r\n let b = a\n a.age = 1\n bump(b)", &["E0708"]),
        (
            "let a = r\n let b = a\n let c = b\n r.age = 1\n bump(c)",
            &["E0708"],
        ),
        ("let a = n\n let b = n\n touch(a)\n touch(b)", &["E0708"]),
        ("let a = n\n print(n)\n touch(a)", &["E0708"]),
        ("let t = (r, r)", &["E0708"]),
        ("let o = Some(r)\n r.age = 1\n bump(o!)", &["E0708"]),
        (
            "if let Some(x) = Some(r) { r.age = 1\n bump(x) }",
            &["E0708"],
        ),
        ("match r { x => { r.age = 1\n bump(x) } }", &["E0708"]),
        ("for u in [r, q] { r.age = 1\n bump(u) }", &["E0708"]),
        ("let l = [r]\n r.age = 1\n print(l.len())", &["E0708"]),
        ("let a = r\n bump(a)\n let b = r\n bump(b)\n bump(r)", &[]),
        ("let a = r\n let b = a\n bump(b)\n bump(a)\n bump(r)", &[]),
        ("let a = r\n let b = r", &[]),
        ("let (a, b) = (r, q)\n bump(a)\n r.age = 1\n bump(b)", &[]),
        ("let v: i64 = n\n touch(n)\n print(v)", &[]),
        ("bump(r)\n bump(r)\n r.age = 1\n bump(r)", &[]),
    ]);
}

#[test]
fn lent_match_payloads_restrict_the_payload_name() {
    for scope in [
        "match o { Some(r) => { BODY }, None => {} }",
        "if let Some(r) = o { BODY }",
        "while let Some(r) = o { BODY\n break }",
    ] {
        for (body, expected) in [
            ("let a = r\n let b = r\n bump(a)\n bump(b)", &["E0708"][..]),
            ("let a = r\n r.age = 1\n bump(a)", &["E0708"]),
            ("both(r, r)", &["E0708"]),
            ("let a = r\n bump(a)\n bump(r)", &NONE),
        ] {
            let source = format!(
                "{LEND}fn f(o: Option<&mut User>) {{ {} }}",
                scope.replace("BODY", body)
            );
            assert_eq!(codes(&source), expected, "{source}");
        }
    }
    for (body, expected) in [
        (
            "match e { Added(u) => { reset(e)\n show(u) }, _ => {} }",
            &["E0708"][..],
        ),
        (
            "match e { Added(u) => { show(u)\n reset(e) }, _ => {} }",
            &NONE,
        ),
        (
            "match e { Count(n) => { reset(e)\n print(n) }, _ => {} }",
            &NONE,
        ),
        ("if let Count(n) = e { reset(e)\n print(n) }", &NONE),
    ] {
        let source = format!("{LEND}fn f(e: &mut Event) {{ {body} }}");
        assert_eq!(codes(&source), expected, "{source}");
    }
}

#[test]
fn lent_references_follow_the_paths_of_the_function() {
    lend_cases(&[
        // Branches and early exits.
        ("if cond() { let a = r\n bump(a) } else { bump(r) }", &[]),
        ("let a = r\n if cond() { bump(a) } else { bump(r) }", &[]),
        (
            "let a = r\n if cond() { bump(a) } else { bump(r) }\n bump(a)",
            &["E0708"],
        ),
        (
            "let a = r\n match 1 { 1 => { bump(r) }, _ => {} }\n bump(a)",
            &["E0708"],
        ),
        (
            "let a = r\n if cond() { r.age = 1\n return }\n bump(a)",
            &[],
        ),
        (
            "let a = r\n if cond() { bump(a)\n return }\n r.age = 1",
            &[],
        ),
        (
            "let a = r\n if cond() { return }\n r.age = 1\n bump(a)",
            &["E0708"],
        ),
        // Loops.
        (
            "let a = r\n for i in 0..3 { bump(a)\n r.age = 1 }",
            &["E0708"],
        ),
        ("let a = r\n while cond() { bump(a)\n bump(r) }", &["E0708"]),
        (
            "let a = r\n loop { bump(a)\n if cond() { break }\n bump(r) }",
            &["E0708"],
        ),
        (
            "let a = r\n while cond() { if cond() { bump(r)\n continue }\n bump(a) }",
            &["E0708"],
        ),
        (
            "let a = r\n loop { if cond() { bump(r)\n break }\n bump(a) }",
            &[],
        ),
        ("for i in 0..3 { let a = r\n bump(a)\n r.age = 1 }", &[]),
        (
            "var a = q\n for i in 0..3 { bump(a)\n r.age = 1\n a = r }",
            &[],
        ),
        (
            "var a = q\n var b = a\n while cond() { bump(b)\n r.age = 1\n b = a\n a = r }",
            &["E0708", "E0708"],
        ),
        // A name that gets another reference stops holding the first one.
        ("var a = r\n bump(a)\n a = q\n r.age = 1\n bump(a)", &[]),
        (
            "var a = r\n if cond() { a = q }\n r.age = 1\n bump(a)",
            &["E0708"],
        ),
        ("var a = r\n a = relay(a)\n bump(a)\n bump(r)", &[]),
        (
            "var a = q\n let c = a\n a = r\n q.age = 1\n bump(c)",
            &["E0708"],
        ),
        ("var a = q\n let c = a\n a = r\n bump(a)\n bump(c)", &[]),
        (
            "var a = q\n { let c = r\n a = c }\n r.age = 1\n bump(a)",
            &["E0708"],
        ),
        // A deferred use runs at the end of the block.
        ("let a = r\n defer bump(a)\n r.age = 1", &["E0708"]),
        ("defer bump(r)\n let a = r\n bump(a)", &[]),
    ]);
}

#[test]
fn closures_and_calls_hold_the_references_they_are_given() {
    lend_cases(&[
        ("let g = () => { bump(r) }\n r.age = 1\n g()", &["E0708"]),
        (
            "let g = () => { bump(r) }\n let h = () => { bump(r) }\n g()\n h()",
            &["E0708"],
        ),
        (
            "let g = () => { print(r.age) }\n r.age = 1\n g()",
            &["E0709"],
        ),
        (
            "let g = () => { print(r.age) }\n show(r)\n g()\n r.age = 1",
            &[],
        ),
        ("let g = () => { bump(r) }\n g()\n r.age = 1", &[]),
        ("let a = r\n run(() => { bump(a)\n r.age = 1 })", &["E0708"]),
        (
            "run(() => { let a = r\n let b = r\n bump(a)\n bump(b) })",
            &["E0708"],
        ),
        ("run(() => { let a = r\n bump(a)\n r.age = 1 })", &[]),
        ("both(r, r)", &["E0708"]),
        ("both(a: r, b: r)", &["E0708"]),
        ("both(relay(r), relay(r))", &["E0708"]),
        ("let a = r\n both(a, r)", &["E0708"]),
        ("mixed(r, r)", &["E0708"]),
        ("mixed(r, &r)", &["E0708"]),
        ("both(r, q)\n both(q, r)", &[]),
        ("let a = view(r)\n r.age = 1\n show(a)", &["E0708"]),
    ]);
}

#[test]
fn stored_and_replaced_references_stay_lent() {
    lend_cases(&[
        (
            "var l = [q]\n l.push(r)\n r.age = 1\n print(l.len())",
            &["E0708"],
        ),
        (
            "var l = [q]\n l[0] = r\n r.age = 1\n print(l.len())",
            &["E0708"],
        ),
        ("var l = [q]\n l.push(r)\n print(l.len())\n r.age = 1", &[]),
        (
            "var t = (r, 1)\n t.0 = q\n q.age = 1\n let a = t.0\n bump(a)",
            &["E0708"],
        ),
        (
            "let g = relay\n var a = r\n a = g(q)\n let b = a\n a.age = 1\n bump(b)",
            &["E0708"],
        ),
        (
            "let g = relay\n let a: &mut User = g(r)\n let b = a\n a.age = 1\n bump(b)",
            &["E0708"],
        ),
    ]);
}

#[test]
fn method_parameters_decide_how_a_reference_is_lent() {
    let items = "struct Cell<T> { v: T }
impl<T> Cell<T> {
    fn look(self: &Cell<T>, a: &User, b: &User) {}
    fn swap(self: &Cell<T>, a: &mut User, b: &mut User) {}
}
struct Plain { n: i64 }
impl Plain {
    fn look(self: &Plain, a: &User, b: &User) {}
    fn swap(self: &Plain, a: &mut User, b: &mut User) {}
    fn lookAt(a: &User, b: &User) {}
    fn swapAt(a: &mut User, b: &mut User) {}
}
impl Two { fn merge(self: &mut Two, o: &mut Two) {} }
";
    for (call, exclusive) in [
        ("c.look", false),
        ("p.look", false),
        ("Plain.lookAt", false),
        ("c.swap", true),
        ("p.swap", true),
        ("Plain.swapAt", true),
    ] {
        let check = |body: &str| {
            codes(&format!(
                "{LEND}{items}fn f(r: &mut User, q: &mut User, c: &Cell<i64>, p: &Plain) {{\n{body}\n}}"
            ))
        };
        let twice: &[&str] = if exclusive { &["E0708"] } else { &NONE };
        assert_eq!(check(&format!("{call}(r, r)")), twice, "{call}");
        assert_eq!(
            check(&format!("{call}(r, q)\n {call}(q, r)")),
            NONE,
            "{call}"
        );
        assert_eq!(
            check(&format!("let a = r\n {call}(r, q)\n bump(a)")),
            ["E0708"],
            "{call}"
        );
    }
    let merge = |arg: &str| {
        codes(&format!(
            "{LEND}{items}fn f(r: &mut Two, q: &mut Two) {{ r.merge({arg}) }}"
        ))
    };
    assert_eq!(merge("r"), ["E0708"]);
    assert_eq!(merge("q"), NONE);
}

#[test]
fn shared_views_of_an_exclusive_reference_allow_reads() {
    lend_cases(&[
        (
            "let a: &User = r\n show(r)\n let b: &User = r\n show(a)\n show(b)",
            &[],
        ),
        ("let a: &User = r\n r.age = 1\n show(a)", &["E0709"]),
        ("let a: &User = r\n bump(r)\n show(a)", &["E0709"]),
        (
            "let a: &User = r\n let b = r\n bump(b)\n show(a)",
            &["E0709"],
        ),
        ("let b = r\n let a: &User = b\n show(r)\n show(a)", &[]),
        (
            "let b = r\n let a: &User = b\n r.age = 1\n show(a)",
            &["E0709"],
        ),
    ]);
    let shared = "fn f(r: &User) { let a = r\n let b = r\n show(a)\n show(b)\n show(r) }";
    assert_eq!(codes(shared), NONE);
    let fields = |body: &str| codes(&format!("{LEND}fn f(r: &mut Two) {{ {body} }}"));
    assert_eq!(
        fields("let a = &mut r.a\n let b = &mut r.b\n both(a, b)"),
        NONE
    );
    assert_eq!(
        fields("let a = &mut r.a\n let b = r\n b.a.age = 1\n bump(a)"),
        ["E0708"]
    );
}

#[test]
fn lent_reference_message_names_the_holder() {
    let source = format!("{PRELUDE}fn f(r: &mut User) {{\n let a = r\n r.age = 1\n bump(a)\n}}\n");
    let found = check_source(&source).diagnostics;
    let [d] = found.as_slice() else {
        panic!("{found:?}");
    };
    assert_eq!(
        d.message,
        "cannot write `r.age` while `a` holds the value of `r`"
    );
    let labels: Vec<_> = d
        .labels
        .iter()
        .map(|l| (&source[l.span.clone()], l.message.as_str()))
        .collect();
    assert_eq!(
        labels,
        [("let a = r", "`r` is lent here"), ("a", "`a` is used here"),]
    );
    assert_eq!(
        d.notes,
        ["use `a` here, or move this after the last use of `a` (spec §7.4)"]
    );
}

#[test]
fn a_mix_of_exclusive_and_shared_references_is_not_exclusive() {
    let check = |body: &str| {
        let source = format!(
            "{LEND}fn fail(u: &mut User) !&mut User = u\n\
             fn f(q: &mut User, r: &mut User, s: &User, g: fn(&mut User) &User) {{\n{body}\n}}\n"
        );
        codes(&source)
    };
    for name in [
        "let a = loop { if cond() { break q }\n break s }",
        "let a = loop { if cond() { break s }\n break q }",
        "let a = loop { if cond() { break q }\n break g(q) }",
        "let a = loop { let z = loop { if cond() { break q }\n break s }\n break z }",
        "let (a, k) = loop { if cond() { break (q, 1) }\n break (s, 2) }",
        "let a = Some(s).unwrapOr(q)",
        "let a = Some(q).unwrapOr(s)",
        "let a = Some(s).or(Some(q))!",
        "let (a, k) = if cond() { (q, 1) } else { (s, 2) }",
        "let (a, k) = ((if cond() { q } else { s }), 1)",
        "let t = if cond() { (q, 1) } else { (s, 2) }\n let a = t.0",
        "let a = fail(q) catch s",
        "let a = if cond() { q } else { s }",
        "let b = if cond() { q } else { s }\n let a = b",
    ] {
        assert_eq!(
            check(&format!("{name}\n bump(&mut a)")),
            ["E0301"],
            "{name}"
        );
    }
    for list in ["[q, s]", "[s, q]"] {
        let body = format!("for a in {list} {{ bump(&mut a) }}");
        assert_eq!(check(&body), ["E0301"], "{list}");
    }
    assert_eq!(
        check("let a = loop { if cond() { break q }\n break s }\n bump(a)"),
        ["E0401"]
    );
    // An owned value next to a lent one is not exclusive either.
    assert_eq!(
        check("let t = (q, s.age)\n let (a, k) = t\n touch(&mut k)"),
        ["E0301"]
    );
    for name in [
        "let a = loop { if cond() { break q }\n break r }",
        "let a = if cond() { q } else { r }",
        "let a = q",
    ] {
        assert_eq!(check(&format!("{name}\n bump(&mut a)\n q.age = 1")), NONE);
    }
    // The mix only reads `q`.
    for name in [
        "let a = loop { if cond() { break q }\n break s }",
        "let a = if cond() { q } else { s }",
        "let a = match 1 { 1 => q, _ => s }",
        "let a = Some(s).unwrapOr(q)",
    ] {
        assert_eq!(
            check(&format!("{name}\n show(q)\n show(a)")),
            NONE,
            "{name}"
        );
        assert_eq!(
            check(&format!("{name}\n bump(q)\n show(a)")),
            ["E0709"],
            "{name}"
        );
    }
}

#[test]
fn a_loop_value_keeps_the_borrows_of_its_breaks() {
    for (body, expected) in [
        (
            "let a = &mut u\n let x = loop { break a }\n u.age = 1\n bump(x)",
            &["E0708"][..],
        ),
        (
            "let x = loop { break (&mut u) }\n u.age = 1\n bump(x)",
            &["E0708"],
        ),
        (
            "let a = &u\n let x = loop { break a }\n u.age = 1\n show(x)",
            &["E0709"],
        ),
        (
            "let a = &mut u\n let x = loop { break loop { break a } }\n u.age = 1\n bump(x)",
            &["E0708"],
        ),
        (
            "let a = &mut u\n let x = loop { break a }\n bump(x)\n u.age = 1",
            &[],
        ),
    ] {
        let source = format!("{LEND}fn f(v: User) {{\nvar u = v\n{body}\n}}\n");
        assert_eq!(codes(&source), expected, "{body}");
    }
    lend_cases(&[
        (
            "let a = loop { break r }\n let b = a\n bump(a)\n bump(b)",
            &["E0708"],
        ),
        (
            "let a = if cond() { loop { break r } } else { q }\n let b = a\n bump(a)\n bump(b)",
            &["E0708"],
        ),
        (
            "let a = loop { break r }\n let b = a\n bump(b)\n bump(a)\n bump(r)",
            &[],
        ),
        (
            "let (a, k) = loop { break (r, 1) }\n r.age = 1\n a.age = 2",
            &["E0708"],
        ),
        (
            "let o = loop { break Some(r) }\n r.age = 1\n let a = o!\n a.age = 2",
            &["E0708"],
        ),
        (
            "let l = loop { break [r] }\n bump(r)\n print(l.len())",
            &["E0708"],
        ),
        (
            "let (a, k) = loop { break (r, 1) }\n a.age = 2\n r.age = 1",
            &[],
        ),
        (
            "let t = loop { break (r, q.age) }\n let (a, k) = t\n touch(k)",
            &["E0712"],
        ),
    ]);
}

#[test]
fn a_number_read_through_a_reference_is_not_lent() {
    let check = |body: &str| {
        let source = format!(
            "{LEND}struct Pt {{ x: i64 }}\nstruct Bag {{ items: List<i64> }}\nstruct Gen<T> {{ v: T }}\n\
             enum Num {{ Is(x: i64), No }}\n\
             fn f(n: &mut i64, o: &mut i64, xs: &mut List<i64>, st: &mut Set<i64>, m: &mut Map<i64, i64>, p: &mut Pt, h: &mut Bag) {{\n{body}\n}}\n"
        );
        codes(&source)
    };
    for (store, read) in [
        ("let t = Pt { x: n }", "t.x"),
        ("let t = Pt { x: if cond() { n } else { o } }", "t.x"),
        ("let t = Gen { v: n }", "t.v"),
        ("xs.push(n)", "xs.len()"),
        ("xs.insert(0, n)", "xs.len()"),
        ("xs[0] = n", "xs[0]"),
        ("var l = [0]\n l[0] = n", "l[0]"),
        ("var l = [0]\n l.push(n)", "l.len()"),
        ("let l = [1, n]", "l.len()"),
        ("let l: List<i64> = [n]", "l.len()"),
        ("h.items.push(n)", "h.items.len()"),
        ("p.x = n", "p.x"),
        ("st.insert(n)", "st.len()"),
        ("m.insert(n, n)", "m.len()"),
        (
            "let e = Num.Is(n)\n let k = match e { Is(x) => x, No => 0 }",
            "k",
        ),
        (
            "let e = Is(n)\n let k = match e { Is(x) => x, No => 0 }",
            "k",
        ),
        ("let k = if cond() { n } else { 1 }", "k"),
        ("let k = if cond() { n } else { p.x }", "k"),
        ("let k = if cond() { n } else { o + 1 }", "k"),
        ("let k = match 1 { 1 => 2, _ => n }", "k"),
        ("let k = loop { if cond() { break 1 }\n break n }", "k"),
        ("let k = load() catch n", "k"),
    ] {
        assert_eq!(
            check(&format!("{store}\n touch(n)\n print({read})")),
            NONE,
            "{store}"
        );
    }
    for (store, read) in [
        ("let k = n", "k"),
        ("let l = [n]", "l.len()"),
        ("let l = [n, o]", "l.len()"),
        ("let t = (n, 1)", "t.0"),
        ("var l = [o]\n l.push(n)", "l.len()"),
        ("var l = [o]\n l[0] = n", "l.len()"),
        ("let k = if cond() { n } else { o }", "k"),
        ("let t = (o, 1)\n let k = if cond() { n } else { t.0 }", "k"),
        ("let k = loop { if cond() { break o }\n break n }", "k"),
    ] {
        assert_eq!(
            check(&format!("{store}\n touch(n)\n print({read})")),
            ["E0708"],
            "{store}"
        );
    }
}

#[test]
fn a_path_that_panics_does_not_use_a_lent_value_again() {
    lend_cases(&[
        (
            "let a = r\n if cond() { bump(r)\n panic(\"x\") }\n bump(a)",
            &[],
        ),
        (
            "let a = r\n if cond() { bump(a) } else { bump(r)\n todo() }\n bump(a)",
            &[],
        ),
        (
            "let a = r\n match 1 { 1 => { bump(r)\n panic(\"x\") }, _ => {} }\n bump(a)",
            &[],
        ),
        (
            "let a = r\n while cond() { bump(r)\n panic(\"x\") }\n bump(a)",
            &[],
        ),
        (
            "let a = r\n let z = load() catch { bump(r)\n panic(\"x\") }\n bump(a)",
            &[],
        ),
        (
            "let a = r\n defer bump(a)\n if cond() { bump(r)\n panic(\"x\") }",
            &[],
        ),
        (
            "let a = r\n if cond() { bump(r)\n bump(a)\n panic(\"x\") }",
            &["E0708"],
        ),
        (
            "let a = r\n while cond() { bump(r)\n if cond() { panic(\"x\") } }\n bump(a)",
            &["E0708"],
        ),
        (
            "let a = r\n if cond() { bump(r) }\n bump(a)\n panic(\"x\")",
            &["E0708"],
        ),
        (
            "let a = if cond() { r } else { panic(\"x\") }\n r.age = 1\n a.age = 1",
            &["E0708"],
        ),
    ]);
    // A function of the package with that name returns.
    let source = format!(
        "{LEND}fn panic(s: &str) {{}}\nfn f(r: &mut User) {{\n let a = r\n if cond() {{ bump(r)\n panic(\"x\") }}\n bump(a)\n}}\n"
    );
    assert_eq!(codes(&source), ["E0708"]);
}

#[test]
fn a_receiver_is_held_while_its_arguments_are_evaluated() {
    let prelude = "impl User { fn setAge(self: &mut User, n: i64) {}\n fn plus(self: &User, n: i64) i64 = n }\n\
                   fn ageOf(u: &User) i64 = u.age\nfn grow(u: &mut User) i64 = u.age\n";
    for (body, expected) in [
        ("let a = r\n a.setAge(ageOf(r))", &["E0708"][..]),
        ("let a = r\n a.setAge(r.age)", &["E0708"]),
        ("let a: &User = r\n print(a.plus(grow(r)))", &["E0709"]),
        ("let a: &User = r\n print(a.plus(ageOf(r)))", &[]),
        ("r.setAge(ageOf(r))\n r.setAge(r.age)", &[]),
        ("let a = r\n a.setAge(ageOf(a))", &[]),
    ] {
        let source = format!("{LEND}{prelude}fn f(r: &mut User) {{\n{body}\n}}\n");
        assert_eq!(codes(&source), expected, "{body}");
    }
    let source = "fn f(xs: &mut List<u64>) {\n xs.push(xs.len())\n xs.push(xs[0])\n}\n";
    assert_eq!(codes(source), NONE);
}

#[test]
fn a_conflict_is_kept_after_the_names_in_it_end() {
    lend_cases(&[
        (
            "var x = q\n { let t = r\n x = t\n bump(t) }\n bump(x)",
            &["E0708"],
        ),
        (
            "var x = q\n while cond() { let t = r\n x = t\n bump(t) }\n bump(x)",
            &["E0708"],
        ),
        ("var x = q\n { let t = r\n x = t }\n bump(x)\n bump(r)", &[]),
        (
            "var x = q\n while cond() { let t = r\n x = t }\n bump(x)",
            &[],
        ),
        (
            "let a = r\n let b = a\n let c = b\n bump(a)\n print(1)\n bump(c)",
            &["E0708"],
        ),
        (
            "let a = r\n let b = a\n { let a = q\n bump(a) }\n bump(r)\n bump(b)",
            &["E0708"],
        ),
        ("let a = r\n defer bump(a)\n bump(r)\n print(1)", &["E0708"]),
    ]);
}

#[test]
fn many_names_of_one_reference_are_checked_quickly() {
    let mut chain = String::from("let a0 = r\n");
    let mut loops = String::new();
    for i in 1..1500 {
        chain.push_str(&format!("let a{i} = a{}\n", i - 1));
    }
    chain.push_str("bump(r)\nbump(a1499)");
    for i in 0..400 {
        loops.push_str(&format!(
            "let a{i} = r\nfor x{i} in 0..3 {{ bump(a{i}) }}\n"
        ));
    }
    let mut live = String::from("let b0 = r\n");
    for i in 1..300 {
        live.push_str(&format!("let b{i} = b{}\n", i - 1));
    }
    for i in (0..300).rev() {
        live.push_str(&format!("bump(b{i})\n"));
    }
    lend_cases(&[(&chain, &["E0708"]), (&loops, &[]), (&live, &[])]);
}

#[test]
fn lent_reference_notes_say_what_to_do() {
    let note = |body: &str| {
        let source = format!(
            "{PRELUDE}{LEND}fn aged(u: &mut User, n: i64) {{}}\nfn f(r: &mut User) {{\n{body}\n}}\n"
        );
        let found = check_source(&source).diagnostics;
        let [d] = found.as_slice() else {
            panic!("{body}: {found:?}");
        };
        d.notes.join("\n")
    };
    for (body, expected) in [
        (
            "both(r, r)",
            "a call cannot take `r` twice: pass it to one parameter, or make separate calls (spec §7.4)",
        ),
        (
            "aged(r, r.age)",
            "a call cannot take `r` and use it in another argument: do that before the call and pass the result (spec §7.4)",
        ),
        (
            "let t = (r, r)",
            "one value cannot hold `r` twice: use it in one place only (spec §7.4)",
        ),
        (
            "let a: &User = r\n r.age = 1\n show(a)",
            "move this after the last use of `a` (spec §7.4)",
        ),
    ] {
        assert_eq!(note(body), expected, "{body}");
    }
}
