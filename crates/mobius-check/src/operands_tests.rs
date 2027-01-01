//! Uses of one value in the operands of one call or literal (spec §7.4).
//! In the programs here `; ` stands for a newline.

use crate::check_source;

fn codes(src: &str) -> Vec<&'static str> {
    let result = check_source(&src.replace("; ", "\n"));
    result.diagnostics.iter().map(|d| d.code).collect()
}

const USERS: &str = r#"struct User { name: String }; struct W { u: User }; struct C { n: i64 }; struct H { n: i64 }
impl User { fn eat(self: &mut User, o: &User) {}; fn swallow(self: &mut User, o: User) {}; fn give(self: &User, o: User) {} }
impl H {
    fn both(self: &H, a: &mut User, b: &mut User) {}; fn pair(a: &mut User, b: &mut User) {}
    fn lr(self: &H, x: &i64, v: &mut List<i64>) {}; fn ls(x: &i64, v: &mut List<i64>) {}
}
fn mk() User = User { name: "a".toString() }; fn bump(u: &mut User) {}; fn show(u: &User) {}; fn inc(n: &mut i64) {}
fn two(a: &mut User, b: &mut User) {}; fn mutRef(a: &mut User, b: &User) {}; fn refMut(a: &User, b: &mut User) {}
fn refOwn(a: &User, b: User) {}; fn tupleOwn(a: (&User, i64), b: User) {}; fn field(a: &mut String, b: &mut User) {}
fn ints(a: &mut i64, b: &mut i64) {}; fn wrap(a: &mut User, w: W) {}; fn own(w: W) {}; fn at(x: &List<i64>) &i64 = &x[0]
fn lr(x: &i64, v: &mut List<i64>) {}; fn ln(x: &i64, n: &mut i64) {}; fn any<T>(x: T, v: &mut List<i64>) {}
"#;

#[test]
fn operands_that_conflict_are_refused() {
    let programs = r#"E0708: two(&mut u, &mut u) | two(b: &mut u, a: &mut u) | h.both(&mut u, &mut u) | H.pair(&mut u, &mut u)
E0708: let g = two; g(&mut u, &mut u) | (&mut u) |> two(&mut u) | let r = &mut u; two(r, r) | mutRef(&mut u, &u)
E0708: field(&mut u.name, &mut u) | ints(&mut xs[0], &mut xs[1]) | u.eat(&u) | u.swallow(u)
E0708: let r = &mut u; let w = W { u }; bump(r) | let r = &mut n; let c = C { n }; inc(r) | let r = &mut u; wrap(r, W { u })
E0709: refMut(&u, &mut u) | refOwn(&u, u) | tupleOwn((&u, 1), u) | u.give(u)
E0709: let r = &u; let w = W { u }; show(r) | let r = &u; own(W { u }); show(r)
E0709: lr(xs.first()!, &mut xs) | lr(&xs[0], &mut xs) | lr(at(&xs), &mut xs) | let r = &n; ln(r, &mut n)
E0709: h.lr(at(&xs), &mut xs) | H.ls(at(&xs), &mut xs) | at(&xs) |> lr(&mut xs) | let k = lr; k(at(&xs), &mut xs)
E0709: let t = (&xs[0], xs.pop())"#;
    for line in programs.lines() {
        let (code, bodies) = line.split_once(": ").unwrap();
        for body in bodies.split(" | ") {
            let locals = "var u = mk(); var xs = [1, 2]; var xss: List<List<i64>> = []; var n = 1";
            let main = format!("fn f(h: &H) {{\n{locals}\n{body}\n}}\n");
            assert_eq!(codes(&format!("{USERS}{main}")), [code], "{body}");
        }
    }
    let param = "fn f(u: &mut User) { two(u, u) }";
    assert_eq!(codes(&format!("{USERS}{param}")), ["E0708"]);
    let own = "struct N { kids: List<N> }\nfn f() { var n = N { kids: [] }\n n.kids.push(n) }";
    assert_eq!(codes(own), ["E0708"]);
}

const POINT: &str = r#"struct P { n: i64, name: String, tags: List<i64> }
fn mk() P = P { n: 1, name: "a".toString(), tags: [1] }
"#;

