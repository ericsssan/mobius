//! Borrow checking (spec §7.2–§7.5), on top of the move pass's flow walk.
//!
//! A borrow is a *loan* of a place (a binding and a field path) held by
//! one or more bindings. The move pass's state carries, per binding, the
//! loans it holds; branches join by union. Every access to a place is
//! recorded with the loans active at that point, and every use of a
//! holder with its position. At the end of a function each access is
//! judged against the loans that are still live there: a loan is live
//! while some holder of it is used later on a path from the access
//! (later in the text and not in another branch of the same `if` or
//! `match`, or anywhere in an enclosing loop the holder was declared
//! outside of). When the checker cannot tell, it reports.

use std::collections::{HashMap, HashSet};

use mobius_diagnostics::{Applicability, Diagnostic, Edit, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode};

use crate::modules::Pkg;

use super::{
    BorrowAccess, Mover, Owner, SelfMode, Storage, child, exprs, first_token, is_expr, ret_type,
    self_mode, span, strip_parens,
};

/// Std methods whose result borrows the receiver (spec §7.7, issue #41).
const BORROW_RESULT: &[&str] = &[
    "iter", "iterMut", "get", "getMut", "first", "last", "keys", "values", "chars", "bytes",
    "trim", "asStr", "split", "lines", "windows", "chunks",
];

/// Std methods whose result carries whatever its receiver (and arguments)
/// borrow: lazy adapters and unwrapping.
const PASS_THROUGH: &[&str] = &[
    "map",
    "filter",
    "enumerate",
    "zip",
    "skip",
    "take",
    "rev",
    "copied",
    "cloned",
    "chain",
    "flatMap",
    "peekable",
    "stepBy",
    "takeWhile",
    "skipWhile",
    "inspect",
    "find",
    "max",
    "min",
    "unwrap",
    "expect",
    "unwrapOr",
    "ok",
    "orElse",
    "next",
];

/// Std methods whose result is owned.
const OWNED_RESULT: &[&str] = &[
    "clone",
    "len",
    "isEmpty",
    "contains",
    "toString",
    "sum",
    "count",
    "parse",
    "join",
    "collect",
    "toList",
    "forEach",
    "fold",
    "any",
    "all",
    "position",
    "push",
    "pop",
    "insert",
    "remove",
    "toUpper",
    "toLower",
    "startsWith",
    "endsWith",
    "eq",
    "cmp",
    "abs",
    "sqrt",
    "isSome",
    "isNone",
    "isOk",
    "isErr",
    "containsKey",
    "clear",
    "sort",
    "reverse",
];

