//! The reject set: wrong programs and the diagnostic code each one should get.
//!
//! Every case is either in `REJECTED` or in `STILL_ACCEPTED`, under the public
//! issue it belongs to, and has a control: a valid program close to it that
//! checks clean. CONTRIBUTING.md says how to add or move a case.

use std::collections::HashSet;

use crate::check_source;

/// Length of `REJECTED`. Change it only together with that list.
const REJECTED_COUNT: usize = 63;

/// Length of `STILL_ACCEPTED`. Change it only together with that list.
const STILL_ACCEPTED_COUNT: usize = 51;

struct Case {
    name: &'static str,
    issue: u32,
    /// What `wrong` gets, or should get while it is still accepted.
    code: &'static str,
    prelude: &'static str,
    wrong: &'static str,
    control: &'static str,
}

const fn case(
    name: &'static str,
    issue: u32,
    code: &'static str,
    prelude: &'static str,
    wrong: &'static str,
    control: &'static str,
) -> Case {
    Case {
        name,
        issue,
        code,
        prelude,
        wrong,
        control,
    }
}

const NONE: &str = "";

/// #139: aliases of an exclusive reference.
const MUTS: &str = "struct User { age: i64 }
fn bump(u: &mut User) {}
";

/// #150: tuple writes through closures.
const CLOSURES: &str = "struct User { age: i64 }
fn run(g: fn()) { g() }
fn mk() User = User { age: 1 }
";

/// #152, #183: reference pointees.
const REFS: &str = "struct User { age: i64 }
struct Other { k: i64 }
struct W { u: User }
fn g(o: &User) {}
fn h(o: &Other) {}
fn mk() User = User { age: 1 }
";