const SCALARS: &str = r#"struct H<T> { v: i64, t: T }; impl<T> H<T> { fn get(self: &Self) i64 = self.v + 0; fn at(self: &Self) &i64 = &self.v }
impl<T> H<T> { fn m(self: &Self, x: i64, v: &mut List<i64>) {}; fn to(self: &mut Self, x: i64) {} }; struct A { n: i64 }
impl A { fn of(x: i64, v: &mut List<i64>) {} }; struct G<T> { v: T }
impl P {
    fn title(self: &Self) String = self.name.clone(); fn num(self: &Self) i64 = self.n
    fn set(self: &mut Self, v: i64) { self.n = v }; fn bump(self: &mut Self) i64 = self.n
}
fn m(p: &mut P, v: i64) {}; fn im(v: i64, p: &mut P) {}; fn ms(p: &mut P, s: String) {}; fn sm(s: String, p: &mut P) {}
fn bm(b: bool, p: &mut P) {}; fn lm(v: i64, p: &mut List<i64>) {}; fn lu(v: usize, p: &mut List<i64>) {}
fn lmo(v: Option<i64>, p: &mut List<i64>) {}; fn llm(v: List<i64>, p: &mut List<i64>) {}; fn two(a: &mut i64, b: i64) {}
fn pickc(x: &List<i64>) &i64 = &x[0]; fn idg<T>(x: T) T = x; fn cnt<T>(x: &T) i64 = 1; fn nameOf(p: &P) String = p.name.clone()
fn nm(p: &P) i64 = p.n
fn f(c: bool) {
var p = mk(); var q = mk(); var v = [1, 2, 3]; var h = H { v: 1, t: 2 }; var i = 0
{ llm(v.iter().copied().toList(), &mut v); llm(v.map(x => x + 1).toList(), &mut v); llm(v.clone(), &mut v) }; { v.push(v.iter().max()!) }
{ h.m(v.first()!, &mut v); h.m(pickc(&v), &mut v); A.of(v.first()!, &mut v); A.of(pickc(&v), &mut v) }; { sm("${p.name}-${p.n}", &mut p) }
{ p.tags.push(p.n); p.tags.push(p.name.len() as i64); p.tags.insert(0, p.tags.len() as i64) }; { let s = H { v: v.first()!, t: v.pop() } }
{ lm(if c { v[0] } else { v.first()! }, &mut v); v.push(if c { v.get(0)! } else { 0 }) }; { if let Some(x) = v.get(0) { two(&mut i, x) } }
{ two(&mut i, if p.n > 0 { p.n } else { 0 }); im(if i > 0 { i } else { 0 }, &mut p) }; { lm(v.iter().fold(0, (a, x) => a + x), &mut v) }
{ let r = H { v: pickc(&v), t: v.pop() }; let t: (i64, i64) = (pickc(&v), v.pop()!) }; { lm(idg(v[0]), &mut v); lm(cnt(&v), &mut v) }
{ v.push(v.iter().sum()); v.push(v.iter().filter(x => x > 0).count() as i64) }; { lm(v.iter().filter(x => x > 0).count() as i64, &mut v) }
{ if v.contains(1) { v.push(2) }; v.push(if v.isEmpty() { 1 } else { 2 }) }; { m(&mut p, if i > 0 { return } else { 1 }); m(&mut p, 2) }
{ lm(v.iter().sum(), &mut v); lm(v.iter().map(x => x * 2).sum(), &mut v) }; { var out: List<i64> = []; for x in v.iter() { out.push(x) } }
{ m(&mut p, v[0]); lm(p.n, &mut p.tags); lm(p.tags.len() as i64, &mut v) }; { lm(match v.get(0) { Some(x) => x, None => 0 }, &mut v) }
{ bm(v.get(0).isSome(), &mut p); bm(p.tags.first().isNone(), &mut p) }; { lm(v.get(0).unwrapOr(0), &mut v); v.push(v.last().unwrapOr(0)) }
{ sm(p.name.toUpper(), &mut p); sm(p.name.trim().toString(), &mut p) }; { let t = (v.get(0)!, v.pop()); let l = [v.first()!, v.pop()!] }
{ let g = nameOf; sm(g(&p), &mut p); let h = nm; im(h(&p), &mut p) }; { let s = (p.n, p.bump(), v.len()); let t = (v.pop(), v.len()) }
{ v.push(v.len() as i64); v.push(v[0]); v.insert(0, v[1] + 1) }; { v.push(h.get()); lm(H { v: v[0], t: 1 }.v, &mut v) }; { h.to(h.at()) }
{ v.push(if let Some(x) = v.get(0) { x } else { 0 }) }; { m(&mut p, q.n); two(&mut p.n, p.tags.len() as i64) }; { lm(v.first()!, &mut v) }
{ v.push(match v.get(0) { Some(x) => 1, None => 2 }) }; { let o = Some(p.n); im(o.map(x => x + 1)!, &mut p) }; { sm(P.title(&p), &mut p) }
{ pickc(&v) |> lm(&mut v); v.first()! |> lm(&mut v) }; { lm(v.get(0).map(x => x + 1).unwrapOr(0), &mut v) }; { lm(v.get(0)! + 1, &mut v) }
{ v.push(if v.len() > 0 { v[0] } else { 0 }) }; { for x in v.iter() { lm(x, &mut p.tags) } }; { let r = &v; lm(r.len() as i64, &mut v) }
{ im(v[0], &mut p); lu(v.len(), &mut v) }; { let g = G { v: 1 }; two(&mut i, g.v) }; { im(v[0], &mut p); two(&mut i, v[0]) }
{ let t = (v[0], 1); lm(t.0, &mut v) }; { v.push(v.iter().find(x => x > 0)!) }; { two(&mut p.n, q.n); p.set(q.num()) }
{ let a: i64 = v.first()!; v.push(a) }; { lmo(v.get(0).map(x => x), &mut v) }; { let r = &p; sm(r.title(), &mut p) }; { v.push(v.pop()!) }
{ let x = v.get(0)!; two(&mut i, x) }; { let k = lm; k(v.first()!, &mut v) }; { im({ let r = &p; r.n }, &mut p) }; { lu(v.len(), &mut v) }
{ let r = &h; lm(r.get(), &mut v) }; { let r = &v; lm(r[0], &mut v) }; { llm(idg(v.clone()), &mut v) }; { let r = &p; im(r.n, &mut p) }
{ im(p.tags.get(0)!, &mut p) }; { ms(&mut p, q.name.clone()) }; { sm(p.n.toString(), &mut p) }; { v.push(v.first()!.clone()) }
{ v.push(v.get(0).unwrap()) }; { v.insert(0, v.get(1)!) }; { sm(nameOf(&p), &mut p) }; { lm(v.get(0)!, &mut v) }; { im(idg(p.n), &mut p) }
{ lm(pickc(&v), &mut v) }; { v.push(v.get(0)! + 1) }; { v.push(v.first()!) }; { im(nm(&p), &mut p) }; { v.push(v.last()!) }
{ v.push(pickc(&v)) }; { p.n |> im(&mut p) }; { v.push(v.get(0)!) }; { lm(v[0], &mut v) }
{ var out: List<i64> = []; for x in v { out.push(x) } }
}
"#;

