//! Lowering function bodies: statements, expressions and patterns.

use std::collections::HashMap;

use mobius_syntax::{SyntaxKind as K, SyntaxNode};

use super::*;

/// An argument as written: its name when passed by name, and its node.
type ArgSrc = (Option<String>, SyntaxNode);

/// A parameter or payload field an argument may fill: name, type, and a
/// default value with the module it is written in.
type Slot = (String, Ty, Option<(usize, SyntaxNode)>);

/// Known error sets can widen into an inferred set. A named destination
/// requires evidence that it contains every source set.
fn error_sets_fit(from: &Sets, to: &Sets) -> bool {
    match (from, to) {
        (_, None) => true,
        (Some(from), Some(to)) => from.iter().all(|set| to.contains(set)),
        (None, Some(_)) => false,
    }
}

impl Ty {
    /// Whether a value of this type is a `want` as it is: `never` is every type.
    pub fn fits(&self, want: &Ty) -> bool {
        match (self, want) {
            (Ty::Never, _) => true,
            (Ty::Err(from), Ty::Err(to)) => error_sets_fit(from, to),
            (Ty::Union(a, from), Ty::Union(b, to)) => a == b && error_sets_fit(from, to),
            (from, to) => from == to,
        }
    }
}

/// A success expression gets its payload context while error expressions
/// retain the surrounding union context for resolving their error set.
fn success_hint(want: Option<&Ty>) -> Option<&Ty> {
    match want {
        Some(Ty::Union(ok, _)) => Some(ok),
        want => want,
    }
}

fn join_error_sets(a: &Sets, b: &Sets) -> Sets {
    let mut sets = a.clone()?;
    sets.extend(b.as_ref()?);
    sets.sort_unstable();
    sets.dedup();
    Some(sets)
}

/// A sibling guides elaboration without requiring its error sets.
#[derive(Clone, Copy)]
struct ValueContext<'a> {
    ty: Option<&'a Ty>,
    sibling: bool,
    /// The open loop that the value leaves: a `break` inside the value may give
    /// it a type.
    exit: Option<usize>,
}

impl<'a> ValueContext<'a> {
    fn required(ty: Option<&'a Ty>) -> Self {
        Self {
            ty,
            sibling: false,
            exit: None,
        }
    }

    fn or_sibling(self, ty: Option<&'a Ty>) -> Self {
        if self.ty.is_some() {
            self
        } else {
            Self {
                ty: ty.filter(|ty| !ty.is_never()),
                sibling: true,
                ..self
            }
        }
    }
}

impl LoopResult {
    /// The type of the loop after a `break` with a `value`. It is read and set in
    /// one step, once the value is lowered.
    fn join(&mut self, value: &Ty) -> Ty {
        let ty = match (&self.context, &self.result) {
            (Some(wanted), _) if !self.sibling => wanted.clone(),
            (_, Some(Ty::Union(ok, _))) | (Some(Ty::Union(ok, _)), None) => {
                Lower::union_result(ok, self.result.iter().chain([value]))
            }
            (_, Some(Ty::Err(a))) => match value {
                Ty::Err(b) => Ty::Err(join_error_sets(a, b)),
                // `Break` wraps the errors before it.
                Ty::Union(ok, b) => Ty::Union(ok.clone(), join_error_sets(a, b)),
                _ => Ty::Err(a.clone()),
            },
            (_, Some(previous)) => previous.clone(),
            (_, None) => value.clone(),
        };
        self.result = Some(ty.clone());
        ty
    }
}

impl Lower {
    pub(super) fn ensure_body(&mut self, f: FnId) {
        if self.bodies[f as usize].is_some() || self.lowering.contains(&f) {
            return;
        }
        self.lowering.insert(f);
        let sig = self.sigs[f as usize].clone();
        let saved = self.module;
        self.module = sig.module;
        let r = self.with_self(sig.self_ty.clone(), |l| l.function(f, &sig));
        self.module = saved;
        self.lowering.remove(&f);
        if let Ok(func) = r {
            self.bodies[f as usize] = Some(func);
        }
    }

    fn fn_ret(&mut self, f: FnId, at: &SyntaxNode) -> R<Ty> {
        if let Some(t) = &self.sigs[f as usize].ret {
            return Ok(t.clone());
        }
        if self.lowering.contains(&f) {
            self.unsupported(
                at,
                "a recursive call of a function without a written return type",
            );
            return Err(());
        }
        self.ensure_body(f);
        match &self.bodies[f as usize] {
            Some(b) => Ok(b.ret.clone()),
            None => Err(()),
        }
    }

    fn function(&mut self, f: FnId, sig: &Sig) -> R<Func> {
        let mut fx = Fx {
            locals: Vec::new(),
            scopes: vec![Vec::new()],
            ret: sig.ret.clone().unwrap_or(Ty::Void),
            loops: Vec::new(),
            loop_ids: 0,
        };
        let params: Vec<LocalId> = sig
            .params
            .iter()
            .map(|p| fx.local(&p.name, p.ty.clone()))
            .collect();
        let want = sig.ret.clone();
        let body = if let Some(b) = child(&sig.node, K::BLOCK) {
            self.block(&mut fx, &b, want.as_ref())?
        } else if let Some(fb) = child(&sig.node, K::FN_BODY) {
            if want.is_none() && fb.descendants().any(|d| d.kind() == K::RETURN_EXPR) {
                self.unsupported(&fb, "`return` in a function without a written return type");
                return Err(());
            }
            let e = exprs(&fb).into_iter().next().ok_or(())?;
            self.expr(&mut fx, &e, want.as_ref())?
        } else {
            self.unsupported(&sig.node, "a function without a body");
            return Err(());
        };
        let ret = want.unwrap_or_else(|| body.ty.clone());
        let body = self.coerce(body, &ret)?;
        Ok(Func {
            name: self.fns[f as usize].clone(),
            module: sig.module,
            params,
            locals: fx.locals,
            ret,
            body,
        })
    }

    /// Make `e` a value of type `want` where Mobius converts implicitly.
    fn coerce(&mut self, mut e: Expr, want: &Ty) -> R<Expr> {
        if e.ty.fits(want) {
            if !e.ty.is_never() {
                e.ty = want.clone();
            }
            return Ok(e);
        }
        let sp = e.span.clone();
        match (want, &e.ty) {
            (Ty::Void, _) => Ok(mk(ExprKind::Block(vec![Stmt::Expr(e)], None), Ty::Void, sp)),
            (Ty::Union(_, to), Ty::Err(from)) if error_sets_fit(from, to) => {
                Ok(mk(ExprKind::WrapErr(Box::new(e)), want.clone(), sp))
            }
            (Ty::Union(ok, _), from) if from == ok.as_ref() => {
                Ok(mk(ExprKind::WrapOk(Box::new(e)), want.clone(), sp))
            }
            _ => {
                let (inner, found) = (self.payload(want), self.payload(&e.ty));
                if matches!(inner, Ty::Cap(_)) && inner != found {
                    self.wrong_capability(sp, &self.ty_name(&inner), &self.ty_name(&found));
                    return Err(());
                }
                let what = format!(
                    "implicit conversion from {} to {}",
                    self.ty_name(&e.ty),
                    self.ty_name(want)
                );
                self.unsupported_span(sp, &what);
                Err(())
            }
        }
    }

    /// What `t` holds inside an error union or `Option`, else `t`.
    fn payload(&self, t: &Ty) -> Ty {
        match t {
            Ty::Union(ok, _) => self.payload(ok),
            t => self
                .option_payload(t)
                .map_or_else(|| t.clone(), |inner| self.payload(&inner)),
        }
    }

    // ---- statements --------------------------------------------------------

    fn block(&mut self, fx: &mut Fx, b: &SyntaxNode, want: Option<&Ty>) -> R<Expr> {
        self.block_context(fx, b, ValueContext::required(want))
    }

    fn block_context(&mut self, fx: &mut Fx, b: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        fx.scopes.push(Vec::new());
        let r = self.block_inner(fx, b, context);
        fx.scopes.pop();
        r
    }

    fn block_inner(&mut self, fx: &mut Fx, b: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let kids: Vec<SyntaxNode> = b.children().collect();
        let mut stmts = Vec::new();
        let mut value = None;
        for (i, s) in kids.iter().enumerate() {
            let last = i + 1 == kids.len();
            match s.kind() {
                K::LET_STMT | K::VAR_STMT => stmts.push(self.let_stmt(fx, s)?),
                K::EXPR_STMT => {
                    let e = exprs(s).into_iter().next().ok_or(())?;
                    if last {
                        value = Some(self.expr_context(fx, &e, context)?);
                    } else {
                        let x = self.expr(fx, &e, None)?;
                        stmts.push(Stmt::Expr(x));
                    }
                }
                K::ASSIGN_STMT => stmts.push(self.assign(fx, s)?),
                K::DEFER_STMT => stmts.push(self.defer(fx, s)?),
                _ => {
                    self.unsupported(s, "an item inside a function");
                    return Err(());
                }
            }
        }
        let ty = value.as_ref().map(|v| v.ty.clone()).unwrap_or(Ty::Void);
        Ok(mk(ExprKind::Block(stmts, value.map(Box::new)), ty, span(b)))
    }

    fn let_stmt(&mut self, fx: &mut Fx, s: &SyntaxNode) -> R<Stmt> {
        let ann = match s.children().find(|c| c.kind().is_type()) {
            Some(t) => Some(self.ty(&t)?),
            None => None,
        };
        let init = exprs(s).into_iter().last().ok_or(())?;
        let e = self.expr(fx, &init, ann.as_ref())?;
        let ty = match &ann {
            Some(t) => t.clone(),
            None => e.ty.clone(),
        };
        let e = self.coerce(e, &ty)?;
        let pat_node = s.children().find(|c| is_pat(c.kind())).ok_or(())?;
        let pat = self.pattern(fx, &pat_node, &ty, &mut HashMap::new())?;
        Ok(Stmt::Let(pat, e))
    }

    /// A place: a local and a path of field indices into it, with its type.
    fn place(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<(LocalId, Vec<usize>, Ty)> {
        match n.kind() {
            K::PATH_EXPR => {
                let name = n.text().to_string();
                let Some(id) = fx.lookup(name.trim()) else {
                    self.unsupported(n, "assignment to this place");
                    return Err(());
                };
                Ok((id, Vec::new(), fx.locals[id as usize].clone()))
            }
            K::PAREN_EXPR => {
                let inner = exprs(n).into_iter().next().ok_or(())?;
                self.place(fx, &inner)
            }
            K::FIELD_EXPR => {
                let base = exprs(n).into_iter().next().ok_or(())?;
                let (id, mut path, ty) = self.place(fx, &base)?;
                let name = idents(n)
                    .last()
                    .map(|t| t.text().to_string())
                    .unwrap_or_default();
                let Ty::Struct(s) = ty else {
                    self.unsupported(n, "assignment to this place");
                    return Err(());
                };
                let fields = &self.structs[s as usize].fields;
                let Some(i) = fields.iter().position(|f| f.0 == name) else {
                    self.unsupported(n, "assignment to this place");
                    return Err(());
                };
                let fty = fields[i].1.clone();
                path.push(i);
                Ok((id, path, fty))
            }
            _ => {
                self.unsupported(n, "assignment to this place");
                Err(())
            }
        }
    }

    fn read_place(&self, fx: &Fx, id: LocalId, path: &[usize], sp: Span) -> Expr {
        let mut e = mk(
            ExprKind::Local(id),
            fx.locals[id as usize].clone(),
            sp.clone(),
        );
        for &i in path {
            let Ty::Struct(s) = &e.ty else { break };
            let fty = self.structs[*s as usize].fields[i].1.clone();
            e = mk(ExprKind::Field(Box::new(e), i), fty, sp.clone());
        }
        e
    }

    fn assign(&mut self, fx: &mut Fx, s: &SyntaxNode) -> R<Stmt> {
        let parts = exprs(s);
        let [lhs, rhs] = parts.as_slice() else {
            return Err(());
        };
        let (id, path, ty) = self.place(fx, lhs)?;
        let op = s
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| {
                matches!(
                    t.kind(),
                    K::EQ | K::PLUS_EQ | K::MINUS_EQ | K::STAR_EQ | K::SLASH_EQ | K::PERCENT_EQ
                )
            })
            .map(|t| t.kind())
            .ok_or(())?;
        let value = self.typed_expr(fx, rhs, &ty)?;
        let value = match op {
            K::EQ => value,
            _ => {
                if !matches!(ty, Ty::Int(_)) {
                    self.unsupported(s, "compound assignment on this type");
                    return Err(());
                }
                let bop = match op {
                    K::PLUS_EQ => BinOp::Add,
                    K::MINUS_EQ => BinOp::Sub,
                    K::STAR_EQ => BinOp::Mul,
                    K::SLASH_EQ => BinOp::Div,
                    _ => BinOp::Rem,
                };
                let read = self.read_place(fx, id, &path, span(lhs));
                mk(
                    ExprKind::Binary(bop, Box::new(read), Box::new(value)),
                    ty.clone(),
                    span(s),
                )
            }
        };
        Ok(Stmt::Assign(id, path, value))
    }

