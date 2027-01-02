//! Code for one Mobius function.

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{Block, InstBuilder, Type, Value, types};
use cranelift_frontend::Variable;
use mobius_ir::{
    Arm, BinOp, Expr, ExprKind, Func, IntTy, Intrinsic, LocalId, LoopId, Pat, Piece, Stmt, Ty, UnOp,
};

use crate::helpers::{Ctx, args};
use crate::{Codegen, sig};

type R<T> = Result<T, String>;

/// A `defer` or `errdefer` registered in a scope that is still open.
#[derive(Clone)]
enum Cleanup<'p> {
    Defer(&'p Expr),
    /// Index into `Gen::errdefers`.
    Err(usize),
}

struct Loop<'p> {
    exit: Block,
    id: LoopId,
    cont: Block,
    /// The type of its value.
    ty: &'p Ty,
    /// How many cleanup scopes were open outside the loop.
    depth: usize,
}

struct Gen<'a, 'b, 'c, 'p> {
    c: &'b mut Ctx<'a, 'c>,
    f: &'p Func,
    vars: Vec<Vec<Variable>>,
    next_var: u32,
    scopes: Vec<Vec<(usize, Cleanup<'p>)>>,
    loops: Vec<Loop<'p>>,
    /// Every `errdefer` reached so far: its armed flag, binding, body and
    /// source position.
    errdefers: Vec<(Variable, Option<LocalId>, &'p Expr, usize)>,
    /// A value of another type than its place has: an internal error.
    bad: Option<String>,
}

pub(crate) fn define(cg: &mut Codegen, i: usize) -> R<()> {
    let prog = cg.prog;
    let f = &prog.funcs[i];
    let mut params = Vec::new();
    for &p in &f.params {
        params.extend(cg.layout(&f.locals[p as usize]));
    }
    let rets = cg.layout(&f.ret);
    let s = sig(cg.call_conv, &params, &rets);
    let id = cg.fns[i];
    cg.define_with(id, s, |c, ps| {
        let mut g = Gen {
            c,
            f,
            vars: Vec::new(),
            next_var: 0,
            scopes: vec![Vec::new()],
            loops: Vec::new(),
            errdefers: Vec::new(),
            bad: None,
        };
        for t in &f.locals {
            let lay = g.c.cg.layout(t);
            let vs = lay.iter().map(|ty| g.new_var(*ty)).collect();
            g.vars.push(vs);
        }
        let mut k = 0;
        for &p in &f.params {
            for v in g.vars[p as usize].clone() {
                g.c.b.def_var(v, ps[k]);
                k += 1;
            }
        }
        let v = g.expr(&f.body)?;
        let v = g.fit(v, &f.body.ty, &f.ret);
        g.ret(v)?;
        match g.bad {
            Some(b) => Err(format!("internal error in `{}`: {b}", f.name)),
            None => Ok(()),
        }
    })
}

impl<'p> Gen<'_, '_, '_, 'p> {
    fn new_var(&mut self, t: Type) -> Variable {
        let v = Variable::from_u32(self.next_var);
        self.next_var += 1;
        self.c.b.declare_var(v, t);
        v
    }

    fn layout(&self, t: &Ty) -> Vec<Type> {
        self.c.cg.layout(t)
    }

    fn loc(&self, offset: usize) -> String {
        self.c.cg.prog.location(self.f.module, offset)
    }

    /// Values of a `never` expression stand in for any type.
    fn fit(&mut self, v: Vec<Value>, from: &Ty, to: &Ty) -> Vec<Value> {
        let lay = self.layout(to);
        if from.is_never() {
            return self.c.zeros(&lay);
        }
        self.same(from, to);
        if v.len() != lay.len() {
            return self.c.zeros(&lay);
        }
        v
    }

    /// A value of type `from` goes to a place of type `to`, or the build ends.
    fn same(&mut self, from: &Ty, to: &Ty) {
        if !from.fits(to) {
            self.bad = Some(format!("a {from:?} value used as {to:?}"));
        }
    }

    /// The value of `x` in a place of type `to`.
    fn value(&mut self, x: &'p Expr, to: &Ty) -> R<Vec<Value>> {
        let v = self.expr(x)?;
        Ok(self.fit(v, &x.ty, to))
    }

    /// The values of `xs`, each in its place.
    fn values<'t>(
        &mut self,
        xs: &'p [Expr],
        places: impl ExactSizeIterator<Item = &'t Ty>,
    ) -> R<Vec<Vec<Value>>> {
        if xs.len() != places.len() {
            return Err("number of values".into());
        }
        xs.iter()
            .zip(places)
            .map(|(x, ty)| self.value(x, ty))
            .collect()
    }

    fn i64c(&mut self, v: i64) -> Value {
        self.c.iconst(types::I64, v)
    }

    /// The error `x` as a value of the error union `to`.
    fn wrap_err(&mut self, x: &'p Expr, to: &Ty) -> R<Vec<Value>> {
        let Ty::Union(ok, sets) = to else {
            return Err("error wrap".into());
        };
        let v = self.value(x, &Ty::Err(sets.clone()))?;
        let lay = self.layout(ok);
        let mut out = vec![v[0]];
        out.extend(self.c.zeros(&lay));
        out.extend_from_slice(&v[1..]);
        Ok(out)
    }