const OWNED: &str = r#"impl P {
    fn title(self: &Self) String = self.name.clone()
    fn dup(self: &Self) P = P { n: self.n + 0, name: self.name.clone(), tags: self.tags.clone() }
    fn set(self: &mut Self, v: usize) {}; fn copyOf(q: &P) P = q.dup()
}
struct B { inner: P }; fn dup(q: &P) P = q.dup(); fn idg<T>(x: T) T = x; fn sm(s: String, p: &mut List<P>) {}
fn f(c: bool) {
var v = [mk(), mk()]; var p = mk()
{ var names = [p.title()]; names.push(names.first()!.clone()); names.push(names[0].toUpper()); names.push(names.get(0)!.trim().toString()) }
{ for q in v.map(x => x.clone()).toList() { v.push(q) }; v.insert(v.iter().position(q => q.n == 1)!, mk()) }; { v.push(v[0].clone()) }
{ var ns = ["a".toString()]; ns.push(match ns.first() { Some(q) => q.clone(), None => "b".toString() }) }; { v.push(v.first()!.clone()) }
{ sm(v[0].title(), &mut v); sm(v[0].name.clone(), &mut v); sm(v.first()!.title(), &mut v) }; { v.push({ let q = &v[0]; q.dup() }) }
{ var names = [p.title()]; names.push("${names[0]}x"); names.push("${names.first()!}y") }; { v.push(dup(&v[0])); v.push(P.copyOf(&v[1])) }
{ let x: P = match v.first() { Some(q) => q.clone(), None => mk() }; v.push(x) }; { v.push(v.first().map(q => q.dup()).unwrapOr(mk())) }
{ sm(match v.first() { Some(q) => q.title(), None => "x".toString() }, &mut v) }; { v.push(idg(v[0].clone())) }; { v.push(v[0].dup()) }
{ v[0].set(v.len()); p.set(p.tags.len()); p.tags.push(p.title().len() as i64) }
{ v.push(P { n: v[0].n, name: v[0].name.clone(), tags: v[0].tags.clone() }) }; { var ys = [mk()]; for q in ys.iter() { v.push(q.dup()) } }
{ let x = match v.first() { Some(q) => q.clone(), None => mk() }; v.push(x) }
{ var bs = [B { inner: mk() }]; bs.push(B { inner: bs[0].inner.dup() }) }; { v.push(if let Some(q) = v.get(0) { q.dup() } else { mk() }) }
{ v.push(match v.first() { Some(q) => q.clone(), None => mk() }) }; { v.push(if let Some(q) = v.get(0) { q.clone() } else { mk() }) }
{ v.push(match v.first() { Some(q) => q.dup(), None => mk() }) }; { v.push(match v.first() { Some(q) => dup(q), None => mk() }) }
{ v.push(if c { v[0].clone() } else { v.last()!.clone() }) }
}
"#;

const CURSORS: &str = r#"fn two(a: i64, b: i64) {}; fn take(a: String, b: String) {}
fn f(v: &mut List<i64>, s: &str) {
var xs = [1, 2, 3]
{ var it = xs.iter(); var out: List<i64> = []; out.push(it.next()!); two(it.next()!, it.count() as i64) }
{ two(xs.pop()!, xs.pop()!); let t = (xs.pop(), xs.pop()); let l = [xs.remove(0), xs.remove(0)] }
{ var it = xs.iter(); let t = (it.next()!, it.next()!); let l = [it.next()!, it.next()!] }
{ var parts = s.lines(); two(parts.next()!.len() as i64, parts.next()!.len() as i64) }
{ var parts = s.split(","); take(parts.next()!.toString(), parts.next()!.toString()) }
{ let r = &mut xs; r.push(r.len() as i64); v.push(v.len() as i64); v.push(v[0]) }; { var it = xs.iter(); let t = (it.next(), it.next()) }
{ var parts = s.split(","); let t = (parts.next()!, parts.next()!) }; { var it = xs.iter(); two(it.next()!, it.next()!) }
}
"#;

const WRITES: &str = r#"type R = &mut P; type S = []i64; type M = &mut C; struct W { inner: P, ps: List<P> }; struct GH<T> { p: P, t: T }
impl<T> GH<T> { fn m(self: &mut Self) &mut P = &mut self.p }; struct H { p: P }; impl H { fn m(self: &mut Self) &mut P = &mut self.p }
struct G<T> { v: T, n: i64, xs: List<i64> }
impl<T> G<T> { fn s(self: &mut Self) { self.n = 1; self.xs[0] = 2 }; fn t(self: &mut G<T>) { self.n = 1 } }; struct C { n: i64 }
impl C { fn byAlias(self: M) { self.n = 1 } }
impl C { fn named(self: &mut Self) { let me = self; me.n = 1 }; fn captured(self: &mut Self) { let g = () => { self.n = 1 }; g() } }
enum E { A(p: P), B }; fn sl(a: &mut List<i64>) &mut []i64 = &mut a[0..1]; fn pick(a: &mut P) &mut P = a; fn id<T>(x: T) T = x
fn dup(a: &P) P = a.clone(); fn g(s: &mut []P) { s[0].n = 1 }
fn w14(c: bool) { var a = mk(); var b = mk(); let r = if c { (&mut a) } else { (&mut b) }; r.n = 1 }; fn w38(var w: W) { w.ps[0].n = 1 }
fn w11(xs: &mut List<P>, ys: &List<P>) { for (x, y) in xs.iterMut().zip(ys.iter()) { x.n = y.n } }; fn w30(o: Option<&mut P>) { o!.n = 1 }
fn w23(c: bool, a: &mut P, b: &mut P) { let r = if c { a } else { b }; r.n = 1 }; fn w34(w: &mut W) { w.ps[0].n = 1; w.inner.tags[0] = 2 }
fn w25(o: &mut Option<P>) { match o { Some(p) => { p.n = 1 }, None => {} } }; fn w29(o: Option<&mut P>) { if let Some(p) = o { p.n = 1 } }
fn w16(m: &mut Map<i64, P>) { if let Some(p) = m.getMut(1) { p.n = 1 } }; fn w9(t: (&mut P, i64)) { let (p, n) = t; p.n = n; t.0.n = 2 }
fn w42(e: &mut E) { match e { A(p) => { p.n = 1 }, B => {} } }; fn w32(w: &mut W) { let p = &mut w.inner; p.n = 1 }
fn w7(s: &mut S) { s[0] = 1; let t = s; t[0] = 2 }; fn w17(m: &mut Map<i64, P>) { m.getMut(1)!.n = 1 }; fn w5(c: &mut C) { c.byAlias() }
fn w40(a: &P, b: &P) i64 { var r = a; r = b; r.n }; fn w33(w: &mut W) { let v = w; v.inner.n = 1 }; fn w27(var o: Option<P>) { o!.n = 1 }
fn w36(p: &mut P) { p.n = 1; p.tags[0] = 2 }; fn w1(r: R) { r.n = 1; let s = r; s.n = 2 }; fn w19(m: &mut Map<i64, i64>) { m[1] = 2 }
fn w21(var m: Map<i64, i64>) { m[1] = 2 }; fn w44(r: M) { r.n = 1 }
fn w3(xs: &mut List<P>) {
{ var it = xs.iterMut(); it.next()!.n = 1; let p = it.next()!; p.n = 2 }; { xs.getMut(0).unwrap().n = 1; let o = xs.getMut(0); o!.n = 2 }
{ var it = xs.iterMut(); while let Some(p) = it.next() { p.n = 1 } }; { match xs.getMut(0) { Some(p) => { p.n = 1 }, None => {} } }
{ for p in xs.iterMut().filter(q => q.n == 1) { p.n = 2 } }; { let p = xs.iterMut().find(q => q.n == 1)!; p.n = 2 }
{ for (i, p) in xs.iterMut().enumerate() { p.n = 1 } }; { if let Some(p) = xs.getMut(0) { p.n = 1 } }; { let p = xs.getMut(0)!; p.n = 1 }
{ for p in xs.iterMut() { p.n = 1 } }; { for p in xs { p.n = 1 } }
}
fn w4() {
{ var a = mk(); var b = mk(); var r = &mut a; r.n = 1; r = &mut b; r.n = 2 }; { var a = mk(); (&mut a).n = 1; var t = a; (t).n = 2 }
{ var xs = [1,2,3]; var s = sl(&mut xs); s[0] = 1; sl(&mut xs)[0] = 2 }; { var a = mk(); id(&mut a).n = 1; let r = id(&mut a); r.n = 2 }
{ var a = mk(); var b = mk(); let x = &a; { let x = &mut b; x.n = 1 } }; { var a = mk(); let g = (p: &mut P) => { p.n = 1 }; g(&mut a) }
{ var a = mk(); var o = Some(a); if let Some(p) = &mut o { p.n = 1 } }; { var h = H { p: mk() }; h.m().n = 1; let r = h.m(); r.n = 2 }
{ var h = GH { p: mk(), t: 1 }; h.m().n = 1; let r = h.m(); r.n = 2 }; { var a = mk(); pick(&mut a).n = 1; let r = pick(&mut a); r.n = 2 }
{ var a = mk(); var b = mk(); let (x, y) = (&mut a, &b); x.n = y.n }; { var xs = [1,2,3]; var s = &mut xs[0..2]; s[0] = 1 }
{ var xs = [1,2,3]; let s = &mut xs[0..2]; s[0] = 1 }; { var a = mk(); match &mut a { x => { x.n = 1 } } }; { var a = id(mk()); a.n = 1 }
{ var xs = [mk()]; for p in &mut xs { p.n = 1 } }; { var a = mk(); var o = Some(&mut a); o!.n = 1 }
{ var a = mk(); let o = Some(&mut a); o!.n = 1 }
}
fn w13(a: &P, b: &P) {
{ var r = a.clone(); r.n = 1; var t = a.tags.clone(); t[0] = 2 }; { var a = mk(); let t = (&mut a, b); t.0.n = 1 }
{ var a = mk(); let b = &mut a; b.n = 1 }; { var c = dup(a); c.n = 1; dup(a).n = 2 }; { var t = b.tags.clone(); t[0] = 1 }
{ var b = b.clone(); b.n = 1 }; { var t = (a.n, 1); t.0 = 2 }
}
"#;