    fn defer(&mut self, fx: &mut Fx, s: &SyntaxNode) -> R<Stmt> {
        let is_err = token(s, K::ERRDEFER_KW).is_some();
        if is_err && !fx.loops.is_empty() {
            self.unsupported(s, "`errdefer` inside a loop");
            return Err(());
        }
        let bind_name = idents(s).first().map(|t| t.text().to_string());
        fx.scopes.push(Vec::new());
        let err_ty = match &fx.ret {
            Ty::Union(_, sets) => Ty::Err(sets.clone()),
            _ => Ty::Err(None),
        };
        let bind = bind_name.map(|n| fx.local(&n, err_ty));
        let loops = std::mem::take(&mut fx.loops);
        let body = (|| {
            let b = s.children().last().ok_or(())?;
            match b.kind() {
                K::BLOCK => self.block(fx, &b, Some(&Ty::Void)),
                K::EXPR_STMT => {
                    let e = exprs(&b).into_iter().next().ok_or(())?;
                    self.expr(fx, &e, Some(&Ty::Void))
                }
                K::ASSIGN_STMT => {
                    let st = self.assign(fx, &b)?;
                    Ok(mk(ExprKind::Block(vec![st], None), Ty::Void, span(&b)))
                }
                _ => Err(()),
            }
        })();
        fx.loops = loops;
        fx.scopes.pop();
        let body = self.coerce(body?, &Ty::Void)?;
        Ok(if is_err {
            Stmt::Errdefer(bind, body, span(s))
        } else {
            Stmt::Defer(body)
        })
    }

    // ---- expressions -------------------------------------------------------

    fn typed_expr(&mut self, fx: &mut Fx, n: &SyntaxNode, want: &Ty) -> R<Expr> {
        let value = self.expr(fx, n, Some(want))?;
        self.coerce(value, want)
    }

    fn expr(&mut self, fx: &mut Fx, n: &SyntaxNode, want: Option<&Ty>) -> R<Expr> {
        self.expr_context(fx, n, ValueContext::required(want))
    }

    fn expr_context(&mut self, fx: &mut Fx, n: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let sp = span(n);
        let exit = context.exit.and_then(|i| fx.loops[i].result.clone());
        let context = match &exit {
            Some(ty) => context.or_sibling(Some(ty)),
            None => context,
        };
        let want = context.ty;
        match n.kind() {
            K::LITERAL => self.literal(n, success_hint(want)),
            K::TEMPLATE => self.template(fx, n),
            K::PATH_EXPR => self.path(fx, n, context),
            K::PAREN_EXPR => {
                let inner = exprs(n).into_iter().next().ok_or(())?;
                self.expr_context(fx, &inner, context)
            }
            K::BLOCK => self.block_context(fx, n, context),
            K::IF_EXPR => self.if_expr(fx, n, context),
            K::MATCH_EXPR => self.match_expr(fx, n, context),
            K::WHILE_EXPR => self.while_expr(fx, n),
            K::LOOP_EXPR => {
                let b = child(n, K::BLOCK).ok_or(())?;
                let id = fx.open_loop(n, want, context.sibling);
                let body = self.block(fx, &b, Some(&Ty::Void));
                let result = fx.loops.pop().expect("loop").result;
                let body = self.coerce(body?, &Ty::Void)?;
                let ty = result.unwrap_or(Ty::Never);
                Ok(mk(ExprKind::Loop(id, Box::new(body)), ty, sp))
            }
            K::FOR_EXPR => self.for_expr(fx, n),
            K::RETURN_EXPR => {
                let ret = fx.ret.clone();
                let v = match exprs(n).into_iter().next() {
                    Some(e) => Some(Box::new(self.typed_expr(fx, &e, &ret)?)),
                    None if ret == Ty::Void => None,
                    None => {
                        let u = unit(sp.clone());
                        Some(Box::new(self.coerce(u, &ret)?))
                    }
                };
                Ok(mk(ExprKind::Return(v), Ty::Never, sp))
            }
            K::BREAK_EXPR | K::CONTINUE_EXPR => {
                let Some(target) = fx.target(n) else {
                    self.unsupported(n, "a `break` or `continue` outside a loop");
                    return Err(());
                };
                if n.kind() == K::BREAK_EXPR {
                    return self.break_expr(fx, n, target);
                }
                let id = fx.loops[target].id;
                Ok(mk(ExprKind::Continue(id), Ty::Never, sp))
            }
            K::BIN_EXPR => self.binary(fx, n, want),
            K::PREFIX_EXPR => self.prefix(fx, n, context),
            K::CAST_EXPR => {
                let inner = exprs(n).into_iter().next().ok_or(())?;
                let t = n.children().find(|c| c.kind().is_type()).ok_or(())?;
                let target = self.ty(&t)?;
                if let Ty::Distinct(_, _, i) = target {
                    let backing = Ty::Int(i);
                    let e = if let Some((negative, token)) = mobius_syntax::integer_literal(&inner)
                    {
                        let value = parse_int(token.text()).ok_or(())?;
                        let value = if negative { -value } else { value };
                        if !(i.min()..=i.max()).contains(&value) {
                            self.unsupported(&inner, "an out-of-range distinct type literal");
                            return Err(());
                        }
                        mk(ExprKind::Int(value), backing.clone(), span(&inner))
                    } else {
                        // The checker requires this expression to have the exact
                        // backing type. Preserve it when lowering control flow
                        // whose individual branches still need integer context.
                        self.expr(fx, &inner, Some(&backing))?
                    };
                    if e.ty != backing && !e.ty.is_never() {
                        self.unsupported(
                            n,
                            "constructing a distinct type from a different representation",
                        );
                        return Err(());
                    }
                    return Ok(mk(ExprKind::Cast(Box::new(e)), target, sp));
                }
                if untyped_int(&inner) && matches!(target, Ty::Int(_)) {
                    let e = self.expr(fx, &inner, Some(&target))?;
                    return Ok(mk(ExprKind::Cast(Box::new(e)), target, sp));
                }
                let e = self.expr(fx, &inner, None)?;
                let extraction = matches!((&e.ty, &target),
                    (Ty::Distinct(_, _, from), Ty::Int(to)) if from == to);
                if !extraction && !matches!((&e.ty, &target), (Ty::Int(_), Ty::Int(_))) {
                    self.unsupported(n, "this `as` conversion");
                    return Err(());
                }
                Ok(mk(ExprKind::Cast(Box::new(e)), target, sp))
            }
            K::FIELD_EXPR => self.field(fx, n),
            K::CALL_EXPR => self.call(fx, n, want, None),
            K::UNWRAP_EXPR => {
                let inner = exprs(n).into_iter().next().ok_or(())?;
                let e = self.expr(fx, &inner, None)?;
                let Ty::Union(t, _) = e.ty.clone() else {
                    self.unsupported(n, "`!` on a value that is not an error union");
                    return Err(());
                };
                Ok(mk(ExprKind::Unwrap(Box::new(e)), *t, sp))
            }
            K::CATCH_EXPR => self.catch(fx, n),
            K::ERROR_EXPR => self.error_value(fx, n, context),
            K::OK_EXPR => {
                let Some(w @ Ty::Union(t, _)) = want else {
                    self.unsupported(n, "`ok(...)` without a known error union type");
                    return Err(());
                };
                let arg = n
                    .descendants()
                    .find(|d| d.kind() == K::ARG)
                    .and_then(|a| exprs(&a).into_iter().next())
                    .or_else(|| exprs(n).into_iter().next())
                    .ok_or(())?;
                let v = self.expr(fx, &arg, Some(t))?;
                let v = self.coerce(v, t)?;
                let ty = if context.sibling {
                    Ty::Union(t.clone(), Some(Vec::new()))
                } else {
                    w.clone()
                };
                Ok(mk(ExprKind::WrapOk(Box::new(v)), ty, sp))
            }
            K::STRUCT_LIT => self.struct_lit(fx, n),
            other => {
                let what = match other {
                    K::LIST_EXPR => "a list literal",
                    K::TUPLE_EXPR => "a tuple",
                    K::LAMBDA => "a lambda",
                    K::INDEX_EXPR => "indexing or slicing",
                    K::RANGE_EXPR => "a range outside `for`",
                    K::COMPTIME_EXPR => "`comptime`",
                    K::BUILTIN_EXPR => "a builtin call",
                    _ => "this expression",
                };
                self.unsupported(n, what);
                Err(())
            }
        }
    }

    /// A `break` of the open loop `target`.
    fn break_expr(&mut self, fx: &mut Fx, n: &SyntaxNode, target: usize) -> R<Expr> {
        let sp = span(n);
        let active = &fx.loops[target];
        let supplied = active.context.clone();
        let previous = active.result.clone();
        let expected = supplied.as_ref().filter(|_| !active.sibling);
        // Only a hint: a `break` inside the value may change the result.
        let hint = previous.as_ref().or(supplied.as_ref());
        let context = ValueContext {
            exit: Some(target),
            ..ValueContext::required(expected).or_sibling(hint)
        };
        let value = match exprs(n).into_iter().next() {
            Some(e) => self.expr_context(fx, &e, context)?,
            None => unit(sp.clone()),
        };
        if value.ty.is_never() {
            return Ok(value);
        }
        let active = &mut fx.loops[target];
        let (id, ty) = (active.id, active.join(&value.ty));
        let value = self.coerce(value, &ty)?;
        Ok(mk(
            ExprKind::Break(id, Some(Box::new(value))),
            Ty::Never,
            sp,
        ))
    }

    fn literal(&mut self, n: &SyntaxNode, want: Option<&Ty>) -> R<Expr> {
        let sp = span(n);
        let tok = n.first_token().ok_or(())?;
        match tok.kind() {
            K::INT => {
                let v = parse_int(tok.text()).ok_or(())?;
                let ty = match want {
                    Some(Ty::Int(i)) => Ty::Int(*i),
                    _ => Ty::Int(IntTy::I64),
                };
                if let Ty::Int(i) = ty {
                    if v > i.max() {
                        self.unsupported(n, "this integer literal");
                        return Err(());
                    }
                }
                Ok(mk(ExprKind::Int(v), ty, sp))
            }
            K::TRUE_KW => Ok(mk(ExprKind::Bool(true), Ty::Bool, sp)),
            K::FALSE_KW => Ok(mk(ExprKind::Bool(false), Ty::Bool, sp)),
            K::STRING => {
                let t = tok.text();
                let inner = t.get(1..t.len().saturating_sub(1)).unwrap_or("");
                Ok(mk(ExprKind::Str(unescape(inner)), Ty::Str, sp))
            }
            K::FLOAT => {
                self.unsupported(n, "a floating-point value");
                Err(())
            }
            K::CHAR => {
                self.unsupported(n, "a `char` value");
                Err(())
            }
            _ => {
                self.unsupported(n, "this literal");
                Err(())
            }
        }
    }