/// #153, #182: borrowed values in owning places.
const OWN: &str = "struct User {
    name: String
    age: i64 = 0
}
struct Row { val: User }
enum Event { Added(u: User), Empty }
enum E { Go(u: User), Stop }
fn own(x: User) {}
fn show(x: &User) {}
fn mk() User = User { name: \"a\".toString() }
";

#[rustfmt::skip]
const REJECTED: &[Case] = &[
    // #139
    case("two_aliases_of_mut_option_parameter", 139, "E0701", MUTS,
        "fn f(o: Option<&mut User>) { let a = o\nlet b = o\nbump(a!)\nbump(b!) }",
        "fn f(o: Option<&mut User>) { let a = o\nbump(a!) }"),

    // #150
    case("captured_tuple_write_direct_let_call", 150, "E0707", CLOSURES,
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nlet g = () => { p.0 = &owner }\ng()\n}\nlet (a, b) = p\nprint(a.age)\n}",
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nlet g = () => { p.0 = o }\ng()\n}\nlet (a, b) = p\nprint(a.age)\n}"),

    // #152
    case("ref_argument", 152, "E0401", REFS,
        "fn f(u: &User) { h(u) }",
        "fn f(u: &User) { g(u) }"),
    case("ref_annotated_let", 152, "E0401", REFS,
        "fn f(u: &User) { let o: &Other = u }",
        "fn f(u: &User) { let o: &User = u }"),
    case("ref_annotated_var", 152, "E0401", REFS,
        "fn f(u: &User) { var o: &Other = u }",
        "fn f(u: &User) { var o: &User = u }"),
    case("ref_direct_borrow", 152, "E0401", REFS,
        "fn f(w: &W) { h(&w.u) }",
        "fn f(w: &W) { g(&w.u) }"),
    case("ref_alias", 152, "E0401", REFS,
        "fn f(u: &User) { let a = u\nh(a) }",
        "fn f(u: &User) { let a = u\ng(a) }"),
    case("ref_iterator_item", 152, "E0401", REFS,
        "fn f(xs: &List<User>) { for u in xs.iter() { h(u) } }",
        "fn f(xs: &List<User>) { for u in xs.iter() { g(u) } }"),
    case("ref_first_item", 152, "E0401", REFS,
        "fn f(xs: &List<User>) { h(xs.first()!) }",
        "fn f(xs: &List<User>) { g(xs.first()!) }"),
    case("ref_option_payload", 152, "E0401", REFS,
        "fn f(o: Option<&User>) { if let Some(u) = o { h(u) } }",
        "fn f(o: Option<&User>) { if let Some(u) = o { g(u) } }"),
    case("ref_owned_call_result", 152, "E0401", REFS,
        "fn f() { h(&mk()) }",
        "fn f() { g(&mk()) }"),
    case("ref_named_argument", 152, "E0401", REFS,
        "fn f(u: &User) { h(o: u) }",
        "fn f(u: &User) { g(o: u) }"),
    case("ref_mut_annotated_let", 152, "E0401", NONE,
        "fn f(s: &mut String) { let a: &mut i64 = s }",
        "fn f(s: &mut String) { let a: &mut String = s }"),
    case("ref_literal_case_type", 152, "E0401", NONE,
        "fn val(o: &Option<bool>) {}\nfn f() { val(&Some(1)) }",
        "fn val(o: &Option<u8>) {}\nfn f() { val(&Some(1)) }"),
    case("ref_literal_case_range", 152, "E0401", NONE,
        "fn val(o: &Option<u8>) {}\nfn f() { val(&Some(256)) }",
        "fn val(o: &Option<u8>) {}\nfn f() { val(&Some(255)) }"),
    case("ref_assignment", 152, "E0401", REFS,
        "fn f(o: &Other, u: &User) { var a: &Other = o\na = u }",
        "fn f(o: &User, u: &User) { var a: &User = o\na = u }"),
    case("ref_return", 152, "E0401", REFS,
        "fn f(u: &User) &Other = u",
        "fn f(u: &User) &User = u"),
    case("ref_shared_scalar", 152, "E0401", NONE,
        "fn k(a: &i64) {}\nfn f(b: &bool) { k(b) }",
        "fn k(a: &bool) {}\nfn f(b: &bool) { k(b) }"),

    // #153
    case("owned_argument", 153, "E0702", OWN,
        "fn f(u: &User) { own(u) }",
        "fn f(u: &User) { own(u.clone()) }"),
    case("owned_argument_from_alias", 153, "E0702", OWN,
        "fn f(u: &User) { let z = u\nown(z) }",
        "fn f(u: &User) { let z = u\nown(z.clone()) }"),
    case("owned_annotated_let", 153, "E0702", OWN,
        "fn f(u: &User) { let z: User = u }",
        "fn f(u: &User) { let z: &User = u }"),
    case("owned_struct_field", 153, "E0702", OWN,
        "fn f(u: &User) { let r = Row { val: u } }",
        "fn f(u: &User) { let r = Row { val: u.clone() } }"),
    case("owned_struct_field_shorthand", 153, "E0702", OWN,
        "fn f(val: &User) { let r = Row { val } }",
        "fn f(val: User) { let r = Row { val } }"),
    case("owned_struct_spread", 153, "E0702", OWN,
        "fn f(u: &User) { let z = User { age: 2, ...u } }",
        "fn f(u: &User) { let z = User { age: 2, ...u.clone() } }"),
    case("owned_assignment", 153, "E0702", OWN,
        "fn f(u: &User) { var z = mk()\nz = u\nshow(&z) }",
        "fn f(u: &User) { var z = mk()\nz = u.clone()\nshow(&z) }"),
    case("owned_field_assignment", 153, "E0702", OWN,
        "fn f(u: &User) { var row = Row { val: mk() }\nrow.val = u }",
        "fn f(u: &User) { var row = Row { val: mk() }\nrow.val = u.clone() }"),
    case("owned_index_assignment", 153, "E0702", OWN,
        "fn f(u: &User) { var xs: List<User> = [mk()]\nxs[0] = u }",
        "fn f(u: &User) { var xs: List<User> = [mk()]\nxs[0] = u.clone() }"),
    case("owned_return_tail", 153, "E0702", OWN,
        "fn f(u: &User) User { u }",
        "fn f(u: &User) &User { u }"),
    case("owned_return_statement", 153, "E0702", OWN,
        "fn f(u: &User) User { return u }",
        "fn f(u: &User) User { return u.clone() }"),
    case("owned_return_from_if", 153, "E0702", OWN,
        "fn f(u: &User, c: bool) User { if c { u } else { mk() } }",
        "fn f(u: &User, c: bool) User { if c { u.clone() } else { mk() } }"),
    case("owned_some_payload", 153, "E0702", OWN,
        "fn f(u: &User) { let o: Option<User> = Some(u) }",
        "fn f(u: &User) { let o: Option<User> = Some(u.clone()) }"),
    case("owned_enum_payload", 153, "E0702", OWN,
        "fn f(u: &User) { let e = Event.Added(u) }",
        "fn f(u: &User) { let e = Event.Added(u.clone()) }"),
    case("owned_by_value_self", 153, "E0702", OWN,
        "impl User { fn consume(self) {} }\nfn f(u: &User) { u.consume() }",
        "impl User { fn consume(self: &User) {} }\nfn f(u: &User) { u.consume() }"),
    case("owned_list_slot", 153, "E0702", OWN,
        "fn f(u: &User) { let xs: List<User> = [u] }",
        "fn f(u: &User) { let xs: List<User> = [u.clone()] }"),
    case("owned_tuple_slot", 153, "E0702", OWN,
        "fn f(u: &User) { let t: (User, i64) = (u, 1) }",
        "fn f(u: &User) { let t: (User, i64) = (u.clone(), 1) }"),
    case("owned_list_push", 153, "E0702", OWN,
        "fn f(u: &User) { var xs: List<User> = []\nxs.push(u) }",
        "fn f(u: &User) { var xs: List<User> = []\nxs.push(u.clone()) }"),
    case("owned_unwrap_or", 153, "E0702", OWN,
        "fn f(u: &User, o: Option<User>) { let z = o.unwrapOr(u) }",
        "fn f(u: &User, o: Option<User>) { let z = o.unwrapOr(u.clone()) }"),
    case("owned_lambda_argument", 153, "E0702", OWN,
        "fn f(u: &User) { let g = () => own(u) }",
        "fn f(u: &User) { let g = () => own(u.clone()) }"),
    case("owned_lambda_result", 153, "E0702", OWN,
        "fn f(u: &User) { let g: fn() User = () => u }",
        "fn f(u: &User) { let g: fn() User = () => u.clone() }"),
    case("owned_from_if_let_payload", 153, "E0702", OWN,
        "fn f(o: Option<&User>) { if let Some(u) = o { own(u) } }",
        "fn f(o: Option<&User>) { if let Some(u) = o { show(u) } }"),
    case("owned_from_match_payload", 153, "E0702", OWN,
        "fn f(o: Option<&User>) { match o { Some(u) => own(u), None => {} } }",
        "fn f(o: Option<&User>) { match o { Some(u) => show(u), None => {} } }"),
    case("owned_from_unwrap", 153, "E0702", OWN,
        "fn f(o: Option<&User>) { own(o!) }",
        "fn f(o: Option<&User>) { show(o!) }"),
    case("owned_from_borrowed_self", 153, "E0702", OWN,
        "impl User { fn give(self: &User) { own(self) } }",
        "impl User { fn give(self: &User) { show(self) } }"),
    case("owned_from_field_borrow", 153, "E0702", OWN,
        "fn f(r: Row) { own(&r.val) }",
        "fn f(r: Row) { show(&r.val) }"),
    case("owned_from_field_through_borrow", 153, "E0702", OWN,
        "fn f(r: &Row) { own(r.val) }",
        "fn f(r: &Row) { own(r.val.clone()) }"),
    case("owned_from_tuple_slot_through_borrow", 153, "E0702", OWN,
        "fn f(t: &(User, i64)) { own(t.0) }",
        "fn f(t: &(User, i64)) { own(t.0.clone()) }"),
    case("owned_from_iterator_item", 153, "E0702", OWN,
        "fn f(xs: &List<User>) { for u in xs.iter() { own(u) } }",
        "fn f(xs: &List<User>) { for u in xs.iter() { show(u) } }"),
    case("owned_from_iter_mut_item", 153, "E0702", OWN,
        "fn f() { var xs: List<User> = [mk()]\nfor u in xs.iterMut() { own(u) } }",
        "fn f() { var xs: List<User> = [mk()]\nfor u in xs.iterMut() { show(u) } }"),
    case("owned_from_generic_borrow", 153, "E0702", NONE,
        "fn own<T>(x: T) {}\nfn f<T>(u: &T) { own(u) }",
        "fn show<T>(x: &T) {}\nfn f<T>(u: &T) { show(u) }"),
    case("owned_from_set_item", 153, "E0702", OWN,
        "fn f(s: &Set<String>) { for x in s.iter() { let y: String = x } }",
        "fn f(s: &Set<String>) { for x in s.iter() { let y: &String = x } }"),
    case("owned_from_slice_item", 153, "E0702", OWN,
        "fn f(xs: []User) { for u in xs.iter() { own(u) } }",
        "fn f(xs: []User) { for u in xs.iter() { show(u) } }"),
    case("owned_from_find_unwrap", 153, "E0702", OWN,
        "fn f(xs: &List<User>) { own(xs.iter().find(x => true)!) }",
        "fn f(xs: &List<User>) { show(xs.iter().find(x => true)!) }"),
    case("ref_alias_typed_let", 152, "E0401", REFS,
        "type O = &Other\nfn f(u: &User) { let a: O = u }",
        "type O = &User\nfn f(u: &User) { let a: O = u }"),
    case("owned_from_reference_alias", 153, "E0702", OWN,
        "type R = &User\nfn f(u: R) { own(u) }",
        "type R = &User\nfn f(u: R) { own(u.clone()) }"),

    // #196
    case("value_as_option_type_argument", 196, "E0308", NONE,
        "fn f() { const M = 4\nlet x: Option<M> = Some(\"s\") }",
        "fn f() { const M = 4\nlet x: Option<i64> = Some(4) }"),
    case("value_as_list_element_type", 196, "E0308", NONE,
        "fn f() { const M = 2 + 2\nlet x: List<M> = [] }",
        "fn f() { const M = 2 + 2\nlet x: List<i64> = [] }"),
    case("value_as_set_element_type", 196, "E0308", "const M = 4\n",
        "fn f(x: Set<M>) {}",
        "fn f(x: Set<i64>) {}"),
    case("value_as_map_key_type", 196, "E0308", NONE,
        "fn f(comptime m: usize, x: Map<m, bool>) {}",
        "fn f(comptime m: usize, x: Map<usize, bool>) {}"),
    case("value_as_map_entry_type", 196, "E0308", NONE,
        "fn f() { const M = 4\nlet x: Map<bool, M> = todo() }",
        "fn f() { const M = 4\nlet x: Map<bool, i64> = todo() }"),
    case("value_as_type_argument_of_mixed_enum", 196, "E0308",
        "enum Sized<T, comptime N: usize> { Value(v: T) }\n",
        "fn f<T, comptime N: usize>(x: Sized<N, N>) {}",
        "fn f<T, comptime N: usize>(x: Sized<T, N>) {}"),
    case("value_in_collection_of_mixed_struct", 196, "E0308",
        "struct Buffer<T, comptime N: usize> { items: [N]T }\n",
        "fn f<T, comptime N: usize>(buf: List<Buffer<T, N>>, wrong: List<N>) {}",
        "fn f<T, comptime N: usize>(buf: List<Buffer<T, N>>, good: List<T>) {}"),
    case("owned_push_to_alias_typed_list", 153, "E0702", OWN,
        "type Users = List<User>\nfn f(u: &User) { var xs: Users = []\nxs.push(u) }",
        "type Users = List<User>\nfn f(u: &User) { var xs: Users = []\nxs.push(u.clone()) }"),
    case("owned_return_in_alias_typed_list", 153, "E0702", OWN,
        "type Users = List<User>\nfn f(u: &User) Users { return [u] }",
        "type Users = List<User>\nfn f(u: &User) Users { return [u.clone()] }"),
];

