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
    BorrowAccess, Mover, Owner, SelfMode, State, Storage, child, exprs, first_token, is_expr,
    ret_type, self_mode, span, strip_parens, tspan,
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

/// Name of the binding that stands for an evaluated part of an expression.
const PART: &str = "<part>";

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
    /// The borrowed binding is an exclusive reference that lends its value.
    /// Uses after a conflicting access are found along the walked paths.
    lent: bool,
    /// Not known to be held by a reference: it restricts its owner, but does
    /// not show that its holder is one.
    unproven: bool,
    at: Span,
}

#[derive(Default)]
pub(super) struct LoopLoanOrigins(HashSet<LoopLoanOrigin>);

/// Two loans with the same key are one loan.
#[derive(PartialEq, Eq, Hash)]
struct LentKey {
    owner: usize,
    path: Vec<String>,
    kind: LoanKind,
    holder_only: bool,
    iterator_only: bool,
    view_role: ViewRole,
    unproven: bool,
    at: Span,
}

#[derive(PartialEq, Eq, Hash)]
struct LoopLoanOrigin {
    holder: usize,
    owner: Option<Span>,
    path: Vec<String>,
    kind: LoanKind,
    holder_only: bool,
    iterator_only: bool,
    view_role: ViewRole,
    broken: bool,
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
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

#[derive(Clone, Debug)]
pub(super) struct MethodInfo {
    /// Per parameter after `self`, as in [`FnSig::params`].
    pub(super) params: Vec<(Option<String>, Option<bool>, bool)>,
    pub(super) mode: SelfMode,
    pub(super) ret_carry: bool,
    pub(super) result_storage: Storage,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FnSig {
    /// Per parameter: name, `Some(mutable)` for a `&T`/`&mut T` type,
    /// and whether it is an `escaping fn`.
    pub(super) params: Vec<(Option<String>, Option<bool>, bool)>,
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

/// Positions in the per-function records where a lambda body starts.
#[derive(Clone, Copy)]
pub(super) struct LambdaRecords {
    breaks: usize,
    uses: usize,
    captured_loans: usize,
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
    /// The loans of values that an exclusive reference lent.
    lent: HashMap<LentKey, usize>,
    /// The first access recorded at a position for a lent value.
    sites: HashMap<(usize, usize, Acc), usize>,
    /// Where each name is written last in the function, in order. A name in a lambda
    /// or a `defer` can be used after that, so it has no last use.
    last_uses: Vec<(usize, String)>,
    /// Per binding, the loans of it.
    owned_loans: HashMap<usize, Vec<usize>>,
    /// Accesses in lambdas to a binding whose value is lent: loan and access.
    breaks: Vec<(usize, usize)>,
    /// The first holder use that follows such an access: holder and position.
    lent_conflicts: HashMap<(usize, usize), (usize, Span)>,
    /// Loans given to a captured reference binding inside a lambda.
    captured_loans: Vec<(usize, usize)>,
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
    pub(super) fn record_last_uses(&mut self, f: &SyntaxNode) {
        let mut last_uses: HashMap<String, usize> = HashMap::new();
        let names = f.descendants_with_tokens().filter_map(|x| x.into_token());
        for name in names.filter(|t| t.kind() == K::IDENT) {
            let later = name
                .parent_ancestors()
                .take_while(|n| n != f)
                .any(|n| matches!(n.kind(), K::LAMBDA | K::DEFER_STMT));
            let end = if later { usize::MAX } else { tspan(&name).end };
            let last = last_uses.entry(name.text().to_string()).or_default();
            *last = end.max(*last);
        }
        self.last_uses = last_uses.into_iter().map(|(name, at)| (at, name)).collect();
        self.last_uses.sort_unstable();
    }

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

/// What an access to the borrowed place of `loan` breaks while it is live.
fn conflict_code(loan: &Loan, access: Acc) -> Option<&'static str> {
    match (loan.kind, access) {
        // A new reference in the holder leaves the lent value alone.
        (_, Acc::Rebind) if loan.lent && loan.holder_only => None,
        (LoanKind::Mut, _) => Some("E0708"),
        (LoanKind::Shared, Acc::Write | Acc::Rebind | Acc::Move | Acc::Mut) => Some("E0709"),
        _ => None,
    }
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

/// A use at `u` can follow the point `p`: later on some path, or on the
/// next iteration of a loop entered after `decl`.
fn reaches(a: &Access, u: &Span, unode: &SyntaxNode, decl: &Span) -> bool {
    let p = &a.node;
    let ps = span(p);
    if u.start >= ps.end && !exclusive(p, unode) {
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

    /// `v` is an exclusive reference whose value a new name borrows from it
    /// (§7.4). Checked iterator items, Option references and String
    /// references follow their own access facts.
    pub(super) fn lends(&self, v: usize) -> bool {
        self.reference_holder(v)
            && self.vars[v].storage.iterator_access().is_none()
            && !self.reference_option_holder(v)
            && {
                let value = self.binding_borrow_value(v).unwrap_or_default();
                // A written `&mut T` counts even where the access of the value
                // is not known.
                let written = self.vars[v].ty.as_ref().is_some_and(|ty| {
                    ty.kind() == K::REF_TYPE
                        && super::ref_access(ty) == Some(BorrowAccess::Exclusive)
                });
                !value.string_reference
                    && !value.opaque_string_reference
                    && (written || value.access == Some(BorrowAccess::Exclusive))
            }
    }

    /// How the position of `e`, an exclusive reference used by value, takes
    /// it: as a new exclusive or shared reference, or only its value (`None`).
    pub(super) fn lend_access(&self, e: &SyntaxNode) -> Option<BorrowAccess> {
        const LEND: Option<BorrowAccess> = Some(BorrowAccess::Exclusive);
        let written = |ty: &SyntaxNode| {
            if !carrying(ty) {
                None
            } else if ty.descendants_with_tokens().any(|t| t.kind() == K::AMP_MUT) {
                LEND
            } else {
                Some(BorrowAccess::Shared)
            }
        };
        let mut at = e.clone();
        loop {
            if self.facts.scalar_reference_reads.contains(&span(&at))
                || self.facts.scalar_slots.contains(&span(&at))
                || self.beside_scalar(&at)
            {
                return None;
            }
            let Some(parent) = at.parent() else {
                return LEND;
            };
            match parent.kind() {
                K::PAREN_EXPR | K::TUPLE_EXPR | K::LIST_EXPR | K::MATCH_ARM => {}
                K::CATCH_EXPR | K::CATCH_HANDLER => {}
                K::MATCH_EXPR if at.kind() == K::MATCH_ARM => {}
                K::BREAK_EXPR => {
                    let target = parent
                        .ancestors()
                        .find(|n| is_loop(n.kind()) || n.kind() == K::LAMBDA);
                    let Some(target) = target.filter(|n| n.kind() == K::LOOP_EXPR) else {
                        return LEND;
                    };
                    at = target;
                    continue;
                }
                // A field holds no reference (§7.2).
                K::FIELD_INIT => return None,
                K::EXPR_STMT | K::BLOCK => {
                    if at.next_sibling().is_some() {
                        return None;
                    }
                }
                K::IF_EXPR if at.kind() != K::BLOCK && at.kind() != K::IF_EXPR => return None,
                K::IF_EXPR => {}
                K::BIN_EXPR if first_token(&parent, K::PIPE_GT).is_none() => return None,
                // Reading through the reference, unless `at` is a value that holds it.
                K::INTERPOLATION | K::FIELD_EXPR | K::INDEX_EXPR | K::PREFIX_EXPR
                    if strip_parens(&at) == strip_parens(e) =>
                {
                    return None;
                }
                K::LET_STMT | K::VAR_STMT => {
                    let ty = self.expanded(parent.children().find(|c| c.kind().is_type()));
                    return ty.as_ref().map_or(LEND, written);
                }
                K::ASSIGN_STMT => {
                    let target = exprs(&parent).next()?;
                    if target == at || first_token(&parent, K::EQ).is_none() {
                        return None;
                    }
                    if let Some((ty, _)) = self.written_ty(&target) {
                        return written(&ty);
                    }
                    return match self.place(&target) {
                        Some((v, path)) if path.is_empty() => {
                            if !self.reference_holder(v) && !self.borrowish(v) {
                                None
                            } else {
                                self.binding_borrow_value(v)
                                    .and_then(|value| value.access)
                                    .or(LEND)
                            }
                        }
                        _ => LEND,
                    };
                }
                K::ARG => {
                    let call = parent.parent()?.parent()?;
                    let callee = strip_parens(&exprs(&call).next()?);
                    if let Some(&access) = self
                        .facts
                        .reference_method_args
                        .get(&span(&strip_parens(&at)))
                    {
                        return Some(access);
                    }
                    let index = parent
                        .parent()?
                        .children()
                        .filter(|c| c.kind() == K::ARG)
                        .position(|c| c == parent)?;
                    if callee.kind() == K::LAMBDA
                        || self.place(&callee).is_some_and(|(_, f)| f.is_empty())
                    {
                        let params = self.function_value_access(&callee);
                        return params.get(index).copied().flatten().or(LEND);
                    }
                    if callee.kind() == K::FIELD_EXPR && self.module_fn(&callee).is_none() {
                        return self.method_arg_access(&callee, &parent, index);
                    }
                    let name = self.module_fn(&callee).or_else(|| {
                        (callee.kind() == K::PATH_EXPR)
                            .then(|| callee.text().to_string().trim().to_string())
                    });
                    let Some(name) = name else {
                        return LEND;
                    };
                    if let Some(sig) = self.sigs.get(&name) {
                        let slot = self.facts.named_call_arg_slots.get(&span(&parent));
                        if slot.is_none() && first_token(&parent, K::COLON).is_some() {
                            // The call does not fit the signature.
                            return Some(BorrowAccess::Shared);
                        }
                        let param = sig.params.get(slot.copied().unwrap_or(index));
                        return match param.and_then(|p| p.1) {
                            Some(false) => Some(BorrowAccess::Shared),
                            _ => LEND,
                        };
                    }
                    if name == "print" {
                        return None;
                    }
                    let payload = self.cases.get(&name).and_then(Option::as_ref);
                    if first_token(&parent, K::COLON).is_none()
                        && payload.and_then(|p| p.get(index)) == Some(&Some(true))
                    {
                        return None;
                    }
                    at = call;
                    continue;
                }
                _ => return LEND,
            }
            at = parent;
        }
    }

    /// Whether `e` joins a reference with a plain number or other scalar, as
    /// in `if c { n } else { 1 }`, and so gives only the value.
    fn beside_scalar(&self, e: &SyntaxNode) -> bool {
        let mut results = Vec::new();
        match e.kind() {
            K::IF_EXPR | K::MATCH_EXPR => tails(e, &mut results),
            K::LIST_EXPR => exprs(e).for_each(|item| tails(&item, &mut results)),
            K::LOOP_EXPR => e
                .descendants()
                .filter(|n| n.kind() == K::BREAK_EXPR)
                .filter(|n| {
                    n.ancestors()
                        .find(|a| is_loop(a.kind()) || a.kind() == K::LAMBDA)
                        .as_ref()
                        == Some(e)
                })
                .filter_map(|n| exprs(&n).next())
                .for_each(|value| tails(&value, &mut results)),
            _ => return false,
        }
        results.iter().any(|result| {
            self.facts.scalar_values.contains(&span(result))
                || match result.kind() {
                    K::BIN_EXPR => first_token(result, K::PIPE_GT).is_none(),
                    // A field, unlike a tuple slot, holds no reference (§7.2).
                    K::FIELD_EXPR => super::last_ident(result).is_some(),
                    _ => false,
                }
        })
    }

    /// How a method or associated function takes its argument `arg`, when it
    /// is an exclusive reference.
    fn method_arg_access(
        &self,
        callee: &SyntaxNode,
        arg: &SyntaxNode,
        index: usize,
    ) -> Option<BorrowAccess> {
        let lend = Some(BorrowAccess::Exclusive);
        let (Some(recv), Some(method)) = (exprs(callee).next(), super::last_ident(callee)) else {
            return lend;
        };
        let recv = strip_parens(&recv);
        let named_type = (recv.kind() == K::PATH_EXPR && self.place(&recv).is_none())
            .then(|| self.canon(recv.text().to_string().trim()));
        let info = named_type
            .and_then(|ty| self.method_infos.get(&(ty, method.clone())).cloned())
            .or_else(|| self.method_info(&recv, &method));
        let Some(info) = info else {
            // A std method that gives an owned result only reads its
            // argument, unless it stores it in the receiver.
            return if OWNED_RESULT.contains(&method.as_str())
                && !STD_MUTATING.contains(&method.as_str())
            {
                Some(BorrowAccess::Shared)
            } else if STD_MUTATING.contains(&method.as_str()) && self.keeps_only_values(&recv) {
                None
            } else {
                lend
            };
        };
        let param = if first_token(arg, K::COLON).is_some() {
            let name = first_token(arg, K::IDENT);
            info.params.iter().find(|p| {
                name.as_ref()
                    .is_some_and(|n| p.0.as_deref() == Some(n.text()))
            })
        } else {
            info.params.get(index)
        };
        match param.and_then(|p| p.1) {
            Some(false) => Some(BorrowAccess::Shared),
            _ => lend,
        }
    }

    /// Whether the written type of the collection `recv` has no place for a
    /// reference.
    fn keeps_only_values(&self, recv: &SyntaxNode) -> bool {
        let written = self.written_ty(recv).map(|(ty, _)| ty);
        let Some(mut ty) = self.expanded(written) else {
            return false;
        };
        while ty.kind() == K::REF_TYPE {
            let Some(inner) = ty.children().find(|c| c.kind().is_type()) else {
                return false;
            };
            ty = inner;
        }
        !carrying(&ty)
    }

    /// Whether a part of an expression keeps this source until the whole
    /// expression has been evaluated.
    fn kept_by_part(&self, source: &Src) -> bool {
        match source.source_roles().0 {
            Src::Place(v, _, mutable) | Src::Reborrow(v, _, mutable) => *mutable || self.lends(*v),
            Src::Loan(id) => {
                let loan = &self.bw.loans[*id];
                loan.lent || loan.kind == LoanKind::Mut
            }
            _ => false,
        }
    }

    /// Hold what `part` borrows while the rest of its call or literal `whole`
    /// is evaluated.
    pub(super) fn hold_part(&mut self, part: &SyntaxNode, whole: &SyntaxNode) -> Option<usize> {
        let mut sources = self.srcs(part);
        sources.retain(|source| self.kept_by_part(source));
        if sources.is_empty() || self.state.dead {
            return None;
        }
        let id = self.vars.len();
        let start = span(whole).start;
        self.declare(PART, false, None, None);
        // No name refers to it.
        if let Some(scope) = self.scopes.last_mut() {
            scope.pop();
        }
        self.vars[id].decl = start..start;
        self.hold(id, &sources, span(part), false);
        Some(id)
    }

    /// The end of a call or literal, where all its parts are used together.
    pub(super) fn use_parts(&mut self, parts: &[usize], whole: &SyntaxNode) {
        for &id in parts {
            self.holder_use(id, whole);
            if let Some((_, at, _, _)) = self.bw.uses.last_mut() {
                *at = at.end.saturating_sub(1)..at.end;
            }
            self.state.holds.remove(&id);
        }
    }

    /// The reference binding `v` gets a new reference: what was lent through
    /// the old one no longer restricts it.
    pub(super) fn end_lending(&mut self, v: usize) {
        let loans = &self.bw.loans;
        for held in self.state.holds.values_mut() {
            held.retain(|&id| {
                let loan = &loans[id];
                !(loan.lent && loan.holder_only && loan.owner == Some(v))
            });
        }
    }

    /// Forget what was lent to and by the bindings of this block that
    /// `statement` names last.
    pub(super) fn end_unused_lending(&mut self, statement: &Span) {
        let ends = &self.bw.last_uses;
        let next = ends.partition_point(|(at, _)| *at <= statement.start);
        let names = ends[next..]
            .iter()
            .take_while(|(at, _)| *at <= statement.end);
        if self.bw.lent.is_empty() || names.clone().next().is_none() {
            return;
        }
        let scope = self.scopes.last().into_iter().flatten();
        let unused: Vec<usize> = scope
            .filter(|(name, _)| names.clone().any(|(_, last)| last == name))
            .map(|&(_, v)| v)
            .collect();
        let loans = &self.bw.loans;
        let owned: Vec<usize> = unused
            .iter()
            .filter_map(|v| self.bw.owned_loans.get(v))
            .flatten()
            .copied()
            .filter(|&l| loans[l].lent && loans[l].holder_only)
            .collect();
        let State { holds, broken, .. } = &mut self.state;
        for v in unused {
            if holds
                .get(&v)
                .is_some_and(|held| held.iter().any(|&l| loans[l].lent))
            {
                holds.remove(&v);
                broken.retain(|(holder, _), _| *holder != v);
            }
        }
        if owned.is_empty() {
            return;
        }
        holds.retain(|&v, held| {
            for l in &owned {
                // A conflict that has happened is reported at a later use of `v`.
                if held.contains(l) && !broken.contains_key(&(v, *l)) {
                    held.retain(|held| held != l);
                    if held.is_empty() {
                        return false;
                    }
                }
            }
            true
        });
    }

    /// Forget what was lent to and by the bindings from `first` on, which
    /// are out of scope in `state`.
    pub(super) fn end_local_lending(&self, state: &mut State, first: usize) {
        if self.bw.lent.is_empty() {
            return;
        }
        let loans = &self.bw.loans;
        let State { holds, broken, .. } = state;
        holds.retain(|&v, held| {
            if !held.iter().any(|&l| loans[l].lent) {
                return true;
            }
            held.retain(|&l| {
                let loan = &loans[l];
                !(loan.lent
                    && loan.holder_only
                    && loan.owner.is_some_and(|owner| owner >= first)
                    && !broken.contains_key(&(v, l)))
            });
            v < first && !held.is_empty()
        });
        broken.retain(|(v, _), _| *v < first);
    }

    /// Like `hold`, where `v` keeps its value and gets more: what already
    /// conflicts with it still does.
    pub(super) fn hold_more(&mut self, v: usize, srcs: &[Src], at: Span, temps: bool) {
        let broken: Vec<_> = self
            .state
            .broken
            .iter()
            .filter(|((holder, _), _)| *holder == v)
            .map(|(key, accesses)| (*key, accesses.clone()))
            .collect();
        self.hold(v, srcs, at, temps);
        self.state.broken.extend(broken);
    }

    /// Storing into a part of `v` adds what an exclusive reference lent to
    /// the stored value.
    pub(super) fn hold_stored(&mut self, v: usize, mut srcs: Vec<Src>, at: Span) {
        srcs.retain(|source| self.any_lent(std::slice::from_ref(source)));
        if srcs.is_empty() || self.state.dead {
            return;
        }
        let before = self.state.holds.get(&v).cloned().unwrap_or_default();
        self.hold_more(v, &srcs, at, false);
        let held = self.state.holds.entry(v).or_default();
        self.bw
            .captured_loans
            .extend(held.iter().map(|&id| (v, id)));
        for id in before {
            if !held.contains(&id) {
                held.push(id);
            }
        }
    }

    /// Keep the loans a lambda body gives a captured reference binding.
    pub(super) fn hold_captured(&mut self, v: usize, srcs: &[Src], at: Span) {
        self.hold(v, srcs, at, false);
        let held = self.state.holds.get(&v).into_iter().flatten();
        self.bw.captured_loans.extend(held.map(|&id| (v, id)));
        self.state.storage_replacements.insert(v);
    }

    pub(super) fn lambda_records(&self) -> LambdaRecords {
        LambdaRecords {
            breaks: self.bw.breaks.len(),
            uses: self.bw.uses.len(),
            captured_loans: self.bw.captured_loans.len(),
        }
    }

    /// Bring what a lambda body does to lent values into the state around
    /// it. The body may run more than once, so its accesses also reach its
    /// own earlier uses of captured names.
    pub(super) fn end_lambda_lending(&mut self, start: LambdaRecords, var_base: usize) {
        if self.state.dead {
            return;
        }
        for &(v, loan) in &self.bw.captured_loans[start.captured_loans..] {
            if v < var_base {
                let held = self.state.holds.entry(v).or_default();
                if !held.contains(&loan) {
                    held.push(loan);
                }
            }
        }
        for &(loan, access) in &self.bw.breaks[start.breaks..] {
            for (&holder, held) in &self.state.holds {
                if held.contains(&loan) {
                    let broken = self.state.broken.entry((holder, loan)).or_default();
                    broken.insert(access);
                }
            }
            for (holder, at, _, held) in &self.bw.uses[start.uses..] {
                if *holder < var_base && held.contains(&loan) {
                    self.bw
                        .lent_conflicts
                        .entry((access, loan))
                        .or_insert_with(|| (*holder, at.clone()));
                }
            }
        }
    }

    /// What a branch or `loop` of this value borrows: a shared reference only
    /// reads what an exclusive one lent to it.
    pub(super) fn yielded_sources(
        &self,
        value: Option<super::BorrowValue>,
        sources: Vec<Src>,
    ) -> Vec<Src> {
        if !value.is_some_and(|v| v.is_shared_reference()) {
            return sources;
        }
        sources
            .into_iter()
            .map(|source| match source {
                Src::Reborrow(v, path, true) if self.lends(v) => Src::Reborrow(v, path, false),
                Src::Loan(id) => self.shared_view(id),
                _ => source,
            })
            .collect()
    }

    /// The value of `o.unwrapOr(x)` when one of the two is a shared reference
    /// and the other is lent by an exclusive one.
    fn shared_fallback(&self, call: &SyntaxNode, sources: &[Src]) -> Option<super::BorrowValue> {
        let callee = strip_parens(&exprs(call).next()?);
        let lent = |source| self.any_lent(std::slice::from_ref(source));
        if super::last_ident(&callee)? != "unwrapOr"
            || !sources.iter().any(lent)
            || sources.iter().all(lent)
        {
            return None;
        }
        let fallback = child(call, K::ARG_LIST)?
            .children()
            .find_map(|arg| exprs(&arg).next());
        let mut value = exprs(&callee)
            .next()
            .into_iter()
            .chain(fallback)
            .filter_map(|x| self.borrow_value(&x))
            .find(|value| value.read_only)?;
        value.access = Some(BorrowAccess::Shared);
        value.wrapped = false;
        Some(value)
    }

    /// What was lent to the values a `loop` gives, when they are not known to
    /// be references: a tuple or an Option can hold one.
    pub(super) fn unproven_sources(&mut self, sources: Vec<Src>, at: &Span) -> Vec<Src> {
        let mut out = Vec::new();
        for source in sources {
            let loan = match source.source_roles().0 {
                Src::Place(v, path, mutable) | Src::Reborrow(v, path, mutable)
                    if self.lends(*v) && self.vars[*v].scope_end.is_none() =>
                {
                    Loan {
                        owner: Some(*v),
                        holder_only: matches!(source.source_roles().0, Src::Reborrow(..)),
                        path: path.clone(),
                        kind: if *mutable {
                            LoanKind::Mut
                        } else {
                            LoanKind::Shared
                        },
                        iterator_only: false,
                        view_role: ViewRole::Derived,
                        lent: true,
                        unproven: true,
                        at: at.clone(),
                    }
                }
                Src::Loan(id) if self.bw.loans[*id].lent => Loan {
                    unproven: true,
                    ..self.bw.loans[*id].clone()
                },
                _ => continue,
            };
            let Some(owner) = loan.owner else {
                continue;
            };
            let key = LentKey {
                owner,
                path: loan.path.clone(),
                kind: loan.kind,
                holder_only: loan.holder_only,
                iterator_only: loan.iterator_only,
                view_role: loan.view_role,
                unproven: true,
                at: loan.at.clone(),
            };
            let next = self.bw.loans.len();
            let id = *self.bw.lent.entry(key).or_insert(next);
            if id == next {
                self.bw.owned_loans.entry(owner).or_default().push(id);
                self.bw.loans.push(loan);
            }
            out.push(Src::Loan(id));
        }
        out
    }

    fn shared_view(&self, id: usize) -> Src {
        let loan = &self.bw.loans[id];
        match loan.owner {
            // A shared view only reads the values its source was lent.
            Some(owner) if loan.lent && loan.holder_only => {
                Src::Reborrow(owner, loan.path.clone(), false)
            }
            _ => Src::Loan(id),
        }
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
        let mut inner = &self.state;
        for l in self.lambdas.iter().rev() {
            if inner.storage_replacements.contains(&v) {
                break;
            }
            inner = &l.outer;
            for x in inner.holds.get(&v).into_iter().flatten() {
                if !out.contains(x) {
                    out.push(*x);
                }
            }
        }
        out
    }

    /// `v` is a borrow: declared as one, or holding loans.
    pub(super) fn borrowish(&self, v: usize) -> bool {
        self.vars[v].borrow
            || self.vars[v].carry
            || self
                .holds_of(v)
                .iter()
                .any(|&id| !self.bw.loans[id].unproven)
    }

    /// Every loan of `owner` active now, with its holders.
    fn active(&self, owner: usize) -> Vec<(usize, Vec<usize>)> {
        let Some(owned) = self.bw.owned_loans.get(&owner) else {
            return Vec::new();
        };
        let mut map: HashMap<usize, Vec<usize>> = HashMap::new();
        let states = std::iter::once(&self.state).chain(self.lambdas.iter().map(|l| &l.outer));
        for s in states {
            for (h, ls) in &s.holds {
                // A long chain of names holds many loans, few of one owner.
                if owned.len() <= 4 && !owned.iter().any(|l| ls.contains(l)) {
                    continue;
                }
                for l in ls {
                    if self.bw.loans[*l].owner != Some(owner) {
                        continue;
                    }
                    let e = map.entry(*l).or_default();
                    if !e.contains(h) {
                        e.push(*h);
                    }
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
        let owner = self.collection_alias_source(v);
        let active = self.active(owner);
        if active.is_empty() {
            return;
        }
        // A lent value is judged along the paths, at the later uses.
        let (lent, mut active): (Vec<_>, Vec<_>) = active
            .into_iter()
            .partition(|(l, _)| self.bw.loans[*l].lent);
        let next = self.bw.accesses.len();
        let mut id = None;
        for (l, holders) in lent {
            let loan = &self.bw.loans[l];
            if self.state.ended
                || !overlap(&loan.path, &path)
                || conflict_code(loan, kind).is_none()
            {
                continue;
            }
            // A loop body is walked more than once: keep one record of each access.
            let at = span(node);
            let id = *id.get_or_insert_with(|| {
                *self
                    .bw
                    .sites
                    .entry((at.start, at.end, kind))
                    .or_insert(next)
            });
            for holder in holders {
                self.state.broken.entry((holder, l)).or_default().insert(id);
            }
            if !self.lambdas.is_empty() {
                self.bw.breaks.push((l, id));
            }
        }
        if active.is_empty() && id != Some(next) {
            return;
        }
        if self.cx.loops.iter().any(|l| l.tracks_condition) {
            self.state.condition_accesses.insert(next);
        }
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
            v: owner,
            path,
            kind,
            node: node.clone(),
            active,
            condition_backedges: Vec::new(),
        });
    }

    /// A use of `v` keeps the values lent to it locked until here: every
    /// conflicting access on a path to this point is an error.
    pub(super) fn lent_use(&mut self, v: usize, held: &[usize], at: Span) {
        if self.state.dead || self.state.ended {
            return;
        }
        for &loan in held {
            let states =
                std::iter::once(&self.state).chain(self.lambdas.iter().map(|lambda| &lambda.outer));
            for &access in states
                .filter_map(|state| state.broken.get(&(v, loan)))
                .flatten()
            {
                self.bw
                    .lent_conflicts
                    .entry((access, loan))
                    .or_insert_with(|| (v, at.clone()));
            }
        }
    }

    /// The part of a tuple literal that a tuple pattern binds to `name`.
    pub(super) fn literal_part(
        init: &SyntaxNode,
        pat: &SyntaxNode,
        name: &Span,
    ) -> Option<SyntaxNode> {
        let init = strip_parens(init);
        if init.kind() != K::TUPLE_EXPR || pat.kind() != K::TUPLE_PAT {
            return None;
        }
        let parts: Vec<_> = exprs(&init).collect();
        if parts.len() != pat.children().count() {
            return None;
        }
        let (part, sub) = parts
            .into_iter()
            .zip(pat.children())
            .find(|(_, sub)| contains(sub, name))?;
        Self::literal_part(&part, &sub, name).or(Some(part))
    }

    /// Whether `sources` come from a value lent by an exclusive reference.
    pub(super) fn any_lent(&self, sources: &[Src]) -> bool {
        sources.iter().any(|source| match source.source_roles().0 {
            Src::Place(v, _, _) | Src::Reborrow(v, _, _) => self.lends(*v),
            Src::Loan(id) => self.bw.loans[*id].lent,
            _ => false,
        })
    }

    /// Record a holder use for liveness and check whether a loan it carries
    /// has outlived its owner or temporary.
    pub(super) fn holder_use(&mut self, v: usize, at: &SyntaxNode) {
        let held = self.holds_of(v);
        self.bw.uses.push((v, span(at), at.clone(), held.clone()));
        self.lent_use(v, &held, span(at));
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
                let mut out: Vec<Src> = held
                    .into_iter()
                    .map(|id| {
                        if mutable {
                            Src::Loan(id)
                        } else {
                            self.shared_view(id)
                        }
                    })
                    .collect();
                out.push(self.holder_source(v, f, mutable));
                return out;
            }
            if self.reference_holder(v) {
                if self.lends(v) || self.iterator_view_access(&e) == Some(BorrowAccess::Exclusive) {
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
        if self.facts.scalar_reference_reads.contains(&span(&e))
            || self.facts.scalar_slots.contains(&span(&e))
        {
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
                // A reference in a tuple slot keeps what was lent to it.
                let mut held = self.holds_of(v);
                held.retain(|&id| self.bw.loans[id].lent);
                if held.is_empty() || !self.expression_storage(&e).is_reference() {
                    return Vec::new();
                }
                return held.into_iter().map(Src::Loan).collect();
            }
            if f.is_empty() && self.lends(v) {
                return self.lend_access(&e).map_or_else(Vec::new, |a| {
                    self.borrow_of(&e, a == BorrowAccess::Exclusive)
                });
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
                if let Some(value) = self.shared_fallback(&e, &sources) {
                    sources = self.yielded_sources(Some(value), sources);
                }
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
            // A reference taken out of a tuple literal or result.
            K::FIELD_EXPR if self.expression_storage(&e).is_reference() => {
                let mut out = exprs(&e).next().map_or_else(Vec::new, |b| self.srcs(&b));
                if !self.any_lent(&out) {
                    out.clear();
                }
                out
            }
            K::LAMBDA => self.lambda_srcs(&e),
            K::IF_EXPR | K::MATCH_EXPR | K::BLOCK | K::LOOP_EXPR => self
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
            if path.is_empty() && !self.lends(v) && !self.holds_of(v).is_empty() {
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
            let mutable = e.descendants().any(|x| {
                if x.kind() == K::PATH_EXPR
                    && self.lends(v)
                    && self.place(&x).is_some_and(|(w, _)| w == v)
                    && self.lend_access(&x) == Some(BorrowAccess::Exclusive)
                {
                    return true;
                }
                let target = match x.kind() {
                    K::ASSIGN_STMT => exprs(&x).next(),
                    K::PREFIX_EXPR if super::ref_access(&x) == Some(BorrowAccess::Exclusive) => {
                        exprs(&x).next()
                    }
                    K::CALL_EXPR => exprs(&x)
                        .next()
                        .filter(|c| c.kind() == K::FIELD_EXPR)
                        .filter(|c| {
                            super::last_ident(c).is_some_and(|m| {
                                exprs(c).next().is_some_and(|r| self.mutates(&r, &m))
                            })
                        })
                        .and_then(|c| exprs(&c).next()),
                    _ => None,
                };
                target.is_some_and(|t| self.borrow_place(&t).is_some_and(|(w, _)| w == v))
            });
            out.push((d, mutable));
        }
        out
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
                let first = &all.first()?.params;
                Some(MethodInfo {
                    params: if all.iter().all(|i| i.params == *first) {
                        first.clone()
                    } else {
                        Vec::new()
                    },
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
            lent: false,
            unproven: false,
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
            && !self.state.holds.iter().any(|(&binding, held)| {
                binding < outer_bindings && held.iter().any(|&id| self.bw.loans[id].lent)
            })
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
                    broken: self.state.broken.contains_key(&(holder, id)),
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
                    let holder_only = matches!(s, Src::Reborrow(..));
                    let kind = if *m { LoanKind::Mut } else { LoanKind::Shared };
                    let view_role = view_role.unwrap_or(ViewRole::Derived);
                    let lent = self.lends(*v);
                    let mut loan = self.bw.loans.len();
                    if lent {
                        if holder_only && self.vars[*v].scope_end.is_some() {
                            // Nothing can name the owner again.
                            continue;
                        }
                        let key = LentKey {
                            owner: *v,
                            path: f.clone(),
                            kind,
                            holder_only,
                            iterator_only,
                            view_role,
                            unproven: false,
                            at: at.clone(),
                        };
                        loan = *self.bw.lent.entry(key).or_insert(loan);
                    }
                    ids.push(loan);
                    if loan < self.bw.loans.len() {
                        continue;
                    }
                    if matches!(s, Src::Reborrow(..))
                        && self.facts.checked_string_reborrows.contains_key(&at)
                    {
                        let parent = self.holds_of(*v);
                        if !parent.is_empty() {
                            self.bw.string_reborrow_parents.insert(loan, parent);
                        }
                    }
                    self.bw.owned_loans.entry(*v).or_default().push(loan);
                    self.bw.loans.push(Loan {
                        owner: Some(*v),
                        holder_only,
                        path: f.clone(),
                        kind,
                        iterator_only,
                        view_role,
                        lent,
                        unproven: false,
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
                            let id = self.bw.loans.len();
                            ids.push(id);
                            if let Some(owner) = loan.owner {
                                self.bw.owned_loans.entry(owner).or_default().push(id);
                            }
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
                        lent: false,
                        unproven: false,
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
        let proven = |src: &Src| !matches!(src, Src::Loan(id) if self.bw.loans[*id].unproven);
        if srcs.iter().any(proven) {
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
        self.state.broken.retain(|(holder, _), _| *holder != h);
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
                || self.lends(v)
                // A value lent from an exclusive reference can be held next
                // to others, so only the access of `v` itself counts there.
                || self.holds_of(v).iter().any(|l| {
                    let loan = &self.bw.loans[*l];
                    loan.kind == LoanKind::Mut && !loan.lent
                }))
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

    /// `r` used while another name holds its value.
    fn lent_conflict(
        &self,
        code: &'static str,
        a: &Access,
        loan: &Loan,
        holder: usize,
        later: &Span,
    ) -> Diagnostic {
        let place = self.render(a.v, &a.path);
        let owner = self.render(a.v, &loan.path);
        let part = self.vars[holder].name == PART;
        let names_value = self.reference_holder(holder);
        let holder = if part {
            "an earlier part of this expression".to_string()
        } else {
            format!("`{}`", self.vars[holder].name)
        };
        let verb = match a.kind {
            Acc::Read | Acc::Shared => "use",
            Acc::Write | Acc::Rebind => "write",
            Acc::Move => "move",
            Acc::Mut => "lend",
        };
        let how = if loan.kind == LoanKind::Mut {
            "holds"
        } else {
            "reads"
        };
        let note = if part {
            let in_call = a
                .node
                .ancestors()
                .find(|n| {
                    matches!(n.kind(), K::CALL_EXPR | K::TUPLE_EXPR | K::LIST_EXPR)
                        && contains(n, &loan.at)
                })
                .is_some_and(|n| n.kind() == K::CALL_EXPR);
            match (in_call, a.kind) {
                (true, Acc::Mut | Acc::Move) => format!(
                    "a call cannot take `{owner}` twice: pass it to one parameter, or make separate calls"
                ),
                (true, _) => format!(
                    "a call cannot take `{owner}` and use it in another argument: do that before the call and pass the result"
                ),
                (false, _) => {
                    format!("one value cannot hold `{owner}` twice: use it in one place only")
                }
            }
        } else if names_value && loan.kind == LoanKind::Mut {
            format!("use {holder} here, or move this after the last use of {holder}")
        } else {
            format!("move this after the last use of {holder}")
        };
        Diagnostic::error(
            code,
            format!("cannot {verb} `{place}` while {holder} {how} the value of `{owner}`"),
            span(&a.node),
        )
        .with_label(loan.at.clone(), format!("`{owner}` is lent here"))
        .with_label(later.clone(), format!("{holder} is used here"))
        .with_note(format!("{note} (spec §7.4)"))
    }

    /// Judge the function's records (called at its end).
    pub(super) fn finish_borrows(&mut self) {
        let bw = std::mem::take(&mut self.bw);
        let mut out = Vec::new();
        let mut lent: Vec<_> = bw.lent_conflicts.iter().collect();
        lent.sort_by_key(|(key, _)| **key);
        let mut lent = lent.into_iter().peekable();
        for (id, a) in bw.accesses.iter().enumerate() {
            while let Some((&(_, l), (holder, later))) =
                lent.next_if(|((access, _), _)| *access == id)
            {
                let loan = &bw.loans[l];
                if let Some(code) = conflict_code(loan, a.kind) {
                    out.push(self.lent_conflict(code, a, loan, *holder, later));
                }
            }
            for (l, holders) in &a.active {
                let loan = &bw.loans[*l];
                if loan.owner != Some(a.v) || !overlap(&loan.path, &a.path) {
                    continue;
                }
                let Some(code) = conflict_code(loan, a.kind) else {
                    continue;
                };
                let requires_same_loan = self.facts.checked_string_reborrows.contains_key(&loan.at);
                let region = self.later_use_region(a, loan);
                let mut conflict = false;
                let mut later: Option<&Span> = None;
                for (h, at, node, loans) in &bw.uses {
                    if !holders.contains(h) {
                        continue;
                    }
                    let same_loan = loans.contains(l);
                    if requires_same_loan && !same_loan {
                        continue;
                    }
                    let decl = &self.vars[*h].decl;
                    // Keep the existing conflict decision even when the label is unproven.
                    if !conflict {
                        conflict = reaches(a, at, node, decl);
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
        self.bw.record_last_uses(f);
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
            lent: false,
            unproven: false,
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