    fn template(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<Expr> {
        let mut pieces = Vec::new();
        for e in n.children_with_tokens() {
            match e {
                rowan::NodeOrToken::Token(t) => {
                    let s = t.text();
                    let s = match t.kind() {
                        K::TEMPLATE_START => s.strip_prefix('"').and_then(|s| s.strip_suffix("${")),
                        K::TEMPLATE_MID => s.strip_prefix('}').and_then(|s| s.strip_suffix("${")),
                        K::TEMPLATE_END => s.strip_prefix('}').and_then(|s| s.strip_suffix('"')),
                        _ => None,
                    };
                    match s {
                        Some(s) if !s.is_empty() => pieces.push(Piece::Lit(unescape(s))),
                        Some(_) => {}
                        None if matches!(
                            t.kind(),
                            K::TEMPLATE_START | K::TEMPLATE_MID | K::TEMPLATE_END
                        ) =>
                        {
                            self.unsupported(n, "this string template");
                            return Err(());
                        }
                        None => {}
                    }
                }
                rowan::NodeOrToken::Node(i) if i.kind() == K::INTERPOLATION => {
                    let debug = token(&i, K::QUESTION).is_some();
                    let inner = exprs(&i).into_iter().next().ok_or(())?;
                    let v = self.expr(fx, &inner, None)?;
                    if !self.formattable(&v.ty, debug) {
                        let what = if debug {
                            "`${x:?}` of this type"
                        } else {
                            "`${x}` of this type"
                        };
                        self.unsupported(&inner, what);
                        return Err(());
                    }
                    pieces.push(if debug {
                        Piece::Debug(v)
                    } else {
                        Piece::Display(v)
                    });
                }
                _ => {}
            }
        }
        Ok(mk(ExprKind::Template(pieces), Ty::Str, span(n)))
    }

    /// `assertEq(a, b)`: each side evaluated once, then a panic showing
    /// both when they differ (spec §17).
    fn assert_eq(
        &mut self,
        fx: &mut Fx,
        a: &SyntaxNode,
        b: &SyntaxNode,
        n: &SyntaxNode,
    ) -> R<Expr> {
        let sp = span(n);
        let (le, re) = self.operands(fx, a, b, None)?;
        if !matches!(le.ty, Ty::Int(_) | Ty::Bool | Ty::Str) || le.ty != re.ty {
            self.unsupported(n, "`assertEq` of values of this type");
            return Err(());
        }
        let ty = le.ty.clone();
        let (tl, tr) = (fx.temp(ty.clone()), fx.temp(ty.clone()));
        let local = |id| mk(ExprKind::Local(id), ty.clone(), sp.clone());
        let ne = mk(
            ExprKind::Binary(BinOp::Ne, Box::new(local(tl)), Box::new(local(tr))),
            Ty::Bool,
            sp.clone(),
        );
        let msg = mk(
            ExprKind::Template(vec![
                Piece::Lit("assertEq failed\n  left: ".into()),
                Piece::Debug(local(tl)),
                Piece::Lit("\n right: ".into()),
                Piece::Debug(local(tr)),
            ]),
            Ty::Str,
            sp.clone(),
        );
        let p = mk(ExprKind::Panic(Box::new(msg)), Ty::Never, sp.clone());
        let check = mk(
            ExprKind::If(Box::new(ne), Box::new(p), None),
            Ty::Void,
            sp.clone(),
        );
        Ok(mk(
            ExprKind::Block(
                vec![
                    Stmt::Let(Pat::Bind(tl), le),
                    Stmt::Let(Pat::Bind(tr), re),
                    Stmt::Expr(check),
                ],
                None,
            ),
            Ty::Void,
            sp,
        ))
    }

    fn formattable(&self, t: &Ty, debug: bool) -> bool {
        match t {
            Ty::Int(_) | Ty::Bool | Ty::Str => true,
            Ty::Void | Ty::Err(_) if debug => true,
            Ty::Struct(s) if debug => self.structs[*s as usize]
                .fields
                .iter()
                .all(|f| self.formattable(&f.1, true)),
            Ty::Enum(e) if debug => self.enums[*e as usize]
                .cases
                .iter()
                .all(|c| c.fields.iter().all(|f| self.formattable(&f.1, true))),
            _ => false,
        }
    }

    fn lookup_type(&self, name: &str) -> Option<TypeRef> {
        if let Some(t) = self.type_names.get(&(self.module, name.to_string())) {
            return Some(t.clone());
        }
        match name {
            "FsError" => Some(TypeRef::ErrSet(0)),
            "Self" => self.self_ty_hint.clone().map(TypeRef::Ty),
            _ => None,
        }
    }

    fn path(&mut self, fx: &mut Fx, n: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let sp = span(n);
        let name = n.text().to_string();
        let name = name.trim();
        if let Some(id) = fx.lookup(name) {
            return Ok(mk(ExprKind::Local(id), fx.locals[id as usize].clone(), sp));
        }
        if let Some(Ty::Enum(e)) = success_hint(context.ty) {
            if let Some(i) = self.enums[*e as usize]
                .cases
                .iter()
                .position(|c| c.name == name && c.fields.is_empty())
            {
                return Ok(mk(
                    ExprKind::EnumLit(i as u32, Vec::new()),
                    Ty::Enum(*e),
                    sp,
                ));
            }
        }
        let konst = self.mods[self.module]
            .root
            .children()
            .find(|i| i.kind() == K::CONST_DECL && name_of(i) == name);
        if let Some(c) = konst {
            let ann = match c.children().find(|k| k.kind().is_type()) {
                Some(t) => Some(self.ty(&t)?),
                None => None,
            };
            let e = exprs(&c).into_iter().last().ok_or(())?;
            let saved = std::mem::replace(&mut fx.scopes, vec![Vec::new()]);
            let v = match ann.as_ref() {
                Some(ty) => self.typed_expr(fx, &e, ty),
                None => self.expr_context(fx, &e, context),
            };
            fx.scopes = saved;
            let mut v = v?;
            v.span = sp;
            return Ok(v);
        }
        if self.fn_names.contains_key(&(self.module, name.to_string())) {
            self.unsupported(n, "a function used as a value");
        } else {
            self.unsupported(n, &format!("the name `{name}` here"));
        }
        Err(())
    }

    /// Lower two operands that must share a type: an untyped literal takes
    /// the other side's type.
    fn operands(
        &mut self,
        fx: &mut Fx,
        l: &SyntaxNode,
        r: &SyntaxNode,
        hint: Option<&Ty>,
    ) -> R<(Expr, Expr)> {
        if untyped_int(l) && !untyped_int(r) {
            let re = self.expr(fx, r, hint)?;
            let lt = re.ty.clone();
            let le = self.expr(fx, l, Some(&lt))?;
            Ok((le, re))
        } else {
            let le = self.expr(fx, l, hint)?;
            let lt = le.ty.clone();
            let re = self.expr(fx, r, Some(&lt))?;
            Ok((le, re))
        }
    }

    fn binary(&mut self, fx: &mut Fx, n: &SyntaxNode, want: Option<&Ty>) -> R<Expr> {
        let sp = span(n);
        let parts = exprs(n);
        let [l, r] = parts.as_slice() else {
            return Err(());
        };
        let op = n
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| {
                !matches!(
                    t.kind(),
                    K::WHITESPACE | K::NEWLINE | K::COMMENT | K::DOC_COMMENT
                )
            })
            .map(|t| t.kind())
            .ok_or(())?;
        if op == K::PIPE_GT {
            if r.kind() != K::CALL_EXPR {
                self.unsupported(n, "this pipe");
                return Err(());
            }
            return self.call(fx, r, want, Some(l));
        }
        let bop = match op {
            K::PLUS => BinOp::Add,
            K::MINUS => BinOp::Sub,
            K::STAR => BinOp::Mul,
            K::SLASH => BinOp::Div,
            K::PERCENT => BinOp::Rem,
            K::PLUS_PERCENT => BinOp::WrapAdd,
            K::MINUS_PERCENT => BinOp::WrapSub,
            K::STAR_PERCENT => BinOp::WrapMul,
            K::AMP => BinOp::BitAnd,
            K::PIPE => BinOp::BitOr,
            K::CARET => BinOp::BitXor,
            K::SHL => BinOp::Shl,
            K::SHR => BinOp::Shr,
            K::EQ2 => BinOp::Eq,
            K::NEQ => BinOp::Ne,
            K::LT => BinOp::Lt,
            K::LTEQ => BinOp::Le,
            K::GT => BinOp::Gt,
            K::GTEQ => BinOp::Ge,
            K::AMP2 => BinOp::And,
            K::PIPE2 => BinOp::Or,
            _ => {
                self.unsupported(n, "this operator");
                return Err(());
            }
        };
        match bop {
            BinOp::And | BinOp::Or => {
                let le = self.typed_expr(fx, l, &Ty::Bool)?;
                let re = self.typed_expr(fx, r, &Ty::Bool)?;
                Ok(mk(
                    ExprKind::Binary(bop, Box::new(le), Box::new(re)),
                    Ty::Bool,
                    sp,
                ))
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let (le, re) = self.operands(fx, l, r, None)?;
                let ok = match &le.ty {
                    Ty::Int(_) => true,
                    Ty::Bool | Ty::Str => matches!(bop, BinOp::Eq | BinOp::Ne),
                    _ => false,
                };
                if !ok || (le.ty != re.ty && !re.ty.is_never() && !le.ty.is_never()) {
                    self.unsupported(n, "comparison of values of this type");
                    return Err(());
                }
                Ok(mk(
                    ExprKind::Binary(bop, Box::new(le), Box::new(re)),
                    Ty::Bool,
                    sp,
                ))
            }
            _ => {
                let hint = match success_hint(want) {
                    Some(t @ Ty::Int(_)) => Some(t),
                    _ => None,
                };
                let (le, re) = self.operands(fx, l, r, hint)?;
                let Ty::Int(_) = le.ty else {
                    self.unsupported(n, "arithmetic on this type");
                    return Err(());
                };
                if le.ty != re.ty && !re.ty.is_never() {
                    self.unsupported(n, "arithmetic on operands of different integer types");
                    return Err(());
                }
                let ty = le.ty.clone();
                Ok(mk(
                    ExprKind::Binary(bop, Box::new(le), Box::new(re)),
                    ty,
                    sp,
                ))
            }
        }
    }