#[test]
fn operands_that_do_not_conflict_are_accepted() {
    for functions in [SCALARS, OWNED, CURSORS, WRITES] {
        let found = codes(&format!("{POINT}{functions}"));
        assert_eq!(found, [""; 0], "{functions}");
    }
}

/// Declarations, the locals of every program, and the programs.
const COPIED_VALUES: [&str; 3] = [
    r#"struct G<T> { v: T }; struct A { n: i64 }; struct W { x: i64, y: i64 }; struct B { r: bool }; enum E { One(v: i64), Two }; distinct Id = i64
struct S { n: i64, name: String, tags: List<i64> }; impl S { fn of(x: i64, v: &mut List<i64>) {}
fn dup(self: &S) S = S { n: self.n + 0, name: self.name.clone(), tags: self.tags.clone() }; fn put(self: &mut S, x: i64) {}
fn opt(self: &mut S, x: Option<i64>) {} }; fn lm(x: i64, v: &mut List<i64>) {}; fn lmo(x: Option<i64>, v: &mut List<i64>) {}
fn lmt(x: (i64, i64), v: &mut List<i64>) {}; fn lmw(x: W, v: &mut List<i64>) {}; fn lme(x: E, v: &mut List<i64>) {}
fn lml(x: List<i64>, v: &mut List<i64>) {}; fn lmg(x: G<i64>, v: &mut List<i64>) {}; fn lmid(x: Id, v: &mut List<Id>) {}
fn lmd(x: i64 = 3, v: &mut List<i64>) {}; fn lms(x: String, v: &mut List<String>) {}; fn lmos(x: Option<String>, v: &mut List<String>) {}
fn gen<T>(x: T, v: &mut List<i64>) {}; fn gen2<T>(x: T, y: T) {}; fn idg<T>(x: T) T = x; fn mk() S = S { n: 1, name: "a".toString(), tags: [1] }
"#,
    r#"var v = [1, 2, 3]; var s = mk(); var names = ["a".toString()]; var ids: List<Id> = [1 as Id]"#,
    r#"S.of(v.first()!, &mut v) | lmo({ v.get(0) }, &mut v) | lm(v.first()! as i64, &mut v) | v.push(names[0].chars().count() as i64)
lmos(names.get(0).map(x => x.clone()), &mut names) | names.push([names[0].clone()].join(",")) | lms(names.first()!.clone(), &mut names)
lmw(W { x: s.n, y: s.tags.len() as i64 }, &mut s.tags) | let t = (names[0].clone(), names.pop()) | lml(v.iter().copied().collect(), &mut v)
lmd(v: &mut v) | ids.push(ids.get(0)!) | ids.push(ids.first()!) | lmid(ids.first()!, &mut ids) | let l = [s.dup(), s.dup()]
lme(One(v.first()!), &mut v) | lme(E.One(v.first()!), &mut v) | v.push(if v.get(0) == Some(1) { 1 } else { 2 })
lmo(v.get(0).filter(x => x > 0), &mut v) | lmo(v.iter().find(x => x > 0), &mut v) | let g = lm; g(v.first()!, &mut v)
gen(idg(v.first()!), &mut v) | gen(v.first()!, &mut v) | lmg(G { v: v.first()! }, &mut v) | lmo(if v.len() > 0 { v.get(0) } else { None }, &mut v)
lms("${names[0]}", &mut names) | let t = (v.get(0).isSome(), v.pop()) | for x in v.iter() { lmo(Some(x), &mut names.len()) }
let t = (v.first()!, () => 1) | let g = (x: Option<i64>, l: &mut List<i64>) => {}; g(v.get(0), &mut v)
let g = (x: i64, l: &mut List<i64>) => {}; g(v.first()!, &mut v) | v.push([...v].len() as i64) | lml([v.first()!], &mut v)
let l = [v.get(0), v.pop()] | let l = [(v.first()!, 1), (v.pop()!, 1)] | let l = [v.first()!, v.pop()!] | let t = ((v.first()!, 1), v.pop())
let t = (Some(v.first()!), v.pop()) | let l = [W { x: v.first()!, y: 0 }, W { x: v.pop()!, y: 0 }] | let t = (v.get(0), v.pop())
let t = (v.first()!, v.pop()) | lmo(v.get(0).map(x => x + 1), &mut v) | lml(v.iter().map(x => x + 1).toList(), &mut v)
lmo(match 1 { 1 => v.get(0), _ => None }, &mut v) | lmo(v.iter().max(), &mut v) | lmo(v.iter().copied().max(), &mut v)
lm(x: v.first()!, v: &mut v) | lmo(v.first(), &mut v) | lmo(v.get(0), &mut v) | lmo(v.last(), &mut v)
let o: Option<i64> = v.get(0); lmo(o, &mut v) | let o = v.get(0); lmo(o, &mut v) | s.opt(s.tags.get(0))
var os: List<Option<i64>> = []; os.push(os.get(0)!) | v.get(0) |> lmo(&mut v) | (v.first()!, 1) |> lmt(&mut v) | v.first()! |> lm(&mut v)
let x = v[0]; let r = &x; let w = W { x, y: 0 }; lm(r, &mut v) | let n = v.len(); let r = &n; let w = W { x: 1, y: 0 }; lm(1, &mut v)
lmo(Some(v.first()!), &mut v) | names.push(names[0].split(",").count().toString()) | names.push(names[0].split(",").next()!.toString())
let x = v.first()!; lmw(W { x, y: 0 }, &mut v) | lmt((W { x: v.first()!, y: 0 }.x, 1), &mut v) | lmw(W { x: v.first()!, y: 0 }, &mut v)
lmt((v[0], 1), &mut v) | let t = (v.first()!, 1); lmt(t, &mut v) | lmt((v.first()!, 1), &mut v) | lm(v.get(0).unwrapOr(v[1]), &mut v)
lm(v.get(0).unwrapOr(0), &mut v) | v.push(v.windows(2).count() as i64)"#,
];