/// Std methods that mutate their receiver.
pub(super) const STD_MUTATING: &[&str] = &[
    "push", "pop", "insert", "remove", "iterMut", "getMut", "clear", "sort", "reverse", "append",
    "extend", "truncate", "set", "swap", "retain",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum LoanKind {
    Shared,
    Mut,
    /// A borrow of a temporary, valid until the end of its statement.
    Temp,
}

#[derive(Clone)]
pub(super) struct Loan {
    /// The borrowed binding, absent for temporaries and external referents.
    pub(super) owner: Option<usize>,
    /// Restricts use of a reference holder while its reborrow is live.
    holder_only: bool,
    path: Vec<String>,
    kind: LoanKind,
    iterator_only: bool,
    view_role: ViewRole,
    at: Span,
}

#[derive(Default)]
pub(super) struct LoopLoanOrigins(HashSet<LoopLoanOrigin>);

#[derive(PartialEq, Eq, Hash)]
struct LoopLoanOrigin {
    holder: usize,
    owner: Option<Span>,
    path: Vec<String>,
    kind: LoanKind,
    holder_only: bool,
    iterator_only: bool,
    view_role: ViewRole,
    at: Span,
}

impl Loan {
    pub(super) fn lifetime_owner(&self) -> Option<usize> {
        self.owner.filter(|_| !self.holder_only)
    }

    pub(super) fn is_shared(&self) -> bool {
        self.kind == LoanKind::Shared
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Acc {
    Read,
    Write,
    Rebind,
    Move,
    Shared,
    Mut,
}

pub(super) struct Access {
    v: usize,
    path: Vec<String>,
    kind: Acc,
    node: SyntaxNode,
    /// Uses from here on come after this access.
    end: usize,
    /// Loans active here and the bindings holding them.
    active: Vec<(usize, Vec<usize>)>,
    /// Conditions reachable from this access on a fallthrough or continue path.
    condition_backedges: Vec<Span>,
}

/// Where a value's borrows come from.
#[derive(Clone, Debug)]
pub(super) enum Src {
    /// A new loan of a local place.
    Place(usize, Vec<String>, bool),
    /// Access through a reference holder, backed by a separate referent loan.
    Reborrow(usize, Vec<String>, bool),
    /// A loan held already.
    Loan(usize),
    /// A temporary borrowed by `&` or as a method receiver.
    Temp(Span),
    /// A borrow from outside the function (a borrow parameter).
    Ext,
    /// The outer result decides whether a source is a loan of the same
    /// Map view or an ordinary loan held by a derived value.
    ViewResult(Box<Src>, ViewRole),
    /// Mark whether a source is needed by the iterator, its items, or both.
    IteratorInput {
        source: Box<Src>,
        iterator_only: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ViewRole {
    // The depth counts List layers around the original Map view.
    MapView(usize),
    Derived,
}

/// A parameter's name and written type, as the slot its argument fills.
pub(super) type ParamSlot = (Option<String>, Option<SyntaxNode>);

#[derive(Clone, Debug)]
pub(super) struct MethodInfo {
    pub(super) params: Vec<ParamSlot>,
    pub(super) mode: SelfMode,
    pub(super) ret_carry: bool,
    pub(super) result_storage: Storage,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FnSig {
    /// Per parameter: name, `Some(mutable)` for a `&T`/`&mut T` type,
    /// and whether it is an `escaping fn`.
    pub(super) params: Vec<(Option<String>, Option<bool>, bool)>,
    pub(super) slots: Vec<ParamSlot>,
    pub(super) ret_carry: bool,
    pub(super) shared_result: bool,
    pub(super) generic_identity: bool,
    pub(super) result_storage: Storage,
}

impl FnSig {
    pub(super) fn generic_result_source(&self, call: &SyntaxNode) -> Option<SyntaxNode> {
        if !self.generic_identity {
            return None;
        }
        let args = child(call, K::ARG_LIST)?;
        let mut args = args.children();
        let arg = args.next()?;
        if arg.kind() != K::ARG || args.next().is_some() {
            return None;
        }
        if first_token(&arg, K::COLON).is_some()
            && !first_token(&arg, K::IDENT)
                .is_some_and(|name| Some(name.text()) == self.params[0].0.as_deref())
        {
            return None;
        }
        exprs(&arg).next()
    }
}

/// The per-function borrow records.
#[derive(Default)]
pub(super) struct Borrows {
    pub(super) loans: Vec<Loan>,
    /// Loans held by a String reference when its child was created. A later
    /// binding assignment does not give that child access to the new value.
    string_reborrow_parents: HashMap<usize, Vec<usize>>,
    /// Holder uses: binding, position, node and loans held at that use.
    pub(super) uses: Vec<(usize, Span, SyntaxNode, Vec<usize>)>,
    pub(super) accesses: Vec<Access>,
    /// Operands of the calls and literals being read, and the loans each
    /// keeps until its call or literal is complete.
    pub(super) operands: Vec<(usize, Vec<usize>)>,
    /// Receivers moved because their method is not known.
    pub(super) guessed_moves: HashSet<Span>,
    /// Where the next access takes place, if not at its own node.
    pub(super) access_end: Option<usize>,
    /// A holder outliving the owner of a loan it holds: holder, loan,
    /// end of the owner's scope.
    pub(super) escapes: Vec<(usize, usize, usize)>,
    /// The access kind for the next place use (`&x`, `x.push()`, `x = ..`).
    pub(super) next_acc: Option<Acc>,
    /// Expressions whose value the function returns.
    pub(super) returned: Vec<Span>,
    pub(super) ret_list: bool,
    /// The function returns a borrow-carrying type.
    pub(super) ret_carry: bool,
    /// The function returns a direct `&mut T`.
    pub(super) ret_exclusive: bool,
    /// Lambdas that escape the function (returned, stored in a struct,
    /// passed to an `escaping fn` parameter).
    pub(super) escaping_lambdas: Vec<Span>,
}

impl Borrows {
    pub(super) fn record_condition_backedge(
        &mut self,
        accesses: &std::collections::HashSet<usize>,
        first_access: usize,
        cond: &SyntaxNode,
    ) {
        for &id in accesses.iter().filter(|&&id| id >= first_access) {
            self.accesses[id].condition_backedges.push(span(cond));
        }
    }
}

/// Whether a written type is borrow-carrying (§7.2): a borrow, a slice,
/// `str`, a std iterator, a non-escaping function type, or a type
/// containing one (not counting an `escaping fn`'s own signature).
pub(crate) fn carrying(t: &SyntaxNode) -> bool {
    match t.kind() {
        K::REF_TYPE | K::SLICE_TYPE => true,
        K::FN_TYPE => first_token(t, K::ESCAPING_KW).is_none(),
        K::PATH_TYPE => {
            let head = super::path_head(t);
            head == "str"
                || head == "Iter"
                || child(t, K::GENERIC_ARGS)
                    .is_some_and(|g| g.children().any(|c| c.kind().is_type() && carrying(&c)))
        }
        _ => t.children().any(|c| c.kind().is_type() && carrying(&c)),
    }
}

/// The parameters of `f` but for `self`.
pub(super) fn param_slots(f: &SyntaxNode, pkg: &Pkg) -> Vec<ParamSlot> {
    child(f, K::PARAM_LIST)
        .into_iter()
        .flat_map(|l| l.children().filter(|p| p.kind() == K::PARAM))
        .map(|p| {
            let name = child(&p, K::IDENT_PAT).and_then(|i| first_token(&i, K::IDENT));
            let ty = super::param_type(&p).map(|t| pkg.expand(&t));
            (name.map(|t| t.text().to_string()), ty)
        })
        .collect()
}

pub(super) fn fn_sig(f: &SyntaxNode, shadowed: &HashSet<String>, pkg: &Pkg) -> FnSig {
    let ret_written = ret_type(f).map(|t| pkg.expand(&t));
    let params = child(f, K::PARAM_LIST)
        .map(|l| {
            l.children()
                .filter(|p| p.kind() == K::PARAM)
                .map(|p| {
                    let name = child(&p, K::IDENT_PAT)
                        .and_then(|i| first_token(&i, K::IDENT))
                        .map(|t| t.text().to_string());
                    let t = super::param_type(&p).map(|t| pkg.expand(&t));
                    let r = t
                        .as_ref()
                        .filter(|t| t.kind() == K::REF_TYPE)
                        .map(|t| first_token(t, K::AMP_MUT).is_some());
                    let esc = t.as_ref().is_some_and(|t| {
                        t.kind() == K::FN_TYPE && first_token(t, K::ESCAPING_KW).is_some()
                    });
                    (name, r, esc)
                })
                .collect()
        })
        .unwrap_or_default();
    let shared_result = ret_written.as_ref().is_some_and(|t| {
        t.kind() == K::REF_TYPE && super::ref_access(t) == Some(BorrowAccess::Shared)
    });
    let generic_identity = ret_type(f).is_some_and(|ret| {
        let head = super::path_head(&ret);
        ret.kind() == K::PATH_TYPE
            && child(&ret, K::GENERIC_ARGS).is_none()
            && super::generic_in_scope(&ret, &head)
            && child(f, K::PARAM_LIST).is_some_and(|list| {
                let mut params = list.children().filter(|p| p.kind() == K::PARAM);
                params
                    .next()
                    .and_then(|p| super::param_type(&p))
                    .is_some_and(|ty| {
                        ty.kind() == K::PATH_TYPE
                            && child(&ty, K::GENERIC_ARGS).is_none()
                            && super::path_head(&ty) == head
                    })
                    && params.next().is_none()
            })
    });
    FnSig {
        shared_result,
        generic_identity,
        params,
        slots: param_slots(f, pkg),
        ret_carry: ret_written.as_ref().is_some_and(carrying),
        result_storage: ret_written
            .as_ref()
            .map_or(Storage::Unknown, |ty| Storage::written(ty, shadowed)),
    }
}

/// The expressions whose value a block or branch yields.
pub(crate) fn tails(e: &SyntaxNode, out: &mut Vec<SyntaxNode>) {
    let e = strip_parens(e);
    match e.kind() {
        K::BLOCK => {
            if let Some(last) = e.children().last() {
                if last.kind() == K::EXPR_STMT {
                    if let Some(x) = exprs(&last).next() {
                        tails(&x, out);
                    }
                } else if is_expr(last.kind()) {
                    tails(&last, out);
                }
            }
        }
        K::IF_EXPR => {
            for c in e.children() {
                if matches!(c.kind(), K::BLOCK | K::IF_EXPR) {
                    tails(&c, out);
                }
            }
        }
        K::MATCH_EXPR => {
            for arm in e.children().filter(|c| c.kind() == K::MATCH_ARM) {
                if let Some(x) = arm.children().filter(|c| is_expr(c.kind())).last() {
                    tails(&x, out);
                }
            }
        }
        K::RETURN_EXPR => {}
        _ => out.push(e),
    }
}

fn overlap(a: &[String], b: &[String]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn is_loop(k: K) -> bool {
    matches!(k, K::FOR_EXPR | K::WHILE_EXPR | K::LOOP_EXPR)
}

fn contains(n: &SyntaxNode, s: &Span) -> bool {
    let r = n.text_range();
    usize::from(r.start()) <= s.start && s.end <= usize::from(r.end())
}

/// `p` and `u` lie in different branches of one `if` or `match`.
fn exclusive(p: &SyntaxNode, u: &SyntaxNode) -> bool {
    let us = span(u);
    let Some(lca) = p.ancestors().find(|a| contains(a, &us)) else {
        return false;
    };
    let ps = span(p);
    let side = |s: &Span| lca.children().find(|c| contains(c, s));
    let (Some(cp), Some(cu)) = (side(&ps), side(&us)) else {
        return false;
    };
    if cp == cu {
        return false;
    }
    match lca.kind() {
        K::IF_EXPR => {
            matches!(cp.kind(), K::BLOCK | K::IF_EXPR) && matches!(cu.kind(), K::BLOCK | K::IF_EXPR)
        }
        K::MATCH_EXPR => cp.kind() == K::MATCH_ARM && cu.kind() == K::MATCH_ARM,
        _ => false,
    }
}

/// An argument uses `place`, the receiver of its call, in a way that the
/// receiver's borrow for the call excludes (spec §7.4).
pub(super) fn receiver_conflict(
    verb: &str,
    place: &str,
    mutable: bool,
    receiver: Span,
    at: Span,
) -> Diagnostic {
    let (code, how, rule) = if mutable {
        (
            "E0708",
            "mutably borrowed",
            "an argument may not keep a borrow of it or move it",
        )
    } else {
        ("E0709", "borrowed", "an argument may not mutate or move it")
    };
    Diagnostic::error(
        code,
        format!("cannot {verb} `{place}` while it is {how} for this call"),
        at,
    )
    .with_label(receiver, format!("`{place}` {how} here"))
    .with_note(format!(
        "a method receiver is borrowed for the call, so {rule} (spec §7.4)"
    ))
}

/// A use at `u` can follow the point `p`: later on some path, or on the
/// next iteration of a loop entered after `decl`.
fn reaches(a: &Access, u: &Span, unode: &SyntaxNode, decl: &Span) -> bool {
    let p = &a.node;
    if u.start >= a.end && !exclusive(p, unode) {
        return true;
    }
    p.ancestors()
        .filter(|a| a.kind() == K::BLOCK && a.parent().is_some_and(|l| is_loop(l.kind())))
        .any(|body| {
            let lp = body.parent().expect("loop body");
            let condition = child(&lp, K::LET_COND);
            (contains(&body, u)
                || condition
                    .as_ref()
                    .is_some_and(|c| contains(c, u) && a.condition_backedges.contains(&span(c))))
                && !contains(&body, decl)
                && !condition.is_some_and(|c| contains(&c, decl))
        })
}

impl Src {
    pub(super) fn is_shared(&self, loans: &[Loan]) -> bool {
        match self.iterator_role().0 {
            Src::Loan(id) => loans[*id].is_shared(),
            Src::Place(_, _, mutable) | Src::Reborrow(_, _, mutable) => !mutable,
            _ => false,
        }
    }

    /// Strip all composed roles without losing the underlying loan.
    /// The outer operation decides whether its item needs this source.
    fn iterator_role(&self) -> (&Src, Option<bool>) {
        let (source, role, _) = self.source_roles();
        (source, role)
    }

    fn source_roles(&self) -> (&Src, Option<bool>, Option<ViewRole>) {
        let mut src = self;
        let mut role = None;
        let mut view_role = None;
        loop {
            match src {
                Src::IteratorInput {
                    source,
                    iterator_only,
                } => {
                    role.get_or_insert(*iterator_only);
                    src = source;
                }
                Src::ViewResult(source, result_role) => {
                    view_role.get_or_insert(*result_role);
                    src = source;
                }
                _ => return (src, role, view_role),
            }
        }
    }

    fn iterator_only(self) -> Src {
        Src::IteratorInput {
            source: Box::new(self),
            iterator_only: true,
        }
    }
}

impl Mover<'_> {
    /// A loan of this reference binding only restricts access through it.
    fn reference_holder(&self, v: usize) -> bool {
        self.vars[v].borrow
            || self.vars[v].storage.is_reference()
            || self
                .facts
                .inferred_reference_bindings
                .contains(&self.vars[v].decl)
    }

    fn holder_source(&self, v: usize, path: Vec<String>, mutable: bool) -> Src {
        // Only positive reference evidence makes this a reborrow. An
        // aggregate can carry loans independently of its own storage.
        if self.reference_holder(v) {
            Src::Reborrow(v, path, mutable)
        } else {
            Src::Place(v, path, mutable)
        }
    }

    /// The loans `v` holds, from the current state or, inside a lambda,
    /// the state around it.
    pub(super) fn holds_of(&self, v: usize) -> Vec<usize> {
        let mut out: Vec<usize> = self.state.holds.get(&v).cloned().unwrap_or_default();
        for l in &self.lambdas {
            if let Some(h) = l.outer.holds.get(&v) {
                for x in h {
                    if !out.contains(x) {
                        out.push(*x);
                    }
                }
            }
        }
        out
    }

    /// `v` is a borrow: declared as one, or holding loans.
    pub(super) fn borrowish(&self, v: usize) -> bool {
        self.vars[v].borrow || self.vars[v].carry || !self.holds_of(v).is_empty()
    }

    /// The loans active now that an access of `kind` to `v` may conflict
    /// with, with their holders.
    fn active(&self, v: usize, kind: Acc) -> Vec<(usize, Vec<usize>)> {
        let mut map: HashMap<usize, Vec<usize>> = HashMap::new();
        let states = std::iter::once(&self.state).chain(self.lambdas.iter().map(|l| &l.outer));
        let operands = self.bw.operands.iter().map(|(h, ls)| (h, ls));
        for (h, ls) in states.flat_map(|s| &s.holds).chain(operands) {
            for l in ls {
                let loan = &self.bw.loans[*l];
                if loan.owner != Some(v)
                    || loan.kind != LoanKind::Mut && matches!(kind, Acc::Read | Acc::Shared)
                {
                    continue;
                }
                let e = map.entry(*l).or_default();
                if !e.contains(h) {
                    e.push(*h);
                }
            }
        }
        let mut v: Vec<_> = map.into_iter().collect();
        v.sort_by_key(|x| x.0);
        v
    }

    /// Record an access to a place.
    pub(super) fn access(&mut self, v: usize, path: Vec<String>, kind: Acc, node: &SyntaxNode) {
        if self.state.dead {
            return;
        }
        let source = self.collection_alias_source(v);
        let active = self.active(source, kind);
        if active.is_empty() {
            return;
        }
        if self.cx.loops.iter().any(|l| l.tracks_condition) {
            self.state.condition_accesses.insert(self.bw.accesses.len());
        }
        let mut active = active;
        if !self.bw.string_reborrow_parents.is_empty() {
            let current = self.holds_of(v);
            active.retain(|(loan, _)| {
                self.bw.loans[*loan].owner != Some(v)
                    || self
                        .bw
                        .string_reborrow_parents
                        .get(loan)
                        .is_none_or(|parent| {
                            kind != Acc::Rebind && parent.iter().any(|id| current.contains(id))
                        })
            });
        }
        self.bw.accesses.push(Access {
            v: source,
            path,
            kind,
            node: node.clone(),
            end: self.bw.access_end.unwrap_or_else(|| span(node).end),
            active,
            condition_backedges: Vec::new(),
        });
    }

    /// Record a holder use for liveness and check whether a loan it carries
    /// has outlived its owner or temporary.
    pub(super) fn holder_use(&mut self, v: usize, at: &SyntaxNode) {
        let held = self.holds_of(v);
        self.bw.uses.push((v, span(at), at.clone(), held.clone()));
        if !self.state.dead {
            for &l in &held {
                let end = std::iter::once(&self.state)
                    .chain(self.lambdas.iter().map(|lambda| &lambda.outer))
                    .filter(|state| state.holds.get(&v).is_some_and(|loans| loans.contains(&l)))
                    .find_map(|state| state.expired_loans.get(&l).copied());
                if let Some(end) = end {
                    if let Some(d) = self.scope_escape(v, &self.bw.loans[l], end, span(at)) {
                        self.push(d);
                    }
                }
            }
        }
        let temp = held
            .into_iter()
            .find(|l| self.bw.loans[*l].kind == LoanKind::Temp);
        if let Some(l) = temp {
            let name = self.vars[v].name.clone();
            let d = Diagnostic::error(
                "E0713",
                format!("`{name}` borrows a temporary that was dropped at the end of its statement"),
                span(at),
            )
            .with_label(self.bw.loans[l].at.clone(), "temporary borrowed here")
            .with_note("a borrow of a temporary lasts until the end of the enclosing statement; there is no lifetime extension (spec §7.2)")
            .with_note("fix: bind the temporary to a local first, then borrow the local");
            self.push(d);
        }
    }

    /// The place `&e` borrows: a binding and field path, cut at the first
    /// index (an index borrows its whole collection, §7.4).
    pub(super) fn borrow_place(&self, e: &SyntaxNode) -> Option<(usize, Vec<String>)> {
        let e = strip_parens(e);
        if let Some(p) = self.place(&e) {
            return Some(p);
        }
        match e.kind() {
            K::FIELD_EXPR | K::INDEX_EXPR => self.borrow_place(&exprs(&e).next()?),
            _ => None,
        }
    }

    /// Borrowing `e` (explicitly or as a method receiver).
    pub(super) fn borrow_of(&self, e: &SyntaxNode, mutable: bool) -> Vec<Src> {
        let e = strip_parens(e);
        if let Some((v, f)) = self.borrow_place(&e) {
            let held = self.holds_of(v);
            if !held.is_empty() {
                // Keep the contained loans and record access to the holder.
                let mut out: Vec<Src> = held.into_iter().map(Src::Loan).collect();
                out.push(self.holder_source(v, f, mutable));
                return out;
            }
            if self.reference_holder(v) {
                if self.iterator_view_access(&e) == Some(BorrowAccess::Exclusive) {
                    // The external referent has no local source loan, but a
                    // child view still restricts its checked parent holder.
                    return vec![Src::Ext, self.holder_source(v, f, mutable)];
                }
                return vec![Src::Ext];
            }
            return vec![self.holder_source(v, f, mutable)];
        }
        if e.kind() == K::LITERAL && e.text().to_string().trim_start().starts_with('"') {
            return vec![Src::Ext];
        }
        if e.kind() == K::PATH_EXPR {
            // A constant or function: static.
            return vec![Src::Ext];
        }
        let s = self.srcs(&e);
        if s.is_empty() {
            vec![Src::Temp(span(&e))]
        } else {
            s
        }
    }

    /// Require a whole-local loan or a reborrow of one such loan.
    pub(super) fn proves_option_match_source(
        &self,
        sources: &[Src],
        mutable: bool,
        reborrow: bool,
        external: bool,
    ) -> bool {
        let live = |v| !self.captured(v) && !self.state.slots.contains_key(&v);
        match sources {
            [Src::Place(v, path, m)] if !reborrow => {
                path.is_empty() && *m == mutable && live(*v) && (!mutable || self.vars[*v].mutable)
            }
            [Src::Loan(id), Src::Reborrow(holder, path, m)] if reborrow => {
                let loan = &self.bw.loans[*id];
                path.is_empty()
                    && *m == mutable
                    && live(*holder)
                    && !self.state.expired_loans.contains_key(id)
                    && loan.path.is_empty()
                    && !loan.iterator_only
                    && (loan.owner.is_some_and(|v| {
                        live(v)
                            && match loan.kind {
                                LoanKind::Mut => self.vars[v].mutable,
                                LoanKind::Shared => !mutable,
                                LoanKind::Temp => false,
                            }
                    }) || (external
                        && loan.owner.is_none()
                        && !loan.holder_only
                        && match loan.kind {
                            LoanKind::Mut => true,
                            LoanKind::Shared => !mutable,
                            LoanKind::Temp => false,
                        }))
            }
            _ => false,
        }
    }

    /// A by-value option pattern transfers the payload loan, without
    /// borrowing the enum holder. A mutable loan can back a shared view.
    pub(super) fn proves_option_payload_source(&self, sources: &[Src], mutable: bool) -> bool {
        let [Src::Loan(id)] = sources else {
            return false;
        };
        let loan = &self.bw.loans[*id];
        loan.path.is_empty()
            && !loan.iterator_only
            && !self.state.expired_loans.contains_key(id)
            && loan.owner.is_some_and(|v| {
                !self.captured(v)
                    && !self.state.slots.contains_key(&v)
                    && match loan.kind {
                        LoanKind::Mut => self.vars[v].mutable,
                        LoanKind::Shared => !mutable,
                        LoanKind::Temp => false,
                    }
            })
    }

    /// Checked call results can retain external and existing loans as well as
    /// the places borrowed by arguments in a direct scrutinee.
    pub(super) fn proves_option_call_sources(&self, sources: &[Src]) -> bool {
        let live = |v| !self.captured(v) && !self.state.slots.contains_key(&v);
        !sources.is_empty()
            && sources.iter().all(|source| match source {
                Src::Loan(id) => {
                    let loan = &self.bw.loans[*id];
                    loan.kind != LoanKind::Temp
                        && !loan.iterator_only
                        && !self.state.expired_loans.contains_key(id)
                        && loan.owner.is_none_or(live)
                }
                Src::Place(v, _, _) | Src::Reborrow(v, _, _) => live(*v),
                Src::Ext => true,
                _ => false,
            })
    }

    /// What the value of `e` borrows.
    pub(super) fn srcs(&self, e: &SyntaxNode) -> Vec<Src> {
        let e = strip_parens(e);
        if let Some(access) = self.string_assignment_access(&e) {
            return self.borrow_of(&e, access == BorrowAccess::Exclusive);
        }
        if self.facts.scalar_reference_reads.contains(&span(&e)) {
            return Vec::new();
        }
        if matches!(
            self.facts.tuple_field_storage.get(&span(&e)),
            Some(Storage::IteratorView(_))
        ) {
            if let Some(tuple) = exprs(&e).next() {
                return self.srcs(&tuple);
            }
        }
        if let Some((v, f)) = self.place(&e) {
            // A field read through a borrow is owned (fields hold no
            // borrows, §7.2). An iterator in a tuple can still carry the
            // tuple binding's retained source loans.
            if !f.is_empty() && !self.iterator_storage(&e) {
                return Vec::new();
            }
            let held = self.holds_of(v);
            if !held.is_empty() {
                return held.into_iter().map(Src::Loan).collect();
            }
            if self.vars[v].borrow || self.vars[v].carry {
                return vec![Src::Ext];
            }
            return Vec::new();
        }
        match e.kind() {
            K::PREFIX_EXPR => {
                let inner = exprs(&e).next();
                if let Some(i) = inner {
                    if first_token(&e, K::AMP_MUT).is_some() {
                        return self.borrow_of(&i, true);
                    }
                    if first_token(&e, K::AMP).is_some() {
                        return self.borrow_of(&i, false);
                    }
                    if first_token(&e, K::TRY_KW).is_some() {
                        return self.srcs(&i);
                    }
                }
                Vec::new()
            }
            K::CALL_EXPR => {
                let mut sources = self.call_srcs(&e);
                if let Some(returned) = self.view_callback_sources.get(&span(&e)) {
                    let method = exprs(&e)
                        .next()
                        .and_then(|callee| super::last_ident(&callee));
                    sources.extend(returned.iter().filter_map(|source| {
                        match (method.as_deref(), self.view_role(source)) {
                            (_, ViewRole::Derived) | (Some("flatMap"), ViewRole::MapView(0)) => {
                                None
                            }
                            (Some("reduce" | "unwrapOrElse" | "flatMap"), _) => {
                                Some(source.clone())
                            }
                            _ => Some(self.contained_view(source.clone())),
                        }
                    }));
                }
                sources
            }
            K::UNWRAP_EXPR | K::CAST_EXPR | K::TUPLE_EXPR | K::STRUCT_LIT | K::LIST_EXPR => {
                let mut out = Vec::new();
                for c in e.descendants().filter(|d| {
                    d.parent().as_ref() == Some(&e)
                        || d.parent().is_some_and(|p| {
                            matches!(p.kind(), K::FIELD_INIT | K::SPREAD)
                                && p.parent().as_ref() == Some(&e)
                        })
                }) {
                    if is_expr(c.kind()) {
                        let sources = self.srcs(&c);
                        if e.kind() == K::LIST_EXPR {
                            out.extend(
                                sources
                                    .into_iter()
                                    .map(|source| self.contained_view(source)),
                            );
                        } else {
                            out.extend(sources);
                        }
                    }
                }
                out
            }
            K::CATCH_EXPR => {
                let mut out = Vec::new();
                for c in exprs(&e) {
                    out.extend(self.srcs(&c));
                }
                if let Some(h) = child(&e, K::CATCH_HANDLER) {
                    for c in exprs(&h) {
                        out.extend(self.srcs(&c));
                    }
                }
                out
            }
            K::LAMBDA => self.lambda_srcs(&e),
            K::IF_EXPR | K::MATCH_EXPR | K::BLOCK => self
                .branch_sources
                .get(&span(&e))
                .cloned()
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn args_srcs(&self, call: &SyntaxNode) -> Vec<Src> {
        let mut out = Vec::new();
        if let Some(args) = child(call, K::ARG_LIST) {
            for a in args.children().filter(|c| c.kind() == K::ARG) {
                if let Some(x) = exprs(&a).next() {
                    out.extend(self.srcs(&x));
                }
            }
        }
        out
    }

    /// An unresolved result can carry a borrow from its arguments or callable
    /// even when the regular signature-based source analysis found none.
    pub(super) fn fallback_result_srcs(&self, call: &SyntaxNode) -> Vec<Src> {
        let call = strip_parens(call);
        if call.kind() != K::CALL_EXPR
            || self.facts.owned_call_results.contains(&span(&call))
            || self.facts.option_call_results.contains_key(&span(&call))
        {
            return Vec::new();
        }
        let Some(callee) = exprs(&call).next() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if strip_parens(&callee).kind() == K::PATH_EXPR && self.place(&callee).is_some() {
            out.extend(self.srcs(&callee));
            out.extend(self.args_srcs(&call));
        } else if self.call_srcs(&call).is_empty() {
            out.extend(self.args_srcs(&call));
        }
        if let Some(args) = child(&call, K::ARG_LIST) {
            for arg in args.children().filter_map(|arg| exprs(&arg).next()) {
                out.extend(self.fallback_result_srcs(&arg));
            }
        }
        out
    }

    pub(super) fn has_shared_receiver_loan(
        &self,
        recv: &SyntaxNode,
        method: &str,
        call: &SyntaxNode,
    ) -> bool {
        if let Some(&access) = self.facts.checked_string_results.get(&span(call)) {
            return access == Some(BorrowAccess::Shared);
        }
        if self.facts.split_calls.contains(&span(call))
            || self.facts.checked_map_views.contains(&span(call))
        {
            return true;
        }
        if let Some(info) = self.method_info(recv, method) {
            return info.ret_carry && info.mode == SelfMode::Shared;
        }
        BORROW_RESULT.contains(&method) && !matches!(method, "iterMut" | "getMut")
    }

    /// A List method can borrow inputs without returning the same Map view.
    /// Keep the regular loans, and keep any view that is itself a stored item.
    fn list_input_sources(&self, sources: Vec<Src>) -> Vec<Src> {
        sources
            .into_iter()
            .map(|source| {
                if self.view_role(&source) == ViewRole::MapView(0) {
                    Src::ViewResult(Box::new(source), ViewRole::Derived)
                } else {
                    source
                }
            })
            .collect()
    }

    fn ordinary_sources(&self, mut sources: Vec<Src>) -> Vec<Src> {
        for source in &mut sources {
            if self.is_map_view_source(source) {
                *source = Src::ViewResult(Box::new(source.clone()), ViewRole::Derived);
            }
        }
        sources
    }

    fn list_argument_sources(&self, call: &SyntaxNode) -> Vec<Src> {
        child(call, K::ARG_LIST)
            .into_iter()
            .flat_map(|args| args.children().filter(|arg| arg.kind() == K::ARG))
            .filter_map(|arg| exprs(&arg).next())
            .flat_map(|arg| {
                let sources = self.srcs(&arg);
                if strip_parens(&arg).kind() == K::LAMBDA {
                    // Captures are loans of inputs, independent of the values returned.
                    self.ordinary_sources(sources)
                } else {
                    self.list_input_sources(sources)
                }
            })
            .collect()
    }

    fn contained_view(&self, source: Src) -> Src {
        if let ViewRole::MapView(depth) = self.view_role(&source) {
            Src::ViewResult(Box::new(source), ViewRole::MapView(depth + 1))
        } else {
            source
        }
    }

    pub(super) fn list_view_items(&self, receiver: &SyntaxNode) -> Vec<Src> {
        self.srcs(receiver)
            .into_iter()
            .filter_map(|source| match self.view_role(&source) {
                ViewRole::MapView(depth) if depth > 0 => Some(Src::ViewResult(
                    Box::new(source),
                    ViewRole::MapView(depth - 1),
                )),
                _ => None,
            })
            .collect()
    }

    fn list_payload_sources(&self, sources: Vec<Src>) -> Vec<Src> {
        sources
            .into_iter()
            .map(|source| match self.view_role(&source) {
                ViewRole::MapView(depth) if depth > 0 => {
                    Src::ViewResult(Box::new(source), ViewRole::MapView(depth - 1))
                }
                _ => source,
            })
            .collect()
    }

    fn call_srcs(&self, e: &SyntaxNode) -> Vec<Src> {
        if let Some(recv) = self.option_unwrap_receiver(e) {
            return self.srcs(&recv);
        }
        if let Some(result) = self.facts.option_call_results.get(&span(e)) {
            let Some(arg) = result.source_arg(e) else {
                return Vec::new();
            };
            let sources = self.fn_call_arg_srcs(&arg, result.source_mutable);
            return if sources.is_empty() {
                self.fallback_result_srcs(&arg)
            } else {
                sources
            };
        }
        let Some(callee) = exprs(e).next().map(|c| strip_parens(&c)) else {
            return Vec::new();
        };
        match callee.kind() {
            K::FIELD_EXPR if self.module_fn(&callee).is_some() => {
                let name = self.module_fn(&callee).unwrap_or_default();
                self.fn_call_srcs(&name, e)
            }
            K::FIELD_EXPR => {
                let Some(recv) = exprs(&callee).next() else {
                    return Vec::new();
                };
                if let Some(&access) = self.facts.checked_string_results.get(&span(e)) {
                    return if access == Some(BorrowAccess::Shared) {
                        self.borrow_of(&recv, false)
                    } else {
                        Vec::new()
                    };
                }
                if let Some(result) = self.facts.method_ref_results.get(&span(e)) {
                    let mut out = self.borrow_of(&recv, result.mode == SelfMode::Mut);
                    out.extend(self.args_srcs(e));
                    return out;
                }
                let Some(m) = super::last_ident(&callee) else {
                    return Vec::new();
                };
                let list = self.facts.list_method_callees.contains(&span(&callee));
                let maps_items =
                    list && matches!(m.as_str(), "map" | "flatMap" | "filterMap" | "reduce");
                let retains_payload = self.facts.list_payload_views.contains(&span(e));
                let receiver_sources = |sources| {
                    if maps_items {
                        self.ordinary_sources(sources)
                    } else if retains_payload {
                        self.list_payload_sources(sources)
                    } else if list {
                        self.list_input_sources(sources)
                    } else {
                        sources
                    }
                };
                let argument_sources = || {
                    if list {
                        self.list_argument_sources(e)
                    } else {
                        self.args_srcs(e)
                    }
                };
                // Exact standard resolution takes precedence over the
                // method-name fallback when a shared receiver has no owner fact.
                if self.facts.split_calls.contains(&span(e)) {
                    let mut out = self
                        .borrow_of(&recv, false)
                        .into_iter()
                        .map(|src| Src::IteratorInput {
                            source: Box::new(src),
                            iterator_only: false,
                        })
                        .collect::<Vec<_>>();
                    out.extend(self.args_srcs(e).into_iter().map(Src::iterator_only));
                    return out;
                }
                let checked_access = self.facts.checked_collection_receiver_access.get(&span(e));
                if (checked_access == Some(&BorrowAccess::Shared)
                    && self.facts.owned_call_results.contains(&span(e)))
                    || self.facts.option_predicate_calls.contains(&span(e))
                {
                    // A checked collection query returns an owned bool.
                    return Vec::new();
                }
                let lookup = self.facts.checked_collection_lookups.get(&span(e));
                if lookup == Some(&Storage::OwnedCopy) {
                    return Vec::new();
                }
                if let Some(access) = checked_access.or(match lookup {
                    Some(Storage::IteratorView(access)) => Some(access),
                    _ => None,
                }) {
                    let mutable = *access == BorrowAccess::Exclusive;
                    let mut sources = self.borrow_of(&recv, mutable);
                    if matches!(sources.as_slice(), [Src::Ext]) {
                        if let Some((holder, path)) = self.borrow_place(&recv) {
                            sources.push(self.holder_source(
                                self.collection_alias_source(holder),
                                path,
                                mutable,
                            ));
                        }
                    }
                    if self.facts.checked_map_views.contains(&span(e)) {
                        return sources
                            .into_iter()
                            .map(|source| Src::ViewResult(Box::new(source), ViewRole::MapView(0)))
                            .collect();
                    }
                    return receiver_sources(sources);
                }
                if lookup.is_some() {
                    return Vec::new();
                }
                if self.facts.iterator_producers.contains_key(&span(e)) {
                    return receiver_sources(self.borrow_of(&recv, false));
                }
                if let Some(storage) = self.extraction_storage(e, &callee, &recv, &m) {
                    let iterator = self.facts.checked_iterator_next.contains_key(&span(e))
                        || self.iterator_storage(&recv);
                    if !iterator {
                        if matches!(m.as_str(), "iter" | "iterMut" | "first" | "last" | "find") {
                            return receiver_sources(self.borrow_of(&recv, m == "iterMut"));
                        }
                        if let Some(result) = self.map_results.get(&span(e)) {
                            return result.sources.clone();
                        }
                    }
                    if iterator && matches!(storage, Storage::Option(_)) {
                        if matches!(storage, Storage::Option(payload) if payload.owned_iterator_item())
                        {
                            return Vec::new();
                        }
                        return self.iterator_item_srcs(&self.srcs(&recv));
                    }
                    let mut out = receiver_sources(self.srcs(&recv));
                    if iterator {
                        if let Some(result) = self.map_results.get(&span(e)) {
                            if !result.escaping
                                && result
                                    .storage
                                    .as_ref()
                                    .is_some_and(|storage| *storage != Storage::Unknown)
                            {
                                return out
                                    .into_iter()
                                    .chain(argument_sources())
                                    .map(Src::iterator_only)
                                    .chain(result.sources.iter().cloned())
                                    .collect();
                            }
                        }
                        if matches!(m.as_str(), "copied" | "cloned") {
                            return out.into_iter().map(Src::iterator_only).collect();
                        }
                    }
                    let args = argument_sources();
                    if iterator
                        && matches!(m.as_str(), "filter" | "takeWhile" | "skipWhile" | "inspect")
                    {
                        out.extend(args.into_iter().map(Src::iterator_only));
                    } else {
                        out.extend(args);
                    }
                    return out;
                }
                let pass_through = self.facts.pass_through_calls.contains(&span(e));
                if let Some(info) = self.method_info(&recv, &m).filter(|_| !pass_through) {
                    if !info.ret_carry {
                        return Vec::new();
                    }
                    let mut out = if info.mode == SelfMode::Value {
                        self.srcs(&recv)
                    } else {
                        self.borrow_of(&recv, info.mode == SelfMode::Mut)
                    };
                    out.extend(argument_sources());
                    return out;
                }
                if self.facts.string_view_filters.contains(&span(e)) {
                    let mut out = receiver_sources(self.srcs(&recv));
                    out.extend(argument_sources().into_iter().map(Src::iterator_only));
                    return out;
                }
                if BORROW_RESULT.contains(&m.as_str()) {
                    let mutable = matches!(m.as_str(), "iterMut" | "getMut");
                    return receiver_sources(self.borrow_of(&recv, mutable));
                }
                if pass_through || PASS_THROUGH.contains(&m.as_str()) {
                    let mut out = receiver_sources(self.srcs(&recv));
                    out.extend(argument_sources());
                    return out;
                }
                if OWNED_RESULT.contains(&m.as_str()) {
                    return Vec::new();
                }
                // A method the checker does not know may return a borrow
                // of its receiver: assume it does.
                let mut sources = receiver_sources(self.borrow_of(&recv, false));
                if list && m == "concat" {
                    sources.extend(
                        argument_sources().into_iter().filter(|source| {
                            matches!(self.view_role(source), ViewRole::MapView(1..))
                        }),
                    );
                }
                sources
            }
            K::PATH_EXPR if self.place(&callee).is_none() => {
                let name = callee.text().to_string().trim().to_string();
                self.fn_call_srcs(&name, e)
            }
            _ => Vec::new(),
        }
    }

    fn fn_call_arg_srcs(&self, arg: &SyntaxNode, mutable: bool) -> Vec<Src> {
        if self
            .facts
            .scalar_reference_reads
            .contains(&span(&strip_parens(arg)))
        {
            return Vec::new();
        }
        let mut srcs = self.srcs(arg);
        // Reborrow the holder itself as long as the result is live.
        if let Some((v, path)) = self.place(arg) {
            if path.is_empty() && !self.holds_of(v).is_empty() {
                srcs.insert(0, self.holder_source(v, Vec::new(), mutable));
            }
        }
        srcs
    }

    /// What a call of the named function `name` holds.
    fn fn_call_srcs(&self, name: &str, e: &SyntaxNode) -> Vec<Src> {
        {
            {
                match self.sigs.get(name) {
                    Some(sig) if sig.generic_identity => sig
                        .generic_result_source(e)
                        .map_or_else(Vec::new, |arg| self.fn_call_arg_srcs(&arg, false)),
                    Some(sig) if !sig.ret_carry => Vec::new(),
                    // A function returning a borrow is tied to its borrow
                    // argument (§7.3); a constructor such as `Some(&x)`
                    // holds what its arguments borrow.
                    Some(sig) => {
                        let mut out = Vec::new();
                        if let Some(args) = child(e, K::ARG_LIST) {
                            for (i, a) in args.children().filter(|c| c.kind() == K::ARG).enumerate()
                            {
                                let Some(x) = exprs(&a).next() else { continue };
                                let slot = self
                                    .facts
                                    .named_call_arg_slots
                                    .get(&span(&a))
                                    .copied()
                                    .unwrap_or(i);
                                let mutable =
                                    sig.params.get(slot).and_then(|p| p.1).unwrap_or(false);
                                out.extend(self.fn_call_arg_srcs(&x, mutable));
                            }
                        }
                        out
                    }
                    None => self.args_srcs(e),
                }
            }
        }
    }

    /// A lambda borrows the outer locals it refers to (§7.2): mutably the
    /// ones it assigns to or calls a mutating method on.
    fn lambda_srcs(&self, e: &SyntaxNode) -> Vec<Src> {
        self.lambda_captures(e)
            .into_iter()
            .flat_map(|(place, mutable)| self.borrow_of(&place, mutable))
            .map(|source| match source {
                // A capture keeps the binding itself available to the closure.
                Src::Reborrow(v, path, mutable) => Src::Place(v, path, mutable),
                source => source,
            })
            .collect()
    }

    pub(super) fn lambda_captures(&self, e: &SyntaxNode) -> Vec<(SyntaxNode, bool)> {
        // An escaping lambda owns its captures (E0705 guards the rest).
        if self.bw.escaping_lambdas.contains(&span(e)) {
            return Vec::new();
        }
        let mut inner: Vec<String> = Vec::new();
        for d in e.descendants() {
            if matches!(
                d.kind(),
                K::LAMBDA_PARAM
                    | K::LET_STMT
                    | K::VAR_STMT
                    | K::FOR_EXPR
                    | K::MATCH_ARM
                    | K::LET_COND
            ) {
                for t in self.pattern_binders(&d) {
                    inner.push(t.text().to_string());
                }
            }
        }
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for d in e.descendants().filter(|d| d.kind() == K::PATH_EXPR) {
            let Some((v, _)) = self.place(&d) else {
                continue;
            };
            if inner.contains(&self.vars[v].name) || seen.contains(&v) {
                continue;
            }
            seen.push(v);
            out.push((d, self.mutated(e, v).next().is_some()));
        }
        out
    }

    /// Whether the lambda `e` changes the place `v.path` outside it.
    pub(super) fn lambda_mutates(&self, e: &SyntaxNode, v: usize, path: &[String]) -> bool {
        self.lambda_captures(e)
            .iter()
            .any(|(place, mutable)| *mutable && self.place(place).is_some_and(|(w, _)| w == v))
            && self.mutated(e, v).any(|p| overlap(&p, path))
    }

    /// The parts of `v` that `e` assigns to, borrows mutably or calls a
    /// mutating method on.
    fn mutated<'a>(&'a self, e: &SyntaxNode, v: usize) -> impl Iterator<Item = Vec<String>> + 'a {
        e.descendants().filter_map(move |x| {
            let target = match x.kind() {
                K::ASSIGN_STMT => exprs(&x).next(),
                K::PREFIX_EXPR if super::ref_access(&x) == Some(BorrowAccess::Exclusive) => {
                    exprs(&x).next()
                }
                K::CALL_EXPR => exprs(&x)
                    .next()
                    .filter(|c| c.kind() == K::FIELD_EXPR)
                    .filter(|c| {
                        super::last_ident(c)
                            .is_some_and(|m| exprs(c).next().is_some_and(|r| self.mutates(&r, &m)))
                    })
                    .and_then(|c| exprs(&c).next()),
                _ => None,
            };
            let (w, path) = self.borrow_place(&target?)?;
            (w == v).then_some(path)
        })
    }

    /// A user-declared method for this receiver: by its type, else by
    /// name when every declaration agrees enough to be safe.
    pub(super) fn method_info(&self, recv: &SyntaxNode, m: &str) -> Option<MethodInfo> {
        match self.recv_owner(recv) {
            Some(Owner::Named(t)) => self.method_infos.get(&(t, m.to_string())).cloned(),
            Some(Owner::Std | Owner::StdIter) => None,
            Some(Owner::Cap) => Some(MethodInfo {
                params: Vec::new(),
                mode: SelfMode::Value,
                ret_carry: false,
                result_storage: Storage::Unknown,
            }),
            None => {
                let all = self.method_names.get(m)?;
                Some(MethodInfo {
                    params: Vec::new(),
                    mode: if all.iter().any(|i| i.mode == SelfMode::Mut) {
                        SelfMode::Mut
                    } else if all.iter().any(|i| i.mode == SelfMode::Shared) {
                        SelfMode::Shared
                    } else {
                        SelfMode::Value
                    },
                    ret_carry: all.iter().any(|i| i.ret_carry),
                    result_storage: Storage::Unknown,
                })
            }
        }
    }

    /// Whether calling `m` on `recv` (not by value) mutates it.
    pub(super) fn mutates(&self, recv: &SyntaxNode, m: &str) -> bool {
        match self.method_info(recv, m) {
            Some(i) => i.mode == SelfMode::Mut,
            None => STD_MUTATING.contains(&m),
        }
    }

    pub(super) fn iterator_item_srcs(&self, srcs: &[Src]) -> Vec<Src> {
        srcs.iter()
            .filter(|src| {
                let (source, role) = src.iterator_role();
                !role.unwrap_or_else(|| match source {
                    Src::Loan(id) => self.bw.loans[*id].iterator_only,
                    _ => false,
                })
            })
            .cloned()
            .collect()
    }

    /// Keep the external referent through aliases and create ordinary local
    /// holder loans when the view is reborrowed.
    pub(super) fn hold_external_reference(&mut self, h: usize, mutable: bool, at: Span) {
        let id = self.bw.loans.len();
        self.bw.loans.push(Loan {
            owner: None,
            holder_only: false,
            path: Vec::new(),
            kind: if mutable {
                LoanKind::Mut
            } else {
                LoanKind::Shared
            },
            iterator_only: false,
            view_role: ViewRole::Derived,
            at: at.clone(),
        });
        self.hold(h, &[Src::Loan(id)], at, false);
    }

    /// Replaying a loop creates fresh loan IDs. Only a previously unseen
    /// source place and borrow site can schedule another pass.
    pub(super) fn loop_loans_grew(
        &self,
        origins: &mut LoopLoanOrigins,
        outer_bindings: usize,
    ) -> bool {
        if !self
            .state
            .storage
            .iter()
            .any(|(&binding, storage)| binding < outer_bindings && storage.contains_iterator())
        {
            return false;
        }
        let before = origins.0.len();
        for (&holder, held) in &self.state.holds {
            if holder >= outer_bindings {
                continue;
            }
            for &id in held {
                let loan = &self.bw.loans[id];
                origins.0.insert(LoopLoanOrigin {
                    holder,
                    owner: loan.owner.map(|owner| self.vars[owner].decl.clone()),
                    path: loan.path.clone(),
                    kind: loan.kind,
                    holder_only: loan.holder_only,
                    iterator_only: loan.iterator_only,
                    view_role: loan.view_role,
                    at: loan.at.clone(),
                });
            }
        }
        origins.0.len() != before
    }

    /// Give holder `h` the loans `srcs` describe.
    pub(super) fn hold(&mut self, h: usize, srcs: &[Src], at: Span, temps: bool) {
        let mut ids = Vec::new();
        for s in srcs {
            let (s, iterator_role, view_role) = s.source_roles();
            let iterator_only = iterator_role.unwrap_or(false);
            match s {
                Src::Place(v, f, m) | Src::Reborrow(v, f, m) => {
                    let loan = self.bw.loans.len();
                    ids.push(loan);
                    if matches!(s, Src::Reborrow(..))
                        && self.facts.checked_string_reborrows.contains_key(&at)
                    {
                        let parent = self.holds_of(*v);
                        if !parent.is_empty() {
                            self.bw.string_reborrow_parents.insert(loan, parent);
                        }
                    }
                    self.bw.loans.push(Loan {
                        owner: Some(*v),
                        holder_only: matches!(s, Src::Reborrow(..)),
                        path: f.clone(),
                        kind: if *m { LoanKind::Mut } else { LoanKind::Shared },
                        iterator_only,
                        view_role: view_role.unwrap_or(ViewRole::Derived),
                        at: at.clone(),
                    });
                }
                Src::Loan(l) => {
                    if temps || self.bw.loans[*l].kind != LoanKind::Temp {
                        if iterator_role.is_some_and(|role| role != self.bw.loans[*l].iterator_only)
                            || view_role.is_some_and(|role| role != self.bw.loans[*l].view_role)
                        {
                            let mut loan = self.bw.loans[*l].clone();
                            if let Some(role) = iterator_role {
                                loan.iterator_only = role;
                            }
                            if let Some(role) = view_role {
                                loan.view_role = role;
                            }
                            ids.push(self.bw.loans.len());
                            self.bw.loans.push(loan);
                        } else {
                            ids.push(*l);
                        }
                    }
                }
                Src::Temp(sp) if temps => {
                    ids.push(self.bw.loans.len());
                    self.bw.loans.push(Loan {
                        owner: None,
                        holder_only: false,
                        path: Vec::new(),
                        kind: LoanKind::Temp,
                        iterator_only,
                        view_role: view_role.unwrap_or(ViewRole::Derived),
                        at: sp.clone(),
                    });
                }
                Src::Temp(_) => {}
                Src::Ext => self.vars[h].carry = true,
                Src::IteratorInput { .. } | Src::ViewResult(..) => {
                    unreachable!("source roles already unwrapped")
                }
            }
        }
        if !srcs.is_empty() {
            self.vars[h].carry = true;
        }
        ids.dedup();
        for &id in &ids {
            if let Some(end) = self.bw.loans[id]
                .lifetime_owner()
                .and_then(|v| self.vars[v].scope_end)
            {
                self.state.expired_loans.entry(id).or_insert(end);
            }
        }
        if ids.is_empty() {
            self.state.holds.remove(&h);
        } else {
            self.state.holds.insert(h, ids);
        }
    }

    /// At the end of a scope: holders declared outside it that hold a loan
    /// of a binding declared in it.
    pub(super) fn scope_end(&mut self, inner: &[usize], end: usize) {
        for id in inner {
            self.state.storage.remove(id);
            self.state.borrow_values.remove(id);
            self.vars[*id].scope_end = Some(end);
        }
        if self.state.dead {
            return;
        }
        let mut found = Vec::new();
        for (h, ls) in &self.state.holds {
            if inner.contains(h) {
                continue;
            }
            for l in ls {
                if self.bw.loans[*l]
                    .lifetime_owner()
                    .is_some_and(|o| inner.contains(&o))
                {
                    found.push((*h, *l, end));
                }
            }
        }
        for (holder, loan, end) in found {
            if self.captured(holder) {
                self.state.expired_loans.entry(loan).or_insert(end);
            } else {
                self.bw.escapes.push((holder, loan, end));
            }
        }
    }

    fn scope_escape(
        &self,
        holder: usize,
        loan: &Loan,
        end: usize,
        later: Span,
    ) -> Option<Diagnostic> {
        let owner = loan.lifetime_owner()?;
        Some(Diagnostic::error(
            "E0707",
            format!(
                "`{}` does not live long enough: `{}` still borrows it after its scope ends",
                self.vars[owner].name, self.vars[holder].name
            ),
            loan.at.clone(),
        )
        .with_label(end.saturating_sub(1)..end, "dropped here")
        .with_label(later, "borrow used later here")
        .with_note("a borrow cannot outlive its owner (spec §7.5); declare the owner in the outer scope"))
    }

    fn view_role(&self, source: &Src) -> ViewRole {
        let (source, _, role) = source.source_roles();
        role.unwrap_or_else(|| match source {
            Src::Loan(id) => self.bw.loans[*id].view_role,
            _ => ViewRole::Derived,
        })
    }

    pub(super) fn is_map_view_source(&self, source: &Src) -> bool {
        self.view_role(source) != ViewRole::Derived
    }

    /// A returned value must not borrow a local or a temporary (E0707).
    pub(super) fn check_return(&mut self, e: &SyntaxNode) {
        let returns_list = self.bw.ret_list && self.lambdas.is_empty();
        if self.state.dead || (!self.bw.ret_carry && !returns_list) {
            return;
        }
        for source in self.srcs(e) {
            // A plain List result can carry a loan from a checked Map
            // projection even though its written element type is owned.
            if !self.bw.ret_carry && !self.is_map_view_source(&source) {
                continue;
            }
            let (s, _, _) = source.source_roles();
            let (owner, at) = match s {
                Src::Place(v, _, _) => (Some(*v), span(e)),
                Src::Reborrow(..) => continue,
                Src::Loan(l) => {
                    let loan = &self.bw.loans[*l];
                    if loan.lifetime_owner().is_none() && loan.kind != LoanKind::Temp {
                        continue;
                    }
                    (loan.owner, loan.at.clone())
                }
                Src::Temp(sp) => (None, sp.clone()),
                Src::Ext => continue,
                Src::IteratorInput { .. } | Src::ViewResult(..) => {
                    unreachable!("source roles already unwrapped")
                }
            };
            // Preserve existing List returns originating directly from a
            // parameter. This check addresses a local Map or temporary.
            if !self.bw.ret_carry && owner.is_some_and(|v| self.vars[v].param) {
                continue;
            }
            let what = match owner {
                Some(v) => format!(
                    "borrow of local `{}` escapes the function",
                    self.vars[v].name
                ),
                None => "borrow of a temporary escapes the function".to_string(),
            };
            let mut d = Diagnostic::error("E0707", what, span(e))
                .with_note("the local is dropped when the function returns; return an owned value instead, or borrow from a parameter (spec §7.3)");
            if at != span(e) {
                d = d.with_label(at, "borrowed here");
            }
            self.push(d);
        }
    }

    /// Inside a lambda that escapes the function: a captured borrow, or a
    /// borrow of a captured local, is E0705.
    pub(super) fn escaping_capture(&mut self, v: usize, e: &SyntaxNode, borrowed: bool) {
        let Some(l) = self.lambdas.last() else {
            return;
        };
        if !l.strict || !self.captured(v) {
            return;
        }
        let var = &self.vars[v];
        let carries = !self.holds_of(v).is_empty()
            || (var.carry && !var.param)
            || (var.borrow && !var.param)
            || var.fn_nonesc;
        if !(carries || borrowed) {
            return;
        }
        let name = var.name.clone();
        let msg = if borrowed {
            format!("escaping lambda borrows local `{name}`")
        } else {
            format!(
                "escaping lambda captures `{name}`, which is a borrow of a local or a non-escaping function"
            )
        };
        let d = Diagnostic::error("E0705", msg, span(e)).with_note(
            "a lambda that is returned, stored or passed to an `escaping fn` owns its captures; it may carry only the borrow the result is tied to (spec §7.6)",
        );
        self.push(d);
    }

    /// E0712: an owned place passed to a `&T` / `&mut T` parameter.
    pub(super) fn check_arg(&mut self, x: &SyntaxNode, mutable: bool) {
        let x = strip_parens(x);
        let Some((v, f)) = self.place(&x) else {
            return;
        };
        if self.iterator_view_access(&x).is_some() {
            if mutable {
                self.check_checked_mut_arg(&x);
            }
            return;
        }
        if f.is_empty() && self.borrowish(v) && !self.reference_option_holder(v) {
            if mutable {
                self.check_checked_mut_arg(&x);
            }
            return;
        }
        let amp = if mutable { "&mut " } else { "&" };
        let d = Diagnostic::error(
            "E0712",
            format!(
                "`{}` is an owned value but the parameter takes `{}T`",
                x.text().to_string().trim(),
                amp.trim_end()
            ),
            span(&x),
        )
        .with_note(
            "a borrow parameter must be passed an explicit borrow at the call site (spec §7.2)",
        )
        .with_fix(
            format!("borrow it with `{}`", amp.trim_end()),
            Applicability::MachineApplicable,
            vec![Edit {
                span: span(&x).start..span(&x).start,
                replacement: amp.into(),
            }],
        );
        self.push(d);
    }

    pub(super) fn check_checked_mut_arg(&mut self, x: &SyntaxNode) {
        if let Some((v, path)) = self.place(x) {
            if self.iterator_view_access(x).is_some() {
                self.check_shared_mut_arg(x);
                self.bw.next_acc = Some(Acc::Mut);
            } else if path.is_empty() && self.tracks_borrow_access(v) {
                if self.checked_access(v).is_some() {
                    self.check_mut_borrow(v, x);
                }
                self.bw.next_acc = Some(Acc::Mut);
            }
        }
    }

    pub(super) fn check_shared_mut_arg(&mut self, x: &SyntaxNode) {
        if self
            .borrow_value(x)
            .is_some_and(|value| value.checked && value.access == Some(BorrowAccess::Shared))
        {
            // This says more than the type mismatch at the same argument.
            self.diags
                .retain(|d| d.code != "E0401" || d.span != span(x));
            self.push(Diagnostic::error(
                "E0301",
                "cannot pass a shared borrow to a mutable reference parameter",
                span(x),
            ));
        }
    }

    /// `&mut x` needs `x` declared `var` (or itself `&mut`); so does a
    /// method taking `&mut self` (`via` names it).
    pub(super) fn check_mut_borrow(&mut self, v: usize, e: &SyntaxNode) {
        self.check_mut_borrow_via(v, e, None);
    }

    pub(super) fn check_mut_borrow_via(&mut self, v: usize, e: &SyntaxNode, via: Option<&str>) {
        let var = &self.vars[v];
        if let Some(access) = self.checked_access(v) {
            if access == BorrowAccess::Shared {
                self.push(Diagnostic::error(
                    "E0301",
                    format!(
                        "cannot access `{}` exclusively through a shared borrow",
                        var.name
                    ),
                    span(e),
                ));
            }
            return;
        }
        if !self.reference_option_holder(v)
            && (var.mutable
                || self
                    .holds_of(v)
                    .iter()
                    .any(|l| self.bw.loans[*l].kind == LoanKind::Mut))
        {
            return;
        }
        let name = var.name.clone();
        let msg = match via {
            Some(m) => format!(
                "cannot call `{m}` on `{name}`: it takes `&mut self` and `{name}` is not declared `var`"
            ),
            None => format!("cannot borrow `{name}` as `&mut`: it is not declared `var`"),
        };
        let d = Diagnostic::error("E0301", msg, span(e))
            .with_note("`&mut x` requires `x` declared `var` (or itself `&mut`) (spec §7.2)");
        self.push(d);
    }

    /// A bounded straight-line region from an explicit borrow to a later use.
    /// The holder must also be initialized inside this region.
    fn later_use_region(&self, access: &Access, loan: &Loan) -> Option<(Span, usize)> {
        const NODE_BUDGET: usize = 128;
        let statement = access
            .node
            .ancestors()
            .take(NODE_BUDGET)
            .find(|node| node.parent().is_some_and(|block| block.kind() == K::BLOCK))?;
        let body = statement.parent()?.parent()?;
        if body.kind() != K::FN_DECL {
            return None;
        }

        let mut remaining = NODE_BUDGET;
        let mut straight_line = |stmt: &SyntaxNode, origin: bool| {
            for node in stmt.descendants() {
                let Some(next) = remaining.checked_sub(1) else {
                    return false;
                };
                remaining = next;
                if self.facts.never_exprs.contains(&span(&node)) {
                    return false;
                }
                match node.kind() {
                    K::LET_STMT
                    | K::VAR_STMT
                    | K::EXPR_STMT
                    | K::IDENT_PAT
                    | K::PATH_TYPE
                    | K::REF_TYPE
                    | K::PATH
                    | K::PATH_EXPR
                    | K::PAREN_EXPR
                    | K::FIELD_EXPR
                    | K::CALL_EXPR
                    | K::ARG_LIST
                    | K::ARG
                    | K::LITERAL => {}
                    K::PREFIX_EXPR
                        if origin
                            && (first_token(&node, K::AMP).is_some()
                                || first_token(&node, K::AMP_MUT).is_some()) => {}
                    K::ASSIGN_STMT
                        if node == statement
                            && exprs(&node).next().as_ref() == Some(&access.node) => {}
                    _ => return false,
                }
            }
            true
        };

        // A joined or replayed loan origin cannot certify the incoming state.
        let mut before = statement.clone();
        let start = loop {
            let at = span(&before);
            let origin = at == loan.at;
            if !straight_line(&before, origin) {
                return None;
            }
            if origin {
                let init = strip_parens(&exprs(&before).next()?);
                if !matches!(before.kind(), K::LET_STMT | K::VAR_STMT)
                    || init.kind() != K::PREFIX_EXPR
                    || (first_token(&init, K::AMP).is_none()
                        && first_token(&init, K::AMP_MUT).is_none())
                {
                    return None;
                }
                break at.start;
            }
            before = before.prev_sibling()?;
        };

        let mut proven_end = span(&statement).end;
        let after = proven_end;
        for stmt in std::iter::successors(statement.next_sibling(), SyntaxNode::next_sibling) {
            if !straight_line(&stmt, false) {
                break;
            }
            proven_end = span(&stmt).end;
        }
        Some((start..after, proven_end))
    }

    /// Whether `p`, in an operand of `e`, is always followed by a jump out of
    /// `e`, which then does not use its operands.
    fn leaves(&self, p: &SyntaxNode, e: &SyntaxNode) -> bool {
        let mut leaves = false;
        for a in p.ancestors().take_while(|a| a != e) {
            if is_loop(a.kind()) || a.kind() == K::LAMBDA {
                leaves = false;
            } else if a.kind() == K::BLOCK {
                leaves |= a.children().any(|s| {
                    let jump = exprs(&s).next().unwrap_or(s);
                    self.facts.never_exprs.contains(&span(&jump))
                });
            }
        }
        leaves
    }

    /// Judge the function's records (called at its end).
    pub(super) fn finish_borrows(&mut self) {
        let bw = std::mem::take(&mut self.bw);
        let mut out = Vec::new();
        let mut reported = HashSet::new();
        let mut uses: HashMap<usize, Vec<_>> = HashMap::new();
        for (h, at, node, loans) in &bw.uses {
            uses.entry(*h).or_default().push((h, at, node, loans));
        }
        for a in &bw.accesses {
            for (l, holders) in &a.active {
                let loan = &bw.loans[*l];
                if loan.owner != Some(a.v) || !overlap(&loan.path, &a.path) {
                    continue;
                }
                let code = match (loan.kind, a.kind) {
                    (LoanKind::Mut, _) => "E0708",
                    (LoanKind::Shared, Acc::Write | Acc::Rebind | Acc::Move | Acc::Mut) => "E0709",
                    _ => continue,
                };
                let receiver = span(&a.node);
                if reported.contains(&(code, receiver.clone())) {
                    continue;
                }
                let requires_same_loan = self.facts.checked_string_reborrows.contains_key(&loan.at);
                let region = self.later_use_region(a, loan);
                let mut conflict = false;
                let mut later: Option<&Span> = None;
                for &(h, at, node, loans) in holders.iter().filter_map(|h| uses.get(h)).flatten() {
                    let same_loan = loans.contains(l);
                    if requires_same_loan && !same_loan {
                        continue;
                    }
                    let decl = &self.vars[*h].decl;
                    // Keep the existing conflict decision even when the label is unproven.
                    if !conflict {
                        conflict = reaches(a, at, node, decl)
                            && !(at.is_empty() && self.leaves(&a.node, node));
                        if conflict && region.is_none() {
                            break;
                        }
                    }
                    if same_loan
                        && later.is_none_or(|best| (at.start, at.end) < (best.start, best.end))
                        && region.as_ref().is_some_and(|(before, end)| {
                            decl.start >= before.start
                                && decl.end <= before.end
                                && at.start >= before.end
                                && at.end <= *end
                        })
                    {
                        later = Some(at);
                    }
                }
                if !conflict {
                    continue;
                }
                let place = self.render(a.v, &a.path);
                // An argument borrows the receiver, which is borrowed already.
                if loan.at.start >= receiver.end && loan.at.end <= a.end {
                    let verb = match loan.kind {
                        LoanKind::Mut => "mutably borrow",
                        _ => "borrow",
                    };
                    let mutable = a.kind == Acc::Mut;
                    out.push(receiver_conflict(
                        verb,
                        &place,
                        mutable,
                        receiver,
                        loan.at.clone(),
                    ));
                    continue;
                }
                reported.insert((code, receiver));
                let owner = self.render(a.v, &loan.path);
                let verb = match a.kind {
                    Acc::Read => "use",
                    Acc::Write | Acc::Rebind => "assign to or mutate",
                    Acc::Move => "move",
                    Acc::Shared => "borrow",
                    Acc::Mut => "mutably borrow",
                };
                let how = if loan.kind == LoanKind::Mut {
                    "mutably borrowed"
                } else {
                    "borrowed"
                };
                let rule = if loan.kind == LoanKind::Mut {
                    "while a `&mut` borrow is live, the place cannot be used in any other way (spec §7.4)"
                } else {
                    "while a `&` borrow is live, the place cannot be mutated or moved (spec §7.4)"
                };
                let mut d = Diagnostic::error(
                    code,
                    format!("cannot {verb} `{place}` while `{owner}` is {how}"),
                    span(&a.node),
                )
                .with_label(loan.at.clone(), format!("`{owner}` {how} here"))
                .with_note(rule)
                .with_note("a borrow is live until its last use: finish using it first, or clone the value");
                if let Some(later) = later {
                    d = d.with_label(later.clone(), "borrow used later here");
                }
                out.push(d);
            }
        }
        for (h, l, end) in &bw.escapes {
            let later = bw
                .uses
                .iter()
                .find(|(u, at, _, _)| u == h && at.start >= *end);
            let Some((_, later, _, _)) = later else {
                continue;
            };
            if let Some(d) = self.scope_escape(*h, &bw.loans[*l], *end, later.clone()) {
                out.push(d);
            }
        }
        for d in out {
            if self.seen.insert((d.code, d.span.clone())) {
                self.diags.push(d);
            }
        }
    }

    /// The written return type and returned expressions of a function,
    /// for E0705 and E0707.
    pub(super) fn begin_returns(&mut self, f: &SyntaxNode) {
        let ret = self.expanded(ret_type(f));
        self.bw.ret_carry = ret.as_ref().is_some_and(carrying);
        self.bw.ret_list = ret
            .as_ref()
            .is_some_and(|ty| super::std_named(ty, &["List"], self.shadow(None)).is_some());
        self.bw.ret_exclusive = ret.as_ref().is_some_and(|t| {
            t.kind() == K::REF_TYPE && super::ref_access(t) == Some(BorrowAccess::Exclusive)
        });
        let lambdas_escape = ret.as_ref().is_some_and(|t| {
            carrying(t) || t.descendants().any(|d| d.kind() == K::FN_TYPE) || t.kind() == K::FN_TYPE
        });
        let mut rets = Vec::new();
        if let Some(b) = child(f, K::BLOCK) {
            tails(&b, &mut rets);
        } else if let Some(e) = child(f, K::FN_BODY).and_then(|b| exprs(&b).next()) {
            tails(&e, &mut rets);
        }
        for r in f.descendants().filter(|d| d.kind() == K::RETURN_EXPR) {
            if let Some(x) = exprs(&r).next() {
                tails(&x, &mut rets);
            }
        }
        if lambdas_escape {
            for r in &rets {
                for l in std::iter::once(r.clone())
                    .chain(r.descendants())
                    .filter(|d| d.kind() == K::LAMBDA)
                {
                    self.bw.escaping_lambdas.push(span(&l));
                }
            }
        }
        self.bw.returned = rets.iter().map(span).collect();
    }
}

/// E0706: a function returning a borrow-carrying type needs exactly one
/// borrow-carrying parameter (§7.3); with none, it may return `&str`
/// string literals only.
pub(crate) fn check_signature(f: &SyntaxNode, pkg: &Pkg) -> Option<Diagnostic> {
    let ret = ret_type(f)?;
    let expanded = pkg.expand(&ret);
    if !carrying(&expanded) {
        return None;
    }
    let mut names = Vec::new();
    if let Some(l) = child(f, K::PARAM_LIST) {
        for p in l.children() {
            match p.kind() {
                K::SELF_PARAM if self_mode(f, pkg) != Some(SelfMode::Value) => {
                    names.push("self".to_string())
                }
                K::PARAM if super::param_type(&p).is_some_and(|t| carrying(&pkg.expand(&t))) => {
                    names.push(
                        child(&p, K::IDENT_PAT).map_or_else(
                            || "_".into(),
                            |i| i.text().to_string().trim().to_string(),
                        ),
                    );
                }
                _ => {}
            }
        }
    }
    if names.len() == 1 {
        return None;
    }
    if names.is_empty() {
        let text = expanded.text().to_string();
        let is_str = matches!(text.trim(), "&str" | "str");
        let mut rets = Vec::new();
        if let Some(b) = child(f, K::BLOCK) {
            tails(&b, &mut rets);
        } else if let Some(e) = child(f, K::FN_BODY).and_then(|b| exprs(&b).next()) {
            tails(&e, &mut rets);
        }
        for r in f.descendants().filter(|d| d.kind() == K::RETURN_EXPR) {
            if let Some(x) = exprs(&r).next() {
                tails(&x, &mut rets);
            }
        }
        let literals = !rets.is_empty()
            && rets.iter().all(|r| {
                r.kind() == K::LITERAL && r.text().to_string().trim_start().starts_with('"')
            });
        if is_str && literals {
            return None;
        }
    }
    let msg = if names.is_empty() {
        "function returns a borrow but has no borrow parameter to tie it to".to_string()
    } else {
        format!(
            "function returns a borrow but has {} borrow-carrying parameters ({})",
            names.len(),
            names
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    Some(
        Diagnostic::error("E0706", msg, span(&ret))
            .with_note("a returned borrow is tied to the one borrow-carrying parameter (counting `self`); with none, only string literals may be returned as `&str` (spec §7.3)")
            .with_note("fix: return an owned type (such as `String` or `List<T>`)"),
    )
}

#[cfg(test)]
mod iteration_tests {
    use super::*;
    use crate::moves::{Mv, Slot, State, join};

    #[test]
    fn iteration_cleanup_keeps_outer_moves_and_loans() {
        let moved = || {
            Slot::Moved(Mv {
                at: 0..1,
                unsure: false,
                capture: false,
                joined: false,
            })
        };
        let loan = |owner| Loan {
            holder_only: false,
            owner: Some(owner),
            path: Vec::new(),
            kind: LoanKind::Shared,
            iterator_only: false,
            view_role: ViewRole::Derived,
            at: 2..3,
        };
        let mut state = State {
            slots: HashMap::from([(0, moved()), (3, moved())]),
            holds: HashMap::from([(1, vec![0]), (2, vec![1]), (4, vec![2])]),
            ..State::default()
        };
        state.end_iteration(3, 20, &[loan(0), loan(3), loan(0)]);
        let state = join(State::default(), state);
        assert_eq!(state.slots.keys().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(state.holds, HashMap::from([(1, vec![0]), (2, vec![1])]));
        assert_eq!(state.expired_loans, HashMap::from([(1, 20)]));
    }
}