    fn prefix(&mut self, fx: &mut Fx, n: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let want = context.ty;
        let sp = span(n);
        let inner = exprs(n).into_iter().next().ok_or(())?;
        let op = n
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !matches!(t.kind(), K::WHITESPACE | K::NEWLINE | K::COMMENT))
            .map(|t| t.kind())
            .ok_or(())?;
        match op {
            K::MINUS => {
                if inner.kind() == K::LITERAL && token(&inner, K::INT).is_some() {
                    let v = parse_int(&inner.text().to_string()).ok_or(())?;
                    let ty = match success_hint(want) {
                        Some(Ty::Int(i)) => *i,
                        _ => IntTy::I64,
                    };
                    if !(ty.min()..=ty.max()).contains(&-v) {
                        self.unsupported(n, "this integer literal");
                        return Err(());
                    }
                    return Ok(mk(ExprKind::Int(-v), Ty::Int(ty), sp));
                }
                let e = self.expr(fx, &inner, want)?;
                if e.ty.is_never() {
                    return Ok(e);
                }
                if !matches!(e.ty, Ty::Int(_)) {
                    self.unsupported(n, "negation of this type");
                    return Err(());
                }
                let ty = e.ty.clone();
                Ok(mk(ExprKind::Unary(UnOp::Neg, Box::new(e)), ty, sp))
            }
            K::BANG => {
                let e = self.typed_expr(fx, &inner, &Ty::Bool)?;
                if e.ty.is_never() {
                    return Ok(e);
                }
                Ok(mk(ExprKind::Unary(UnOp::Not, Box::new(e)), Ty::Bool, sp))
            }
            K::TILDE => {
                let e = self.expr(fx, &inner, want)?;
                if e.ty.is_never() {
                    return Ok(e);
                }
                if !matches!(e.ty, Ty::Int(_)) {
                    self.unsupported(n, "bitwise complement of this type");
                    return Err(());
                }
                let ty = e.ty.clone();
                Ok(mk(ExprKind::Unary(UnOp::BitNot, Box::new(e)), ty, sp))
            }
            // A shared borrow reads the value; nothing can change it while
            // the borrow lives (§7.4), so a copy is the same value.
            K::AMP => self.expr_context(fx, &inner, context),
            K::TRY_KW => {
                let e = self.expr(fx, &inner, None)?;
                let Ty::Union(t, _) = e.ty.clone() else {
                    self.unsupported(n, "`try` on this expression");
                    return Err(());
                };
                Ok(mk(ExprKind::Try(Box::new(e)), *t, sp))
            }
            _ => {
                self.unsupported(n, "a `&mut` borrow");
                Err(())
            }
        }
    }

    fn catch(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<Expr> {
        let sp = span(n);
        let lhs = exprs(n).into_iter().next().ok_or(())?;
        let e = self.expr(fx, &lhs, None)?;
        let Ty::Union(t, sets) = e.ty.clone() else {
            self.unsupported(n, "`catch` on this expression");
            return Err(());
        };
        let t = *t;
        fx.scopes.push(Vec::new());
        let r = (|| {
            if let Some(h) = child(n, K::CATCH_HANDLER) {
                let name = idents(&h).first().map(|t| t.text().to_string());
                let bind = name.map(|nm| fx.local(&nm, Ty::Err(sets.clone())));
                let body = exprs(&h).into_iter().last().ok_or(())?;
                let hv = self.expr(fx, &body, Some(&t))?;
                Ok((bind, self.coerce(hv, &t)?))
            } else {
                let body = exprs(n).into_iter().nth(1).ok_or(())?;
                let hv = self.expr(fx, &body, Some(&t))?;
                Ok((None, self.coerce(hv, &t)?))
            }
        })();
        fx.scopes.pop();
        let (bind, h) = r?;
        Ok(mk(ExprKind::Catch(Box::new(e), bind, Box::new(h)), t, sp))
    }

    /// The case id of `error.Name`, from the sets the context allows.
    fn err_case(&mut self, at: &SyntaxNode, name: &str, sets: &Sets) -> R<(u32, u32)> {
        let candidates: Vec<u32> = match sets {
            Some(s) => s.clone(),
            None => {
                let mine: Vec<u32> = self
                    .type_names
                    .iter()
                    .filter(|((m, _), _)| *m == self.module)
                    .filter_map(|(_, t)| match t {
                        TypeRef::ErrSet(s) => Some(*s),
                        _ => None,
                    })
                    .chain([0])
                    .collect();
                mine
            }
        };
        let mut found: Vec<(u32, u32)> = candidates
            .iter()
            .flat_map(|&s| {
                self.error_sets[s as usize]
                    .cases
                    .iter()
                    .map(move |&g| (s, g))
            })
            .filter(|&(_, g)| self.error_cases[g as usize - 1].name == name)
            .collect();
        found.sort_unstable();
        found.dedup();
        match found.as_slice() {
            [case] => Ok(*case),
            _ => {
                self.unsupported(at, &format!("`error.{name}` without a known error set"));
                Err(())
            }
        }
    }

    fn error_value(&mut self, fx: &mut Fx, n: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let sp = span(n);
        let mut sets = match context.ty {
            Some(Ty::Union(_, s)) | Some(Ty::Err(s)) => s.clone(),
            _ => None,
        };
        let name = idents(n)
            .last()
            .map(|t| t.text().to_string())
            .unwrap_or_default();
        if context.sibling {
            sets = sets.filter(|sets| {
                sets.iter()
                    .flat_map(|&s| &self.error_sets[s as usize].cases)
                    .any(|&g| self.error_cases[g as usize - 1].name == name)
            });
        }
        let (set, g) = self.err_case(n, &name, &sets)?;
        let fields = self.error_cases[g as usize - 1].fields.clone();
        let args = self.args_of(n);
        let slots: Vec<Slot> = fields.into_iter().map(|(n, t)| (n, t, None)).collect();
        let (pre, vals) = self.match_args(fx, &slots, &args, None, None, n)?;
        let e = mk(ExprKind::ErrLit(g, vals), Ty::Err(Some(vec![set])), sp);
        Ok(wrap_pre(pre, e))
    }

    fn args_of(&self, n: &SyntaxNode) -> Vec<ArgSrc> {
        let Some(list) = child(n, K::ARG_LIST) else {
            return Vec::new();
        };
        list.children()
            .filter(|a| a.kind() == K::ARG)
            .filter_map(|a| {
                let e = exprs(&a).into_iter().last()?;
                let named = token(&a, K::COLON)
                    .and(token(&a, K::IDENT))
                    .map(|t| t.text().to_string());
                Some((named, e))
            })
            .collect()
    }

    /// Match arguments to slots: positional ones first, then by name, then
    /// defaults. Returns what [`in_order`] needs run before the call.
    fn match_args(
        &mut self,
        fx: &mut Fx,
        slots: &[Slot],
        args: &[ArgSrc],
        piped: Option<&SyntaxNode>,
        recv: Option<&mut Expr>,
        at: &SyntaxNode,
    ) -> R<(Vec<Stmt>, Vec<Expr>)> {
        let mut all: Vec<ArgSrc> = Vec::new();
        if let Some(p) = piped {
            all.push((None, p.clone()));
        }
        all.extend(args.iter().cloned());
        if all.iter().any(|(_, e)| e.kind() == K::SPREAD) {
            self.unsupported(at, "a spread argument");
            return Err(());
        }
        let mut filled: Vec<Option<Expr>> = vec![None; slots.len()];
        let mut order = Vec::new();
        let mut pos = 0;
        for (name, node) in &all {
            let i = match name {
                Some(nm) => match slots.iter().position(|s| s.0 == *nm) {
                    Some(i) => i,
                    None => {
                        self.bad_arguments(at);
                        return Err(());
                    }
                },
                None => {
                    let i = pos;
                    pos += 1;
                    i
                }
            };
            let Some(slot) = slots.get(i).filter(|_| filled[i].is_none()) else {
                self.bad_arguments(at);
                return Err(());
            };
            let v = self.typed_expr(fx, node, &slot.1)?;
            filled[i] = Some(v);
            order.push(i);
        }
        let mut defaulted = vec![false; slots.len()];
        for (i, (_, ty, def)) in slots.iter().enumerate() {
            if filled[i].is_some() {
                continue;
            }
            let Some((m, d)) = def.clone() else {
                self.bad_arguments(at);
                return Err(());
            };
            let saved_mod = std::mem::replace(&mut self.module, m);
            let saved = std::mem::replace(&mut fx.scopes, vec![Vec::new()]);
            let v = self.typed_expr(fx, &d, ty);
            fx.scopes = saved;
            self.module = saved_mod;
            filled[i] = Some(v?);
            defaulted[i] = true;
        }
        let mut out: Vec<Expr> = filled.into_iter().map(|v| v.expect("filled")).collect();
        // A default left in the call would run before a later argument.
        let effect = |i: usize, default: bool| defaulted[i] == default && !inert(&out[i]);
        let early = (0..out.len()).find(|&i| effect(i, true));
        let reorder = !order.is_sorted()
            || early.is_some_and(|d| (d + 1..out.len()).any(|i| effect(i, false)));
        let mut slot_refs: Vec<Option<&mut Expr>> = out.iter_mut().map(Some).collect();
        let given = order.iter().filter_map(|&i| slot_refs[i].take()).collect();
        let pre = in_order(fx, piped.is_some(), recv, given, reorder);
        Ok((pre, out))
    }

    fn call(
        &mut self,
        fx: &mut Fx,
        n: &SyntaxNode,
        want: Option<&Ty>,
        piped: Option<&SyntaxNode>,
    ) -> R<Expr> {
        let sp = span(n);
        let callee = n.first_child().ok_or(())?;
        if child(n, K::GENERIC_ARGS).is_some() || callee.kind() == K::GENERIC_ARGS {
            self.unsupported(n, "a generic call");
            return Err(());
        }
        let args = self.args_of(n);
        match callee.kind() {
            K::PATH_EXPR => {
                let name = callee.text().to_string();
                let name = name.trim();
                if fx.lookup(name).is_some() {
                    self.unsupported(n, "calling a function value");
                    return Err(());
                }
                if let Some(&f) = self.fn_names.get(&(self.module, name.to_string())) {
                    return self.call_fn(fx, f, &args, piped, None, n);
                }
                match name {
                    "print" | "eprint" => {
                        let vals = self.plain_args(fx, &args, piped, &[Some(&Ty::Str)], n)?;
                        let i = if name == "print" {
                            Intrinsic::Print
                        } else {
                            Intrinsic::Eprint
                        };
                        return Ok(intrinsic(i, vals, Ty::Void, sp));
                    }
                    "panic" => {
                        let mut vals = self.plain_args(fx, &args, piped, &[Some(&Ty::Str)], n)?;
                        let msg = vals.pop().ok_or(())?;
                        return Ok(mk(ExprKind::Panic(Box::new(msg)), Ty::Never, sp));
                    }
                    "todo" | "unimplemented" if args.is_empty() => {
                        let text = if name == "todo" {
                            "not yet implemented"
                        } else {
                            "not implemented"
                        };
                        let msg = mk(ExprKind::Str(text.into()), Ty::Str, sp.clone());
                        return Ok(mk(ExprKind::Panic(Box::new(msg)), Ty::Never, sp));
                    }
                    "skip" => {
                        let mut vals = self.plain_args(fx, &args, piped, &[Some(&Ty::Str)], n)?;
                        let msg = vals.pop().ok_or(())?;
                        return Ok(mk(ExprKind::Skip(Box::new(msg)), Ty::Never, sp));
                    }
                    "assertEq" if args.len() == 2 && piped.is_none() => {
                        return self.assert_eq(fx, &args[0].1, &args[1].1, n);
                    }
                    "assert" if args.len() == 1 && piped.is_none() => {
                        let c = self.typed_expr(fx, &args[0].1, &Ty::Bool)?;
                        if c.ty.is_never() {
                            return Ok(c);
                        }
                        let not = mk(
                            ExprKind::Unary(UnOp::Not, Box::new(c)),
                            Ty::Bool,
                            sp.clone(),
                        );
                        let msg = mk(
                            ExprKind::Str("assertion failed".into()),
                            Ty::Str,
                            sp.clone(),
                        );
                        let p = mk(ExprKind::Panic(Box::new(msg)), Ty::Never, sp.clone());
                        return Ok(mk(
                            ExprKind::If(Box::new(not), Box::new(p), None),
                            Ty::Void,
                            sp,
                        ));
                    }
                    _ => {}
                }
                if name == "Some" {
                    let payload = success_hint(want).and_then(|w| self.option_payload(w));
                    let mut vals = self.plain_args(fx, &args, piped, &[payload.as_ref()], n)?;
                    let v = vals.pop().ok_or(())?;
                    if v.ty.is_never() {
                        return Ok(v);
                    }
                    let t = payload.unwrap_or_else(|| v.ty.clone());
                    let e = self.option(t.clone());
                    return Ok(mk(ExprKind::EnumLit(0, vec![v]), Ty::Enum(e), sp));
                }
                if let Some(Ty::Enum(e)) = success_hint(want) {
                    let e = *e;
                    if let Some(i) = self.enums[e as usize]
                        .cases
                        .iter()
                        .position(|c| c.name == name)
                    {
                        return self.enum_case(fx, e, i as u32, &args, piped, n);
                    }
                }
                self.unsupported(n, &format!("calling `{name}`"));
                Err(())
            }
            K::FIELD_EXPR => {
                let base = exprs(&callee).into_iter().next().ok_or(())?;
                let mname = idents(&callee)
                    .last()
                    .map(|t| t.text().to_string())
                    .unwrap_or_default();
                if base.kind() == K::PATH_EXPR {
                    let bname = base.text().to_string();
                    let bname = bname.trim();
                    if fx.lookup(bname).is_none() {
                        if let Some(&m) = self.mods[self.module].aliases.get(bname) {
                            let Some(&f) = self.fn_names.get(&(m, mname.clone())) else {
                                self.unsupported(n, "this module member");
                                return Err(());
                            };
                            return self.call_fn(fx, f, &args, piped, None, n);
                        }
                        match self.lookup_type(bname) {
                            Some(TypeRef::Ty(t)) => {
                                if let Ty::Enum(e) = t {
                                    if let Some(i) = self.enums[e as usize]
                                        .cases
                                        .iter()
                                        .position(|c| c.name == mname)
                                    {
                                        return self.enum_case(fx, e, i as u32, &args, piped, n);
                                    }
                                }
                                if let Some(&f) = self.methods.get(&(t.clone(), mname.clone())) {
                                    if !self.sigs[f as usize].has_self {
                                        return self.call_fn(fx, f, &args, piped, None, n);
                                    }
                                }
                                self.unsupported(n, "this associated call");
                                return Err(());
                            }
                            Some(TypeRef::ErrSet(s)) => {
                                let (_, g) = self.err_case(n, &mname, &Some(vec![s]))?;
                                let fields = self.error_cases[g as usize - 1].fields.clone();
                                let slots: Vec<Slot> =
                                    fields.into_iter().map(|(n, t)| (n, t, None)).collect();
                                let (pre, vals) =
                                    self.match_args(fx, &slots, &args, piped, None, n)?;
                                return Ok(wrap_pre(
                                    pre,
                                    mk(ExprKind::ErrLit(g, vals), Ty::Err(Some(vec![s])), sp),
                                ));
                            }
                            None => {}
                        }
                    }
                }
                let recv = self.expr(fx, &base, None)?;
                self.method(fx, recv, &mname, &args, piped, n)
            }
            _ => {
                self.unsupported(n, "this call");
                Err(())
            }
        }
    }

    /// Positional arguments of a built-in, each lowered with its type.
    fn plain_args(
        &mut self,
        fx: &mut Fx,
        args: &[ArgSrc],
        piped: Option<&SyntaxNode>,
        tys: &[Option<&Ty>],
        at: &SyntaxNode,
    ) -> R<Vec<Expr>> {
        let mut all: Vec<SyntaxNode> = piped.into_iter().cloned().collect();
        for (name, a) in args {
            if name.is_some() {
                self.unsupported(at, "a named argument here");
                return Err(());
            }
            all.push(a.clone());
        }
        if all.len() != tys.len() {
            self.unsupported(at, "this call");
            return Err(());
        }
        let mut out = Vec::new();
        for (a, t) in all.iter().zip(tys) {
            let value = match t {
                Some(t) => self.typed_expr(fx, a, t)?,
                None => self.expr(fx, a, None)?,
            };
            out.push(value);
        }
        Ok(out)
    }

    fn method(
        &mut self,
        fx: &mut Fx,
        recv: Expr,
        m: &str,
        args: &[ArgSrc],
        piped: Option<&SyntaxNode>,
        n: &SyntaxNode,
    ) -> R<Expr> {
        let sp = span(n);
        let i64t = Ty::Int(IntTy::I64);
        match recv.ty.clone() {
            t @ (Ty::Struct(_) | Ty::Enum(_)) => {
                if let Some(&f) = self.methods.get(&(t, m.to_string())) {
                    if self.sigs[f as usize].has_self {
                        return self.call_fn(fx, f, args, piped, Some(recv), n);
                    }
                }
            }
            Ty::Str => {
                let none = &[];
                match m {
                    "len" => {
                        self.plain_args(fx, args, piped, none, n)?;
                        return Ok(mk(
                            ExprKind::Intrinsic(Intrinsic::StrLen, vec![recv]),
                            i64t,
                            sp,
                        ));
                    }
                    "isEmpty" => {
                        self.plain_args(fx, args, piped, none, n)?;
                        let len = mk(
                            ExprKind::Intrinsic(Intrinsic::StrLen, vec![recv]),
                            i64t.clone(),
                            sp.clone(),
                        );
                        let zero = mk(ExprKind::Int(0), i64t, sp.clone());
                        return Ok(mk(
                            ExprKind::Binary(BinOp::Eq, Box::new(len), Box::new(zero)),
                            Ty::Bool,
                            sp,
                        ));
                    }
                    // Strings are immutable in the supported subset, so a
                    // copy can share the bytes.
                    "toString" | "clone" => {
                        self.plain_args(fx, args, piped, none, n)?;
                        let mut r = recv;
                        r.span = sp;
                        return Ok(r);
                    }
                    _ => {}
                }
            }
            Ty::Int(_) | Ty::Bool if m == "toString" => {
                self.plain_args(fx, args, piped, &[], n)?;
                return Ok(mk(
                    ExprKind::Template(vec![Piece::Display(recv)]),
                    Ty::Str,
                    sp,
                ));
            }
            Ty::Cap(c) => {
                // Each built-in, with the capability that has it.
                let (owner, op) = match m {
                    "stdout" => ("Stdio", Ok(Intrinsic::Stdout)),
                    "stderr" => ("Stdio", Ok(Intrinsic::Stderr)),
                    "get" => ("Env", Ok(Intrinsic::EnvGet)),
                    "readToString" | "writeString" | "remove" => (
                        "Fs",
                        Err(format!(
                            "`fs.{m}` (until the Fs root is enforced in M2, spec §19)"
                        )),
                    ),
                    _ => (c, Err(format!("the capability method `{m}`"))),
                };
                if c != owner {
                    self.wrong_capability(recv.span, owner, c);
                    return Err(());
                }
                let op = op.map_err(|what| self.unsupported(n, &what))?;
                let (tys, ret) = match op {
                    Intrinsic::EnvGet => (vec![Some(&Ty::Str)], Ty::Enum(self.option(Ty::Str))),
                    _ => (vec![], Ty::Writer),
                };
                let vals = self.plain_args(fx, args, piped, &tys, n)?;
                return Ok(builtin_method(fx, op, recv, vals, piped, ret, sp));
            }
            Ty::Writer if m == "write" || m == "print" => {
                let vals = self.plain_args(fx, args, piped, &[Some(&Ty::Str)], n)?;
                let i = if m == "write" {
                    Intrinsic::WriterWrite
                } else {
                    Intrinsic::WriterPrint
                };
                return Ok(builtin_method(fx, i, recv, vals, piped, Ty::Void, sp));
            }
            _ => {}
        }
        self.unsupported(n, &format!("the method `{m}` on this type"));
        Err(())
    }

    fn call_fn(
        &mut self,
        fx: &mut Fx,
        f: FnId,
        args: &[ArgSrc],
        piped: Option<&SyntaxNode>,
        mut recv: Option<Expr>,
        n: &SyntaxNode,
    ) -> R<Expr> {
        let sig = self.sigs[f as usize].clone();
        let ret = self.fn_ret(f, n)?;
        let skip = usize::from(recv.is_some());
        if sig.has_self && recv.is_none() {
            self.unsupported(n, "calling a method by its type name");
            return Err(());
        }
        let slots: Vec<Slot> = sig.params[skip..]
            .iter()
            .map(|p| {
                (
                    p.name.clone(),
                    p.ty.clone(),
                    p.default.clone().map(|d| (sig.module, d)),
                )
            })
            .collect();
        let saved = self.self_ty_hint.clone();
        let (pre, vals) = self.match_args(fx, &slots, args, piped, recv.as_mut(), n)?;
        self.self_ty_hint = saved;
        let mut all: Vec<Expr> = recv.into_iter().collect();
        all.extend(vals);
        Ok(wrap_pre(pre, mk(ExprKind::Call(f, all), ret, span(n))))
    }

    fn enum_case(
        &mut self,
        fx: &mut Fx,
        e: u32,
        i: u32,
        args: &[ArgSrc],
        piped: Option<&SyntaxNode>,
        n: &SyntaxNode,
    ) -> R<Expr> {
        let fields = self.enums[e as usize].cases[i as usize].fields.clone();
        let slots: Vec<Slot> = fields.into_iter().map(|(n, t)| (n, t, None)).collect();
        let (pre, vals) = self.match_args(fx, &slots, args, piped, None, n)?;
        Ok(wrap_pre(
            pre,
            mk(ExprKind::EnumLit(i, vals), Ty::Enum(e), span(n)),
        ))
    }

    fn field(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<Expr> {
        let sp = span(n);
        let base = exprs(n).into_iter().next().ok_or(())?;
        let Some(name) = idents(n).last().map(|t| t.text().to_string()) else {
            self.unsupported(n, "a tuple field");
            return Err(());
        };
        if base.kind() == K::PATH_EXPR {
            let bname = base.text().to_string();
            let bname = bname.trim();
            if fx.lookup(bname).is_none() {
                match self.lookup_type(bname) {
                    Some(TypeRef::Ty(Ty::Enum(e))) => {
                        if let Some(i) = self.enums[e as usize]
                            .cases
                            .iter()
                            .position(|c| c.name == name && c.fields.is_empty())
                        {
                            return Ok(mk(
                                ExprKind::EnumLit(i as u32, Vec::new()),
                                Ty::Enum(e),
                                sp,
                            ));
                        }
                    }
                    Some(TypeRef::ErrSet(s)) => {
                        let (_, g) = self.err_case(n, &name, &Some(vec![s]))?;
                        if !self.error_cases[g as usize - 1].fields.is_empty() {
                            self.unsupported(n, "an error case without its payload");
                            return Err(());
                        }
                        return Ok(mk(
                            ExprKind::ErrLit(g, Vec::new()),
                            Ty::Err(Some(vec![s])),
                            sp,
                        ));
                    }
                    _ => {}
                }
            }
        }
        let b = self.expr(fx, &base, None)?;
        match b.ty.clone() {
            Ty::Struct(s) => {
                let fields = &self.structs[s as usize].fields;
                let Some(i) = fields.iter().position(|f| f.0 == name) else {
                    self.unsupported(n, "this field");
                    return Err(());
                };
                let fty = fields[i].1.clone();
                Ok(mk(ExprKind::Field(Box::new(b), i), fty, sp))
            }
            Ty::Cap(c) if matches!(name.as_str(), "fs" | "env" | "clock" | "stdio") => {
                if c != "Caps" {
                    self.wrong_capability(b.span, "Caps", c);
                    return Err(());
                }
                let cap = match name.as_str() {
                    "fs" => "Fs",
                    "env" => "Env",
                    "clock" => "Clock",
                    _ => "Stdio",
                };
                Ok(mk(ExprKind::Field(Box::new(b), 0), Ty::Cap(cap), sp))
            }
            _ => {
                self.unsupported(n, "this field access");
                Err(())
            }
        }
    }

    fn struct_lit(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<Expr> {
        let sp = span(n);
        let tnode = n.first_child().ok_or(())?;
        let tref = match tnode.kind() {
            K::PATH_EXPR => {
                let t = tnode.text().to_string();
                self.lookup_type(t.trim())
            }
            K::FIELD_EXPR => {
                let base = exprs(&tnode).into_iter().next().ok_or(())?;
                let b = base.text().to_string();
                let nm = idents(&tnode)
                    .last()
                    .map(|t| t.text().to_string())
                    .unwrap_or_default();
                self.mods[self.module]
                    .aliases
                    .get(b.trim())
                    .and_then(|m| self.type_names.get(&(*m, nm)).cloned())
            }
            _ => None,
        };
        let Some(TypeRef::Ty(Ty::Struct(s))) = tref else {
            self.unsupported(n, "this struct literal");
            return Err(());
        };
        let fields = self.structs[s as usize].fields.clone();
        let mut given: Vec<Option<Expr>> = vec![None; fields.len()];
        let mut pre = Vec::new();
        let mut spread = None;
        for c in n.children() {
            match c.kind() {
                K::FIELD_INIT => {
                    let fname = idents(&c)
                        .first()
                        .map(|t| t.text().to_string())
                        .unwrap_or_default();
                    let i = fields.iter().position(|f| f.0 == fname).ok_or(())?;
                    let fty = fields[i].1.clone();
                    let v = match exprs(&c).into_iter().next() {
                        Some(e) => self.expr(fx, &e, Some(&fty))?,
                        None => {
                            let id = fx.lookup(&fname).ok_or(())?;
                            mk(
                                ExprKind::Local(id),
                                fx.locals[id as usize].clone(),
                                span(&c),
                            )
                        }
                    };
                    let v = self.coerce(v, &fty)?;
                    let t = fx.temp(fty.clone());
                    pre.push(Stmt::Let(Pat::Bind(t), v));
                    given[i] = Some(mk(ExprKind::Local(t), fty, span(&c)));
                }
                K::SPREAD => {
                    let e = exprs(&c).into_iter().next().ok_or(())?;
                    let v = self.expr(fx, &e, Some(&Ty::Struct(s)))?;
                    let v = self.coerce(v, &Ty::Struct(s))?;
                    let t = fx.temp(Ty::Struct(s));
                    pre.push(Stmt::Let(Pat::Bind(t), v));
                    spread = Some(t);
                }
                _ => {}
            }
        }
        let decl = self.struct_nodes[s as usize].clone();
        let mut vals = Vec::new();
        for (i, g) in given.into_iter().enumerate() {
            match g {
                Some(v) => vals.push(v),
                None => {
                    let fty = fields[i].1.clone();
                    if let Some(t) = spread {
                        let base = mk(ExprKind::Local(t), Ty::Struct(s), sp.clone());
                        vals.push(mk(ExprKind::Field(Box::new(base), i), fty, sp.clone()));
                        continue;
                    }
                    let fnode = child(&decl.1, K::FIELD_LIST)
                        .and_then(|l| l.children().filter(|c| c.kind() == K::FIELD).nth(i))
                        .ok_or(())?;
                    let d = exprs(&fnode).into_iter().last().ok_or(())?;
                    let saved_mod = std::mem::replace(&mut self.module, decl.0);
                    let saved = std::mem::replace(&mut fx.scopes, vec![Vec::new()]);
                    let v = self.typed_expr(fx, &d, &fty);
                    fx.scopes = saved;
                    self.module = saved_mod;
                    vals.push(v?);
                }
            }
        }
        Ok(wrap_pre(
            pre,
            mk(ExprKind::StructLit(vals), Ty::Struct(s), sp),
        ))
    }

    /// Infer a common branch type, preserving all known error-set alternatives.
    fn join(want: Option<&Ty>, tys: &[&Ty]) -> Ty {
        if let Some(w) = want {
            return w.clone();
        }
        tys.iter()
            .filter(|t| !t.is_never())
            .fold(Ty::Never, |joined, ty| match (&joined, *ty) {
                (Ty::Never, ty) => ty.clone(),
                (Ty::Err(a), Ty::Err(b)) => Ty::Err(join_error_sets(a, b)),
                (Ty::Union(ok, a), Ty::Err(b)) | (Ty::Err(b), Ty::Union(ok, a)) => {
                    Ty::Union(ok.clone(), join_error_sets(a, b))
                }
                (Ty::Union(ok, a), Ty::Union(other, b)) if ok == other => {
                    Ty::Union(ok.clone(), join_error_sets(a, b))
                }
                (plain, Ty::Union(ok, _)) if plain == ok.as_ref() => (*ty).clone(),
                _ => joined,
            })
    }

    fn union_result<'a>(ok: &Ty, types: impl IntoIterator<Item = &'a Ty>) -> Ty {
        let sets = types.into_iter().try_fold(Vec::new(), |sets, ty| match ty {
            Ty::Err(more) | Ty::Union(_, more) => join_error_sets(&Some(sets), more),
            _ => Some(sets),
        });
        Ty::Union(Box::new(ok.clone()), sets)
    }

    fn branch_result(context: ValueContext<'_>, types: &[&Ty]) -> Ty {
        match (context.sibling, context.ty) {
            (true, Some(Ty::Union(ok, _))) => Self::union_result(ok, types.iter().copied()),
            (true, Some(Ty::Err(_))) => Self::join(None, types),
            (_, want) => Self::join(want, types),
        }
    }

    fn if_expr(&mut self, fx: &mut Fx, n: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let sp = span(n);
        let then_b = child(n, K::BLOCK).ok_or(())?;
        let else_n = n
            .children()
            .filter(|c| matches!(c.kind(), K::BLOCK | K::IF_EXPR))
            .nth(1);
        let has_else = token(n, K::ELSE_KW).is_some() && else_n.is_some();
        let lower_else = |l: &mut Self, fx: &mut Fx, hint: ValueContext<'_>| -> R<Option<Expr>> {
            match (&else_n, has_else) {
                (Some(e), true) => Ok(Some(l.expr_context(fx, e, hint)?)),
                _ => Ok(None),
            }
        };
        let tail_context = if has_else {
            context
        } else {
            ValueContext::required(Some(&Ty::Void))
        };
        if let Some(lc) = child(n, K::LET_COND) {
            let scrut_n = exprs(&lc).into_iter().last().ok_or(())?;
            let scrut = self.expr(fx, &scrut_n, None)?;
            fx.scopes.push(Vec::new());
            let r = (|| {
                let pn = lc.children().find(|c| is_pat(c.kind())).ok_or(())?;
                let pat = self.pattern(fx, &pn, &scrut.ty, &mut HashMap::new())?;
                let then = self.block_context(fx, &then_b, tail_context)?;
                Ok((pat, then))
            })();
            fx.scopes.pop();
            let (pat, then) = r?;
            let els = lower_else(self, fx, context.or_sibling(Some(&then.ty)))?;
            let ty = match &els {
                Some(e) => Self::branch_result(context, &[&then.ty, &e.ty]),
                None => Ty::Void,
            };
            let then = self.coerce(then, &ty)?;
            let els = match els {
                Some(e) => self.coerce(e, &ty)?,
                None => unit(sp.clone()),
            };
            let arms = vec![
                Arm {
                    pat,
                    guard: None,
                    body: then,
                },
                Arm {
                    pat: Pat::Wild,
                    guard: None,
                    body: els,
                },
            ];
            return Ok(mk(ExprKind::Match(Box::new(scrut), arms), ty, sp));
        }
        let cond_n = exprs(n).into_iter().next().ok_or(())?;
        let cond = self.typed_expr(fx, &cond_n, &Ty::Bool)?;
        let then = self.block_context(fx, &then_b, tail_context)?;
        let els = lower_else(self, fx, context.or_sibling(Some(&then.ty)))?;
        let ty = match &els {
            Some(e) => Self::branch_result(context, &[&then.ty, &e.ty]),
            None => Ty::Void,
        };
        let then = self.coerce(then, &ty)?;
        let els = els.map(|e| self.coerce(e, &ty).map(Box::new)).transpose()?;
        Ok(mk(
            ExprKind::If(Box::new(cond), Box::new(then), els),
            ty,
            sp,
        ))
    }

    fn match_expr(&mut self, fx: &mut Fx, n: &SyntaxNode, context: ValueContext<'_>) -> R<Expr> {
        let sp = span(n);
        let scrut_n = exprs(n).into_iter().next().ok_or(())?;
        let scrut = self.expr(fx, &scrut_n, None)?;
        let mut arms = Vec::new();
        let mut first = None;
        for a in n.children().filter(|c| c.kind() == K::MATCH_ARM) {
            fx.scopes.push(Vec::new());
            let r = (|| {
                let pn = a.children().find(|c| is_pat(c.kind())).ok_or(())?;
                let pat = self.pattern(fx, &pn, &scrut.ty, &mut HashMap::new())?;
                let guard = match child(&a, K::MATCH_GUARD) {
                    Some(g) => {
                        let ge = exprs(&g).into_iter().next().ok_or(())?;
                        Some(self.typed_expr(fx, &ge, &Ty::Bool)?)
                    }
                    None => None,
                };
                let body_n = exprs(&a).into_iter().last().ok_or(())?;
                let body = self.expr_context(fx, &body_n, context.or_sibling(first.as_ref()))?;
                Ok(Arm { pat, guard, body })
            })();
            fx.scopes.pop();
            let arm = r?;
            if first.is_none() && !arm.body.ty.is_never() {
                first = Some(arm.body.ty.clone());
            }
            arms.push(arm);
        }
        let tys: Vec<&Ty> = arms.iter().map(|a| &a.body.ty).collect();
        let ty = Self::branch_result(context, &tys);
        let arms = arms
            .into_iter()
            .map(|a| {
                Ok(Arm {
                    body: self.coerce(a.body, &ty)?,
                    ..a
                })
            })
            .collect::<R<_>>()?;
        Ok(mk(ExprKind::Match(Box::new(scrut), arms), ty, sp))
    }

    fn while_expr(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<Expr> {
        let sp = span(n);
        let body_b = child(n, K::BLOCK).ok_or(())?;
        if let Some(lc) = child(n, K::LET_COND) {
            let scrut_n = exprs(&lc).into_iter().last().ok_or(())?;
            let id = fx.open_loop(n, Some(&Ty::Void), false);
            fx.scopes.push(Vec::new());
            let r = (|| {
                let scrut = self.expr(fx, &scrut_n, None)?;
                let pn = lc.children().find(|c| is_pat(c.kind())).ok_or(())?;
                let pat = self.pattern(fx, &pn, &scrut.ty, &mut HashMap::new())?;
                let body = self.block(fx, &body_b, Some(&Ty::Void))?;
                Ok((scrut, pat, body))
            })();
            fx.scopes.pop();
            fx.loops.pop();
            let (scrut, pat, body) = r?;
            let body = self.coerce(body, &Ty::Void)?;
            let brk = mk(ExprKind::Break(id, None), Ty::Never, sp.clone());
            let arms = vec![
                Arm {
                    pat,
                    guard: None,
                    body,
                },
                Arm {
                    pat: Pat::Wild,
                    guard: None,
                    body: brk,
                },
            ];
            let m = mk(ExprKind::Match(Box::new(scrut), arms), Ty::Void, sp.clone());
            return Ok(mk(ExprKind::Loop(id, Box::new(m)), Ty::Void, sp));
        }
        let cond_n = exprs(n).into_iter().next().ok_or(())?;
        let cond = self.typed_expr(fx, &cond_n, &Ty::Bool)?;
        let id = fx.open_loop(n, Some(&Ty::Void), false);
        let body = self.block(fx, &body_b, Some(&Ty::Void));
        fx.loops.pop();
        let body = self.coerce(body?, &Ty::Void)?;
        Ok(mk(
            ExprKind::While(id, Box::new(cond), Box::new(body)),
            Ty::Void,
            sp,
        ))
    }

    fn for_expr(&mut self, fx: &mut Fx, n: &SyntaxNode) -> R<Expr> {
        let sp = span(n);
        let iter = exprs(n).into_iter().next().ok_or(())?;
        if iter.kind() != K::RANGE_EXPR {
            self.unsupported(&iter, "`for` over anything but an integer range");
            return Err(());
        }
        let bounds = exprs(&iter);
        let [lo, hi] = bounds.as_slice() else {
            self.unsupported(&iter, "an open range");
            return Err(());
        };
        let inclusive = token(&iter, K::DOT2EQ).is_some();
        let (lo, hi) = self.operands(fx, lo, hi, None)?;
        let t = lo.ty.clone();
        if !matches!(t, Ty::Int(_)) {
            self.unsupported(&iter, "`for` over this range");
            return Err(());
        }
        let hi = self.coerce(hi, &t)?;
        let body_b = child(n, K::BLOCK).ok_or(())?;
        let pn = n.children().find(|c| is_pat(c.kind())).ok_or(())?;
        fx.scopes.push(Vec::new());
        let id = fx.open_loop(n, Some(&Ty::Void), false);
        let r = (|| {
            let pat = self.pattern(fx, &pn, &t, &mut HashMap::new())?;
            let body = self.block(fx, &body_b, Some(&Ty::Void))?;
            Ok((pat, body))
        })();
        fx.loops.pop();
        fx.scopes.pop();
        let (pat, body) = r?;
        let body = self.coerce(body, &Ty::Void)?;
        let i = fx.temp(t.clone());
        let end = fx.temp(t.clone());
        let local = |id| mk(ExprKind::Local(id), t.clone(), sp.clone());
        let one = mk(ExprKind::Int(1), t.clone(), sp.clone());
        let inc = Stmt::Assign(
            i,
            Vec::new(),
            mk(
                ExprKind::Binary(BinOp::Add, Box::new(local(i)), Box::new(one)),
                t.clone(),
                sp.clone(),
            ),
        );
        let cmp = |op, a: Expr, b: Expr| {
            mk(
                ExprKind::Binary(op, Box::new(a), Box::new(b)),
                Ty::Bool,
                sp.clone(),
            )
        };
        let block = |stmts: Vec<Stmt>| mk(ExprKind::Block(stmts, None), Ty::Void, sp.clone());
        let mut stmts = vec![Stmt::Let(Pat::Bind(i), lo), Stmt::Let(Pat::Bind(end), hi)];
        if inclusive {
            let go = fx.temp(Ty::Bool);
            let golocal = mk(ExprKind::Local(go), Ty::Bool, sp.clone());
            stmts.push(Stmt::Let(
                Pat::Bind(go),
                cmp(BinOp::Le, local(i), local(end)),
            ));
            let stop = Stmt::Assign(
                go,
                Vec::new(),
                mk(ExprKind::Bool(false), Ty::Bool, sp.clone()),
            );
            let step = mk(
                ExprKind::If(
                    Box::new(cmp(BinOp::Eq, local(i), local(end))),
                    Box::new(block(vec![stop])),
                    Some(Box::new(block(vec![inc]))),
                ),
                Ty::Void,
                sp.clone(),
            );
            let inner = block(vec![
                Stmt::Let(pat, local(i)),
                Stmt::Expr(step),
                Stmt::Expr(body),
            ]);
            stmts.push(Stmt::Expr(mk(
                ExprKind::While(id, Box::new(golocal), Box::new(inner)),
                Ty::Void,
                sp.clone(),
            )));
        } else {
            let inner = block(vec![Stmt::Let(pat, local(i)), inc, Stmt::Expr(body)]);
            let c = cmp(BinOp::Lt, local(i), local(end));
            stmts.push(Stmt::Expr(mk(
                ExprKind::While(id, Box::new(c), Box::new(inner)),
                Ty::Void,
                sp.clone(),
            )));
        }
        Ok(block(stmts))
    }

    // ---- patterns ------------------------------------------------------------

    fn pattern(
        &mut self,
        fx: &mut Fx,
        n: &SyntaxNode,
        ty: &Ty,
        binds: &mut HashMap<String, LocalId>,
    ) -> R<Pat> {
        match n.kind() {
            K::WILDCARD_PAT => Ok(Pat::Wild),
            K::IDENT_PAT => {
                let name = name_of(n);
                if let Ty::Enum(e) = ty {
                    if let Some(i) = self.enums[*e as usize]
                        .cases
                        .iter()
                        .position(|c| c.name == name && c.fields.is_empty())
                    {
                        return Ok(Pat::Case(i as u32, Vec::new()));
                    }
                }
                self.pattern_binding(fx, n, &name, ty, binds)
            }
            K::LITERAL_PAT => {
                let neg = n.descendants_with_tokens().any(|e| e.kind() == K::MINUS);
                let tok = n
                    .descendants_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| matches!(t.kind(), K::INT | K::TRUE_KW | K::FALSE_KW | K::STRING));
                match tok.map(|t| (t.kind(), t.text().to_string())) {
                    Some((K::INT, s)) => {
                        let v = parse_int(&s).ok_or(())?;
                        let v = if neg { -v } else { v };
                        if matches!(ty, Ty::Int(i) | Ty::Distinct(_, _, i) if (i.min()..=i.max()).contains(&v))
                        {
                            Ok(Pat::Int(v))
                        } else {
                            self.unsupported(
                                n,
                                "this integer literal pattern for the matched type",
                            );
                            Err(())
                        }
                    }
                    Some((K::TRUE_KW, _)) if *ty == Ty::Bool => Ok(Pat::Bool(true)),
                    Some((K::FALSE_KW, _)) if *ty == Ty::Bool => Ok(Pat::Bool(false)),
                    Some((K::STRING, s)) if *ty == Ty::Str => {
                        let inner = s.get(1..s.len().saturating_sub(1)).unwrap_or("");
                        Ok(Pat::Str(unescape(inner)))
                    }
                    _ => {
                        self.unsupported(n, "this literal pattern");
                        Err(())
                    }
                }
            }
            K::RANGE_PAT => {
                let Ty::Int(it) = ty else {
                    self.unsupported(n, "this range pattern");
                    return Err(());
                };
                let mut lo = None;
                let mut hi = None;
                let mut neg = false;
                let mut after = false;
                let mut inclusive = false;
                for t in n.descendants_with_tokens().filter_map(|e| e.into_token()) {
                    match t.kind() {
                        K::MINUS => neg = true,
                        K::INT => {
                            let v = parse_int(t.text()).ok_or(())?;
                            let v = if neg { -v } else { v };
                            neg = false;
                            if after { hi = Some(v) } else { lo = Some(v) }
                        }
                        K::DOT2 => after = true,
                        K::DOT2EQ => {
                            after = true;
                            inclusive = true;
                        }
                        _ => {}
                    }
                }
                let lo = lo.unwrap_or(it.min());
                let hi = match hi {
                    Some(h) if inclusive => h,
                    Some(h) => h - 1,
                    None => it.max(),
                };
                Ok(Pat::Range(lo, hi))
            }
            K::CASE_PAT => {
                let path = child(n, K::PATH).ok_or(())?;
                let name = idents(&path)
                    .last()
                    .map(|t| t.text().to_string())
                    .unwrap_or_default();
                let Ty::Enum(e) = ty else {
                    self.unsupported(n, "this case pattern");
                    return Err(());
                };
                let Some(ci) = self.enums[*e as usize]
                    .cases
                    .iter()
                    .position(|c| c.name == name)
                else {
                    self.unsupported(n, "this case pattern");
                    return Err(());
                };
                let fields = self.enums[*e as usize].cases[ci].fields.clone();
                let subs = self.sub_patterns(fx, n, &fields, binds)?;
                Ok(Pat::Case(ci as u32, subs))
            }
            K::STRUCT_PAT => {
                let Ty::Struct(s) = ty else {
                    self.unsupported(n, "this struct pattern");
                    return Err(());
                };
                let fields = self.structs[*s as usize].fields.clone();
                let mut out = Vec::new();
                for fp in n.children().filter(|c| c.kind() == K::FIELD_PAT) {
                    let fname = idents(&fp)
                        .first()
                        .map(|t| t.text().to_string())
                        .unwrap_or_default();
                    let i = fields.iter().position(|f| f.0 == fname).ok_or(())?;
                    let p = match fp.children().find(|c| is_pat(c.kind())) {
                        Some(sub) => self.pattern(fx, &sub, &fields[i].1, binds)?,
                        None => self.pattern_binding(fx, &fp, &fname, &fields[i].1, binds)?,
                    };
                    out.push((i, p));
                }
                Ok(Pat::Struct(out))
            }
            K::OK_PAT => {
                let Ty::Union(t, _) = ty else {
                    self.unsupported(n, "this `ok` pattern");
                    return Err(());
                };
                let sub = n.children().find(|c| is_pat(c.kind())).ok_or(())?;
                Ok(Pat::Ok(Box::new(self.pattern(fx, &sub, t, binds)?)))
            }
            K::ERROR_CASE_PAT => {
                let sets = match ty {
                    Ty::Union(_, s) | Ty::Err(s) => s.clone(),
                    _ => {
                        self.unsupported(n, "an error pattern on a non-error type");
                        return Err(());
                    }
                };
                let path = child(n, K::PATH).ok_or(())?;
                let name = idents(&path)
                    .last()
                    .map(|t| t.text().to_string())
                    .unwrap_or_default();
                let (_, g) = self.err_case(n, &name, &sets)?;
                let fields = self.error_cases[g as usize - 1].fields.clone();
                let subs = self.sub_patterns(fx, n, &fields, binds)?;
                Ok(Pat::ErrCase(g, subs))
            }
            K::ERROR_BIND_PAT => {
                let sets = match ty {
                    Ty::Union(_, s) | Ty::Err(s) => s.clone(),
                    _ => {
                        self.unsupported(n, "an error pattern on a non-error type");
                        return Err(());
                    }
                };
                let inner = match token(n, K::IDENT) {
                    Some(t) => self.pattern_binding(fx, n, t.text(), &Ty::Err(sets), binds)?,
                    None => Pat::Wild,
                };
                Ok(Pat::ErrAny(Box::new(inner)))
            }
            K::OR_PAT => {
                let mut nodes = n.children().filter(|c| is_pat(c.kind()));
                let first = self.pattern(fx, &nodes.next().ok_or(())?, ty, binds)?;
                let expected = pattern_bindings(&first);
                let mut alts = vec![first];
                for a in nodes {
                    let alt = self.pattern(fx, &a, ty, binds)?;
                    if pattern_bindings(&alt) != expected {
                        self.unsupported(&a, "different bindings across or-pattern alternatives");
                        return Err(());
                    }
                    alts.push(alt);
                }
                Ok(Pat::Or(alts))
            }
            _ => {
                self.unsupported(n, "this pattern");
                Err(())
            }
        }
    }

    fn pattern_binding(
        &mut self,
        fx: &mut Fx,
        n: &SyntaxNode,
        name: &str,
        ty: &Ty,
        binds: &mut HashMap<String, LocalId>,
    ) -> R<Pat> {
        if let Some(&id) = binds.get(name) {
            if fx.locals[id as usize] != *ty {
                self.unsupported(n, "a pattern binding with incompatible types");
                return Err(());
            }
            return Ok(Pat::Bind(id));
        }
        let id = fx.local(name, ty.clone());
        binds.insert(name.to_owned(), id);
        Ok(Pat::Bind(id))
    }

    fn sub_patterns(
        &mut self,
        fx: &mut Fx,
        n: &SyntaxNode,
        fields: &[(String, Ty)],
        binds: &mut HashMap<String, LocalId>,
    ) -> R<Vec<Pat>> {
        let subs: Vec<SyntaxNode> = n.children().filter(|c| is_pat(c.kind())).collect();
        let mut out = Vec::new();
        for (i, (_, t)) in fields.iter().enumerate() {
            match subs.get(i) {
                Some(s) => out.push(self.pattern(fx, s, t, binds)?),
                None => out.push(Pat::Wild),
            }
        }
        Ok(out)
    }
}