const COPIES_IN_CALLS: [&str; 3] = [
    r#"trait Tr { fn t(self: &mut Self, x: i64, v: &mut List<i64>) }; struct S { n: i64, f: f64, b: bool, c: char, tags: List<i64> }
impl Tr for S { fn t(self: &mut S, x: i64, v: &mut List<i64>) {} }; struct GS<T> { t: T }
impl<T> GS<T> { fn take(self: &mut GS<T>, x: T, v: &mut List<i64>) {}; fn of(x: T, v: &mut List<i64>) {} }; enum E { A, B }
impl E { fn take(self: &E, x: i64, v: &mut List<i64>) {} }; fn lm(x: i64, v: &mut List<i64>) {}; fn lf(x: f64, v: &mut List<f64>) {}
fn lb(x: bool, v: &mut List<bool>) {}; fn lc(x: char, v: &mut List<char>) {}; fn gen2<T>(x: T, v: &mut List<T>) {}
fn hof(g: fn(i64, &mut List<i64>), v: &mut List<i64>) { g(v.first()!, v) }
fn viaTrait<T: Tr>(t: &mut T, v: &mut List<i64>) { t.t(v.first()!, v) }
fn param(v: &mut List<i64>, w: &mut List<i64>) { lm(v.first()!, v); v.push(v.get(0)!); v.insert(0, v.last()!) }
fn gp2<T: Clone>(v: &mut List<T>) { v.push(v.first()!.clone()) }
"#,
    r#"var v = [1, 2, 3]; var s = S { n: 1, f: 1.0, b: true, c: 'a', tags: [1] }; var fs = [1.0]; var bs = [true]; var cs = ['a']; var gs = GS { t: 1 }; var vv = [[1]]; var i = 0"#,
    r#"lm(v.first()! + 1, &mut v); lm(-v.first()!, &mut v); lm(v.first()! * v.pop()!, &mut v) | lm(v.first()! as i64, &mut v)
lb(bs.first()!, &mut bs); bs.push(bs.get(0)!) | lc(cs.first()!, &mut cs); cs.push(cs.get(0)!) | s.tags.push(s.n); lm(s.n, &mut s.tags)
let t = (&mut s.n, &mut s.tags); let u = (&mut s.f, &s.b) | E.A.take(v.first()!, &mut v) | let e = E.A; e.take(v.first()!, &mut v)
lf(fs.first()!, &mut fs); fs.push(fs.get(0)!) | s.tags.push(s.tags.first()!); s.tags.insert(0, s.n) | for x in v.iter() { lm(x, &mut s.tags) }
gen2(v.first()!, &mut v) | gen2(v.get(0)!, &mut v) | GS.of(v.first()!, &mut v) | gs.take(v.first()!, &mut v) | v.push(v[v.len() - 1])
let r = &v[0]; lm(r, &mut s.tags) | match v.first() { Some(x) => lm(x, &mut v), None => {} } | vv[0].push(vv[0].first()!)
vv[0].push(vv.len() as i64) | vv.push(vv[0].clone()) | vv.get(0)!.len(); vv.push([vv.len() as i64]) | lm(v.get(0)!, &mut s.tags)
lm((v.first()!), &mut v); v.push((v.get(0)!)) | print("${v.first()!} ${v.pop()!}") | v.push({ let a = v.first()!; a + 1 })
v.push(v.len() as i64 + v.pop()!) | let g = () => { v.push(v.len() as i64) }; g() | v.push(v.iter().fold(v[0], (a, x) => a + x))
for k in 0..3 { v.push(v.get(k)!) } | v.push(if v.len() > 1 { v.pop()! } else { 0 }) | v.push(v.iter().map(x => x + v[0]).sum())
v.push(v.iter().filter(x => x == v[0]).count() as i64) | while i < 3 { v.push(v.first()!); i = i + 1 }
v.push(match v.len() { 0 => 0, _ => v[0] }) | let a = &v; let b = &v; let t = (a, b); print("${t.0.len()}")
let t = (&v, &v); let l = [v.first()!, v.first()!] | s.t(v.first()!, &mut v) | v.push(v.iter().map(x => x + v.len() as i64).max()!)
s.tags.push(v.iter().map(x => x + v[0]).sum()) | let n = s.tags.contains(s.tags.iter().map(x => x + s.tags[0]).sum())"#,
];