#[rustfmt::skip]
const STILL_ACCEPTED: &[Case] = &[
    // #139
    case("two_mut_aliases_of_parameter", 139, "E0701", MUTS,
        "fn f(r: &mut User) { let a = r\nlet b = r\nbump(a)\nbump(b) }",
        "fn f(r: &mut User) { let a = r\nbump(a) }"),
    case("original_used_while_alias_live", 139, "E0701", MUTS,
        "fn f(r: &mut User) { let a = r\nbump(r)\nbump(a) }",
        "fn f(r: &mut User) { let a = r\nbump(a) }"),
    case("two_mut_aliases_of_match_payload", 139, "E0701", MUTS,
        "fn f(o: Option<&mut User>) { match o { Some(r) => { let a = r\nlet b = r\nbump(a)\nbump(b) }, None => {} } }",
        "fn f(o: Option<&mut User>) { match o { Some(r) => { let a = r\nbump(a) }, None => {} } }"),

    // #150
    case("captured_tuple_write_inline_closure", 150, "E0707", CLOSURES,
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nrun(() => { p.0 = &owner })\n}\nlet (a, b) = p\nprint(a.age)\n}",
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nrun(() => { p.0 = o })\n}\nlet (a, b) = p\nprint(a.age)\n}"),
    case("captured_tuple_write_named_closure", 150, "E0707", CLOSURES,
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nlet g = () => { p.0 = &owner }\nrun(g)\n}\nlet (a, b) = p\nprint(a.age)\n}",
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nlet g = () => { p.0 = o }\nrun(g)\n}\nlet (a, b) = p\nprint(a.age)\n}"),
    case("captured_tuple_write_var_closure", 150, "E0707", CLOSURES,
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nvar g = () => { p.0 = &owner }\ng()\n}\nlet (a, b) = p\nprint(a.age)\n}",
        "fn f(o: &User) {\nvar p = (o, mk())\n{\nlet owner = mk()\nvar g = () => { p.0 = o }\ng()\n}\nlet (a, b) = p\nprint(a.age)\n}"),
    case("captured_tuple_write_outer_owner", 150, "E0709", CLOSURES,
        "fn f(o: &User) {\nvar p = (o, mk())\nvar owner = mk()\nrun(() => { p.0 = &owner })\nowner.age = 2\nlet (a, b) = p\nprint(a.age)\n}",
        "fn f(o: &User) {\nvar p = (o, mk())\nvar owner = mk()\nrun(() => { p.0 = &owner })\nlet (a, b) = p\nprint(a.age)\nowner.age = 2\n}"),

    // #152
    case("ref_method_argument", 152, "E0401", REFS,
        "impl W { fn m(self: &W, o: &Other) {} }\nfn f(w: &W, u: &User) { w.m(u) }",
        "impl W { fn m(self: &W, o: &User) {} }\nfn f(w: &W, u: &User) { w.m(u) }"),
    case("ref_associated_function_argument", 152, "E0401", REFS,
        "impl W { fn m(o: &Other) {} }\nfn f(u: &User) { W.m(u) }",
        "impl W { fn m(o: &User) {} }\nfn f(u: &User) { W.m(u) }"),
    case("ref_function_value_argument", 152, "E0401", REFS,
        "fn f(u: &User) { let k = h\nk(u) }",
        "fn f(u: &User) { let k = g\nk(u) }"),
    case("ref_list_pointee", 152, "E0401", REFS,
        "fn k(xs: &List<Other>) {}\nfn f(xs: &List<User>) { k(xs) }",
        "fn k(xs: &List<User>) {}\nfn f(xs: &List<User>) { k(xs) }"),
    case("ref_inside_option", 152, "E0401", REFS,
        "fn k(o: Option<&Other>) {}\nfn f(u: &User) { k(Some(u)) }",
        "fn k(o: Option<&User>) {}\nfn f(u: &User) { k(Some(u)) }"),
    case("ref_item_of_mut_list_iter", 152, "E0401", REFS,
        "fn f(xs: &mut List<User>) { for u in xs.iter() { h(u) } }",
        "fn f(xs: &mut List<User>) { for u in xs.iter() { g(u) } }"),
    case("ref_default_value", 152, "E0401", REFS,
        "const U: User = User { age: 1 }\nfn k(o: &Other = &U) {}",
        "const U: User = User { age: 1 }\nfn k(o: &User = &U) {}"),
    case("ref_tuple_slot", 152, "E0401", REFS,
        "fn f(u: &User) { let t: (&Other, i64) = (u, 1) }",
        "fn f(u: &User) { let t: (&User, i64) = (u, 1) }"),
    case("ref_item_of_mut_list_index", 152, "E0401", REFS,
        "fn f(xs: &mut List<User>) { h(&xs[0]) }",
        "fn f(xs: &mut List<User>) { g(&xs[0]) }"),
    case("ref_item_of_mut_list_pop", 152, "E0401", REFS,
        "fn f(xs: &mut List<User>) { h(&xs.pop()!) }",
        "fn f(xs: &mut List<User>) { g(&xs.pop()!) }"),
    case("ref_generic_result", 152, "E0401", REFS,
        "fn at<T>(xs: &List<T>) &T = &xs[0]\nfn f(xs: &List<User>) { h(at(xs)) }",
        "fn at<T>(xs: &List<T>) &T = &xs[0]\nfn f(xs: &List<User>) { g(at(xs)) }"),
    case("ref_enum_payload_on_reference", 152, "E0401", REFS,
        "enum B { One(u: User) }\nfn f(b: &B) { match b { One(u) => h(u) } }",
        "enum B { One(u: User) }\nfn f(b: &B) { match b { One(u) => g(u) } }"),
    case("ref_enum_case", 152, "E0401", REFS,
        "enum N { A, B }\nfn f() { h(&N.B) }\nfn k(n: &N) {}",
        "enum N { A, B }\nfn f() { k(&N.B) }\nfn k(n: &N) {}"),

    // #153
    case("owned_pipe_argument", 153, "E0702", OWN,
        "fn f(u: &User) { u |> own() }",
        "fn f(u: &User) { u |> show() }"),
    case("owned_associated_function_argument", 153, "E0702", OWN,
        "impl Row { fn keep(x: User) {} }\nfn f(u: &User) { Row.keep(u) }",
        "impl Row { fn keep(x: User) {} }\nfn f(u: &User) { Row.keep(u.clone()) }"),
    case("owned_ok_payload", 153, "E0702", OWN,
        "fn f(u: &User) !User { ok(u) }",
        "fn f(u: &User) !User { ok(u.clone()) }"),
    case("owned_nested_some_pattern", 153, "E0702", OWN,
        "fn f(o: &Option<Option<User>>) { if let Some(Some(u)) = o { own(u) } }",
        "fn f(o: &Option<Option<User>>) { if let Some(Some(u)) = o { show(u) } }"),
    case("owned_tuple_in_some", 153, "E0702", OWN,
        "fn f(u: &User) { let o: Option<(User, i64)> = Some((u, 1)) }",
        "fn f(u: &User) { let o: Option<(User, i64)> = Some((u.clone(), 1)) }"),
    case("owned_as_ref_payload", 153, "E0702", OWN,
        "fn f(o: Option<User>) { own(o.asRef()!) }",
        "fn f(o: Option<User>) { show(o.asRef()!) }"),
    case("stored_push_after_empty_list", 153, "E0702", OWN,
        "fn f(u: &User) { var xs = []\nxs.push(u) }",
        "fn f(u: &User) { var xs = []\nxs.push(u.clone()) }"),
    case("stored_push_after_associated_function", 153, "E0702", OWN,
        "impl User { fn list() List<User> = todo() }\nfn f(u: &User) { var xs = User.list()\nxs.push(u) }",
        "impl User { fn list() List<User> = todo() }\nfn f(u: &User) { var xs = User.list()\nxs.push(u.clone()) }"),
    case("stored_push_after_tuple_destructure", 153, "E0702", OWN,
        "fn pairs() (List<User>, i64) = todo()\nfn f(u: &User) { var (xs, n): (List<User>, i64) = pairs()\nxs.push(u) }",
        "fn pairs() (List<User>, i64) = todo()\nfn f(u: &User) { var (xs, n): (List<User>, i64) = pairs()\nxs.push(u.clone()) }"),
    case("stored_map_index_on_parameter", 153, "E0702", OWN,
        "fn f(mm: &mut Map<i64, User>, u: &User) { mm[1] = u }",
        "fn f(mm: &mut Map<i64, User>, u: &User) { mm[1] = u.clone() }"),
    case("owned_self_in_trait_impl", 153, "E0702", OWN,
        "trait Give { fn give(self: &Self) }\nimpl Give for User { fn give(self: &User) { own(self) } }",
        "trait Give { fn give(self: &Self) }\nimpl Give for User { fn give(self: &User) { show(self) } }"),
    case("owned_self_in_generic_instance_impl", 153, "E0702", OWN,
        "struct B<T> { v: T }\nfn keep(b: B<User>) {}\nfn see(b: &B<User>) {}\nimpl B<User> { fn give(self: &B<User>) { keep(self) } }",
        "struct B<T> { v: T }\nfn keep(b: B<User>) {}\nfn see(b: &B<User>) {}\nimpl B<User> { fn give(self: &B<User>) { see(self) } }"),
    case("owned_pass_through_call", 153, "E0702", OWN,
        "fn same<T>(x: T) T = x\nfn f(u: &User) { own(same(u)) }",
        "fn same<T>(x: T) T = x\nfn f(u: &User) { own(same(u.clone())) }"),
    case("owned_named_pass_through_call", 153, "E0702", OWN,
        "fn same<T>(x: T) T = x\nfn f(u: &User) { own(same(x: u)) }",
        "fn same<T>(x: T) T = x\nfn f(u: &User) { own(same(x: u.clone())) }"),
    case("owned_catch_fallback", 153, "E0702", OWN,
        "fn load() !User = mk()\nfn f(u: &User) { let z: User = load() catch u }",
        "fn load() !User = mk()\nfn f(u: &User) { let z: User = load() catch u.clone() }"),
    case("owned_from_list_field", 153, "E0702", OWN,
        "struct P { items: List<User> }\nfn f(p: &P) { for u in p.items.iter() { own(u) } }",
        "struct P { items: List<User> }\nfn f(p: &P) { for u in p.items.iter() { show(u) } }"),
    case("owned_from_loop_over_block", 153, "E0702", OWN,
        "fn f(xs: &List<User>) { for u in { xs } { own(u) } }",
        "fn f(xs: &List<User>) { for u in { xs } { show(u) } }"),
    case("owned_whole_borrowed_tuple", 153, "E0702", OWN,
        "fn keep(t: (User, i64)) {}\nfn see(t: &(User, i64)) {}\nfn f(t: &(User, i64)) { keep(t) }",
        "fn keep(t: (User, i64)) {}\nfn see(t: &(User, i64)) {}\nfn f(t: &(User, i64)) { see(t) }"),
    case("stored_push_after_user_method", 153, "E0702", OWN,
        "struct M {}\nimpl M { fn users(self: &M) List<User> = todo() }\nfn f(m: &M, u: &User) { var xs = m.users()\nxs.push(u) }",
        "struct M {}\nimpl M { fn users(self: &M) List<User> = todo() }\nfn f(m: &M, u: &User) { var xs = m.users()\nxs.push(u.clone()) }"),
    case("stored_insert_after_user_method", 153, "E0702", OWN,
        "struct M {}\nimpl M { fn users(self: &M) List<User> = todo() }\nfn f(m: &M, u: &User) { var xs = m.users()\nxs.insert(0, u) }",
        "struct M {}\nimpl M { fn users(self: &M) List<User> = todo() }\nfn f(m: &M, u: &User) { var xs = m.users()\nxs.insert(0, u.clone()) }"),
    case("stored_assignment_after_user_method", 153, "E0702", OWN,
        "struct M {}\nimpl M { fn one(self: &M) User = mk() }\nfn f(m: &M, u: &User) { var z = m.one()\nz = u\nshow(&z) }",
        "struct M {}\nimpl M { fn one(self: &M) User = mk() }\nfn f(m: &M, u: &User) { var z = m.one()\nz = u.clone()\nshow(&z) }"),
    case("stored_push_after_list_field_clone", 153, "E0702", OWN,
        "struct P { items: List<User> }\nfn f(p: &P, u: &User) { var xs = p.items.clone()\nxs.push(u) }",
        "struct P { items: List<User> }\nfn f(p: &P, u: &User) { var xs = p.items.clone()\nxs.push(u.clone()) }"),
    case("stored_push_after_generic_call", 153, "E0702", OWN,
        "fn gen<T>(x: T) T = x\nfn mks() List<User> = todo()\nfn f(u: &User) { var xs = gen(mks())\nxs.push(u) }",
        "fn gen<T>(x: T) T = x\nfn mks() List<User> = todo()\nfn f(u: &User) { var xs = gen(mks())\nxs.push(u.clone()) }"),
    case("stored_push_after_function_value", 153, "E0702", OWN,
        "fn mks() List<User> = todo()\nfn f(u: &User) { let g = mks\nvar xs = g()\nxs.push(u) }",
        "fn mks() List<User> = todo()\nfn f(u: &User) { let g = mks\nvar xs = g()\nxs.push(u.clone()) }"),
    case("stored_push_on_tuple_slot", 153, "E0702", OWN,
        "fn f(u: &User) { var pr: (List<User>, i64) = ([], 1)\npr.0.push(u) }",
        "fn f(u: &User) { var pr: (List<User>, i64) = ([], 1)\npr.0.push(u.clone()) }"),

    // #179
    case("borrowed_array_argument", 179, "E0702", NONE,
        "fn accept(x: [2]String) {}\nfn f(x: &[2]String) { accept(x) }",
        "fn accept(x: &[2]String) {}\nfn f(x: &[2]String) { accept(x) }"),
    case("borrowed_array_annotated_let", 179, "E0702", NONE,
        "fn f(x: &[2]String) { let y: [2]String = x }",
        "fn f(x: &[2]String) { let y: &[2]String = x }"),
    case("borrowed_array_return", 179, "E0702", NONE,
        "fn f(x: &[2]String) [2]String { x }",
        "fn f(x: &[2]String) &[2]String { x }"),
    case("borrowed_array_of_struct", 179, "E0702", "struct User { name: String }\n",
        "fn accept(x: [2]User) {}\nfn f(x: &[2]User) { accept(x) }",
        "fn accept(x: &[2]User) {}\nfn f(x: &[2]User) { accept(x) }"),
    case("borrowed_array_of_nested", 179, "E0702", NONE,
        "fn accept(x: [2][2]String) {}\nfn f(x: &[2][2]String) { accept(x) }",
        "fn accept(x: &[2][2]String) {}\nfn f(x: &[2][2]String) { accept(x) }"),
    case("borrowed_array_of_tuple", 179, "E0702", NONE,
        "fn accept(x: [2](String, i64)) {}\nfn f(x: &[2](String, i64)) { accept(x) }",
        "fn accept(x: &[2](String, i64)) {}\nfn f(x: &[2](String, i64)) { accept(x) }"),
];