fn pattern_bindings(pat: &Pat) -> HashSet<LocalId> {
    fn collect(pat: &Pat, ids: &mut HashSet<LocalId>) {
        match pat {
            Pat::Bind(id) => {
                ids.insert(*id);
            }
            Pat::Case(_, parts) | Pat::ErrCase(_, parts) | Pat::Or(parts) => {
                for part in parts {
                    collect(part, ids);
                }
            }
            Pat::Struct(fields) => {
                for (_, part) in fields {
                    collect(part, ids);
                }
            }
            Pat::Ok(part) | Pat::ErrAny(part) => collect(part, ids),
            Pat::Wild | Pat::Int(_) | Pat::Bool(_) | Pat::Str(_) | Pat::Range(..) => {}
        }
    }
    let mut ids = HashSet::new();
    collect(pat, &mut ids);
    ids
}

/// A diverging argument ends evaluation before a built-in consumes its arguments.
fn intrinsic(op: Intrinsic, mut args: Vec<Expr>, ty: Ty, sp: Span) -> Expr {
    if let Some(i) = args.iter().position(|arg| arg.ty.is_never()) {
        args.truncate(i + 1);
        let never = args.pop().expect("diverging argument");
        return wrap_pre(args.into_iter().map(Stmt::Expr).collect(), never);
    }
    mk(ExprKind::Intrinsic(op, args), ty, sp)
}