const COPIES_IN_METHODS: [&str; 3] = [
    r#"trait Named { fn label(self: &Self) String }; struct S { n: i64, name: String, tags: List<i64> }
impl Named for S { fn label(self: &S) String = "x".toString() }
impl S { fn build(o: &S) S = S { n: o.n + 0, name: o.name.clone(), tags: o.tags.clone() }; fn put(self: &mut S, x: S) {}
fn s(self: &mut S, x: String) {}; fn l(self: &mut S, x: List<i64>) {}; fn r(self: &mut S, x: &String) {} }; enum E { A(n: i64), B }
impl E { fn name(self: &E) String = "e".toString() }; fn lml(x: List<i64>, v: &mut List<i64>) {}; fn ms(x: String, v: &mut S) {}
fn nm(x: &S) String = x.name.clone(); fn viaT<T: Named>(t: &mut S, o: &T) { t.s(o.label()) }; fn viaP(s: &mut S, g: fn(&S) String) { s.s(g(&s)) }
fn viaP2(s: &mut S, g: fn(&S) String) { ms(g(&s), &mut s) }
fn pair(s: &mut S) { s.s(s.name.clone()); s.l(s.tags.clone()); s.s(s.label()); s.s(nm(s)); s.put(S.build(s)) }
fn errs(x: &S) !String = ok(x.name.clone()); fn mk() S = S { n: 1, name: "a".toString(), tags: [1] }
"#,
    r#"var v = [1, 2, 3]; var s = mk(); var e = E.A(1); var ss = [mk()]; var names = ["a".toString()]"#,
    r#"s.put(S.build(&s)); s.s(S.build(&s).name) | names.push({ let x = &names[0]; x.clone() }) | v.push({ let x = &v[0]; x + 1 })
v.push({ let x = &v; x.len() as i64 }) | v.push({ let x = &v[0]; x }) | names.push("${names[0]}" ) | s.s(e.name())
let n = 1; let r = &n; let a = S { n: n, name: "a".toString(), tags: [] }; print("${r}") | let g = nm; s.s(g(&s)); ms(g(&s), &mut s)
names.push(if true { names[0].clone() } else { "x".toString() }) | let cp = (x: &List<i64>) => x.clone(); lml(cp(&v), &mut v)
let cp = (x: &S) => x.name.clone(); ms(cp(&s), &mut s); s.s(cp(&s)) | names.push(loop { break names[0].clone() })
names.push(match names.first() { Some(x) => { let g = () => x.clone(); g() }, None => "x".toString() })
names.push(match names.first() { Some(x) => x.clone(), None => "x".toString() })
s.s(names.first().map(x => x.clone()).unwrapOr("b".toString())); names.push(names.first().map(x => x.clone()).unwrapOr("b".toString()))
names.push(names.get(0)!.clone()); names.push(names.last()!.toUpper())
for n in v.iter() { let a = S { n, name: "a".toString(), tags: [] }; let b = S { n, name: "b".toString(), tags: [] } }
let (n, m) = (1, 2); let a = S { n, name: "a".toString(), tags: [] }; let b = S { n, name: "a".toString(), tags: [] }
let n = 1; let r = &n; let a = S { n, name: "a".toString(), tags: [] }; print("${r}")
let n = v.len() as i64; let a = (S { n, name: "a".toString(), tags: [] }, S { n, name: "a".toString(), tags: [] })
let l = [S { n: s.n, name: s.name.clone(), tags: s.tags.clone() }, S.build(&s)] | s.put(S { n: s.n, name: s.name.clone(), tags: v })
let n = s.n; let name = s.name.clone(); let tags = [1]; ss.push(S { n, name, tags })
let t = (names[0].clone(), names.pop()); let u = (s.name.clone(), &mut s)
let n = 1; let r = &n; let a = S { n: n, name: "a".toString(), tags: [] }; print("${r}")
let n = s.n; let r = &n; let a = S { n, name: "a".toString(), tags: [] }; print("${r}")
let n: i64 = 1; let r = &n; let a = S { n, name: "a".toString(), tags: [] }; print("${r}")
let n = 1; let r = &n; let a = S { n, name: "a".toString(), tags: [] }; print("${r}") | s.s(s.label())"#,
];

