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
E0708: field(&mut u.name, &mut u) | ints(&mut xs[0], &mut xs[1]) | u.eat(&u) | u.swallow(u) | xss.push(xss)
E0708: let r = &mut u; let w = W { u }; bump(r) | let r = &mut n; let c = C { n }; inc(r) | let r = &mut u; wrap(r, W { u })
E0709: refMut(&u, &mut u) | refOwn(&u, u) | tupleOwn((&u, 1), u) | u.give(u)
E0709: let r = &u; let w = W { u }; show(r) | let r = &u; own(W { u }); show(r)
E0709: lr(xs.first()!, &mut xs) | lr(&xs[0], &mut xs) | lr(at(&xs), &mut xs) | let r = &n; ln(r, &mut n)
E0709: h.lr(at(&xs), &mut xs) | H.ls(at(&xs), &mut xs) | at(&xs) |> lr(&mut xs) | let k = lr; k(at(&xs), &mut xs)
E0709: any(at(&xs), &mut xs) | let t = (&xs[0], xs.pop())"#;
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