/// A call to a built-in method, which takes the receiver as its first operand.
fn builtin_method(
    fx: &mut Fx,
    op: Intrinsic,
    mut recv: Expr,
    mut vals: Vec<Expr>,
    piped: Option<&SyntaxNode>,
    ty: Ty,
    sp: Span,
) -> Expr {
    let given = vals.iter_mut().collect();
    let pre = in_order(fx, piped.is_some(), Some(&mut recv), given, false);
    vals.insert(0, recv);
    wrap_pre(pre, intrinsic(op, vals, ty, sp))
}

/// The order of evaluation of a call (spec §2.1, §2.4): the piped value, the
/// receiver, the arguments as written (`given`, which begins with the piped
/// value), then the omitted defaults. A call runs its receiver and then its
/// parameters in order. Where that differs, this binds the receiver and the
/// given arguments to temporaries, returned as the statements to run first.
fn in_order<'a>(
    fx: &mut Fx,
    piped: bool,
    recv: Option<&'a mut Expr>,
    mut given: Vec<&'a mut Expr>,
    reorder: bool,
) -> Vec<Stmt> {
    // A literal reads nothing, so it may run after the receiver.
    let late_pipe = piped
        && recv.as_deref().is_some_and(|r| {
            let v = &given[0];
            let literal = matches!(
                v.kind,
                ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Str(_)
            );
            !(literal || inert(r) && inert(v))
        });
    if !(reorder || late_pipe) {
        return Vec::new();
    }
    if let Some(r) = recv {
        given.insert(usize::from(piped), r);
    }
    given
        .into_iter()
        .map(|e| {
            let t = fx.temp(e.ty.clone());
            let local = mk(ExprKind::Local(t), e.ty.clone(), e.span.clone());
            Stmt::Let(Pat::Bind(t), std::mem::replace(e, local))
        })
        .collect()
}