const SLOTS: [&str; 3] = [
    r#"struct User { name: String }; struct G<T> { v: T }; struct GG<A, B> { a: A, b: B }; struct W { x: i64, o: Option<i64> }; struct H { n: i64 }
enum E { One(v: i64), Two }; impl H { fn m(self: &Self, x: i64, v: &mut List<i64>) {}; fn mo(self: &Self, x: Option<&i64>, v: &mut List<i64>) {}
fn st(x: i64, v: &mut List<i64>) {}; fn sto(x: Option<&i64>, v: &mut List<i64>) {} }; fn mk() User = User { name: "a".toString() }
fn pickc(x: &List<i64>) &i64 = &x[0]; fn lm(x: i64, v: &mut List<i64>) {}; fn lmo(x: Option<i64>, v: &mut List<i64>) {}
fn lmro(x: Option<&i64>, v: &mut List<i64>) {}; fn lmt(x: (i64, i64), v: &mut List<i64>) {}; fn lmrt(x: (i64, &i64), v: &mut List<i64>) {}
fn lml(x: List<i64>, v: &mut List<i64>) {}; fn lmw(x: W, v: &mut List<i64>) {}; fn lmg(x: G<i64>, v: &mut List<i64>) {}
fn lref(x: &i64, v: &mut List<i64>) {}; fn eat(u: User, v: &mut User) {}; fn two(a: &mut User, b: &mut User) {}
fn any<T>(x: T, v: &mut List<i64>) {}; fn sw(v: &mut List<i64>, t: (i64, &i64)) {}; fn p3(n: i64, t: (i64, &i64), v: &mut List<i64>) {}
fn lml3(x: List<(i64, i64)>, v: &mut List<i64>) {}; fn lmn(x: ((i64, i64), i64), v: &mut List<i64>) {}
fn lmot(x: Option<(i64, i64)>, v: &mut List<i64>) {}; struct WT { t: (i64, i64) }; fn pickc2(x: &List<(i64, i64)>) &i64 = &x[0].0
fn pickt(x: &List<(i64, i64)>) &(i64, i64) = &x[0]; fn pickt2(x: &List<i64>) (i64, i64) = (x[0], 1)
impl<A, B> GG<A, B> { fn ma(self: &mut Self) &mut A = &mut self.a }; impl User { fn nm(self: &User) &String = &self.name
fn selfm(self: &mut Self, o: Self) {}; fn selfg(self: &mut Self, o: &Self) {} }; struct N1 { u: User, k: i64 }; struct N2 { a: N1 }
impl User { fn putn(self: &mut User, s: String) {}; fn puta(self: &mut User, s: N1) {} }; struct WS { a: List<i64>, b: List<i64>, n: i64 }
fn rt(t: (i64, &i64), v: &mut List<i64>) i64 = 1; fn any2<T>(x: T, u: &mut User) {}; fn pu(u: &mut User) &mut User = u; fn ps(u: &User) &User = u
fn ps2(u: &mut User) &User = u; fn it(x: Iter<&i64>, v: &mut List<i64>) {}; fn lm2(v: &mut List<i64>, x: i64) {}
impl H { fn own(self: &mut H, x: i64) {}; fn grow(self: &mut H) {} }; struct R { v: List<i64>, k: i64 }; fn anyr<T>(x: T, r: &mut R) {}
"#,
    r#"var v = [1, 2]; var u = mk(); var n = 1; var h2 = H { n: 1 }"#,
    r#"var r = R { v: [1], k: 1 }; any(match &r { { v, k } => (&v) }, &mut v)
let k = lm; k(pickc(&v), &mut v) | let k: fn(i64, &mut List<i64>) = lm; k(pickc(&v), &mut v) | let k = lmo; k(v.first(), &mut v)
lmt((pickc(&v), 1), &mut v) | lml([pickc(&v)], &mut v) | lmo(Some(pickc(&v)), &mut v) | lmw(W { x: pickc(&v), o: Some(pickc(&v)) }, &mut v)
lmg(G { v: pickc(&v) }, &mut v) | h.m(pickc(&v), &mut v) | H.st(pickc(&v), &mut v) | let t: (i64, i64) = (pickc(&v), v.pop()!)
let l: List<i64> = [pickc(&v), v.pop()!] | let t: ((i64, i64), i64) = ((pickc(&v), 1), v.pop()!) | lm(if c { pickc(&v) } else { 1 }, &mut v)
lmt(if c { (pickc(&v), 1) } else { (1, 2) }, &mut v) | var xs: List<(i64, i64)> = [(1, 2)]; xs.push(xs.first()!)
var xs = [(1, 2)]; xs.push(xs.first()!) | var xs: List<Option<i64>> = []; xs.push(xs.get(0)!) | v.push(pickc(&v))
var w: List<i64> = [1]; w.push(pickc(&w)) | var w: List<i64> = [1]; w.insert(0, pickc(&w))
var xs = [(1, 2)]; var k: List<i64> = [1]; k.push(match c { true => pickc(&k), _ => 1 }) | let t = (v.first()!, v.pop())
match (pickc(&v), v.pop()) { _ => {} } | while n < 3 { n = n + 1; lmt((1, continue), &mut v) }
for i in 0..3 { two(&mut u, match i { 0 => { u = mk(); continue }, _ => break }) }
for i in 0..3 { let t = (&mut u, match i { 0 => { u = mk(); continue }, _ => 1 }) }
let x = n; let r = &x; let g = W { x, o: None }; any(r, &mut v) | let t = [...v.iter(), v.pop()!] | lm({ (&v[0], v[1]); pickc(&v) }, &mut v)
any(pickc(&v), &mut v) | any(v.first()!, &mut v) | any(v[0], &mut v) | let o = v.first(); lmo(o, &mut v)
for i in 0..3 { let t = (&mut u, match i { 0 => { u = mk(); continue }, _ => 1 }) }
for i in 0..3 { let t = (&mut u, if i > 0 { u = mk(); return } else { 1 }) } | for i in 0..3 { two(&mut u, { u = mk(); break }) }
lml3([(pickc(&v), 1)], &mut v) | lmn(((pickc(&v), 1), 1), &mut v) | lmt(if c { (pickc(&v), 1) } else { (1, 2) }, &mut v)
lmo(if c { Some(pickc(&v)) } else { None }, &mut v) | lmot(Some((pickc(&v), 1)), &mut v)
let g = (a: (i64, i64), b: &mut List<i64>) => {}; g((pickc(&v), 1), &mut v) | var w: List<(i64, i64)> = [(1, 2)]; w.push((pickc2(&w), 1))
var w: List<(i64, i64)> = [(1, 2)]; w.push(pickt(&w)) | var w = [(1, 2)]; w.push(pickt(&w))
let t: (i64, i64) = if c { (pickc(&v), v.pop()!) } else { (1, 2) } | let t: Option<(i64, i64)> = Some((pickc(&v), v.pop()!))
let w = W { x: pickc(&v), o: v.pop() } | let w = G { v: (pickc(&v), v.pop()!) } | let r = &mut n; lmt((r, 1), &mut v)
let w = WT { t: (pickc(&v), v.pop()!) } | let w = WT { t: pickt2(&v) } | u.selfm(mk()) | lm(v.getMut(0)!, &mut v)
let o = Some(1); lm(o!, &mut v) | var z: List<i64> = [1]; z.push(z.iter().map(x => x + z[0]).sum())
var z: List<i64> = [1]; let k = z.map(x => x + z[0]) | v.forEach(x => { n = n + x }) | v.forEach(x => { n = n + v[0] })
v.forEach(v => { n = n + v }) | v.forEach(x => { var v = [1]; v.push(x) })
var s = WS { a: [1], b: [2], n: 1 }; s.a.forEach(x => { s.b.push(x) }) | var s = WS { a: [1], b: [2], n: 1 }; s.a.forEach(x => { s.n = s.n + x })
var z = [3]; v.push(z.iter().map(x => { v.push(x); x }).sum()) | var z: List<i64> = [3]; v.push(z.fold(0, (a, x) => { v.push(x); a }))
any(if c { (v.first()!, &u) } else { (1, &u) }, &mut v) | any({ let w = v.first()!; (w, &u) }, &mut v)
any(if c { (pickc(&v), 1) } else { (1, 2) }, &mut v) | any2(if c { (&mut u, 1); 2 } else { 1 }, &mut u)
var us = [mk()]; us.push(if c { us[0].clone() } else { mk() }) | v.forEach(x => { n = n + v[0]; var v = [1]; v.push(x) })
var w: List<(i64, i64)> = [(1, 2)]; w.push(w.first()!) | var w: List<[2]i64> = [[1, 2]]; w.push(w.first()!)
for i in 0..3 { lm(match i { 0 => continue, _ => i }, &mut v); lm2(&mut v, match i { 0 => continue, _ => i }) }
for i in 0..3 { let t = [(&mut v, match i { 0 => { continue }, _ => i })] } | while n < 3 { n = n + 1; lm2(&mut v, continue) }; v.push(1)
while n < 3 { n = n + 1; lm2(&mut v, match n { 1 => continue, 2 => break, _ => 3 }) }; v.push(1)
for a in 0..2 { for b in 0..2 { let t = (&mut v, break) }; v.push(1) } | while true { lm2(&mut v, break) }; v.push(1) | h2.own(h2.n)"#,
];