    // ---- exits ------------------------------------------------------------

    /// The open loop `id`.
    fn target(&self, id: LoopId) -> R<&Loop<'p>> {
        let open = self.loops.iter().rev().find(|l| l.id == id);
        open.ok_or_else(|| "a jump outside its loop".into())
    }

    /// Run the cleanups of scopes deeper than `depth`, innermost first.
    fn cleanups(&mut self, depth: usize) -> R<()> {
        let pending: Vec<Cleanup<'p>> = self.scopes[depth..]
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev().map(|(_, c)| c.clone()))
            .collect();
        for c in pending {
            if let Cleanup::Defer(e) = c {
                self.expr(e)?;
            }
        }
        Ok(())
    }

    /// Return `vals` from the function, running every open `defer` and,
    /// on an error return, every armed `errdefer`, in reverse order of
    /// registration.
    fn ret(&mut self, vals: Vec<Value>) -> R<()> {
        let mut items: Vec<(usize, Cleanup<'p>)> = self
            .scopes
            .iter()
            .flat_map(|s| {
                s.iter()
                    .filter(|(_, c)| matches!(c, Cleanup::Defer(_)))
                    .cloned()
            })
            .collect();
        items.extend(
            self.errdefers
                .iter()
                .enumerate()
                .map(|(i, e)| (e.3, Cleanup::Err(i))),
        );
        items.sort_by_key(|(pos, _)| std::cmp::Reverse(*pos));
        let is_err = match &self.f.ret {
            Ty::Union(..) if !self.errdefers.is_empty() => {
                Some(self.c.b.ins().icmp_imm(IntCC::NotEqual, vals[0], 0))
            }
            _ => None,
        };
        for (_, item) in items {
            match item {
                Cleanup::Defer(e) => {
                    self.expr(e)?;
                }
                Cleanup::Err(i) => {
                    let (flag, bind, body, _) = self.errdefers[i];
                    let Some(is_err) = is_err else { continue };
                    let armed = self.c.b.use_var(flag);
                    let run = self.c.b.ins().band(armed, is_err);
                    let Ty::Union(ok, sets) = &self.f.ret else {
                        continue;
                    };
                    let n = self.layout(ok).len();
                    let mut err = vec![vals[0]];
                    err.extend_from_slice(&vals[1 + n..]);
                    let then = self.c.b.create_block();
                    let cont = self.c.b.create_block();
                    self.c.b.ins().brif(run, then, &[], cont, &[]);
                    self.c.b.switch_to_block(then);
                    if let Some(b) = bind {
                        self.def_local(b, &Ty::Err(sets.clone()), &err);
                    }
                    self.expr(body)?;
                    self.c.b.ins().jump(cont, &[]);
                    self.c.b.switch_to_block(cont);
                }
            }
        }
        self.c.b.ins().return_(&vals);
        self.c.dead();
        Ok(())
    }

    fn def_local(&mut self, id: LocalId, ty: &Ty, vals: &[Value]) {
        self.same(ty, &self.f.locals[id as usize]);
        let vs = self.vars[id as usize].clone();
        for (v, x) in vs.iter().zip(vals) {
            self.c.b.def_var(*v, *x);
        }
    }

    // ---- statements ---------------------------------------------------------

    fn stmt(&mut self, s: &'p Stmt) -> R<()> {
        match s {
            Stmt::Let(p, e) => {
                let v = self.expr(e)?;
                let v = self.fit(v, &e.ty, &e.ty.clone());
                let fail = self.c.b.create_block();
                self.pat(p, &v, &e.ty, fail)?;
                let cont = self.c.b.create_block();
                self.c.b.ins().jump(cont, &[]);
                self.c.b.switch_to_block(fail);
                self.c
                    .b
                    .ins()
                    .trap(cranelift_codegen::ir::TrapCode::unwrap_user(2));
                self.c.b.switch_to_block(cont);
            }
            Stmt::Expr(e) => {
                self.expr(e)?;
            }
            Stmt::Assign(id, path, e) => {
                let v = self.expr(e)?;
                let v = self.fit(v, &e.ty, &e.ty.clone());
                let mut ty = self.f.locals[*id as usize].clone();
                let mut off = 0;
                for &i in path {
                    let Ty::Struct(s) = ty else {
                        return Err("assignment path".into());
                    };
                    let fields = &self.c.cg.prog.structs[s as usize].fields;
                    for f in &fields[..i] {
                        off += self.c.cg.layout(&f.1).len();
                    }
                    ty = fields[i].1.clone();
                }
                self.same(&e.ty, &ty);
                let vs = self.vars[*id as usize][off..off + v.len()].to_vec();
                for (var, x) in vs.iter().zip(&v) {
                    self.c.b.def_var(*var, *x);
                }
            }
            Stmt::Defer(e) => {
                let pos = e.span.start;
                self.scopes
                    .last_mut()
                    .expect("scope")
                    .push((pos, Cleanup::Defer(e)));
            }
            Stmt::Errdefer(bind, e, sp) => {
                let flag = self.new_var(types::I8);
                let one = self.c.iconst(types::I8, 1);
                self.c.b.def_var(flag, one);
                self.errdefers.push((flag, *bind, e, sp.start));
            }
        }
        Ok(())
    }

    // ---- expressions --------------------------------------------------------

    fn expr(&mut self, e: &'p Expr) -> R<Vec<Value>> {
        let loc = || e.span.start;
        Ok(match &e.kind {
            ExprKind::Int(v) => {
                let t = self.layout(&e.ty)[0];
                vec![self.c.iconst(t, *v as i64)]
            }
            ExprKind::Bool(b) => vec![self.c.iconst(types::I8, i64::from(*b))],
            ExprKind::Str(s) => self.c.str_const(s)?.to_vec(),
            ExprKind::Unit => Vec::new(),
            ExprKind::Local(id) => {
                self.same(&self.f.locals[*id as usize], &e.ty);
                let vs = self.vars[*id as usize].clone();
                vs.iter().map(|v| self.c.b.use_var(*v)).collect()
            }
            ExprKind::Call(f, a) => {
                let callee = &self.c.cg.prog.funcs[*f as usize];
                self.same(&callee.ret, &e.ty);
                let params = callee.params.iter().map(|&p| &callee.locals[p as usize]);
                let vals = self.values(a, params)?.concat();
                let id = self.c.cg.fns[*f as usize];
                let r = self.c.call_id(id, &vals);
                if e.ty.is_never() {
                    self.c
                        .b
                        .ins()
                        .trap(cranelift_codegen::ir::TrapCode::unwrap_user(3));
                    self.c.dead();
                }
                r
            }
            ExprKind::Intrinsic(i, a) => self.intrinsic(*i, a, &e.ty)?,
            ExprKind::Panic(m) => {
                let v = self.expr(m)?;
                if m.ty.is_never() {
                    return Ok(Vec::new());
                }
                let l = self.loc(loc());
                self.c.panic([v[0], v[1]], &l)?;
                Vec::new()
            }
            ExprKind::Skip(m) => {
                let v = self.expr(m)?;
                if m.ty.is_never() {
                    return Ok(Vec::new());
                }
                self.c.helper("skip", &[v[0], v[1]]);
                self.c
                    .b
                    .ins()
                    .trap(cranelift_codegen::ir::TrapCode::unwrap_user(1));
                self.c.dead();
                Vec::new()
            }
            ExprKind::Unary(op, x) => {
                let v = self.expr(x)?;
                if x.ty.is_never() {
                    return Ok(Vec::new());
                }
                match op {
                    UnOp::Not => vec![self.c.b.ins().bxor_imm(v[0], 1)],
                    UnOp::BitNot => vec![self.c.b.ins().bnot(v[0])],
                    UnOp::Neg => {
                        let zero = self.c.iconst(self.layout(&x.ty)[0], 0);
                        let (r, of) = self.c.b.ins().ssub_overflow(zero, v[0]);
                        let l = self.loc(loc());
                        self.c.panic_if(of, "integer overflow", &l)?;
                        vec![r]
                    }
                }
            }
            ExprKind::Binary(op, l, r) => self.binary(*op, l, r, loc())?,
            ExprKind::Cast(x) => {
                let v = self.expr(x)?;
                if x.ty.is_never() {
                    return Ok(Vec::new());
                }
                match (&x.ty, &e.ty) {
                    (Ty::Int(from), Ty::Int(to)) => vec![self.cast(v[0], *from, *to, loc())?],
                    (Ty::Int(from), Ty::Distinct(_, _, to))
                    | (Ty::Distinct(_, _, from), Ty::Int(to))
                        if from == to =>
                    {
                        v
                    }
                    _ => return Err("cast".into()),
                }
            }
            ExprKind::StructLit(fs) => {
                let Ty::Struct(s) = &e.ty else {
                    return Err("struct literal".into());
                };
                let decl = &self.c.cg.prog.structs[*s as usize].fields;
                self.values(fs, decl.iter().map(|f| &f.1))?.concat()
            }
            ExprKind::Field(x, i) => {
                let v = self.expr(x)?;
                let v = self.fit(v, &x.ty, &x.ty.clone());
                if matches!(x.ty, Ty::Cap(_)) {
                    return Ok(self.fit(v, &x.ty, &Ty::Cap("Caps")));
                }
                let Ty::Struct(s) = &x.ty else {
                    return Err("field of a non-struct".into());
                };
                let fields = self.c.cg.prog.structs[*s as usize].fields.clone();
                let off: usize = fields[..*i].iter().map(|f| self.layout(&f.1).len()).sum();
                let n = self.layout(&fields[*i].1).len();
                self.same(&fields[*i].1, &e.ty);
                v[off..off + n].to_vec()
            }
            ExprKind::EnumLit(case, a) => {
                let Ty::Enum(en) = &e.ty else {
                    return Err("enum literal".into());
                };
                let slots = self.c.cg.enum_slots(*en);
                let mut out = vec![self.i64c(i64::from(*case))];
                let mut payload = Vec::new();
                let decl = &self.c.cg.prog.enums[*en as usize].cases[*case as usize].fields;
                for v in self.values(a, decl.iter().map(|f| &f.1))? {
                    payload.extend(self.c.pack(&v));
                }
                while payload.len() < slots {
                    payload.push(self.i64c(0));
                }
                out.extend(payload);
                out
            }
            ExprKind::ErrLit(g, a) => {
                let mut out = vec![self.i64c(i64::from(*g))];
                let mut payload = Vec::new();
                let decl = &self.c.cg.prog.error_cases[*g as usize - 1].fields;
                for v in self.values(a, decl.iter().map(|f| &f.1))? {
                    payload.extend(self.c.pack(&v));
                }
                while payload.len() < self.c.cg.err_slots {
                    payload.push(self.i64c(0));
                }
                out.extend(payload);
                out
            }
            ExprKind::WrapOk(x) => {
                let Ty::Union(ok, _) = &e.ty else {
                    return Err("success wrap".into());
                };
                let v = self.value(x, ok)?;
                let mut out = vec![self.i64c(0)];
                out.extend(v);
                let n = self.c.cg.err_slots;
                out.extend(self.c.zeros(&vec![types::I64; n]));
                out
            }
            ExprKind::WrapErr(x) => self.wrap_err(x, &e.ty)?,
            ExprKind::Block(stmts, value) => {
                self.scopes.push(Vec::new());
                for s in stmts {
                    self.stmt(s)?;
                }
                let v = match value {
                    Some(x) => {
                        let v = self.expr(x)?;
                        self.fit(v, &x.ty, &e.ty)
                    }
                    None => Vec::new(),
                };
                let depth = self.scopes.len() - 1;
                self.cleanups(depth)?;
                self.scopes.pop();
                v
            }
            ExprKind::If(cnd, t, els) => {
                let c = self.expr(cnd)?;
                if cnd.ty.is_never() {
                    return Ok(Vec::new());
                }
                let lay = self.layout(&e.ty);
                let then_b = self.c.b.create_block();
                let else_b = self.c.b.create_block();
                let join = self.c.b.create_block();
                for t in &lay {
                    self.c.b.append_block_param(join, *t);
                }
                self.c.b.ins().brif(c[0], then_b, &[], else_b, &[]);
                self.c.b.switch_to_block(then_b);
                let tv = self.value(t, &e.ty)?;
                self.c.b.ins().jump(join, &args(&tv));
                self.c.b.switch_to_block(else_b);
                let ev = match els {
                    Some(x) => self.value(x, &e.ty)?,
                    None => Vec::new(),
                };
                self.c.b.ins().jump(join, &args(&ev));
                self.c.b.switch_to_block(join);
                self.c.b.block_params(join).to_vec()
            }
            ExprKind::Match(s, arms) => self.match_expr(s, arms, &e.ty, loc())?,
            ExprKind::Loop(id, body) => {
                let head = self.c.b.create_block();
                let exit = self.c.b.create_block();
                for t in self.layout(&e.ty) {
                    self.c.b.append_block_param(exit, t);
                }
                self.c.b.ins().jump(head, &[]);
                self.c.b.switch_to_block(head);
                self.loops.push(Loop {
                    id: *id,
                    exit,
                    ty: &e.ty,
                    cont: head,
                    depth: self.scopes.len(),
                });
                self.expr(body)?;
                self.loops.pop();
                self.c.b.ins().jump(head, &[]);
                self.c.b.switch_to_block(exit);
                self.c.b.block_params(exit).to_vec()
            }
            ExprKind::While(id, cnd, body) => {
                let head = self.c.b.create_block();
                let body_b = self.c.b.create_block();
                let exit = self.c.b.create_block();
                self.c.b.ins().jump(head, &[]);
                self.c.b.switch_to_block(head);
                let c = self.expr(cnd)?;
                let c = self.fit(c, &cnd.ty, &Ty::Bool);
                self.c.b.ins().brif(c[0], body_b, &[], exit, &[]);
                self.c.b.switch_to_block(body_b);
                self.loops.push(Loop {
                    id: *id,
                    exit,
                    ty: &Ty::Void,
                    cont: head,
                    depth: self.scopes.len(),
                });
                self.expr(body)?;
                self.loops.pop();
                self.c.b.ins().jump(head, &[]);
                self.c.b.switch_to_block(exit);
                Vec::new()
            }
            ExprKind::Break(id, v) => {
                let l = self.target(*id)?;
                let (exit, depth, ty) = (l.exit, l.depth, l.ty);
                let vals = match v {
                    // A later `break` made the type of the loop an error union.
                    Some(x) if matches!((&x.ty, ty), (Ty::Err(_), Ty::Union(..))) => {
                        self.wrap_err(x, ty)?
                    }
                    Some(x) => self.value(x, ty)?,
                    None => Vec::new(),
                };
                self.cleanups(depth)?;
                let n = self.c.b.func.dfg.num_block_params(exit);
                let vals = if vals.len() == n {
                    vals
                } else {
                    let tys: Vec<Type> = self
                        .c
                        .b
                        .func
                        .dfg
                        .block_params(exit)
                        .iter()
                        .map(|p| self.c.b.func.dfg.value_type(*p))
                        .collect();
                    self.c.zeros(&tys)
                };
                self.c.b.ins().jump(exit, &args(&vals));
                self.c.dead();
                Vec::new()
            }
            ExprKind::Continue(id) => {
                let l = self.target(*id)?;
                let (cont, depth) = (l.cont, l.depth);
                self.cleanups(depth)?;
                self.c.b.ins().jump(cont, &[]);
                self.c.dead();
                Vec::new()
            }
            ExprKind::Return(v) => {
                let vals = match v {
                    Some(x) => {
                        let v = self.expr(x)?;
                        self.fit(v, &x.ty, &self.f.ret.clone())
                    }
                    None => Vec::new(),
                };
                self.ret(vals)?;
                Vec::new()
            }
            ExprKind::Try(x) => {
                let v = self.expr(x)?;
                let v = self.fit(v, &x.ty, &x.ty.clone());
                let Ty::Union(ok, _) = &x.ty else {
                    return Err("try".into());
                };
                let n = self.layout(ok).len();
                let failed = self.c.b.ins().icmp_imm(IntCC::NotEqual, v[0], 0);
                let err_b = self.c.b.create_block();
                let ok_b = self.c.b.create_block();
                self.c.b.ins().brif(failed, err_b, &[], ok_b, &[]);
                self.c.b.switch_to_block(err_b);
                let Ty::Union(fok, _) = &self.f.ret.clone() else {
                    return Err("try outside an error-union function".into());
                };
                let flay = self.layout(fok);
                let mut out = vec![v[0]];
                out.extend(self.c.zeros(&flay));
                out.extend_from_slice(&v[1 + n..]);
                self.ret(out)?;
                self.c.b.ins().jump(ok_b, &[]);
                self.c.b.switch_to_block(ok_b);
                v[1..1 + n].to_vec()
            }
            ExprKind::Catch(x, bind, h) => {
                let v = self.expr(x)?;
                let v = self.fit(v, &x.ty, &x.ty.clone());
                let Ty::Union(ok, sets) = &x.ty else {
                    return Err("catch".into());
                };
                let n = self.layout(ok).len();
                let lay = self.layout(&e.ty);
                let failed = self.c.b.ins().icmp_imm(IntCC::NotEqual, v[0], 0);
                let err_b = self.c.b.create_block();
                let ok_b = self.c.b.create_block();
                let join = self.c.b.create_block();
                for t in &lay {
                    self.c.b.append_block_param(join, *t);
                }
                self.c.b.ins().brif(failed, err_b, &[], ok_b, &[]);
                self.c.b.switch_to_block(err_b);
                if let Some(b) = bind {
                    let mut err = vec![v[0]];
                    err.extend_from_slice(&v[1 + n..]);
                    self.def_local(*b, &Ty::Err(sets.clone()), &err);
                }
                let hv = self.expr(h)?;
                let hv = self.fit(hv, &h.ty, &e.ty);
                self.c.b.ins().jump(join, &args(&hv));
                self.c.b.switch_to_block(ok_b);
                let okv = v[1..1 + n].to_vec();
                let okv = self.fit(okv, &e.ty, &e.ty.clone());
                self.c.b.ins().jump(join, &args(&okv));
                self.c.b.switch_to_block(join);
                self.c.b.block_params(join).to_vec()
            }
            ExprKind::Unwrap(x) => {
                let v = self.expr(x)?;
                let v = self.fit(v, &x.ty, &x.ty.clone());
                let Ty::Union(ok, sets) = &x.ty else {
                    return Err("unwrap".into());
                };
                let n = self.layout(ok).len();
                let failed = self.c.b.ins().icmp_imm(IntCC::NotEqual, v[0], 0);
                let mut err = vec![v[0]];
                err.extend_from_slice(&v[1 + n..]);
                let et = Ty::Err(sets.clone());
                let l = self.loc(loc());
                self.c.when(failed, |c| {
                    let buf = c.new_buf();
                    c.push_lit(buf, "unwrapped an error: ")?;
                    c.fmt_debug(buf, &err, &et)?;
                    let msg = c.buf_str(buf);
                    c.panic(msg, &l)
                })?;
                v[1..1 + n].to_vec()
            }
            ExprKind::Template(pieces) => {
                let buf = self.c.new_buf();
                for p in pieces {
                    match p {
                        Piece::Lit(s) => self.c.push_lit(buf, s)?,
                        Piece::Display(x) | Piece::Debug(x) => {
                            let v = self.expr(x)?;
                            let v = self.fit(v, &x.ty, &x.ty.clone());
                            if matches!(p, Piece::Debug(_)) {
                                self.c.fmt_debug(buf, &v, &x.ty)?;
                            } else {
                                self.c.fmt_display(buf, &v, &x.ty)?;
                            }
                        }
                    }
                }
                self.c.buf_str(buf).to_vec()
            }
        })
    }

    fn intrinsic(&mut self, i: Intrinsic, a: &'p [Expr], ty: &Ty) -> R<Vec<Value>> {
        let want: &[Ty] = match i {
            Intrinsic::Print | Intrinsic::Eprint | Intrinsic::StrLen => &[Ty::Str],
            Intrinsic::Stdout | Intrinsic::Stderr => &[Ty::Cap("Stdio")],
            Intrinsic::WriterWrite | Intrinsic::WriterPrint => &[Ty::Writer, Ty::Str],
            Intrinsic::EnvGet => &[Ty::Cap("Env"), Ty::Str],
        };
        let vals = self.values(a, want.iter())?.concat();
        let fd = |g: &mut Self, n: i64| g.c.iconst(types::I32, n);
        Ok(match i {
            Intrinsic::Print | Intrinsic::Eprint => {
                let f = fd(self, if i == Intrinsic::Print { 1 } else { 2 });
                self.c.helper("write_all", &[f, vals[0], vals[1]]);
                let [p, n] = self.c.str_const("\n")?;
                self.c.helper("write_all", &[f, p, n]);
                Vec::new()
            }
            Intrinsic::Stdout => vec![fd(self, 1)],
            Intrinsic::Stderr => vec![fd(self, 2)],
            Intrinsic::WriterWrite | Intrinsic::WriterPrint => {
                self.c.helper("write_all", &[vals[0], vals[1], vals[2]]);
                if i == Intrinsic::WriterPrint {
                    let [p, n] = self.c.str_const("\n")?;
                    self.c.helper("write_all", &[vals[0], p, n]);
                }
                Vec::new()
            }
            Intrinsic::StrLen => vec![vals[1]],
            Intrinsic::EnvGet => {
                let r = self.c.helper("env_get", &[vals[0], vals[1]]);
                // Option<String>: Some is case 0, None case 1.
                let found = self.c.b.ins().uextend(types::I64, r[0]);
                let tag = self.c.b.ins().bxor_imm(found, 1);
                let Ty::Enum(en) = ty else {
                    return Err("env.get".into());
                };
                let slots = self.c.cg.enum_slots(*en);
                let mut out = vec![tag, r[1], r[2]];
                while out.len() < 1 + slots {
                    out.push(self.i64c(0));
                }
                out
            }
        })
    }

    fn binary(&mut self, op: BinOp, l: &'p Expr, r: &'p Expr, at: usize) -> R<Vec<Value>> {
        if matches!(op, BinOp::And | BinOp::Or) {
            let lv = self.expr(l)?;
            let lv = self.fit(lv, &l.ty, &Ty::Bool);
            let rhs_b = self.c.b.create_block();
            let join = self.c.b.create_block();
            self.c.b.append_block_param(join, types::I8);
            if op == BinOp::And {
                self.c.b.ins().brif(lv[0], rhs_b, &[], join, &args(&lv));
            } else {
                self.c.b.ins().brif(lv[0], join, &args(&lv), rhs_b, &[]);
            }
            self.c.b.switch_to_block(rhs_b);
            let rv = self.expr(r)?;
            let rv = self.fit(rv, &r.ty, &Ty::Bool);
            self.c.b.ins().jump(join, &args(&rv));
            self.c.b.switch_to_block(join);
            return Ok(self.c.b.block_params(join).to_vec());
        }
        let lv = self.expr(l)?;
        let lv = self.fit(lv, &l.ty, &l.ty.clone());
        let rv = self.expr(r)?;
        let rv = self.fit(rv, &r.ty, &l.ty.clone());
        if l.ty.is_never() || r.ty.is_never() {
            return Ok(Vec::new());
        }
        if l.ty == Ty::Str {
            let eq = self.c.helper("str_eq", &[lv[0], lv[1], rv[0], rv[1]])[0];
            return Ok(vec![if op == BinOp::Ne {
                self.c.b.ins().bxor_imm(eq, 1)
            } else {
                eq
            }]);
        }
        let (a, b) = (lv[0], rv[0]);
        let it = match &l.ty {
            Ty::Int(i) => *i,
            _ => IntTy {
                bits: 8,
                signed: false,
            },
        };
        let s = it.signed;
        let loc = self.loc(at);
        let ins = self.c.b.ins();
        let cmp = |cc_s: IntCC, cc_u: IntCC| if s { cc_s } else { cc_u };
        let v = match op {
            BinOp::Eq => ins.icmp(IntCC::Equal, a, b),
            BinOp::Ne => ins.icmp(IntCC::NotEqual, a, b),
            BinOp::Lt => ins.icmp(cmp(IntCC::SignedLessThan, IntCC::UnsignedLessThan), a, b),
            BinOp::Le => ins.icmp(
                cmp(IntCC::SignedLessThanOrEqual, IntCC::UnsignedLessThanOrEqual),
                a,
                b,
            ),
            BinOp::Gt => ins.icmp(
                cmp(IntCC::SignedGreaterThan, IntCC::UnsignedGreaterThan),
                a,
                b,
            ),
            BinOp::Ge => ins.icmp(
                cmp(
                    IntCC::SignedGreaterThanOrEqual,
                    IntCC::UnsignedGreaterThanOrEqual,
                ),
                a,
                b,
            ),
            BinOp::WrapAdd => ins.iadd(a, b),
            BinOp::WrapSub => ins.isub(a, b),
            BinOp::WrapMul => ins.imul(a, b),
            BinOp::BitAnd => ins.band(a, b),
            BinOp::BitOr => ins.bor(a, b),
            BinOp::BitXor => ins.bxor(a, b),
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let (v, of) = match (op, s) {
                    (BinOp::Add, true) => ins.sadd_overflow(a, b),
                    (BinOp::Add, false) => ins.uadd_overflow(a, b),
                    (BinOp::Sub, true) => ins.ssub_overflow(a, b),
                    (BinOp::Sub, false) => ins.usub_overflow(a, b),
                    (_, true) => ins.smul_overflow(a, b),
                    (_, false) => ins.umul_overflow(a, b),
                };
                self.c.panic_if(of, "integer overflow", &loc)?;
                v
            }
            BinOp::Div | BinOp::Rem => {
                let zero = ins.icmp_imm(IntCC::Equal, b, 0);
                self.c.panic_if(zero, "division by zero", &loc)?;
                if s {
                    let t = self.layout(&l.ty)[0];
                    let min = self.c.iconst(t, it.min() as i64);
                    let is_min = self.c.b.ins().icmp(IntCC::Equal, a, min);
                    let neg1 = self.c.b.ins().icmp_imm(IntCC::Equal, b, -1);
                    let both = self.c.b.ins().band(is_min, neg1);
                    self.c.panic_if(both, "integer overflow", &loc)?;
                }
                let ins = self.c.b.ins();
                match (op, s) {
                    (BinOp::Div, true) => ins.sdiv(a, b),
                    (BinOp::Div, false) => ins.udiv(a, b),
                    (_, true) => ins.srem(a, b),
                    (_, false) => ins.urem(a, b),
                }
            }
            BinOp::Shl | BinOp::Shr => {
                let bad = ins.icmp_imm(IntCC::UnsignedGreaterThanOrEqual, b, i64::from(it.bits));
                self.c.panic_if(bad, "shift amount out of range", &loc)?;
                let ins = self.c.b.ins();
                match (op, s) {
                    (BinOp::Shl, _) => ins.ishl(a, b),
                    (_, true) => ins.sshr(a, b),
                    (_, false) => ins.ushr(a, b),
                }
            }
            BinOp::And | BinOp::Or => unreachable!(),
        };
        Ok(vec![v])
    }

    fn cast(&mut self, v: Value, from: IntTy, to: IntTy, at: usize) -> R<Value> {
        let loc = self.loc(at);
        let ft = self.layout(&Ty::Int(from))[0];
        let tt = self.layout(&Ty::Int(to))[0];
        if from.signed && to.min() > from.min() {
            let c = self
                .c
                .b
                .ins()
                .icmp_imm(IntCC::SignedLessThan, v, to.min() as i64);
            self.c
                .panic_if(c, "integer conversion out of range", &loc)?;
        }
        if to.max() < from.max() {
            let cc = if from.signed {
                IntCC::SignedGreaterThan
            } else {
                IntCC::UnsignedGreaterThan
            };
            let c = self.c.b.ins().icmp_imm(cc, v, to.max() as i64);
            self.c
                .panic_if(c, "integer conversion out of range", &loc)?;
        }
        Ok(if tt.bits() < ft.bits() {
            self.c.b.ins().ireduce(tt, v)
        } else if tt.bits() > ft.bits() {
            if from.signed {
                self.c.b.ins().sextend(tt, v)
            } else {
                self.c.b.ins().uextend(tt, v)
            }
        } else {
            v
        })
    }

    fn match_expr(&mut self, s: &'p Expr, arms: &'p [Arm], ty: &Ty, at: usize) -> R<Vec<Value>> {
        let sv = self.expr(s)?;
        let sv = self.fit(sv, &s.ty, &s.ty.clone());
        let lay = self.layout(ty);
        let join = self.c.b.create_block();
        for t in &lay {
            self.c.b.append_block_param(join, *t);
        }
        for arm in arms {
            let next = self.c.b.create_block();
            self.pat(&arm.pat, &sv, &s.ty, next)?;
            if let Some(g) = &arm.guard {
                let gv = self.expr(g)?;
                let gv = self.fit(gv, &g.ty, &Ty::Bool);
                let body = self.c.b.create_block();
                self.c.b.ins().brif(gv[0], body, &[], next, &[]);
                self.c.b.switch_to_block(body);
            }
            let v = self.expr(&arm.body)?;
            let v = self.fit(v, &arm.body.ty, ty);
            self.c.b.ins().jump(join, &args(&v));
            self.c.b.switch_to_block(next);
        }
        let l = self.loc(at);
        let m = self.c.str_const("no match arm matched")?;
        self.c.panic(m, &l)?;
        let z = self.c.zeros(&lay);
        self.c.b.ins().jump(join, &args(&z));
        self.c.b.switch_to_block(join);
        Ok(self.c.b.block_params(join).to_vec())
    }

    /// Test `vals` (of type `ty`) against `p`, jumping to `fail` on a
    /// mismatch and binding its variables otherwise.
    fn pat(&mut self, p: &Pat, vals: &[Value], ty: &Ty, fail: Block) -> R<()> {
        let check = |g: &mut Self, c: Value| {
            let cont = g.c.b.create_block();
            g.c.b.ins().brif(c, cont, &[], fail, &[]);
            g.c.b.switch_to_block(cont);
        };
        match p {
            Pat::Wild => {}
            Pat::Bind(id) => self.def_local(*id, ty, vals),
            Pat::Int(v) => {
                let c = self.c.b.ins().icmp_imm(IntCC::Equal, vals[0], *v as i64);
                check(self, c);
            }
            Pat::Bool(b) => {
                let c = self
                    .c
                    .b
                    .ins()
                    .icmp_imm(IntCC::Equal, vals[0], i64::from(*b));
                check(self, c);
            }
            Pat::Str(s) => {
                let [p, n] = self.c.str_const(s)?;
                let c = self.c.helper("str_eq", &[vals[0], vals[1], p, n])[0];
                check(self, c);
            }
            Pat::Range(lo, hi) => {
                let signed = matches!(ty, Ty::Int(i) if i.signed);
                let (ge, le) = if signed {
                    (
                        IntCC::SignedGreaterThanOrEqual,
                        IntCC::SignedLessThanOrEqual,
                    )
                } else {
                    (
                        IntCC::UnsignedGreaterThanOrEqual,
                        IntCC::UnsignedLessThanOrEqual,
                    )
                };
                let a = self.c.b.ins().icmp_imm(ge, vals[0], *lo as i64);
                let b = self.c.b.ins().icmp_imm(le, vals[0], *hi as i64);
                let c = self.c.b.ins().band(a, b);
                check(self, c);
            }
            Pat::Case(ci, subs) => {
                let Ty::Enum(e) = ty else {
                    return Err("case pattern".into());
                };
                let c = self
                    .c
                    .b
                    .ins()
                    .icmp_imm(IntCC::Equal, vals[0], i64::from(*ci));
                check(self, c);
                let fields = self.c.cg.prog.enums[*e as usize].cases[*ci as usize]
                    .fields
                    .clone();
                let parts = self.c.unpack(&vals[1..], &fields);
                for ((sub, v), (_, ft)) in subs.iter().zip(parts).zip(&fields) {
                    self.pat(sub, &v, ft, fail)?;
                }
            }
            Pat::Struct(fps) => {
                let Ty::Struct(s) = ty else {
                    return Err("struct pattern".into());
                };
                let fields = self.c.cg.prog.structs[*s as usize].fields.clone();
                for (i, sub) in fps {
                    let off: usize = fields[..*i].iter().map(|f| self.layout(&f.1).len()).sum();
                    let n = self.layout(&fields[*i].1).len();
                    self.pat(sub, &vals[off..off + n], &fields[*i].1, fail)?;
                }
            }
            Pat::Ok(sub) => {
                let Ty::Union(ok, _) = ty else {
                    return Err("ok pattern".into());
                };
                let n = self.layout(ok).len();
                let c = self.c.b.ins().icmp_imm(IntCC::Equal, vals[0], 0);
                check(self, c);
                self.pat(sub, &vals[1..1 + n], ok, fail)?;
            }
            Pat::ErrCase(g, subs) => {
                let start = match ty {
                    Ty::Union(ok, _) => 1 + self.layout(ok).len(),
                    _ => 1,
                };
                let c = self
                    .c
                    .b
                    .ins()
                    .icmp_imm(IntCC::Equal, vals[0], i64::from(*g));
                check(self, c);
                let fields = self.c.cg.prog.error_cases[*g as usize - 1].fields.clone();
                let parts = self.c.unpack(&vals[start..], &fields);
                for ((sub, v), (_, ft)) in subs.iter().zip(parts).zip(&fields) {
                    self.pat(sub, &v, ft, fail)?;
                }
            }
            Pat::ErrAny(sub) => {
                let (err, et) = match ty {
                    Ty::Union(ok, sets) => {
                        let n = self.layout(ok).len();
                        let c = self.c.b.ins().icmp_imm(IntCC::NotEqual, vals[0], 0);
                        check(self, c);
                        let mut err = vec![vals[0]];
                        err.extend_from_slice(&vals[1 + n..]);
                        (err, Ty::Err(sets.clone()))
                    }
                    other => (vals.to_vec(), other.clone()),
                };
                self.pat(sub, &err, &et, fail)?;
            }
            Pat::Or(alts) => {
                let ok = self.c.b.create_block();
                for (i, alt) in alts.iter().enumerate() {
                    if i + 1 == alts.len() {
                        self.pat(alt, vals, ty, fail)?;
                    } else {
                        let next = self.c.b.create_block();
                        self.pat(alt, vals, ty, next)?;
                        self.c.b.ins().jump(ok, &[]);
                        self.c.b.switch_to_block(next);
                    }
                }
                self.c.b.ins().jump(ok, &[]);
                self.c.b.switch_to_block(ok);
            }
        }
        Ok(())
    }
}