/// Whether evaluating `e` changes nothing and cannot stop the program.
fn inert(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Unit
        | ExprKind::Local(_) => true,
        ExprKind::Field(base, _) => inert(base),
        ExprKind::StructLit(xs) | ExprKind::EnumLit(_, xs) => xs.iter().all(inert),
        _ => false,
    }
}

/// Evaluate `pre` (argument temporaries) before `e`.
fn wrap_pre(pre: Vec<Stmt>, e: Expr) -> Expr {
    if pre.is_empty() {
        return e;
    }
    let ty = e.ty.clone();
    let sp = e.span.clone();
    mk(ExprKind::Block(pre, Some(Box::new(e))), ty, sp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lowerer() -> Lower {
        package_lowerer(
            &[(
                "main.mob".into(),
                "test".into(),
                "main".into(),
                "pub fn main() {}".into(),
            )],
            false,
        )
    }

    fn value(ty: Ty) -> Expr {
        mk(ExprKind::Local(0), ty, 0..1)
    }

    fn union(ok: Ty, sets: Sets) -> Ty {
        Ty::Union(Box::new(ok), sets)
    }

    #[test]
    fn rejects_incompatible_coercions_before_producing_a_program() {
        let named = union(Ty::Bool, Some(vec![0]));
        for (from, to) in [
            (Ty::Bool, Ty::Str),
            (Ty::Str, named.clone()),
            (Ty::Err(Some(vec![1])), named.clone()),
            (Ty::Err(None), named.clone()),
            (Ty::Err(Some(vec![1])), Ty::Err(Some(vec![0]))),
            (Ty::Err(None), Ty::Err(Some(vec![0]))),
            (union(Ty::Str, Some(vec![0])), named.clone()),
            (union(Ty::Bool, Some(vec![0, 1])), named.clone()),
            (union(Ty::Bool, None), named),
        ] {
            let mut lower = lowerer();
            assert!(lower.coerce(value(from), &to).is_err());
            let diags = lower.run(None).expect_err("lowering must fail");
            assert_eq!(diags.len(), 1);
            assert_eq!(diags[0].1.code, "E1805");
            assert_eq!(diags[0].1.span, 0..1);
        }
    }

    #[test]
    fn rejects_expressions_with_incompatible_type_facts() {
        for (expression, fact, ret) in [
            ("print(value)", Ty::Bool, Ty::Void),
            ("assert(value)", Ty::Str, Ty::Void),
            ("if value {}", Ty::Str, Ty::Void),
            ("while value {}", Ty::Str, Ty::Void),
            ("!value", Ty::Str, Ty::Void),
            ("true && value", Ty::Str, Ty::Void),
            ("~value", Ty::Bool, Ty::Void),
            ("for _ in 0..value {}", Ty::Bool, Ty::Void),
            ("match value { true => 1, _ => 0 }", Ty::Str, Ty::Void),
            ("match 1 { _ if value => 1, _ => 0 }", Ty::Str, Ty::Void),
            ("return", Ty::Void, Ty::Bool),
        ] {
            let mut lower = lowerer();
            let root = mobius_syntax::parse(&format!("fn f() {{ {expression} }}")).syntax();
            let body = root.descendants().find(|n| n.kind() == K::BLOCK).unwrap();
            let node = exprs(&body.first_child().unwrap()).remove(0);
            let mut fx = Fx {
                locals: vec![],
                scopes: vec![vec![]],
                ret,
                loops: vec![],
                loop_ids: 0,
            };
            fx.local("value", fact);
            assert!(lower.expr(&mut fx, &node, None).is_err(), "{expression}");
            assert_eq!(lower.diags.len(), 1, "{expression}");
            assert_eq!(lower.diags[0].1.code, "E1805");
        }
    }

    #[test]
    fn rejects_incompatible_or_pattern_binding_types() {
        let mut lower = lowerer();
        // Supply synthetic enum layouts and lower the pattern in isolation.
        lower.enums.push(EnumDef {
            name: "Pair".into(),
            cases: vec![
                CaseDef {
                    name: "Left".into(),
                    fields: vec![("x".into(), Ty::Bool)],
                },
                CaseDef {
                    name: "Right".into(),
                    fields: vec![("x".into(), Ty::Int(IntTy::I64))],
                },
            ],
        });
        let root = mobius_syntax::parse("fn f() { match x { Left(x) | Right(x) => x } }").syntax();
        let node = root.descendants().find(|n| n.kind() == K::OR_PAT).unwrap();
        let mut fx = Fx {
            locals: vec![],
            scopes: vec![vec![]],
            ret: Ty::Void,
            loops: vec![],
            loop_ids: 0,
        };
        assert!(
            lower
                .pattern(&mut fx, &node, &Ty::Enum(0), &mut HashMap::new())
                .is_err()
        );
        assert_eq!(lower.diags[0].1.code, "E1805");
    }

    #[test]
    fn joins_retain_error_set_evidence() {
        let mut lower = lowerer();
        let left = union(Ty::Bool, Some(vec![0]));
        let right = union(Ty::Bool, Some(vec![1]));
        let merged = union(Ty::Bool, Some(vec![0, 1]));
        let unknown = union(Ty::Bool, None);
        assert_eq!(Lower::join(None, &[&left, &right]), merged);
        assert!(lower.coerce(value(merged), &left).is_err());
        assert_eq!(Lower::join(None, &[&left, &unknown]), unknown);
        assert!(lower.coerce(value(unknown), &left).is_err());
    }

    #[test]
    fn contextual_joins_keep_the_actual_sets_in_ir() {
        let modules = [(
            "main.mob".into(),
            "test".into(),
            "main".into(),
            "error A { X }\nerror B { Y }\nfn one() A!i64 = 1\n\
             fn branch(b: bool) = if b { one() } else { if b { ok(2) } else { error.Y } }\n\
             fn exits(b: bool) = loop { if b { break error.X }\n break error.Y }\n\
             fn two() B!i64 = 2\n\
             fn unions(b: bool) = loop { if b { break one() }\n break two() }\n\
             pub fn main() {}"
                .into(),
        )];
        let ir = lower_package(&modules, BuildOptions::default()).unwrap();
        let branch = ir
            .funcs
            .iter()
            .find(|f| f.name.ends_with("branch"))
            .unwrap();
        let exits = ir.funcs.iter().find(|f| f.name.ends_with("exits")).unwrap();
        let sets = ["A", "B"].map(|name| {
            ir.error_sets
                .iter()
                .position(|set| set.name == name)
                .unwrap() as u32
        });
        assert_eq!(branch.ret, union(Ty::Int(IntTy::I64), Some(sets.to_vec())));
        assert_eq!(exits.ret, Ty::Err(Some(sets.to_vec())));
        let unions = ir
            .funcs
            .iter()
            .find(|f| f.name.ends_with("unions"))
            .unwrap();
        assert_eq!(unions.ret, union(Ty::Int(IntTy::I64), Some(sets.to_vec())));
    }

    /// `@` is a `Clock` where an `Env` is wanted. The checker is not run here.
    #[test]
    fn one_capability_never_stands_in_for_another() {
        let items = "error Bad { A }
struct F { e: Env }
struct G { e: Env = pass(make()) }
enum C { One(e: Env), None }
fn make() Clock = todo()
fn pass(c: Clock) Clock = c
fn fails(c: Clock) Bad!Clock = c
fn some(c: Clock) Option<Clock> = Some(c)
fn take(e: Env, n: i64 = 1) {}
fn given(e: Env = pass(make())) {}
fn both(c: Clock, e: Env) {}
impl F {
    fn take(self: &Self, e: &Env) {}
    fn new(e: Env) F = F { e }
}
";
        let lower = |body: &str, ret: &str| {
            let src = format!(
                "{items}fn t(env: Env, stdio: Stdio, clock: Clock, fs: Fs, f: F, b: bool) {ret} {{\n{body}\n}}\n\
                 pub fn main(caps: Caps) {{\n let r = t(caps.env, caps.stdio, caps.clock, caps.fs, F {{ e: caps.env }}, true)\n}}\n"
            );
            let modules = [("main.mob".into(), "test".into(), "main".into(), src)];
            lower_package(&modules, BuildOptions::default())
                .map(|_| ())
                .map_err(|d| d[0].1.message.clone())
        };
        let wrong = |want: &str, found: &str| {
            Err(format!("wrong capability: expected {want}, found {found}"))
        };
        for (body, ret) in [
            ("take(@)", "void"),
            ("take(&@)", "void"),
            ("take(n: 2, e: @)", "void"),
            ("@ |> take()", "void"),
            ("both(clock, @)", "void"),
            ("f.take(@)", "void"),
            ("@ |> f.take()", "void"),
            ("let x = F.new(@)", "void"),
            ("let e: Env = @", "void"),
            ("let e: &Env = @", "void"),
            ("var e = env\n e = @", "void"),
            ("var g = f\n g.e = @", "void"),
            ("let g = F { e: @ }", "void"),
            ("let e = @\n let g = F { e }", "void"),
            ("let c = C.One(@)", "void"),
            ("let o: Option<Env> = Some(@)", "void"),
            ("@", "Env"),
            ("return @", "Env"),
            ("@", "Bad!Env"),
            ("ok(@)", "Bad!Env"),
            ("Some(@)", "Option<Env>"),
            ("if b { env } else { @ }", "Env"),
            ("let e = if b { env } else { @ }", "void"),
            (
                "let e = if let Some(x) = some(clock) { env } else { @ }",
                "void",
            ),
            ("match b { true => env, false => @ }", "Env"),
            ("let e = match b { true => env, false => @ }", "void"),
            ("let e = loop { if b { break env }\n break @ }", "void"),
            ("loop { break @ }", "Env"),
            ("let e = loop { break { if b { break env }\n @ } }", "void"),
            (
                "let e = loop { break match b { true => { break env }, false => @ } }",
                "void",
            ),
        ] {
            let with = |value: &str| lower(&body.replace('@', value), ret);
            assert_eq!(with("env"), Ok(()), "{body}");
            assert_eq!(with("clock"), wrong("Env", "Clock"), "{body}");
            assert_eq!(with("pass(clock)"), wrong("Env", "Clock"), "{body}");
        }
        for (body, ret, want, found) in [
            ("given()", "void", "Env", "Clock"),
            ("let g = G { }", "void", "Env", "Clock"),
            ("let e = fails(clock) catch env", "void", "Clock", "Env"),
            ("fails(clock)", "Bad!Env", "Env", "Clock"),
            ("some(clock)", "Option<Env>", "Env", "Clock"),
            ("take(fails(clock)!)", "void", "Env", "Clock"),
            (
                "match some(clock) { Some(x) => take(x), None => {} }",
                "void",
                "Env",
                "Clock",
            ),
            (
                "match fails(clock) { ok(x) => take(x), error(x) => {} }",
                "void",
                "Env",
                "Clock",
            ),
            ("take(\"x\")", "void", "Env", "string"),
            ("let s = clock.get(\"X\")", "void", "Env", "Clock"),
            (
                "let e = loop { break { if b { break clock }\n env } }",
                "void",
                "Clock",
                "Env",
            ),
            (
                "take(loop { break { if b { break }\n env } })",
                "void",
                "Env",
                "void",
            ),
            ("let w = env.stdout()", "void", "Stdio", "Env"),
            ("let w = env.stderr()", "void", "Stdio", "Env"),
            ("let s = env.readToString(\"x\")", "void", "Fs", "Env"),
            ("let s = env.writeString(\"x\", \"y\")", "void", "Fs", "Env"),
            ("let s = env.remove(\"x\")", "void", "Fs", "Env"),
            ("let e = clock.env", "void", "Caps", "Clock"),
            ("let e: Stdio = fs", "void", "Stdio", "Fs"),
        ] {
            assert_eq!(lower(body, ret), wrong(want, found), "{body}");
        }
        for body in [
            "let w = stdio.stdout()\n let x = stdio.stderr()",
            "let s = env.get(\"X\")",
        ] {
            assert_eq!(lower(body, "void"), Ok(()), "{body}");
        }
    }

    #[test]
    fn rejects_wrong_error_sets_in_branch_and_loop_results() {
        for body in [
            "let r = if b { one() } else { if b { ok(2) } else { error.Y } }\n return r",
            "let r = loop { if b { break error.X }\n break error.Y }\n return r",
            "loop { if b { break error.X }\n break B.Y }",
        ] {
            let modules = [(
                "main.mob".into(),
                "test".into(),
                "main".into(),
                format!(
                    "error A {{ X }}\nerror B {{ Y }}\nfn one() A!i64 = 1\n\
                     fn reject(b: bool) A!i64 {{ {body} }}\npub fn main() {{}}"
                ),
            )];
            let errors = lower_package(&modules, BuildOptions::default())
                .expect_err("lowering should reject the wrong set");
            assert_eq!(errors.len(), 1, "{body}");
            assert_eq!(errors[0].1.code, "E1805");
        }
    }

    #[test]
    fn retains_supported_coercions() {
        let mut lower = lowerer();
        let same = lower.coerce(value(Ty::Bool), &Ty::Bool).unwrap();
        assert!(matches!(same.kind, ExprKind::Local(0)));
        let never = lower.coerce(value(Ty::Never), &Ty::Bool).unwrap();
        assert_eq!(never.ty, Ty::Never);
        let void = lower.coerce(value(Ty::Str), &Ty::Void).unwrap();
        assert!(matches!(void.kind, ExprKind::Block(_, None)));

        let wide = union(Ty::Bool, Some(vec![0, 1]));
        let ok = lower.coerce(value(Ty::Bool), &wide).unwrap();
        assert!(matches!(ok.kind, ExprKind::WrapOk(_)));
        let err = lower.coerce(value(Ty::Err(Some(vec![0]))), &wide).unwrap();
        assert!(matches!(err.kind, ExprKind::WrapErr(_)));

        let narrow = union(Ty::Bool, Some(vec![0]));
        let inferred = union(Ty::Bool, None);
        for (from, to) in [(narrow, wide.clone()), (wide, inferred)] {
            let result = lower.coerce(value(from), &to).unwrap();
            assert!(matches!(result.kind, ExprKind::Local(0)));
            assert_eq!(result.ty, to);
        }
        assert!(lower.diags.is_empty());
    }
}