/// The programs of a table, each as the body of a function.
fn bodies(table: [&str; 3], programs: &str) -> Vec<(String, String)> {
    let [declarations, locals, _] = table;
    let program = |body: &str| {
        let main = format!("fn f(c: bool, h: &H) {{\n{locals}\n{body}\n}}\n");
        let main = if declarations.contains("struct H ") {
            main
        } else {
            main.replace(", h: &H", "")
        };
        (body.to_string(), format!("{declarations}{main}"))
    };
    programs
        .lines()
        .flat_map(|line| line.split(" | "))
        .map(program)
        .collect()
}

#[test]
fn an_operand_for_a_slot_that_carries_no_borrow_is_a_copy() {
    for table in [COPIED_VALUES, COPIES_IN_CALLS, COPIES_IN_METHODS, SLOTS] {
        for (body, program) in bodies(table, table[2]) {
            assert_eq!(codes(&program), [""; 0], "{body}");
        }
    }
}

#[test]
fn an_operand_that_is_or_may_carry_a_borrow_is_held() {
    let programs = r#"E0708: let t = (&mut u, &mut u) | let t = ((&mut u, 1), &mut u) | let t = [&mut u, &mut u] | let t = (Some(&mut u), &mut u)
E0708: let g = GG { a: &mut u, b: &mut u } | let b = (&mut u, &u) | let t = (&mut u, { loop { u = mk(); break }; 1 })
E0708: for i in 0..3 { let t = (&mut u, { for j in 0..2 { if j > 0 { u = mk(); continue } }; 1 }) }
E0708: let t = (&mut u, if c { u = mk(); 2 } else { 1 }) | let t = (GG { a: &mut u, b: 1 }, &mut u) | u.selfg(&u)
E0708: let r = &mut u; let t = (r, &mut u) | any2(pu(&mut u), &mut u) | let t = ([&mut u], &mut u)
E0708: let t = (match c { true => pu(&mut u), _ => &mut u }, &mut u) | u.putn(u.name) | var z = N2 { a: N1 { u: mk(), k: 1 } }; z.a.u.puta(z.a)
E0708: any2(if c { (&mut u, 1) } else { (&mut u, 2) }, &mut u) | any2({ (&mut u, n) }, &mut u)
E0708: any2(match n { 1 => (&mut u, 1), _ => (&mut u, 2) }, &mut u) | any2(if c { ((&mut u, 1), 1) } else { ((&mut u, 1), 2) }, &mut u)
E0708: any2({ let w = &mut u; w }, &mut u) | h2.own({ h2.grow(); 1 }); two(&mut u, &mut u)
E0709: lref(v.first()!, &mut v) | h.mo(v.first(), &mut v) | H.sto(v.first(), &mut v) | v.first() |> lmro(&mut v) | lmrt((1, v.first()!), &mut v)
E0709: lmrt((v[0], pickc(&v)), &mut v) | lmro(Some(&v[0]), &mut v) | lmrt(if c { (1, pickc(&v)) } else { (1, &v[0]) }, &mut v)
E0709: let g = GG { a: v.iter(), b: v.pop()! } | let t = (v.iter(), v.pop()) | let i = v.iter(); let t = (i, v.pop())
E0709: let r = &u; let t = (r, &mut u) | it(v.iter(), &mut v) | lref(x: &v[0], v: &mut v) | sw(t: (1, v.first()!), v: &mut v)
E0709: 1 |> p3((1, v.first()!), &mut v) | let k: fn((i64, &i64), &mut List<i64>) = lmrt; k((1, v.first()!), &mut v)
E0709: let g = GG { a: 1, b: 2 }; var w = mk(); let t = (w.nm(), &mut w) | let r = &u; let t = (r, &mut u) | any2(ps(&u), &mut u)
E0709: var ws = [mk()]; let t = (&ws[0], ws.pop()) | let t = [ps(&u), ps2(&mut u)] | lmrt(((1, v.first()!)), &mut v)
E0709: rt((1, v.first()!), &mut v) |> lm(&mut v) | v.forEach(x => { v.push(x) })
E0709: let w: List<i64> = [1]; var z: List<i64> = [1]; z.forEach(x => { z.push(x) }) | var z = [[1]]; z[0].forEach(x => { z.push([x]) })
E0709: var s = WS { a: [1], b: [2], n: 1 }; s.a.forEach(x => { s.a.push(x) }) | lmrt(if c { (1, v.first()!) } else { (2, v.first()!) }, &mut v)
E0709: var r = R { v: [1], k: 1 }; anyr(match &r { { v, k } => (&v[0]) }, &mut r)"#;
    for line in programs.lines() {
        let (code, line) = line.split_once(": ").unwrap();
        for (body, program) in bodies(SLOTS, line) {
            assert_eq!(codes(&program), [code], "{body}");
        }
    }
}