fn codes(prelude: &str, body: &str) -> Vec<&'static str> {
    check_source(&format!("{prelude}{body}"))
        .diagnostics
        .iter()
        .map(|d| d.code)
        .collect()
}

#[test]
fn reject_set() {
    let mut names = HashSet::new();
    let mut failures = Vec::new();
    let lists = [(REJECTED, true), (STILL_ACCEPTED, false)];
    for (cases, rejected) in lists {
        for c in cases {
            let at = format!("{} (#{})", c.name, c.issue);
            if !names.insert(c.name) {
                failures.push(format!("{at}: the name is used twice"));
            }
            let control = codes(c.prelude, c.control);
            if !control.is_empty() {
                failures.push(format!("{at}: the control got {control:?}"));
            }
            let found = codes(c.prelude, c.wrong);
            if rejected && found != [c.code] {
                failures.push(format!("{at}: expected [{:?}], got {found:?}", c.code));
            }
            if !rejected && !found.is_empty() {
                failures.push(format!(
                    "{at}: listed as still accepted, expected [{:?}] once reported, got \
                     {found:?}; if that is right, move it to REJECTED, raise REJECTED_COUNT \
                     and lower STILL_ACCEPTED_COUNT",
                    c.code
                ));
            }
        }
    }
    println!(
        "reject set: {} rejected, {} still accepted",
        REJECTED.len(),
        STILL_ACCEPTED.len()
    );
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    assert_eq!(
        REJECTED.len(),
        REJECTED_COUNT,
        "the rejected list and its recorded size differ"
    );
    assert_eq!(
        STILL_ACCEPTED.len(),
        STILL_ACCEPTED_COUNT,
        "the still-accepted list and its recorded size differ"
    );
}
