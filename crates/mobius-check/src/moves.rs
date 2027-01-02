//! Move checking (spec §7.1, §4.9): use after move (E0701) and moves out of
//! a borrow (E0702), flow-sensitive within each function body. The borrow
//! checker (`borrows`, §7.2–§7.6) rides on the same walk.
//!
//! The pass runs after type checking and reads, per expression, whether its
//! type is copy (`typeck::Facts`). When the type is not known the value is
//! treated as moved: the checker reports rather than accepts, and the
//! diagnostic says so.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use mobius_diagnostics::{Applicability, Diagnostic, Edit, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken, jump_target};

use crate::modules::Pkg;
use crate::typeck::{
    BorrowAccess, BorrowedOptionBinding, Facts, OptionBindingSource, Owner, generic_params,
    ref_access,
};

#[path = "borrows.rs"]
mod borrows;
pub(crate) use borrows::check_signature;
use borrows::{Acc, Borrows, FnSig, LoopLoanOrigins, MethodInfo};
pub(super) use borrows::{carrying, tails};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SelfMode {
    Value,
    Shared,
    Mut,
}

/// A function's written return type.
pub(super) fn ret_type(f: &SyntaxNode) -> Option<SyntaxNode> {
    child(f, K::RET_TYPE).and_then(|r| r.children().find(|c| c.kind().is_type()))
}

pub(super) fn self_mode(f: &SyntaxNode, pkg: &Pkg) -> Option<SelfMode> {
    let s = child(f, K::PARAM_LIST).and_then(|l| child(&l, K::SELF_PARAM))?;
    // `self: R` borrows as what the alias `R` stands for does.
    let written = receiver_type(&s, pkg).filter(|t| t.kind() == K::REF_TYPE);
    let toks: Vec<K> = written
        .unwrap_or(s)
        .descendants_with_tokens()
        .filter_map(|x| x.into_token())
        .map(|t| t.kind())
        .collect();
    Some(if toks.contains(&K::AMP_MUT) {
        SelfMode::Mut
    } else if toks.contains(&K::AMP) {
        SelfMode::Shared
    } else {
        SelfMode::Value
    })
}

const PRIMS: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64", "u128", "int", "isize", "usize",
    "f32", "f64", "bool", "char", "void", "never",
];

/// Std collection, `String` and iterator methods that take their receiver
/// by reference (spec §4.3, §4.4, §4.9, §7.2, §7.7, §7.8).
const STD_BORROWING: &[&str] = &[
    "clone", "push", "iter", "iterMut", "get", "getMut", "len", "isEmpty", "contains", "first",
    "last", "pop", "insert", "remove", "keys", "values", "toString", "sum", "count", "map",
    "filter", "bytes", "chars", "parse", "join",
];

/// Std types whose methods are std methods.
const STD_TYPES: &[&str] = &["List", "Map", "Set", "String", "str", "Option", "Iter"];

/// The std collections and strings. Their known methods read the receiver
/// unless they consume it ([`std_consuming`]); a name not known moves it.
const STD_COLLECTIONS: &[&str] = &["List", "Map", "Set", "String", "str"];

/// Std collection and string methods that read their receiver, beyond
/// [`STD_BORROWING`] and the mutating ones: the spec §7.1 std method lists
/// that return a borrow of the receiver or an owned value, plus `find` and
/// `splitWhitespace`. Iterator adapters are not here: on a collection they
/// stay unknown and move it.
const STD_COLLECTION_READING: &[&str] = &[
    "trim",
    "asStr",
    "split",
    "splitWhitespace",
    "lines",
    "windows",
    "chunks",
    "collect",
    "toList",
    "forEach",
    "fold",
    "any",
    "all",
    "position",
    "find",
    "toUpper",
    "toLower",
    "startsWith",
    "endsWith",
    "eq",
    "cmp",
    "containsKey",
];

fn span(n: &SyntaxNode) -> Span {
    let r = n.text_range();
    r.start().into()..r.end().into()
}

fn tspan(t: &SyntaxToken) -> Span {
    let r = t.text_range();
    r.start().into()..r.end().into()
}

fn first_token(n: &SyntaxNode, kind: K) -> Option<SyntaxToken> {
    n.children_with_tokens()
        .filter_map(|x| x.into_token())
        .find(|t| t.kind() == kind)
}

fn child(n: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    n.children().find(|c| c.kind() == kind)
}

fn is_expr(k: K) -> bool {
    matches!(
        k,
        K::LITERAL
            | K::TEMPLATE
            | K::PATH_EXPR
            | K::PAREN_EXPR
            | K::TUPLE_EXPR
            | K::LIST_EXPR
            | K::STRUCT_LIT
            | K::IF_EXPR
            | K::MATCH_EXPR
            | K::FOR_EXPR
            | K::WHILE_EXPR
            | K::LOOP_EXPR
            | K::RETURN_EXPR
            | K::BREAK_EXPR
            | K::CONTINUE_EXPR
            | K::COMPTIME_EXPR
            | K::ERROR_EXPR
            | K::OK_EXPR
            | K::BUILTIN_EXPR
            | K::LAMBDA
            | K::BIN_EXPR
            | K::RANGE_EXPR
            | K::PREFIX_EXPR
            | K::CAST_EXPR
            | K::FIELD_EXPR
            | K::CALL_EXPR
            | K::INDEX_EXPR
            | K::UNWRAP_EXPR
            | K::CATCH_EXPR
            | K::BLOCK
    )
}

fn exprs(n: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> + use<> {
    n.children().filter(|c| is_expr(c.kind()))
}

/// Whether a written type is copy (§4.9), when that can be told from the
/// syntax alone: primitives, borrows and slices copy; a fixed array copies
/// if its element does; a named type that is not primitive moves.
fn syn_copy(t: &SyntaxNode) -> Option<bool> {
    match t.kind() {
        K::REF_TYPE | K::SLICE_TYPE => Some(true),
        K::FN_TYPE => Some(first_token(t, K::ESCAPING_KW).is_none()),
        K::ARRAY_TYPE | K::TUPLE_TYPE => {
            let mut all = true;
            for c in t.children().filter(|c| c.kind().is_type()) {
                match syn_copy(&c) {
                    Some(true) => {}
                    Some(false) => return Some(false),
                    None => all = false,
                }
            }
            if all { Some(true) } else { None }
        }
        K::PATH_TYPE => {
            if child(t, K::GENERIC_ARGS).is_some() {
                return Some(false);
            }
            let text = t.text().to_string();
            let text = text.trim();
            Some(PRIMS.contains(&text))
        }
        _ => None,
    }
}

/// The struct name a written type refers to, through one borrow.
fn type_name(t: &SyntaxNode) -> Option<String> {
    match t.kind() {
        K::PATH_TYPE if child(t, K::GENERIC_ARGS).is_none() => {
            Some(t.text().to_string().trim().to_string())
        }
        K::REF_TYPE => t
            .children()
            .find(|c| c.kind().is_type())
            .and_then(|i| type_name(&i)),
        _ => None,
    }
}

#[derive(Clone, Debug)]
struct Mv {
    at: Span,
    /// The type was not known, so the move is assumed.
    unsure: bool,
    /// Moved into a lambda's captures.
    capture: bool,
    /// Moved on only some of the paths that joined.
    joined: bool,
}

#[derive(Clone, Debug)]
enum Slot {
    Moved(Mv),
    /// Fields moved out (each a field path from the binding).
    Partial(Vec<(Vec<String>, Mv)>),
}

#[derive(Clone, Default)]
struct State {
    /// Bindings that are not fully live; every other binding is live.
    slots: HashMap<usize, Slot>,
    /// No path reaches here (after `return`, `break`, `continue`).
    dead: bool,
    /// Current tuple and iterator storage, tracked through rebinding and control-flow joins.
    storage: HashMap<usize, Storage>,
    /// Captured bindings written on any path, or fully replaced on every path.
    storage_writes: HashSet<usize>,
    storage_replacements: HashSet<usize>,
    /// Per binding, the loans it holds (§7.4).
    holds: HashMap<usize, Vec<usize>>,
    /// The access mode of a reference value, independent of its source loans.
    borrow_values: HashMap<usize, BorrowValue>,
    /// Loans retained by an outer holder after their local owner died.
    expired_loans: HashMap<usize, usize>,
    /// Borrow accesses on paths that reach this point inside a while-let.
    condition_accesses: HashSet<usize>,
}

/// How a call's result can carry one of its arguments.
#[derive(Clone, Copy, PartialEq)]
enum Holds {
    /// A generic function that returns what it was given.
    Argument,
    /// An enum case around it.
    Case,
}

#[derive(Clone, Copy, Default)]
struct BorrowValue {
    access: Option<BorrowAccess>,
    /// The value or binding participates in checked Option payload borrowing.
    checked: bool,
    /// A field or index read can supply a value or serve as a returned borrow.
    shared_projection: bool,
    string_reference: bool,
    /// A compatible reference result whose source is tracked by the call rules.
    opaque_string_reference: bool,
    /// The value is a `&T`. Unlike `access`, a call result has it only
    /// when the callee returns a reference, not when an argument is one.
    read_only: bool,
    /// `read_only` because a case such as `Some(x)` holds a `&T`; the
    /// value itself is not one, so `&mut` of its binding is exclusive.
    wrapped: bool,
}

impl BorrowValue {
    fn restrict(&mut self, source: Option<Self>) {
        if let Some(source) = source {
            self.checked |= source.checked;
            if source.access == Some(BorrowAccess::Shared) {
                self.access = source.access;
            }
        }
    }

    fn join(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        let access = match (a.and_then(|v| v.access), b.and_then(|v| v.access)) {
            (Some(BorrowAccess::Shared), _) | (_, Some(BorrowAccess::Shared)) => {
                Some(BorrowAccess::Shared)
            }
            (Some(BorrowAccess::Exclusive), Some(BorrowAccess::Exclusive)) => {
                Some(BorrowAccess::Exclusive)
            }
            _ => None,
        };
        let checked = a.is_some_and(|v| v.checked) || b.is_some_and(|v| v.checked);
        let shared_projection =
            a.is_some_and(|v| v.shared_projection) || b.is_some_and(|v| v.shared_projection);
        let string_reference =
            a.is_some_and(|v| v.string_reference) && b.is_some_and(|v| v.string_reference);
        let opaque_string_reference = !string_reference
            && [a, b].into_iter().all(|value| {
                value.is_some_and(|v| v.string_reference || v.opaque_string_reference)
            });
        let read_only = a.is_some_and(|v| v.read_only) || b.is_some_and(|v| v.read_only);
        let wrapped = read_only
            && [a, b]
                .into_iter()
                .all(|value| value.is_none_or(|v| v.wrapped || !v.read_only));
        (access.is_some() || checked || shared_projection || read_only).then_some(Self {
            read_only,
            wrapped,
            access,
            checked,
            shared_projection,
            string_reference,
            opaque_string_reference,
        })
    }
}

impl State {
    fn end_iteration(&mut self, first_local: usize, end: usize, loans: &[borrows::Loan]) {
        self.end_local_scope(|id| id >= first_local, end, loans);
    }

    fn end_local_scope(
        &mut self,
        is_local: impl Fn(usize) -> bool,
        end: usize,
        loans: &[borrows::Loan],
    ) {
        self.slots.retain(|&id, _| !is_local(id));
        self.storage.retain(|&id, _| !is_local(id));
        self.holds.retain(|&id, _| !is_local(id));
        self.borrow_values.retain(|&id, _| !is_local(id));
        for &loan in self.holds.values().flatten() {
            if loans[loan].lifetime_owner().is_some_and(&is_local) {
                self.expired_loans.entry(loan).or_insert(end);
            }
        }
        self.expired_loans
            .retain(|loan, _| self.holds.values().any(|held| held.contains(loan)));
    }
}

fn joined(slot: Slot) -> Slot {
    match slot {
        Slot::Moved(mut m) => {
            m.joined = true;
            Slot::Moved(m)
        }
        Slot::Partial(list) => Slot::Partial(
            list.into_iter()
                .map(|(p, mut m)| {
                    m.joined = true;
                    (p, m)
                })
                .collect(),
        ),
    }
}

fn join(a: State, mut b: State) -> State {
    if a.dead {
        return b;
    }
    if b.dead {
        return a;
    }
    let mut out = a;
    out.storage.retain(|id, storage| {
        if let Some(other) = b.storage.get(id) {
            *storage = storage.common(other);
            true
        } else {
            false
        }
    });
    out.storage_writes.extend(b.storage_writes);
    out.storage_replacements
        .retain(|id| b.storage_replacements.contains(id));
    out.expired_loans.extend(b.expired_loans);
    out.condition_accesses.extend(b.condition_accesses);
    out.borrow_values.retain(|v, value| {
        if let Some(joined) = BorrowValue::join(Some(*value), b.borrow_values.remove(v)) {
            *value = joined;
            true
        } else {
            false
        }
    });
    out.borrow_values.extend(
        b.borrow_values.into_iter().filter_map(|(v, value)| {
            BorrowValue::join(None, Some(value)).map(|joined| (v, joined))
        }),
    );
    for (k, ls) in &b.holds {
        let e = out.holds.entry(*k).or_default();
        for l in ls {
            if !e.contains(l) {
                e.push(*l);
            }
        }
    }
    let only_a: Vec<usize> = out
        .slots
        .keys()
        .filter(|k| !b.slots.contains_key(k))
        .copied()
        .collect();
    for k in only_a {
        if let Some(v) = out.slots.remove(&k) {
            out.slots.insert(k, joined(v));
        }
    }
    for (k, v) in b.slots {
        let merged = match (out.slots.remove(&k), v) {
            (None, v) => joined(v),
            (Some(Slot::Moved(m)), _) | (Some(Slot::Partial(_)), Slot::Moved(m)) => Slot::Moved(m),
            (Some(Slot::Partial(mut x)), Slot::Partial(y)) => {
                for (p, m) in y {
                    if !x.iter().any(|(q, _)| *q == p) {
                        x.push((p, m));
                    }
                }
                Slot::Partial(x)
            }
        };
        out.slots.insert(k, merged);
    }
    out
}

/// Storage evidence independent of the loans a value carries. Preserve the
/// shape of tuples and Option payloads so patterns can use per-element evidence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Storage {
    #[default]
    Unknown,
    Reference,
    IteratorReference(BorrowAccess),
    /// A reference yielded by a checked iterator extraction or loop.
    CheckedIteratorReference(BorrowAccess),
    IteratorView(BorrowAccess),
    Owned,
    OwnedCopy,
    Tuple(Slots),
    EmptyOption,
    Option(Box<Self>),
    List(Box<Self>),
    Iter(Box<Self>),
}

/// A tuple has more than `MAX_TUPLE_SLOTS`. The checks accept what has unknown
/// storage, so this is an error, E0311.
#[derive(Debug)]
pub(super) struct TooLarge;

mod slots {
    use super::{Rc, Storage, TooLarge};

    /// The most slots a tuple may have, those of the tuples in it included:
    /// each join of two branches walks them all.
    pub(crate) const MAX_TUPLE_SLOTS: usize = 1 << 10;

    /// The slots of a tuple. They are private, so that no tuple is built
    /// without a look at the limit. Shared, so that storage made of copies of
    /// a tuple does not grow.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Slots(Rc<[Storage]>);

    impl Slots {
        pub(super) fn new(slots: impl IntoIterator<Item = Storage>) -> Result<Self, TooLarge> {
            let slots: Rc<[Storage]> = slots.into_iter().collect();
            if slots.iter().map(Storage::slots).sum::<usize>() > MAX_TUPLE_SLOTS {
                return Err(TooLarge);
            }
            Ok(Slots(slots))
        }

        /// What both tuples, of the same length, have in common.
        pub(super) fn common(&self, other: &Self) -> Self {
            if self.is(other) {
                return self.clone();
            }
            Slots(
                self.iter()
                    .zip(other.iter())
                    .map(|(a, b)| a.common(b))
                    .collect(),
            )
        }

        pub(crate) fn is(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.0, &other.0)
        }

        pub(super) fn get_mut(&mut self, index: usize) -> Option<&mut Storage> {
            Rc::make_mut(&mut self.0).get_mut(index)
        }
    }

    impl std::ops::Deref for Slots {
        type Target = [Storage];

        fn deref(&self) -> &[Storage] {
            &self.0
        }
    }
}
pub(crate) use slots::MAX_TUPLE_SLOTS;
use slots::Slots;

/// E0311 for the type or the value at `at`.
pub(crate) fn tuple_too_large(at: Span) -> Diagnostic {
    Diagnostic::error(
        "E0311",
        format!("tuple is too large: it has more than {MAX_TUPLE_SLOTS} slots"),
        at,
    )
    .with_note("the slots of the tuples in it count too; use a struct for a part of it")
}

impl Storage {
    pub(super) fn tuple(slots: impl IntoIterator<Item = Self>) -> Result<Self, TooLarge> {
        Slots::new(slots).map(Self::Tuple)
    }

    fn slots(&self) -> usize {
        match self {
            Self::Tuple(slots) => slots.iter().map(Self::slots).sum::<usize>() + 1,
            Self::Option(item) | Self::List(item) | Self::Iter(item) => item.slots(),
            _ => 1,
        }
    }

    /// The type check reports a written type that is too large.
    pub(super) fn written(ty: &SyntaxNode, shadowed: &HashSet<String>) -> Self {
        Self::written_value(ty, shadowed, false).unwrap_or_default()
    }

    fn written_value(
        ty: &SyntaxNode,
        shadowed: &HashSet<String>,
        iterator_item: bool,
    ) -> Result<Self, TooLarge> {
        let reference = |access| {
            if iterator_item {
                Self::IteratorReference(access)
            } else {
                Self::Reference
            }
        };
        Ok(match ty.kind() {
            K::REF_TYPE => reference(ref_access(ty).unwrap_or(BorrowAccess::Shared)),
            K::SLICE_TYPE => reference(BorrowAccess::Shared),
            K::PATH_TYPE => {
                let head = path_head(ty);
                if std_named(ty, &["str"], shadowed).is_some() {
                    return Ok(reference(BorrowAccess::Shared));
                }
                if generic_in_scope(ty, &head) {
                    return Ok(Self::Unknown);
                }
                if std_named(ty, &["Option", "List", "Iter"], shadowed).is_some() {
                    if let Some(payload) = child(ty, K::GENERIC_ARGS)
                        .and_then(|args| args.children().find(|c| c.kind().is_type()))
                    {
                        let payload =
                            Box::new(Self::written_value(&payload, shadowed, head == "Iter")?);
                        return Ok(match head.as_str() {
                            "Option" => Self::Option(payload),
                            "Iter" => Self::Iter(payload),
                            _ => Self::List(payload),
                        });
                    }
                }
                if iterator_item && std_named(ty, PRIMS, shadowed).is_some() {
                    Self::OwnedCopy
                } else {
                    Self::Owned
                }
            }
            K::TUPLE_TYPE => {
                let slots = (ty.children().filter(|c| c.kind().is_type()))
                    .map(|c| Self::written_value(&c, shadowed, iterator_item))
                    .collect::<Result<Vec<_>, _>>()?;
                if first_token(ty, K::COMMA).is_some() {
                    return Self::tuple(slots);
                }
                slots.into_iter().next().unwrap_or(Self::Owned)
            }
            _ => Self::Owned,
        })
    }

    pub(super) fn is_reference(&self) -> bool {
        self == &Self::Reference || self.iterator_access().is_some()
    }

    fn iterator_access(&self) -> Option<BorrowAccess> {
        match *self {
            Self::IteratorReference(access)
            | Self::CheckedIteratorReference(access)
            | Self::IteratorView(access) => Some(access),
            _ => None,
        }
    }

    pub(super) fn owned_iterator_item(&self) -> bool {
        match self {
            Self::Owned | Self::OwnedCopy => true,
            Self::Tuple(items) => items.iter().all(Self::owned_iterator_item),
            _ => false,
        }
    }

    fn contains_iterator(&self) -> bool {
        match self {
            Self::Iter(_) => true,
            Self::Tuple(items) => items.iter().any(Self::contains_iterator),
            _ => false,
        }
    }

    pub(super) fn common(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Tuple(a), Self::Tuple(b)) if a.len() == b.len() => Self::Tuple(a.common(b)),
            (Self::Option(a), Self::Option(b)) => Self::Option(Box::new(a.common(b))),
            (Self::EmptyOption, option @ Self::Option(_))
            | (option @ Self::Option(_), Self::EmptyOption) => option.clone(),
            (Self::List(a), Self::List(b)) => Self::List(Box::new(a.common(b))),
            (Self::Iter(a), Self::Iter(b)) => Self::Iter(Box::new(a.common(b))),
            _ if self == other => self.clone(),
            (Self::Owned | Self::OwnedCopy, Self::Owned | Self::OwnedCopy) => Self::Owned,
            _ if self.is_reference() && other.is_reference() => Self::Reference,
            _ => Self::Unknown,
        }
    }

    fn at_fields_mut(&mut self, fields: &[String]) -> Option<&mut Self> {
        let mut current = self;
        for field in fields {
            let Self::Tuple(items) = current else {
                return None;
            };
            current = items.get_mut(field.parse::<usize>().ok()?)?;
        }
        Some(current)
    }

    fn conflicts(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => false,
            (Self::Tuple(a), Self::Tuple(b)) => {
                a.len() != b.len() || a.iter().zip(b.iter()).any(|(a, b)| a.conflicts(b))
            }
            (Self::Option(a), Self::Option(b))
            | (Self::List(a), Self::List(b))
            | (Self::Iter(a), Self::Iter(b)) => a.conflicts(b),
            (a, b) if a.is_reference() && b.is_reference() => false,
            (a, b) if a.is_reference() || b.is_reference() => true,
            _ => false,
        }
    }

    fn project(&self, pat: &SyntaxNode, bindings: &mut HashMap<Span, Self>) {
        match (pat.kind(), self) {
            (K::IDENT_PAT, _) => {
                if let Some(name) = first_token(pat, K::IDENT) {
                    bindings.insert(tspan(&name), self.clone());
                }
            }
            (K::TUPLE_PAT, Self::Tuple(elements)) if elements.len() == pat.children().count() => {
                for (p, element) in pat.children().zip(elements.iter()) {
                    element.project(&p, bindings);
                }
            }
            (K::CASE_PAT, Self::Option(payload))
                if child(pat, K::PATH).is_some_and(|path| path.text() == "Some") =>
            {
                if let Some(p) = pat.children().find(|c| c.kind() != K::PATH) {
                    payload.project(&p, bindings);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
struct Var {
    name: String,
    /// Declared as a borrow (`&T`, `[]T`, `&x`): it copies, and nothing
    /// may be moved out of it.
    borrow: bool,
    /// Copyness from the written type, when the checker's type is unknown.
    copy: Option<bool>,
    /// The struct it holds (through a borrow), for field copyness.
    ty_name: Option<String>,
    /// Its written type is a std type (methods are std methods).
    std: bool,
    /// For a written list, slice, array or map type: whether its element
    /// (map value) type copies, and the element's struct name.
    elem: Option<(Option<bool>, Option<String>)>,
    /// Its written type, when it has a single-name declaration with one.
    ty: Option<SyntaxNode>,
    /// Parameter access for a function value held by this local.
    fn_arg_access: Vec<Option<BorrowAccess>>,
    /// A parameter of the function.
    param: bool,
    /// Declared `var` or `&mut` (may be borrowed `&mut`).
    mutable: bool,
    /// Its value carries a borrow (from its type or its initializer).
    carry: bool,
    storage: Storage,
    checked_collection_alias_of: Option<usize>,
    /// Where it is declared.
    decl: Span,
    /// End of the lexical scope, once traversal leaves it.
    scope_end: Option<usize>,
    /// A non-escaping function parameter (borrow-carrying, §7.6).
    fn_nonesc: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Transfer into a position that takes ownership of the value.
    Own,
    /// Transfer the expression as-is, allowing an inferred alias of a view.
    Move,
    Read,
}

struct LoopCtx {
    node: SyntaxNode,
    breaks: Vec<State>,
    conts: Vec<State>,
    /// Defer frames open outside the loop.
    frames: usize,
    /// Bindings with a smaller id belong outside the loop.
    first_local: usize,
    tracks_condition: bool,
}

struct LambdaCtx {
    /// Bindings with a smaller id belong outside the lambda.
    var_base: usize,
    escaping: bool,
    /// Escapes the function: may not capture borrows (E0705).
    strict: bool,
    outer: State,
    captures: Vec<(usize, Mv)>,
    shared_return: bool,
    map_result: Option<CallbackResult>,
    storage_exits: Option<Vec<State>>,
}

#[derive(Clone)]
struct StorageWrite {
    binding: usize,
    string_reference: bool,
    opaque_string_reference: bool,
    storage: Storage,
    loans: Vec<usize>,
    replaces: bool,
}

#[derive(Default)]
struct CallbackResult {
    storage: Option<Storage>,
    sources: Vec<borrows::Src>,
    escaping: bool,
}

impl CallbackResult {
    fn add(&mut self, storage: Storage, sources: Vec<borrows::Src>) {
        self.storage = Some(
            self.storage
                .take()
                .map_or_else(|| storage.clone(), |other| other.common(&storage)),
        );
        self.sources.extend(sources);
    }
}

/// An open block.
#[derive(Clone)]
struct Frame {
    block: SyntaxNode,
    /// Bindings with a smaller id belong outside the block.
    first_local: usize,
    defers: Vec<SyntaxNode>,
}

/// The per-function context a lambda body replaces.
#[derive(Default)]
struct FnCtx {
    loops: Vec<LoopCtx>,
    frames: Vec<Frame>,
    errdefers: Vec<SyntaxNode>,
}

struct Mover<'a> {
    pkg: &'a Pkg,
    me: usize,
    /// While collecting another module: its resolved-name prefix.
    prefix: Option<String>,
    facts: &'a Facts,
    /// In a `catch` fallback without a binding.
    plain_fallback: bool,
    checked_option_bindings: HashMap<Span, bool>,
    src: String,
    diags: Vec<Diagnostic>,
    /// Expressions with a tuple that is too large, by where they start.
    too_large: RefCell<BTreeMap<usize, Span>>,
    seen: HashSet<(&'static str, Span)>,
    vars: Vec<Var>,
    scopes: Vec<Vec<(String, usize)>>,
    state: State,
    branch_values: HashMap<Span, Option<BorrowValue>>,
    /// Sources captured before the scope of a yielding branch or block closes.
    pub(super) branch_sources: HashMap<Span, Vec<borrows::Src>>,
    branch_storage: HashMap<Span, Storage>,
    map_results: HashMap<Span, CallbackResult>,
    view_callback_sources: HashMap<Span, Vec<borrows::Src>>,
    cx: FnCtx,
    lambdas: Vec<LambdaCtx>,
    local_storage_writes: HashMap<usize, Vec<StorageWrite>>,
    /// Inside a defer body run at an exit.
    in_defer: usize,
    /// Top-level functions: per parameter, its name and whether it is a
    /// non-escaping function type.
    fns: HashMap<String, Vec<(Option<String>, bool)>>,
    /// (impl target, method) -> takes `self` by value.
    typed_methods: HashMap<(String, String), bool>,
    /// Struct name -> field name -> written field type copies.
    fields: HashMap<String, HashMap<String, Option<bool>>>,
    /// Struct name -> field name -> its written type and the resolved-name
    /// prefix of the module declaring it.
    field_tys: HashMap<String, HashMap<String, (SyntaxNode, Option<String>)>>,
    /// Per module (by resolved-name prefix, `None` for the checked one),
    /// the std type names it declares as its own items or binds as import
    /// aliases: a type written there with one of these names is not std.
    shadowed: HashMap<Option<String>, HashSet<String>>,
    /// The `impl` target while checking its methods.
    impl_self: Option<String>,
    /// Enum case name -> per payload field, whether its written type copies
    /// (`None` for the whole case when enums disagree).
    cases: HashMap<String, Option<Vec<Option<bool>>>>,
    /// Borrow records of the function being checked.
    bw: Borrows,
    /// Top-level function signatures.
    sigs: HashMap<String, FnSig>,
    /// (impl target, method) -> self mode and whether it returns a borrow.
    method_infos: HashMap<(String, String), MethodInfo>,
    /// Method name -> every declaration's info.
    method_names: HashMap<String, Vec<MethodInfo>>,
}

pub(crate) fn check(pkg: &Pkg, me: usize, facts: &Facts) -> (Vec<Diagnostic>, HashSet<Span>) {
    let root = &pkg.mods[me].root;
    let mut m = Mover {
        pkg,
        me,
        prefix: None,
        facts,
        plain_fallback: false,
        checked_option_bindings: HashMap::new(),
        src: root.text().to_string(),
        diags: Vec::new(),
        too_large: RefCell::default(),
        seen: HashSet::new(),
        vars: Vec::new(),
        scopes: Vec::new(),
        state: State::default(),
        branch_values: HashMap::new(),
        branch_sources: HashMap::new(),
        branch_storage: HashMap::new(),
        map_results: HashMap::new(),
        view_callback_sources: HashMap::new(),
        cx: FnCtx::default(),
        lambdas: Vec::new(),
        local_storage_writes: HashMap::new(),
        in_defer: 0,
        fns: HashMap::new(),
        typed_methods: HashMap::new(),
        fields: HashMap::new(),
        field_tys: HashMap::new(),
        shadowed: HashMap::new(),
        impl_self: None,
        cases: HashMap::new(),
        bw: Borrows::default(),
        sigs: HashMap::new(),
        method_infos: HashMap::new(),
        method_names: HashMap::new(),
    };
    m.collect(root);
    // Other modules' functions, methods and fields, under their resolved
    // names (`package.module.name`), for calls and receivers of their types.
    for (i, info) in pkg.mods.iter().enumerate() {
        if i != me {
            m.prefix = Some(info.id.clone());
            m.collect(&info.root);
        }
    }
    m.prefix = None;
    for item in root.children() {
        m.item(&item);
    }
    for f in root.descendants().filter(|d| d.kind() == K::FN_DECL) {
        if let Some(d) = check_signature(&f, m.pkg) {
            m.diags.push(d);
        }
    }
    m.diags
        .extend(m.too_large.take().into_values().map(tuple_too_large));
    let checked_reads = facts
        .borrowed_option_reads
        .iter()
        .filter(|(_, binding)| m.checked_option_bindings.get(*binding) == Some(&true))
        .map(|(read, _)| read.clone())
        .collect();
    (m.diags, checked_reads)
}

/// Whether a written type is `&T`.
fn written_shared(t: &SyntaxNode) -> bool {
    t.kind() == K::REF_TYPE && ref_access(t) == Some(BorrowAccess::Shared)
}

/// The written type of a `self` parameter, aliases expanded.
pub(super) fn receiver_type(p: &SyntaxNode, pkg: &Pkg) -> Option<SyntaxNode> {
    param_type(p).map(|t| pkg.expand(&t))
}

fn param_type(p: &SyntaxNode) -> Option<SyntaxNode> {
    p.children().find(|c| c.kind().is_type())
}

impl Mover<'_> {
    /// A written type as the checks read it: aliases that stand for a
    /// borrow are expanded.
    pub(super) fn expanded(&self, t: Option<SyntaxNode>) -> Option<SyntaxNode> {
        t.map(|t| self.pkg.expand(&t))
    }

    /// The table key of a name declared in the module being collected.
    fn key(&self, name: &str) -> String {
        match &self.prefix {
            Some(p) => format!("{p}.{name}"),
            None => name.to_string(),
        }
    }

    /// A written type or path name resolved through the checked module's
    /// imports: `u.User` becomes `package.module.User`.
    fn canon(&self, name: &str) -> String {
        match self.pkg.member(self.me, name) {
            // An expansion may name an item of this module in full.
            Some((t, rest)) if t == self.me && name.matches('.').count() > 1 => rest.to_string(),
            Some((t, rest)) => format!("{}.{rest}", self.pkg.mods[t].id),
            None => name.to_string(),
        }
    }

    fn tname(&self, t: &SyntaxNode) -> Option<String> {
        let name = type_name(t)?;
        (!generic_in_scope(t, &name)).then(|| self.canon(&name))
    }

    /// `alias.f` naming a function of an imported module (no local of the
    /// alias's name in scope): its resolved name.
    pub(super) fn module_fn(&self, callee: &SyntaxNode) -> Option<String> {
        if callee.kind() != K::FIELD_EXPR {
            return None;
        }
        let recv = exprs(callee).next()?;
        if recv.kind() != K::PATH_EXPR || self.place(&recv).is_some() {
            return None;
        }
        let head = recv.text().to_string();
        let &t = self.pkg.mods[self.me].aliases.get(head.trim())?;
        let m = last_ident(callee)?;
        Some(format!("{}.{m}", self.pkg.mods[t].id))
    }

    fn collect(&mut self, root: &SyntaxNode) {
        for item in root.children() {
            if !matches!(
                item.kind(),
                K::FN_DECL | K::IMPL_DECL | K::CONST_DECL | K::TEST_DECL | K::IMPORT
            ) {
                if let Some(n) = first_token(&item, K::IDENT) {
                    if STD_TYPES.contains(&n.text()) || PRIMS.contains(&n.text()) {
                        self.shadowed
                            .entry(self.prefix.clone())
                            .or_default()
                            .insert(n.text().to_string());
                    }
                }
            }
        }
        for item in root.children() {
            match item.kind() {
                K::FN_DECL => {
                    let Some(name) = first_token(&item, K::IDENT) else {
                        continue;
                    };
                    let params = child(&item, K::PARAM_LIST)
                        .map(|l| {
                            l.children()
                                .filter(|p| p.kind() == K::PARAM)
                                .map(|p| {
                                    let pname = child(&p, K::IDENT_PAT)
                                        .and_then(|i| first_token(&i, K::IDENT))
                                        .map(|t| t.text().to_string());
                                    let nonesc = self.expanded(param_type(&p)).is_some_and(|t| {
                                        t.kind() == K::FN_TYPE
                                            && first_token(&t, K::ESCAPING_KW).is_none()
                                    });
                                    (pname, nonesc)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    self.fns.insert(self.key(name.text()), params);
                    self.sigs.insert(
                        self.key(name.text()),
                        borrows::fn_sig(&item, self.shadow(self.prefix.as_deref()), self.pkg),
                    );
                }
                K::IMPL_DECL | K::TRAIT_DECL => {
                    for f in item.descendants().filter(|d| d.kind() == K::FN_DECL) {
                        let by_value = self_mode(&f, self.pkg) == Some(SelfMode::Value);
                        if let Some(n) = first_token(&f, K::IDENT) {
                            let ret = self.expanded(ret_type(&f));
                            let info = MethodInfo {
                                params: borrows::param_slots(&f, self.pkg),
                                mode: self_mode(&f, self.pkg).unwrap_or(SelfMode::Value),
                                ret_carry: ret.as_ref().is_some_and(borrows::carrying),
                                result_storage: ret.as_ref().map_or(Storage::Unknown, |ty| {
                                    Storage::written(ty, self.shadow(self.prefix.as_deref()))
                                }),
                            };
                            self.method_names
                                .entry(n.text().to_string())
                                .or_default()
                                .push(info.clone());
                            if let Some(target) = impl_target(&item).map(|t| self.key(&t)) {
                                self.method_infos
                                    .insert((target.clone(), n.text().to_string()), info);
                                self.typed_methods
                                    .insert((target, n.text().to_string()), by_value);
                            }
                        }
                    }
                }
                _ if child(&item, K::CASE_LIST).is_some() => {
                    for case in child(&item, K::CASE_LIST)
                        .into_iter()
                        .flat_map(|l| l.children())
                        .filter(|c| c.kind() == K::CASE)
                    {
                        let Some(n) = first_token(&case, K::IDENT) else {
                            continue;
                        };
                        let payload: Vec<Option<bool>> = child(&case, K::FIELD_LIST)
                            .into_iter()
                            .flat_map(|l| l.children())
                            .filter(|f| f.kind() == K::FIELD)
                            .map(|f| self.expanded(param_type(&f)).and_then(|t| syn_copy(&t)))
                            .collect();
                        let entry = self
                            .cases
                            .entry(n.text().to_string())
                            .or_insert_with(|| Some(payload.clone()));
                        if entry.as_ref() != Some(&payload) {
                            *entry = None;
                        }
                    }
                }
                K::STRUCT_DECL => {
                    let Some(name) = first_token(&item, K::IDENT) else {
                        continue;
                    };
                    let mut map = HashMap::new();
                    let mut tys = HashMap::new();
                    if let Some(list) = child(&item, K::FIELD_LIST) {
                        for f in list.children().filter(|c| c.kind() == K::FIELD) {
                            if let Some(n) = first_token(&f, K::IDENT) {
                                let t = self.expanded(param_type(&f));
                                map.insert(n.text().to_string(), t.as_ref().and_then(syn_copy));
                                if let Some(t) = t {
                                    tys.insert(n.text().to_string(), (t, self.prefix.clone()));
                                }
                            }
                        }
                    }
                    self.fields.insert(self.key(name.text()), map);
                    self.field_tys.insert(self.key(name.text()), tys);
                }
                _ => {}
            }
        }
    }

    fn item(&mut self, item: &SyntaxNode) {
        match item.kind() {
            K::FN_DECL => self.function(item),
            K::IMPL_DECL | K::TRAIT_DECL => {
                self.impl_self =
                    child(item, K::PATH_TYPE).map(|t| t.text().to_string().trim().to_string());
                for list in item.children().filter(|c| c.kind() == K::ITEM_LIST) {
                    for f in list.children() {
                        self.item(&f);
                    }
                }
                self.impl_self = None;
            }
            K::CONST_DECL | K::TEST_DECL => {
                self.begin_fn();
                for c in exprs(item) {
                    self.expr(&c, Mode::Move);
                }
                self.finish_borrows();
            }
            _ => {}
        }
    }

    fn begin_fn(&mut self) {
        self.vars.clear();
        self.scopes = vec![Vec::new()];
        self.state = State::default();
        self.branch_values.clear();
        self.branch_sources.clear();
        self.branch_storage.clear();
        self.map_results.clear();
        self.cx = FnCtx::default();
        self.lambdas.clear();
        self.local_storage_writes.clear();
        self.bw = Borrows::default();
    }

    fn function(&mut self, f: &SyntaxNode) {
        self.begin_fn();
        self.begin_returns(f);
        if let Some(list) = child(f, K::PARAM_LIST) {
            for p in list.children() {
                let first = self.vars.len();
                match p.kind() {
                    K::SELF_PARAM => {
                        let mode = self_mode(f, self.pkg);
                        let borrow = mode != Some(SelfMode::Value);
                        let ty_name = self.impl_self.clone();
                        let id = self.declare("self", borrow, Some(borrow), ty_name);
                        self.vars[id].decl = span(&p);
                        self.vars[id].mutable =
                            mode == Some(SelfMode::Mut) || first_token(&p, K::VAR_KW).is_some();
                        if borrow {
                            self.set_storage(id, Storage::Reference);
                            let access = if mode == Some(SelfMode::Mut) {
                                BorrowAccess::Exclusive
                            } else {
                                BorrowAccess::Shared
                            };
                            self.state.borrow_values.insert(
                                id,
                                BorrowValue {
                                    access: Some(access),
                                    read_only: access == BorrowAccess::Shared,
                                    ..BorrowValue::default()
                                },
                            );
                        }
                    }
                    K::PARAM => {
                        let t = self.expanded(param_type(&p));
                        self.declare_pattern_vars(&p, t.as_ref());
                        self.check_parameter_pattern(&p, &Storage::Unknown);
                        let mutable = t
                            .as_ref()
                            .is_some_and(|t| first_token(t, K::AMP_MUT).is_some());
                        let carry = t.as_ref().is_some_and(borrows::carrying);
                        let nonesc = t.as_ref().is_some_and(|t| {
                            t.kind() == K::FN_TYPE && first_token(t, K::ESCAPING_KW).is_none()
                        });
                        for v in &mut self.vars[first..] {
                            v.mutable = mutable;
                            v.carry |= carry;
                            v.fn_nonesc = nonesc;
                        }
                    }
                    _ => {}
                }
                for v in &mut self.vars[first..] {
                    v.param = true;
                }
                if self
                    .expanded(param_type(&p))
                    .as_ref()
                    .is_some_and(written_shared)
                {
                    for id in first..self.vars.len() {
                        let value = self.state.borrow_values.entry(id).or_default();
                        value.access = Some(BorrowAccess::Shared);
                        value.read_only = true;
                    }
                }
                for id in first..self.vars.len() {
                    let at = self.vars[id].decl.clone();
                    if let Some(&access) = self.facts.checked_reference_parameters.get(&at) {
                        self.set_storage(id, Storage::IteratorReference(access));
                        self.establish_iterator_item_access(id);
                        if self.facts.checked_string_reborrows.contains_key(&at) {
                            if let Some(value) = self.state.borrow_values.get_mut(&id) {
                                value.string_reference = true;
                            }
                        }
                        self.hold_external_reference(id, access == BorrowAccess::Exclusive, at);
                    }
                }
            }
        }
        if let Some(body) = child(f, K::BLOCK) {
            let tail = self.block(&body);
            if let Some(e) = &tail {
                let value = self.branch_values.get(&span(&body)).copied().flatten();
                self.check_return_access(e, value);
            }
            self.fn_exit(tail);
        } else if let Some(body) = child(f, K::FN_BODY) {
            if let Some(e) = exprs(&body).next() {
                self.expr(&e, Mode::Move);
                if self.bw.ret_exclusive {
                    self.check_return_access(&e, self.borrow_value(&e));
                }
                self.fn_exit(Some(e));
            }
        }
        self.finish_borrows();
    }

    /// Function end: an `errdefer` runs if the value returned may be an
    /// error, which is so when the tail is an error union.
    fn fn_exit(&mut self, tail: Option<SyntaxNode>) {
        if self.state.dead {
            return;
        }
        if tail.is_some_and(|t| self.facts.union_exprs.contains(&span(&t))) {
            let saved = self.state.clone();
            let errs = self.cx.errdefers.clone();
            self.run_defers(&errs);
            self.state = saved;
        }
    }

    fn declare(
        &mut self,
        name: &str,
        borrow: bool,
        copy: Option<bool>,
        ty_name: Option<String>,
    ) -> usize {
        let id = self.vars.len();
        self.vars.push(Var {
            name: name.to_string(),
            borrow,
            copy: if borrow { Some(true) } else { copy },
            ty_name,
            std: false,
            elem: None,
            ty: None,
            fn_arg_access: Vec::new(),
            param: false,
            mutable: false,
            carry: false,
            storage: Storage::Unknown,
            checked_collection_alias_of: None,
            decl: 0..0,
            scope_end: None,
            fn_nonesc: false,
        });
        self.state.slots.remove(&id);
        if let Some(s) = self.scopes.last_mut() {
            s.push((name.to_string(), id));
        }
        id
    }

    /// What a written type tells about a binding's methods and elements.
    fn written(&mut self, id: usize, ty: Option<&SyntaxNode>) {
        let Some(ty) = ty else {
            return;
        };
        self.vars[id].std = std_type(ty, self.shadow(None));
        self.vars[id].ty = Some(ty.clone());
        if ty.kind() == K::FN_TYPE {
            self.vars[id].fn_arg_access = ty
                .children()
                .filter(|c| c.kind().is_type())
                .map(|param| ref_access(&param))
                .collect();
        }
        if ty.kind() == K::REF_TYPE {
            if let Some(access) = ref_access(ty) {
                self.state.borrow_values.insert(
                    id,
                    BorrowValue {
                        access: Some(access),
                        ..BorrowValue::default()
                    },
                );
            }
        }
        self.vars[id].elem =
            elem_type(ty, self.shadow(None)).map(|t| (syn_copy(&t), self.tname(&t)));
    }

    /// Declare every name a parameter or `let` pattern binds. A single
    /// name takes the written type's copyness and borrow-ness.
    fn declare_pattern_vars(&mut self, pat_holder: &SyntaxNode, ty: Option<&SyntaxNode>) {
        let borrow = ty.is_some_and(|t| matches!(t.kind(), K::REF_TYPE | K::SLICE_TYPE));
        let copy = ty.and_then(syn_copy);
        let ty_name = ty.and_then(|t| self.tname(t));
        let pats: Vec<_> = pat_holder
            .children()
            .filter(|c| !c.kind().is_type() && !is_expr(c.kind()))
            .collect();
        let single = pats.len() == 1 && pats[0].kind() == K::IDENT_PAT;
        let mut storage = HashMap::new();
        for p in &pats {
            if let Some(ty) = ty {
                Storage::written(ty, self.shadow(None)).project(p, &mut storage);
            }
            for t in binders(p) {
                let id = if single {
                    let id = self.declare(t.text(), borrow, copy, ty_name.clone());
                    self.written(id, ty);
                    id
                } else {
                    let c = self.binder_copy(&t);
                    self.declare(t.text(), false, c, None)
                };
                let at = tspan(&t);
                self.set_storage(id, storage.remove(&at).unwrap_or_default());
                if let Some(storage) = self.facts.borrowed_pattern_slots.get(&at) {
                    self.vars[id].copy = self.binder_copy(&t);
                    self.set_storage(id, storage.clone());
                    self.establish_iterator_item_access(id);
                } else if let Some(&(access, copy)) = self.facts.lambda_bindings.get(&at) {
                    let storage = match access {
                        Some(access) => Storage::IteratorReference(access),
                        None if copy => Storage::OwnedCopy,
                        None => Storage::Owned,
                    };
                    self.vars[id].copy = Some(copy);
                    self.set_storage(id, storage);
                    self.establish_iterator_item_access(id);
                }
                self.vars[id].decl = at;
            }
        }
    }

    /// Whether a pattern binding copies: from the type checker, or else
    /// from the written payload type of the enum case it binds.
    fn binder_copy(&self, t: &SyntaxToken) -> Option<bool> {
        if let Some(c) = self.facts.bind_copy.get(&tspan(t)).copied().flatten() {
            return Some(c);
        }
        let pat = t.parent()?;
        let case = pat.parent().filter(|c| c.kind() == K::CASE_PAT)?;
        let name = child(&case, K::PATH)?
            .descendants_with_tokens()
            .filter_map(|x| x.into_token())
            .filter(|x| x.kind() == K::IDENT)
            .last()?;
        let idx = case
            .children()
            .filter(|c| c.kind() != K::PATH)
            .position(|c| c == pat)?;
        self.cases
            .get(name.text())?
            .as_ref()?
            .get(idx)
            .copied()
            .flatten()
    }

    fn lookup(&self, name: &str) -> Option<usize> {
        self.scopes
            .iter()
            .rev()
            .find_map(|s| s.iter().rev().find(|(n, _)| n == name).map(|&(_, id)| id))
    }

    fn line(&self, at: usize) -> usize {
        self.src[..at.min(self.src.len())].matches('\n').count() + 1
    }

    fn push(&mut self, d: Diagnostic) {
        if self.state.dead {
            return;
        }
        if self.seen.insert((d.code, d.span.clone())) {
            self.diags.push(d);
        }
    }

    // ---- blocks and statements ----

    /// Walk a block; returns its tail expression.
    fn block(&mut self, b: &SyntaxNode) -> Option<SyntaxNode> {
        self.block_with_tail_mode(b, Mode::Move)
    }

    fn block_with_tail_mode(&mut self, b: &SyntaxNode, mode: Mode) -> Option<SyntaxNode> {
        self.scopes.push(Vec::new());
        self.cx.frames.push(Frame {
            block: b.clone(),
            first_local: self.vars.len(),
            defers: Vec::new(),
        });
        let stmts: Vec<_> = b.children().collect();
        let mut tail = None;
        for (i, s) in stmts.iter().enumerate() {
            let last = i + 1 == stmts.len();
            match s.kind() {
                K::LET_STMT | K::VAR_STMT => self.binding(s),
                K::ASSIGN_STMT => self.assign(s),
                K::DEFER_STMT => {
                    let err = first_token(s, K::ERRDEFER_KW).is_some();
                    if err {
                        if !self.cx.errdefers.contains(s) {
                            self.cx.errdefers.push(s.clone());
                        }
                    } else if let Some(f) = self.cx.frames.last_mut() {
                        f.defers.push(s.clone());
                    }
                }
                K::EXPR_STMT => {
                    for e in exprs(s) {
                        self.expr(&e, if last { mode } else { Mode::Move });
                        if last {
                            tail = Some(e);
                        }
                    }
                }
                k if is_expr(k) => {
                    self.expr(s, if last { mode } else { Mode::Move });
                    if last {
                        tail = Some(s.clone());
                    }
                }
                _ => {}
            }
        }
        let value = tail.as_ref().and_then(|e| self.borrow_value(e));
        self.branch_values.insert(span(b), value);
        let sources = tail
            .as_ref()
            .filter(|_| !self.state.dead)
            .map(|e| self.srcs(e))
            .unwrap_or_default();
        self.branch_sources.insert(span(b), sources);
        let storage = tail
            .as_ref()
            .filter(|_| !self.state.dead)
            .map_or(Storage::Unknown, |e| self.expression_storage(e));
        self.branch_storage.insert(span(b), storage);
        let frame = self.cx.frames.pop();
        if let Some(frame) = frame.filter(|_| !self.state.dead) {
            self.run_defers(&frame.defers);
        }
        if let Some(scope) = self.scopes.pop() {
            let inner: Vec<usize> = scope.iter().map(|x| x.1).collect();
            self.scope_end(&inner, span(b).end);
        }
        tail
    }

    /// Run `defer`s or `errdefer`s, last registered first, on the current state.
    fn run_defers(&mut self, defers: &[SyntaxNode]) {
        for d in defers.iter().rev() {
            self.defer_body(d);
        }
    }

    fn defer_body(&mut self, d: &SyntaxNode) {
        self.in_defer += 1;
        self.scopes.push(Vec::new());
        // `errdefer |e|` binds the error.
        if first_token(d, K::ERRDEFER_KW).is_some() {
            if let Some(b) = first_token(d, K::IDENT) {
                self.declare(b.text(), false, None, None);
            }
        }
        // The body runs in its own context: it cannot leave itself (E0809).
        let loops = std::mem::take(&mut self.cx.loops);
        let frames = std::mem::take(&mut self.cx.frames);
        let errdefers = std::mem::take(&mut self.cx.errdefers);
        for c in d.children() {
            match c.kind() {
                K::BLOCK => {
                    self.block(&c);
                }
                K::EXPR_STMT => {
                    for e in exprs(&c) {
                        self.expr(&e, Mode::Move);
                    }
                }
                K::ASSIGN_STMT => self.assign(&c),
                k if is_expr(k) => self.expr(&c, Mode::Move),
                _ => {}
            }
        }
        self.cx = FnCtx {
            loops,
            frames,
            errdefers,
        };
        self.scopes.pop();
        self.in_defer -= 1;
    }

    /// Leave the blocks from frame `from` inwards on the current state: run the
    /// `defer`s of each, optionally its `errdefer`s, and end its bindings.
    fn run_exits(&mut self, from: usize, errdefers: bool) {
        let frames = self.cx.frames[from.min(self.cx.frames.len())..].to_vec();
        let mut errs = self.cx.errdefers.clone();
        for f in frames.iter().rev() {
            self.run_defers(&f.defers);
            if errdefers {
                let (own, rest) = errs
                    .into_iter()
                    .partition(|d| d.parent().as_ref() == Some(&f.block));
                errs = rest;
                self.run_defers(&own);
            }
            self.state
                .end_iteration(f.first_local, span(&f.block).end, &self.bw.loans);
        }
        if errdefers {
            self.run_defers(&errs);
        }
    }

    fn set_storage(&mut self, id: usize, storage: Storage) {
        if matches!(storage, Storage::Tuple(_) | Storage::Iter(_)) {
            self.state.storage.insert(id, storage.clone());
        }
        self.vars[id].storage = storage;
    }

    fn collection_alias_source(&self, mut id: usize) -> usize {
        while let Some(source) = self.vars[id].checked_collection_alias_of {
            id = source;
        }
        id
    }

    fn establish_iterator_item_access(&mut self, id: usize) {
        if let Some(access) = self.vars[id].storage.iterator_access() {
            self.vars[id].borrow = true;
            self.set_borrow_value(
                id,
                BorrowValue {
                    access: Some(access),
                    checked: true,
                    read_only: access == BorrowAccess::Shared,
                    ..BorrowValue::default()
                },
            );
        }
    }

    pub(super) fn expression_storage(&self, e: &SyntaxNode) -> Storage {
        let e = strip_parens(e);
        if self
            .facts
            .checked_filter_map_empty_tails
            .contains(&span(&e))
        {
            return Storage::EmptyOption;
        }
        if self.facts.scalar_reference_reads.contains(&span(&e)) {
            return Storage::OwnedCopy;
        }
        if let Some(&access) = self.facts.option_unwrap_views.get(&span(&e)) {
            return Storage::IteratorView(access);
        }
        match e.kind() {
            K::PATH_EXPR | K::FIELD_EXPR => {
                if let Some(storage) = self.facts.tuple_field_storage.get(&span(&e)) {
                    return storage.clone();
                }
                if let Some((id, fields)) = self.place(&e) {
                    let mut storage = self
                        .state
                        .storage
                        .get(&id)
                        .unwrap_or(&self.vars[id].storage)
                        .clone();
                    if let Some(storage) = storage.at_fields_mut(&fields) {
                        return storage.clone();
                    }
                }
                self.written_ty(&e)
                    .map_or(Storage::Unknown, |(ty, module)| {
                        Storage::written(&ty, self.shadow(module.as_deref()))
                    })
            }
            K::BLOCK | K::IF_EXPR | K::MATCH_EXPR => self
                .branch_storage
                .get(&span(&e))
                .cloned()
                .unwrap_or_default(),
            K::STRUCT_LIT | K::LAMBDA => Storage::Owned,
            K::LITERAL
                if e.children_with_tokens().any(|c| {
                    matches!(
                        c.kind(),
                        K::INT | K::FLOAT | K::CHAR | K::TRUE_KW | K::FALSE_KW
                    )
                }) =>
            {
                Storage::OwnedCopy
            }
            K::PREFIX_EXPR if ref_access(&e).is_some() => Storage::Reference,
            K::LIST_EXPR => {
                let mut items = exprs(&e).map(|item| self.expression_storage(&item));
                let first = items.next().unwrap_or_default();
                let item = if items.all(|item| item == first) {
                    first
                } else {
                    Storage::Unknown
                };
                Storage::List(Box::new(item))
            }
            K::TUPLE_EXPR => self.within_limit(
                Storage::tuple(exprs(&e).map(|c| self.expression_storage(&c))),
                &e,
            ),
            K::CALL_EXPR => {
                let Some(callee) = exprs(&e).next().map(|c| strip_parens(&c)) else {
                    return Storage::Unknown;
                };
                if let Some(name) = self.module_fn(&callee) {
                    return self
                        .sigs
                        .get(&name)
                        .map_or(Storage::Unknown, |sig| self.call_storage(sig, &e));
                }
                if callee.kind() == K::PATH_EXPR && self.place(&callee).is_none() {
                    let name = callee.text().to_string();
                    if let Some(sig) = self.sigs.get(name.trim()) {
                        return self.call_storage(sig, &e);
                    }
                }
                if self.facts.prelude_some_calls.contains(&span(&e)) {
                    let payload = child(&e, K::ARG_LIST)
                        .and_then(|args| child(&args, K::ARG))
                        .and_then(|arg| exprs(&arg).next());
                    return Storage::Option(Box::new(
                        payload.map_or(Storage::Unknown, |e| self.expression_storage(&e)),
                    ));
                }
                if callee.kind() == K::FIELD_EXPR {
                    if let (Some(receiver), Some(method)) =
                        (exprs(&callee).next(), last_ident(&callee))
                    {
                        if let Some(storage) =
                            self.extraction_storage(&e, &callee, &receiver, &method)
                        {
                            return storage;
                        }
                        if let Some(info) = self.method_info(&receiver, &method) {
                            return info.result_storage;
                        }
                        if matches!(method.as_str(), "get" | "getMut" | "first" | "last")
                            && (self.std_collection(&receiver)
                                || self.facts.list_method_callees.contains(&span(&callee)))
                        {
                            return Storage::Option(Box::new(Storage::Reference));
                        }
                    }
                }
                if let Some(access) = self.facts.iterator_producers.get(&span(&e)) {
                    return Storage::Iter(Box::new(
                        access.map_or(Storage::OwnedCopy, Storage::IteratorReference),
                    ));
                }
                if matches!(self.facts.expr_owner.get(&span(&e)), Some(Owner::StdIter)) {
                    return Storage::Iter(Box::new(Storage::Unknown));
                }
                Storage::Unknown
            }
            K::UNWRAP_EXPR => match exprs(&e).next().map(|c| self.expression_storage(&c)) {
                Some(Storage::Option(payload)) => *payload,
                _ => Storage::Unknown,
            },
            _ => Storage::Unknown,
        }
    }

    fn call_storage(&self, sig: &FnSig, call: &SyntaxNode) -> Storage {
        sig.generic_result_source(call).map_or_else(
            || sig.result_storage.clone(),
            |arg| self.expression_storage(&arg),
        )
    }

    // Results whose storage follows a resolved standard receiver. The
    // Option and iterator shapes survive even when their payload type is
    // unavailable to ordinary type inference.
    pub(super) fn extraction_storage(
        &self,
        call: &SyntaxNode,
        callee: &SyntaxNode,
        receiver: &SyntaxNode,
        method: &str,
    ) -> Option<Storage> {
        let at = span(call);
        if let Some(payload) = self
            .facts
            .checked_collection_lookups
            .get(&at)
            .or_else(|| self.facts.checked_iterator_next.get(&at))
        {
            return Some(Storage::Option(Box::new(payload.clone())));
        }
        let arity = match method {
            "iter" | "iterMut" | "intoIter" | "next" | "first" | "last" | "unwrap" | "rev"
            | "copied" | "cloned" | "peekable" | "enumerate" | "min" | "max" => 0,
            "find" | "nth" | "or" | "unwrapOr" | "filter" | "map" | "skip" | "take" | "chain"
            | "zip" | "stepBy" | "takeWhile" | "skipWhile" | "inspect" | "flatMap"
            | "filterMap" => 1,
            _ => return None,
        };
        let args = child(call, K::ARG_LIST)?;
        let mut args = args.children();
        let argument = args.next();
        if argument.is_some() != (arity == 1)
            || args.next().is_some()
            || argument
                .as_ref()
                .is_some_and(|arg| arg.kind() != K::ARG || first_token(arg, K::COLON).is_some())
        {
            return None;
        }
        let receiver_storage = self.expression_storage(receiver);
        let list = self.facts.list_method_callees.contains(&span(callee))
            || matches!(receiver_storage, Storage::List(_))
            || self.written_ty(receiver).is_some_and(|(ty, module)| {
                let list = if ty.kind() == K::REF_TYPE {
                    ty.children().find(|c| c.kind().is_type())
                } else {
                    Some(ty)
                };
                list.is_some_and(|ty| {
                    std_named(&ty, &["List"], self.shadow(module.as_deref())).is_some()
                })
            });
        if list && !matches!(receiver_storage, Storage::Iter(_)) {
            match method {
                "iter" | "iterMut" => {
                    let access = if method == "iter" {
                        BorrowAccess::Shared
                    } else {
                        BorrowAccess::Exclusive
                    };
                    return Some(Storage::Iter(Box::new(Storage::IteratorReference(access))));
                }
                "first" | "last" => return Some(Storage::Option(Box::new(Storage::Reference))),
                "find" if receiver_storage == Storage::Reference => {
                    return Some(Storage::Option(Box::new(Storage::Reference)));
                }
                "enumerate" => {
                    let item = match receiver_storage {
                        Storage::List(item) => *item,
                        _ => Storage::Unknown,
                    };
                    return Some(self.enumerated(item, call));
                }
                _ => {}
            }
        }
        match (receiver_storage, method) {
            (Storage::List(item), "intoIter") => Some(Storage::Iter(item)),
            (Storage::Iter(item), "next" | "nth" | "find" | "last" | "min" | "max") => {
                Some(Storage::Option(item))
            }
            (
                Storage::Iter(item),
                "filter" | "skip" | "rev" | "take" | "stepBy" | "peekable" | "takeWhile"
                | "skipWhile" | "inspect",
            ) => Some(Storage::Iter(item)),
            (Storage::Iter(item), "chain" | "zip") => {
                let argument = exprs(&argument?).next()?;
                let other = match self.expression_storage(&argument) {
                    Storage::Iter(other) | Storage::List(other) => other,
                    _ => return None,
                };
                let item = if method == "chain" {
                    item.common(&other)
                } else {
                    self.within_limit(Storage::tuple([*item, *other]), call)
                };
                Some(Storage::Iter(Box::new(item)))
            }
            (Storage::Iter(item), "enumerate") => Some(self.enumerated(*item, call)),
            (Storage::Iter(_), "copied" | "cloned") => {
                Some(Storage::Iter(Box::new(Storage::Owned)))
            }
            (Storage::Iter(item), "map" | "flatMap" | "filterMap") => {
                let argument = exprs(&argument?).next()?;
                let result = self.map_result_storage(call, &argument, &item);
                match (method, result) {
                    ("flatMap", Storage::Iter(item) | Storage::List(item))
                    | ("filterMap", Storage::Option(item)) => Some(Storage::Iter(item)),
                    ("map", result) => Some(Storage::Iter(Box::new(result))),
                    _ => Some(Storage::Iter(Box::new(Storage::Unknown))),
                }
            }
            (Storage::Option(payload), "unwrap") => Some(*payload),
            (Storage::Option(payload), "filter") => Some(Storage::Option(payload)),
            (Storage::Option(item), "map") => {
                let argument = exprs(&argument?).next()?;
                Some(Storage::Option(Box::new(
                    self.map_result_storage(call, &argument, &item),
                )))
            }
            (Storage::Option(payload), "or") => {
                let argument = exprs(&argument?).next()?;
                Some(Storage::Option(payload).common(&self.expression_storage(&argument)))
            }
            (Storage::Option(payload), "unwrapOr") => {
                let argument = exprs(&argument?).next()?;
                Some(payload.common(&self.expression_storage(&argument)))
            }
            _ => None,
        }
    }

    fn enumerated(&self, item: Storage, call: &SyntaxNode) -> Storage {
        let item = self.within_limit(Storage::tuple([Storage::OwnedCopy, item]), call);
        Storage::Iter(Box::new(item))
    }

    /// `storage`, or E0311 at `at` when it has too many slots.
    fn within_limit(&self, storage: Result<Storage, TooLarge>, at: &SyntaxNode) -> Storage {
        storage.unwrap_or_else(|TooLarge| {
            self.too_large.borrow_mut().insert(span(at).start, span(at));
            Storage::Unknown
        })
    }

    fn map_result_storage(
        &self,
        call: &SyntaxNode,
        callback: &SyntaxNode,
        item: &Storage,
    ) -> Storage {
        if let Some(result) = self.map_results.get(&span(call)) {
            return result.storage.clone().unwrap_or_default();
        }
        let callback = strip_parens(callback);
        let name = if callback.kind() == K::PATH_EXPR && self.place(&callback).is_none() {
            Some(callback.text().to_string().trim().to_string())
        } else {
            self.module_fn(&callback)
        };
        name.and_then(|name| self.sigs.get(&name))
            .filter(|sig| sig.params.len() == 1)
            .map_or(Storage::Unknown, |sig| {
                if sig.generic_identity {
                    item.clone()
                } else {
                    sig.result_storage.clone()
                }
            })
    }

    fn iterator_storage(&self, e: &SyntaxNode) -> bool {
        matches!(self.expression_storage(e), Storage::Iter(_))
    }

    fn binding(&mut self, s: &SyntaxNode) {
        let ty = self.expanded(s.children().find(|c| c.kind().is_type()));
        let init = exprs(s).next();
        let pat = s
            .children()
            .find(|c| !c.kind().is_type() && !is_expr(c.kind()));
        let string_access = self.facts.checked_string_reborrows.get(&span(s)).copied();
        let checked_string_reborrow = string_access.filter(|_| {
            init.as_ref().is_some_and(|e| {
                self.is_checked_string_reference(e)
                    || self
                        .facts
                        .string_local_borrows
                        .contains(&span(&strip_parens(e)))
            })
        });
        let opaque_string_reborrow = string_access.filter(|&access| {
            init.as_ref().is_some_and(|e| {
                self.place(e).is_some_and(|(v, path)| {
                    path.is_empty()
                        && self.binding_borrow_value(v).is_some_and(|value| {
                            value.opaque_string_reference
                                && value.access.is_some_and(|source| {
                                    access == BorrowAccess::Shared || source == access
                                })
                        })
                })
            })
        });
        let string_reborrow = checked_string_reborrow.or(opaque_string_reborrow);
        let exclusive_view = init.as_ref().and_then(|init| {
            if !pat.as_ref().is_some_and(|pat| pat.kind() == K::IDENT_PAT) {
                return None;
            }
            let init = strip_parens(init);
            let explicit_access = (init.kind() == K::PREFIX_EXPR)
                .then(|| ref_access(&init))
                .flatten();
            let source = if explicit_access.is_some() {
                strip_parens(&exprs(&init).next()?)
            } else {
                init.clone()
            };
            let storage = self.expression_storage(&source);
            if let Some(access) = string_reborrow {
                return Some((access, explicit_access.is_none()));
            }
            if storage != Storage::IteratorView(BorrowAccess::Exclusive) {
                return None;
            }
            let access = match ty.as_ref() {
                Some(ty) if ty.kind() == K::REF_TYPE => ref_access(ty)?,
                Some(_) => return None,
                None => explicit_access.unwrap_or(BorrowAccess::Exclusive),
            };
            let access = if explicit_access == Some(BorrowAccess::Shared) {
                BorrowAccess::Shared
            } else {
                access
            };
            let implicit_reborrow = explicit_access.is_none() && self.place(&source).is_some();
            Some((access, implicit_reborrow))
        });
        let mut storage_writes = Vec::new();
        let mut borrow_init = false;
        let mut ty_name = ty.as_ref().and_then(|t| self.tname(t));
        if let Some(e) = &init {
            let e = strip_parens(e);
            if e.kind() == K::PREFIX_EXPR
                && (first_token(&e, K::AMP).is_some() || first_token(&e, K::AMP_MUT).is_some())
            {
                borrow_init = true;
                if let Some(inner) = exprs(&e).next() {
                    if let Some((v, f)) = self.place(&inner) {
                        if f.is_empty() {
                            ty_name = ty_name.or_else(|| self.vars[v].ty_name.clone());
                        }
                    }
                }
            } else if e.kind() == K::STRUCT_LIT {
                ty_name = ty_name.or_else(|| {
                    child(&e, K::PATH_EXPR).map(|p| p.text().to_string().trim().to_string())
                });
            } else if let Some((v, f)) = self.place(&e) {
                if f.is_empty() {
                    ty_name = ty_name.or_else(|| self.vars[v].ty_name.clone());
                    borrow_init = self.vars[v].borrow;
                    storage_writes = self
                        .local_storage_writes
                        .get(&v)
                        .cloned()
                        .unwrap_or_default();
                }
            }
            match &pat {
                Some(p) if p.kind() == K::STRUCT_PAT && self.place(&e).is_some() => {
                    self.destructure(&e, p);
                }
                Some(p) if matches!(p.kind(), K::STRUCT_PAT | K::TUPLE_PAT) => {
                    let storage = self.expression_storage(&e);
                    let borrowed_place = self.place(&e).is_some_and(|(v, _)| self.vars[v].borrow);
                    self.expr(
                        &e,
                        if borrowed_place || storage.is_reference() {
                            Mode::Read
                        } else {
                            Mode::Move
                        },
                    );
                    self.check_reference_destructure(p, &storage, borrowed_place);
                }
                // A lambda kept in a local is non-escaping (§7.6): it
                // borrows its captures.
                _ if e.kind() == K::LAMBDA => {
                    let track = s.kind() == K::LET_STMT
                        && pat.as_ref().is_some_and(|p| p.kind() == K::IDENT_PAT);
                    (_, storage_writes) = self.lambda(&e, true, None, track, None);
                }
                _ => {
                    if let Some((access, true)) = exclusive_view {
                        self.bw.next_acc = Some(if access == BorrowAccess::Exclusive {
                            Acc::Mut
                        } else {
                            Acc::Shared
                        });
                    }
                    self.expr(
                        &e,
                        if string_reborrow.is_some() {
                            Mode::Read
                        } else if ty.as_ref().is_some_and(|ty| {
                            !Storage::written(ty, self.shadow(None)).is_reference()
                        }) {
                            Mode::Own
                        } else {
                            Mode::Move
                        },
                    );
                    self.bw.next_acc = None;
                }
            }
        }
        let mut srcs = init
            .as_ref()
            .map(|e| match exclusive_view {
                Some((access, true)) => self.borrow_of(e, access == BorrowAccess::Exclusive),
                _ => self.srcs(e),
            })
            .unwrap_or_default();
        let borrow_value = init.as_ref().and_then(|e| self.borrow_value(e));
        if let Some(e) = init
            .as_ref()
            .filter(|_| borrow_value.is_some_and(|v| v.checked))
        {
            srcs.extend(self.fallback_result_srcs(e));
        }
        // A non-borrow-carrying written type suppresses ordinary inference.
        // A written standard List can still hold actual checked Map views.
        let srcs = match (&init, &ty) {
            (_, Some(t)) if !borrows::carrying(t) => {
                if std_named(t, &["List"], self.shadow(None)).is_some() {
                    srcs.retain(|source| self.is_map_view_source(source));
                } else {
                    srcs.clear();
                }
                srcs
            }
            (Some(_), _) => srcs,
            _ => Vec::new(),
        };
        let collection_alias_of = init
            .as_ref()
            .filter(|_| self.facts.checked_collection_aliases.contains(&span(s)))
            .and_then(|e| self.place(e))
            .and_then(|(v, path)| path.is_empty().then_some(v));
        let var_kw = s.kind() == K::VAR_STMT;
        let mut_ty = ty
            .as_ref()
            .is_some_and(|t| first_token(t, K::AMP_MUT).is_some());
        if let Some(p) = &pat {
            let single = p.kind() == K::IDENT_PAT;
            let init_storage = init
                .as_ref()
                .map_or(Storage::Unknown, |e| self.expression_storage(e));
            let storage = if let Some((access, _)) = exclusive_view {
                if string_reborrow.is_some() {
                    Storage::IteratorReference(access)
                } else {
                    Storage::IteratorView(access)
                }
            } else {
                ty.as_ref().map_or_else(
                    || init_storage.clone(),
                    |ty| {
                        let written = Storage::written(ty, self.shadow(None));
                        if matches!(
                            (&written, &init_storage),
                            (Storage::Tuple(_), Storage::Tuple(_))
                        ) {
                            written.common(&init_storage)
                        } else {
                            written
                        }
                    },
                )
            };
            let borrowed_aggregate = !single
                && (storage.is_reference()
                    || init
                        .as_ref()
                        .is_some_and(|e| self.place(e).is_some_and(|(v, _)| self.vars[v].borrow)));
            let mut bindings = HashMap::new();
            storage.project(p, &mut bindings);
            for t in binders(p) {
                let id = if single {
                    let fn_arg_access = init
                        .as_ref()
                        .filter(|_| ty.is_none() && !var_kw)
                        .map(|init| self.function_value_access(init));
                    let borrow = borrow_init
                        || ty
                            .as_ref()
                            .is_some_and(|t| matches!(t.kind(), K::REF_TYPE | K::SLICE_TYPE));
                    let copy = ty.as_ref().and_then(syn_copy);
                    let id = self.declare(t.text(), borrow, copy, ty_name.clone());
                    self.written(id, ty.as_ref());
                    self.vars[id].checked_collection_alias_of = collection_alias_of;
                    if let Some(access) = fn_arg_access {
                        self.vars[id].fn_arg_access = access;
                    }
                    if !var_kw && !storage_writes.is_empty() {
                        self.local_storage_writes
                            .insert(id, std::mem::take(&mut storage_writes));
                    }
                    if let Some(mut value) = borrow_value {
                        // A written value type copies out of a reference.
                        value.read_only &= ty.as_ref().is_none_or(borrows::carrying);
                        self.set_borrow_value(id, value);
                    } else if ty.as_ref().is_some_and(written_shared) {
                        self.set_borrow_value(id, BorrowValue::default());
                    }
                    if ty.is_none() {
                        self.vars[id].std = collection_alias_of.is_some()
                            || init.as_ref().is_some_and(|e| {
                                strip_parens(e).kind() == K::LIST_EXPR
                                    || matches!(
                                        self.facts.expr_owner.get(&span(e)),
                                        Some(Owner::Std)
                                    )
                                    || self
                                        .facts
                                        .string_local_borrows
                                        .contains(&span(&strip_parens(e)))
                                    || (self.facts.checked_string_reborrows.contains_key(&span(s))
                                        && self.recv_owner(e) == Some(Owner::Std))
                            });
                    }
                    id
                } else {
                    let c = self.binder_copy(&t);
                    self.declare(t.text(), false, c, None)
                };
                let at = tspan(&t);
                let mut storage = bindings.remove(&at).unwrap_or_default();
                if !single
                    && matches!(storage, Storage::Unknown | Storage::Reference)
                    && self.facts.inferred_reference_bindings.contains(&at)
                {
                    if let Some(copy) = self.binder_copy(&t) {
                        let access = if copy {
                            BorrowAccess::Shared
                        } else {
                            BorrowAccess::Exclusive
                        };
                        storage = Storage::IteratorReference(access);
                    }
                }
                let owned_slot = !single
                    && (self.owned_pattern_slot(&at, &storage)
                        || (borrowed_aggregate && self.facts.owned_pattern_bindings.contains(&at)));
                if var_kw && string_reborrow.is_some() {
                    // Captured assignments use the same state summaries as other
                    // tracked holders, including assignments made by local calls.
                    self.state.storage.insert(id, storage.clone());
                }
                self.set_storage(id, storage);
                self.establish_iterator_item_access(id);
                if string_reborrow.is_some() {
                    if let Some(value) = self.state.borrow_values.get_mut(&id) {
                        value.string_reference = checked_string_reborrow.is_some();
                        value.opaque_string_reference = opaque_string_reborrow.is_some();
                    }
                }
                self.vars[id].decl = at;
                self.vars[id].mutable = var_kw || mut_ty;
                self.vars[id].carry = ty.as_ref().is_some_and(borrows::carrying);
                if !owned_slot {
                    self.hold(id, &srcs, span(s), true);
                }
            }
        }
    }

    /// `let { name, .. } = place`: each field bound by a non-copy value is
    /// moved out of the place (a partial move, §4.5).
    fn destructure(&mut self, e: &SyntaxNode, p: &SyntaxNode) {
        let Some((v, base)) = self.place(e) else {
            return;
        };
        self.check_use(v, &base, e);
        if self.facts.hidden_exprs.contains(&span(p)) {
            return;
        }
        for fp in p.children().filter(|c| c.kind() == K::FIELD_PAT) {
            if self.facts.hidden_exprs.contains(&span(&fp)) {
                continue;
            }
            let Some(fname) = first_token(&fp, K::IDENT) else {
                continue;
            };
            let toks = match fp.children().next() {
                Some(sub) => binders(&sub)
                    .into_iter()
                    .filter(|tok| self.pattern_binding_visible(tok))
                    .collect(),
                None => vec![fname.clone()],
            };
            if toks.is_empty() {
                continue;
            }
            let mut copy = Some(true);
            for t in &toks {
                match self.binder_copy(t) {
                    Some(true) => {}
                    Some(false) => copy = Some(false),
                    None => {
                        if copy == Some(true) {
                            copy = None;
                        }
                    }
                }
            }
            let mut path = base.clone();
            path.push(fname.text().to_string());
            self.check_use(v, &path, &fp);
            if copy != Some(true) {
                self.move_place(v, path, &fp, copy.is_none(), span(&fp));
            }
        }
    }

    /// A borrowed aggregate can supply copies of its fields, but cannot
    /// transfer owned values into a destructuring pattern.
    fn check_reference_destructure(&mut self, pat: &SyntaxNode, storage: &Storage, borrowed: bool) {
        if !matches!(pat.kind(), K::STRUCT_PAT | K::TUPLE_PAT) {
            return;
        }
        if borrowed || storage.is_reference() {
            for tok in binders(pat) {
                if self.pattern_binding_visible(&tok) && self.binder_copy(&tok) != Some(true) {
                    self.push(Diagnostic::error(
                        "E0702",
                        format!("cannot move `{}` out of a borrowed value", tok.text()),
                        tspan(&tok),
                    ));
                }
            }
        } else if let Storage::Tuple(items) = storage {
            if pat.kind() == K::TUPLE_PAT && pat.children().count() == items.len() {
                for (sub, item) in pat.children().zip(items.iter()) {
                    self.check_reference_destructure(&sub, item, false);
                }
            }
        }
    }

    /// The pattern of parameter `p`, which cannot move a part out of an
    /// argument that is a borrow.
    fn check_parameter_pattern(&mut self, p: &SyntaxNode, storage: &Storage) -> Option<SyntaxNode> {
        let pat = p.children().find(|c| !c.kind().is_type())?;
        if (self.facts.borrowed_pattern_slots).contains_key(&span(&pat)) {
            self.check_borrowed_struct_patterns(&pat);
        } else {
            let borrowed = self.facts.borrowed_parameter_patterns.contains(&span(&pat));
            self.check_reference_destructure(&pat, storage, borrowed);
        }
        Some(pat)
    }

    fn pattern_binding_visible(&self, tok: &SyntaxToken) -> bool {
        !tok.parent_ancestors()
            .any(|node| self.facts.hidden_exprs.contains(&span(&node)))
    }

    fn checked_access(&self, v: usize) -> Option<BorrowAccess> {
        let value = self.state.borrow_values.get(&v)?;
        value.access.filter(|_| value.checked)
    }

    fn tracks_borrow_access(&self, v: usize) -> bool {
        self.state
            .borrow_values
            .get(&v)
            .is_some_and(|value| value.checked)
    }

    fn set_borrow_value(&mut self, v: usize, mut value: BorrowValue) {
        if self.vars[v].ty.as_ref().is_some_and(|ty| {
            ty.kind() == K::REF_TYPE && ref_access(ty) == Some(BorrowAccess::Shared)
        }) {
            value.access = Some(BorrowAccess::Shared);
            value.read_only = true;
        }
        self.state.borrow_values.insert(v, value);
    }

    fn borrow_value(&self, expr: &SyntaxNode) -> Option<BorrowValue> {
        let expr = strip_parens(expr);
        if self.facts.scalar_reference_reads.contains(&span(&expr)) {
            return None;
        }
        if let Some(Storage::IteratorView(access)) =
            self.facts.tuple_field_storage.get(&span(&expr))
        {
            return Some(BorrowValue {
                access: Some(*access),
                read_only: *access == BorrowAccess::Shared,
                checked: true,
                ..BorrowValue::default()
            });
        }
        if let Some(&access) = self.facts.option_unwrap_access.get(&span(&expr)) {
            let mut value = BorrowValue {
                access: Some(access),
                read_only: access == BorrowAccess::Shared,
                checked: true,
                ..BorrowValue::default()
            };
            let inner = exprs(&expr).next()?;
            let source = if expr.kind() == K::CALL_EXPR {
                self.option_unwrap_receiver(&expr)
                    .and_then(|recv| self.borrow_value(&recv))
            } else {
                self.borrow_value(&inner)
            };
            value.read_only |= source.is_some_and(|v| v.read_only);
            value.restrict(source);
            return Some(value);
        }
        if expr.kind() == K::CALL_EXPR {
            if self.facts.owned_call_results.contains(&span(&expr)) {
                return None;
            }
            return Some(self.call_borrow_value(&expr));
        }
        if expr.kind() == K::PREFIX_EXPR {
            if let Some(access) = ref_access(&expr) {
                let operand = exprs(&expr).next()?;
                let source = self
                    .borrow_place(&operand)
                    .and_then(|(v, _)| self.binding_borrow_value(v))
                    .or_else(|| self.borrow_value(&operand));
                return Some(BorrowValue {
                    access: if access == BorrowAccess::Shared
                        || source.is_some_and(|v| v.access == Some(BorrowAccess::Shared))
                    {
                        Some(BorrowAccess::Shared)
                    } else {
                        self.exclusive_receiver(&operand, source)
                            .then_some(BorrowAccess::Exclusive)
                    },
                    checked: source.is_some_and(|v| v.checked),
                    read_only: access == BorrowAccess::Shared
                        || source.is_some_and(|v| v.read_only && !v.wrapped),
                    string_reference: self.facts.string_local_borrows.contains(&span(&expr)),
                    ..BorrowValue::default()
                });
            }
        }
        if matches!(expr.kind(), K::FIELD_EXPR | K::INDEX_EXPR) {
            let base = self.borrow_value(&exprs(&expr).next()?)?;
            let projected = base.access == Some(BorrowAccess::Shared) || base.shared_projection;
            return (projected || base.read_only).then_some(BorrowValue {
                shared_projection: true,
                ..BorrowValue::default()
            });
        }
        if let Some((v, _)) = self.place(&expr) {
            return self.binding_borrow_value(v);
        }
        if expr.kind() == K::PATH_EXPR {
            let name = expr.text().to_string();
            if self
                .sigs
                .get(name.trim())
                .is_some_and(|sig| sig.shared_result)
            {
                return Some(BorrowValue {
                    access: Some(BorrowAccess::Shared),
                    ..BorrowValue::default()
                });
            }
        }
        if expr.kind() == K::LAMBDA {
            let inputs = self.lambda_captures(&expr);
            let shared = self
                .branch_values
                .get(&span(&expr))
                .is_some_and(Option::is_some)
                || inputs.iter().any(|(place, mutable)| {
                    !mutable
                        || self.borrow_place(place).is_some_and(|(v, _)| {
                            self.binding_borrow_value(v)
                                .is_some_and(|v| v.access == Some(BorrowAccess::Shared))
                        })
                });
            return shared.then_some(BorrowValue {
                access: Some(BorrowAccess::Shared),
                ..BorrowValue::default()
            });
        }
        if matches!(expr.kind(), K::IF_EXPR | K::MATCH_EXPR | K::BLOCK) {
            return self.branch_values.get(&span(&expr)).copied().flatten();
        }
        if matches!(expr.kind(), K::CAST_EXPR | K::UNWRAP_EXPR)
            || (expr.kind() == K::PREFIX_EXPR && first_token(&expr, K::TRY_KW).is_some())
        {
            // A cast to a scalar gives a new value. Any other target can
            // still be the reference, through a struct name or an alias.
            if self.facts.scalar_casts.contains(&span(&expr)) {
                return None;
            }
            let source = self.borrow_value(&exprs(&expr).next()?)?;
            return Some(BorrowValue {
                access: source.access.filter(|a| *a == BorrowAccess::Shared),
                checked: source.checked,
                read_only: source.read_only,
                ..BorrowValue::default()
            });
        }
        self.shared_loan_value(&expr)
    }

    fn check_return_access(&mut self, e: &SyntaxNode, value: Option<BorrowValue>) {
        if self.bw.ret_exclusive
            && self.lambdas.is_empty()
            && self.in_defer == 0
            && value.is_some_and(|v| v.access == Some(BorrowAccess::Shared) || v.shared_projection)
        {
            self.push(Diagnostic::error(
                "E0401",
                "mismatched types: expected a mutable reference, found a shared reference",
                span(&strip_parens(e)),
            ));
        }
    }

    fn binding_borrow_value(&self, v: usize) -> Option<BorrowValue> {
        self.state.borrow_values.get(&v).copied().or_else(|| {
            self.holds_of(v)
                .iter()
                .any(|&id| self.bw.loans[id].is_shared())
                .then_some(BorrowValue {
                    access: Some(BorrowAccess::Shared),
                    ..BorrowValue::default()
                })
        })
    }

    fn shared_loan_value(&self, expr: &SyntaxNode) -> Option<BorrowValue> {
        self.srcs(expr)
            .iter()
            .any(|source| source.is_shared(&self.bw.loans))
            .then_some(BorrowValue {
                access: Some(BorrowAccess::Shared),
                ..BorrowValue::default()
            })
    }

    pub(super) fn option_unwrap_receiver(&self, call: &SyntaxNode) -> Option<SyntaxNode> {
        if self.facts.option_unwrap_access.contains_key(&span(call)) {
            return exprs(&exprs(call).next()?).next();
        }
        None
    }

    fn call_borrow_value(&self, expr: &SyntaxNode) -> BorrowValue {
        // Each argument is read once below: reading it again for this would
        // double the work at every level of nested calls.
        let (returns_shared, holds_arguments) = self.result_read_only(expr);
        let mut value = BorrowValue {
            read_only: returns_shared,
            ..BorrowValue::default()
        };
        let case = holds_arguments == Some(Holds::Case);
        if let Some(result) = self.facts.option_call_results.get(&span(expr)) {
            value.access = Some(result.access());
            let source = result
                .source_arg(expr)
                .and_then(|arg| self.borrow_value(&arg));
            value.read_only |= holds_arguments.is_some() && source.is_some_and(|v| v.read_only);
            value.wrapped = case && !returns_shared && value.read_only;
            value.restrict(source);
            return value;
        }
        let method = self.facts.method_ref_results.get(&span(expr));
        let direct_result = self.facts.call_ref_access.get(&span(expr));
        let mut exclusive_source = false;
        let mut checked_shared_arg = false;
        let mut compatible = true;
        let mut direct = None;
        if let Some(callee) = exprs(expr).next().map(|c| strip_parens(&c)) {
            if callee.kind() == K::FIELD_EXPR && self.module_fn(&callee).is_none() {
                if let Some(receiver) = exprs(&callee).next() {
                    let source = self
                        .borrow_place(&receiver)
                        .and_then(|(v, _)| self.binding_borrow_value(v))
                        .or_else(|| self.borrow_value(&receiver));
                    compatible = method.is_none_or(|m| {
                        m.mode != SelfMode::Mut || self.exclusive_receiver(&receiver, source)
                    });
                    value.restrict(source);
                    if last_ident(&callee)
                        .is_some_and(|name| self.has_shared_receiver_loan(&receiver, &name, expr))
                    {
                        value.access = Some(BorrowAccess::Shared);
                    }
                }
            } else if self.place(&callee).is_some() || callee.kind() != K::PATH_EXPR {
                value.restrict(self.borrow_value(&callee));
                if self.place(&callee).is_some_and(|(v, path)| {
                    path.is_empty()
                        && self.vars[v].ty.as_ref().is_some_and(|ty| {
                            ty.kind() == K::FN_TYPE
                                && ret_type(ty).is_some_and(|ret| {
                                    ret.kind() == K::REF_TYPE
                                        && ref_access(&ret) == Some(BorrowAccess::Shared)
                                })
                        })
                }) {
                    value.access = Some(BorrowAccess::Shared);
                }
            } else {
                direct = self.sigs.get(callee.text().to_string().trim());
            }
        }
        if let Some(args) = child(expr, K::ARG_LIST) {
            for (index, node) in args
                .children()
                .filter(|arg| arg.kind() == K::ARG)
                .enumerate()
            {
                let Some(arg) = exprs(&node).next() else {
                    continue;
                };
                let source = self.borrow_value(&arg);
                checked_shared_arg |=
                    source.is_some_and(|v| v.checked && v.access == Some(BorrowAccess::Shared));
                if direct_result.and_then(|r| r.exclusive_source.as_ref()) == Some(&span(&node)) {
                    exclusive_source =
                        source.is_some_and(|v| v.access == Some(BorrowAccess::Exclusive));
                }
                let slot = self
                    .facts
                    .named_call_arg_slots
                    .get(&span(&node))
                    .copied()
                    .unwrap_or(index);
                if direct
                    .and_then(|sig| sig.params.get(slot))
                    .is_some_and(|param| param.1 == Some(true))
                    || method.is_some_and(|m| {
                        m.ref_args.iter().any(|(at, required)| {
                            *required == BorrowAccess::Exclusive && *at == span(&strip_parens(&arg))
                        })
                    })
                {
                    compatible &= source.is_some_and(|v| v.access == Some(BorrowAccess::Exclusive));
                }
                // Only what the argument is: a field or index read here is
                // copied or moved into the result.
                value.read_only |= holds_arguments.is_some() && source.is_some_and(|v| v.read_only);
                value.restrict(source);
            }
        }
        // Keep checked shared access when a generic call has multiple
        // possible borrow sources and reference provenance is unresolved.
        if let Some(method) = method.filter(|m| compatible && !(m.generic && checked_shared_arg)) {
            value.access = Some(method.access);
        } else if let Some(result) = direct_result {
            if result.access == BorrowAccess::Shared
                || (compatible
                    && (value.access.is_none() || (exclusive_source && !checked_shared_arg)))
            {
                value.access = Some(result.access);
            }
        }
        value.wrapped = case && !returns_shared && value.read_only;
        value
    }

    /// Whether the callee returns a `&T`, and whether its result can instead
    /// be one of the arguments or hold them.
    fn result_read_only(&self, call: &SyntaxNode) -> (bool, Option<Holds>) {
        let at = span(call);
        let declared = [
            self.facts.option_call_results.get(&at).map(|r| r.access()),
            self.facts.call_ref_access.get(&at).map(|r| r.access),
            self.facts.method_ref_results.get(&at).map(|r| r.access),
        ];
        let shared = declared.contains(&Some(BorrowAccess::Shared));
        let Some(callee) = exprs(call).next().map(|c| strip_parens(&c)) else {
            return (shared, None);
        };
        let name = if callee.kind() == K::PATH_EXPR {
            // A local of the same name hides the top-level function.
            self.place(&callee)
                .is_none()
                .then(|| callee.text().to_string().trim().to_string())
        } else {
            self.module_fn(&callee)
        };
        let Some(name) = name else {
            return (shared, None);
        };
        match self.sigs.get(&name) {
            Some(sig) if sig.generic_identity => (shared, Some(Holds::Argument)),
            Some(sig) => (shared || sig.shared_result, None),
            // A case such as `Some(x)` holds what it is given.
            None if name.starts_with(char::is_uppercase) => (shared, Some(Holds::Case)),
            None => (shared, None),
        }
    }

    fn exclusive_receiver(&self, receiver: &SyntaxNode, source: Option<BorrowValue>) -> bool {
        source.is_some_and(|v| v.access == Some(BorrowAccess::Exclusive))
            || (source.is_none_or(|v| v.access.is_none() && !v.checked)
                && self
                    .borrow_place(receiver)
                    .is_some_and(|(v, _)| self.vars[v].mutable && !self.borrowish(v)))
    }

    fn assign(&mut self, s: &SyntaxNode) {
        let mut es = exprs(s);
        let (Some(target), value) = (es.next(), es.next()) else {
            return;
        };
        let plain = first_token(s, K::EQ).is_some();
        let reborrow = self.facts.checked_string_reborrows.get(&span(s)).copied();
        if let Some(v) = &value {
            // `x += v` is arithmetic: `v` is read.
            let mode = if !plain {
                Mode::Read
            } else if self.expression_storage(&target).is_reference() {
                Mode::Move
            } else {
                Mode::Own
            };
            self.expr(v, mode);
            self.bw.next_acc = None;
        }
        let mut srcs = value.as_ref().map(|v| self.srcs(v)).unwrap_or_default();
        let borrow_value = value.as_ref().and_then(|e| self.borrow_value(e));
        let reborrow = reborrow.filter(|_| borrow_value.is_some_and(|v| v.string_reference));
        let target = strip_parens(&target);
        if let Some((v, fields)) = self.place(&target) {
            if !fields.is_empty() && self.checked_access(v).is_some() {
                self.check_mut_borrow(v, &target);
            }
            let access = if fields.is_empty()
                && (reborrow.is_some()
                    || self.facts.string_reference_replacements.contains(&span(s)))
            {
                Acc::Rebind
            } else {
                Acc::Write
            };
            self.access(v, fields, access, &target);
        } else if let Some((v, _)) = self.borrow_place(&target) {
            if self.checked_access(v).is_some() {
                self.check_mut_borrow(v, &target);
            }
        }
        match self.place(&target) {
            Some((v, fields)) if plain => {
                if fields.is_empty() {
                    self.state.slots.remove(&v);
                    let checked = self.tracks_borrow_access(v);
                    let mut rhs = borrow_value.unwrap_or_default();
                    if let Some(access) = reborrow {
                        rhs.access = Some(access);
                        rhs.checked = true;
                        self.state
                            .storage
                            .insert(v, Storage::IteratorReference(access));
                    }
                    rhs.string_reference = reborrow.is_some();
                    rhs.opaque_string_reference =
                        self.facts.string_reference_replacements.contains(&span(s))
                            && rhs.access.is_some();
                    rhs.checked |= checked;
                    // A binding that holds a value copies out of a reference.
                    rhs.read_only &= self.vars[v].borrow;
                    self.set_borrow_value(v, rhs);
                    if !self.captured(v) || self.state.storage.contains_key(&v) {
                        if let Some(e) = value.as_ref().filter(|_| rhs.checked) {
                            srcs.extend(self.fallback_result_srcs(e));
                        }
                        self.hold(v, &srcs, span(s), true);
                    }
                } else {
                    // Assigning a field restores it; the rest of the binding
                    // must still be there.
                    if let Some(Slot::Moved(_)) = self.state.slots.get(&v) {
                        self.check_use(v, &[], &target);
                        return;
                    }
                    if let Some(Slot::Partial(list)) = self.state.slots.get_mut(&v) {
                        list.retain(|(p, _)| !p.starts_with(&fields));
                        if list.is_empty() {
                            self.state.slots.remove(&v);
                        }
                    }
                    // A use of a moved parent field is still an error.
                    let parent = &fields[..fields.len() - 1];
                    self.check_use(v, parent, &target);
                    if self.state.storage.contains_key(&v) {
                        // Captured writes keep the caller's existing loans at
                        // call time, so only accumulate new loans here.
                        let held = if self.captured(v) {
                            self.state.holds.get(&v).cloned().unwrap_or_default()
                        } else {
                            self.holds_of(v)
                        };
                        srcs.extend(held.into_iter().map(borrows::Src::Loan));
                        self.hold(v, &srcs, span(s), true);
                    }
                }
                if let Some(value) = &value {
                    self.assign_storage(v, &fields, value);
                    if self.captured(v) && self.state.storage.contains_key(&v) {
                        self.state.storage_writes.insert(v);
                        if fields.is_empty() {
                            self.state.storage_replacements.insert(v);
                        }
                    }
                }
            }
            Some((v, f)) => self.check_use(v, &f, &target),
            None => {
                self.bw.next_acc = Some(Acc::Write);
                self.expr(&target, Mode::Read);
                self.bw.next_acc = None;
            }
        }
    }

    fn assign_storage(&mut self, v: usize, fields: &[String], value: &SyntaxNode) {
        if matches!(self.vars[v].storage, Storage::Iter(_)) {
            if fields.is_empty() {
                let rhs = self.expression_storage(value);
                self.state.storage.insert(v, rhs);
            }
            return;
        }
        if !matches!(self.vars[v].storage, Storage::Tuple(_)) {
            return;
        }
        let mut declared = self.vars[v].storage.clone();
        let Some(expected) = declared.at_fields_mut(fields) else {
            return;
        };
        let rhs = self.expression_storage(value);
        if expected.conflicts(&rhs) {
            self.push(Diagnostic::error(
                "E0401",
                "tuple assignment changes the reference storage of an element",
                span(value),
            ));
        }
        let written = expected.common(&rhs);
        if let Some(current) = self
            .state
            .storage
            .entry(v)
            .or_insert(declared)
            .at_fields_mut(fields)
        {
            *current = written;
        }
    }

    // ---- places ----

    /// A binding and a field path, for `x`, `self`, `x.a.b`.
    fn place(&self, e: &SyntaxNode) -> Option<(usize, Vec<String>)> {
        let e = strip_parens(e);
        match e.kind() {
            K::PATH_EXPR => {
                let toks: Vec<_> = e
                    .descendants_with_tokens()
                    .filter_map(|x| x.into_token())
                    .filter(|t| !t.kind().is_trivia())
                    .collect();
                match toks.as_slice() {
                    [t] if matches!(t.kind(), K::IDENT | K::SELF_KW) => {
                        self.lookup(t.text()).map(|v| (v, Vec::new()))
                    }
                    _ => None,
                }
            }
            K::FIELD_EXPR => {
                let base = exprs(&e).next()?;
                let name = e
                    .children_with_tokens()
                    .filter_map(|x| x.into_token())
                    .filter(|t| t.kind() == K::IDENT || t.kind() == K::INT)
                    .last()?;
                let (v, mut f) = self.place(&base)?;
                f.push(name.text().to_string());
                Some((v, f))
            }
            _ => None,
        }
    }

    fn render(&self, v: usize, fields: &[String]) -> String {
        let mut s = self.vars[v].name.clone();
        for f in fields {
            s.push('.');
            s.push_str(f);
        }
        s
    }

    /// The binding belongs outside the lambda being checked.
    fn captured(&self, v: usize) -> bool {
        self.lambdas.last().is_some_and(|l| v < l.var_base)
    }

    /// E0701 if `v.fields` (or a part of it) was moved.
    fn check_use(&mut self, v: usize, fields: &[String], at: &SyntaxNode) {
        self.holder_use(v, at);
        let slot = if self.captured(v) {
            self.lambdas
                .last()
                .and_then(|l| l.outer.slots.get(&v).cloned())
        } else {
            self.state.slots.get(&v).cloned()
        };
        let Some(slot) = slot else {
            return;
        };
        let hit = match &slot {
            Slot::Moved(m) => Some((Vec::new(), m.clone())),
            Slot::Partial(list) => list
                .iter()
                .find(|(p, _)| p.starts_with(fields) || fields.starts_with(p))
                .map(|(p, m)| (p.clone(), m.clone())),
        };
        let Some((moved, mv)) = hit else {
            return;
        };
        let whole = self.render(v, &[]);
        let used = self.render(v, fields);
        let what = if moved.is_empty() {
            format!("use of moved value `{used}`")
        } else if moved.len() > fields.len() {
            format!(
                "use of partially moved value `{used}`: `{}` was moved",
                self.render(v, &moved)
            )
        } else {
            format!("use of moved value `{used}`")
        };
        let line = self.line(mv.at.start);
        let label = if mv.capture {
            format!("`{whole}` moved into this lambda's captures")
        } else {
            format!("value moved here (line {line})")
        };
        let mut d = Diagnostic::error("E0701", format!("{what} (moved on line {line})"), span(at))
            .with_label(mv.at.clone(), label);
        if mv.at.start >= span(at).start && self.in_defer == 0 && !self.cx.loops.is_empty() {
            d = d.with_note("the move happens later in the loop body, so it reaches this use on the next iteration");
        }
        if self.in_defer > 0 {
            d = d.with_note("a `defer` or `errdefer` body runs when its block or function exits, after the move (spec §8.5)");
        }
        if mv.unsure {
            d = d.with_note("the checker does not know this value's type, so it treats it as moved; a copy type (§4.9) would not move");
        }
        if mv.joined {
            d = d.with_note("a value moved on any path is moved after the paths join (spec §7.1)");
        }
        let caps = matches!(self.facts.expr_owner.get(&mv.at), Some(Owner::Cap));
        if caps {
            // `Caps` is not `Clone` (§10): hand on only what is needed.
            d = d.with_note(
                "`Caps` moves; pass on only the capability the callee needs, such as \
`caps.fs` (capabilities are copy types), or borrow it with `&caps` (spec §10)",
            );
        } else if !mv.capture {
            d = d.with_fix(
                "clone the value where it moves",
                Applicability::MaybeIncorrect,
                vec![Edit {
                    span: mv.at.end..mv.at.end,
                    replacement: ".clone()".into(),
                }],
            );
        }
        self.push(d);
    }

    /// Record a move of `v.fields` at `at` (E0702 when it is out of a
    /// borrow).
    fn move_place(
        &mut self,
        v: usize,
        fields: Vec<String>,
        node: &SyntaxNode,
        unsure: bool,
        at: Span,
    ) {
        if self.captured(v) {
            self.move_capture_in_body(v, &fields, node);
            return;
        }
        let mv = Mv {
            at,
            unsure,
            capture: false,
            joined: false,
        };
        if fields.is_empty() {
            self.state.slots.insert(v, Slot::Moved(mv));
            return;
        }
        if self.vars[v].borrow {
            let name = self.render(v, &fields);
            let base = self.vars[v].name.clone();
            let d = Diagnostic::error(
                "E0702",
                format!("cannot move `{name}` out of `{base}`, which is a borrow"),
                span(node),
            )
            .with_note(
                "a borrow does not own its value; moving out of one is not allowed (spec §7.1)",
            )
            .with_fix(
                "clone the field",
                Applicability::MaybeIncorrect,
                vec![Edit {
                    span: span(node).end..span(node).end,
                    replacement: ".clone()".into(),
                }],
            );
            self.push(d);
            return;
        }
        match self.state.slots.entry(v) {
            std::collections::hash_map::Entry::Occupied(mut o) => {
                if let Slot::Partial(list) = o.get_mut() {
                    list.push((fields, mv));
                }
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(Slot::Partial(vec![(fields, mv)]));
            }
        }
    }

    /// A move inside a lambda body of a binding the lambda captured: the
    /// lambda may run more than once, and a non-escaping one only borrows
    /// its captures (§7.6), so it is E0702.
    fn move_capture_in_body(&mut self, v: usize, fields: &[String], node: &SyntaxNode) {
        let name = self.render(v, fields);
        let escaping = self.lambdas.last().is_some_and(|l| l.escaping);
        let why = if escaping {
            "the lambda owns its captures but may run more than once, so it cannot give one away"
        } else {
            "a lambda passed straight to a function parameter only borrows what it captures (spec §7.6)"
        };
        let d = Diagnostic::error(
            "E0702",
            format!("cannot move captured `{name}` out of the lambda"),
            span(node),
        )
        .with_note(why)
        .with_fix(
            "clone it",
            Applicability::MaybeIncorrect,
            vec![Edit {
                span: span(node).end..span(node).end,
                replacement: ".clone()".into(),
            }],
        );
        self.push(d);
    }

    /// Whether the value at `e` (a place) copies.
    fn place_copy(&self, e: &SyntaxNode, v: usize, fields: &[String]) -> Option<bool> {
        if fields.is_empty() {
            if let Some(access) = self.vars[v].storage.iterator_access() {
                return Some(access == BorrowAccess::Shared);
            }
            if self.vars[v].storage == Storage::OwnedCopy {
                return Some(true);
            }
        } else if self.expression_storage(e) == Storage::OwnedCopy {
            return Some(true);
        }
        if let Some(c) = self.facts.expr_copy.get(&span(e)).copied().flatten() {
            return Some(c);
        }
        let var = &self.vars[v];
        match fields {
            [] => var.copy,
            [f] => var
                .ty_name
                .as_ref()
                .and_then(|t| self.fields.get(t))
                .and_then(|m| m.get(f).copied().flatten())
                .or_else(|| self.written_copy(e)),
            _ => self.written_copy(e),
        }
    }

    /// A use of a place: E0701 if moved; in move position, the move.
    fn use_place(&mut self, e: &SyntaxNode, v: usize, fields: Vec<String>, mode: Mode) {
        self.check_use(v, &fields, e);
        let copy = if mode == Mode::Read {
            None
        } else {
            self.place_copy(e, v, &fields)
        };
        let acc = match self.bw.next_acc.take() {
            Some(a) => a,
            None if mode == Mode::Read || copy == Some(true) => Acc::Read,
            None => Acc::Move,
        };
        self.access(v, fields.clone(), acc, e);
        if mode == Mode::Read || copy == Some(true) {
            return;
        }
        let unsure = copy.is_none();
        self.move_place(v, fields, e, unsure, span(e));
    }

    // ---- expressions ----

    pub(super) fn string_assignment_access(&self, e: &SyntaxNode) -> Option<BorrowAccess> {
        self.facts
            .string_assignment_tails
            .get(&span(e))
            .copied()
            .filter(|_| self.is_checked_string_reference(e))
    }

    fn is_checked_string_reference(&self, e: &SyntaxNode) -> bool {
        self.place(e).is_some_and(|(v, fields)| {
            fields.is_empty()
                && self
                    .binding_borrow_value(v)
                    .is_some_and(|v| v.string_reference)
        })
    }

    fn expr(&mut self, e: &SyntaxNode, mode: Mode) {
        let is_return = self.bw.returned.contains(&span(e));
        let returned = self.bw.ret_carry && is_return;
        // A place returned as a borrow is borrowed, not moved (§4.3).
        let at = span(&strip_parens(e));
        if let Some(access) = self.string_assignment_access(&strip_parens(e)) {
            self.bw.next_acc = Some(if access == BorrowAccess::Exclusive {
                Acc::Mut
            } else {
                Acc::Shared
            });
            self.expr_inner(e, Mode::Read);
            self.bw.next_acc = None;
            return;
        }
        let copy_read = self.facts.scalar_reference_reads.contains(&at)
            || (mode == Mode::Own && self.facts.exclusive_scalar_referents.contains(&at));
        let view = !copy_read && mode != Mode::Read && self.iterator_view_access(e).is_some();
        let borrowed_use = !returned && self.facts.borrowed_owned_uses.contains_key(&at);
        let owned_use = borrowed_use
            || !copy_read
                && !returned
                && self.facts.owned_value_uses.contains(&at)
                && (view
                    || (self.facts.borrowed_option_reads.contains_key(&at)
                        && self.place(e).is_some_and(|(v, fields)| {
                            fields.is_empty() && self.checked_access(v).is_some()
                        }))
                    || matches!(
                        self.expression_storage(e),
                        Storage::CheckedIteratorReference(_)
                    )
                    || (self.facts.noncopy_reference_pointees.contains_key(&at)
                        && self.expression_storage(e).is_reference()));
        if !borrowed_use && (owned_use || (view && !returned && mode == Mode::Own)) {
            self.reject_owned_use(&strip_parens(e));
        }
        self.expr_inner(
            e,
            if returned || owned_use || view || copy_read {
                Mode::Read
            } else {
                mode
            },
        );
        // A move inside the value, as in `o!`, is the same mistake.
        if borrowed_use
            && !self
                .diags
                .iter()
                .any(|d| d.code == "E0702" && at.start <= d.span.start && d.span.end <= at.end)
        {
            self.reject_owned_use(&strip_parens(e));
        }
        if is_return {
            self.check_return(e);
        }
        if self.facts.exclusive_values.contains(&span(e)) {
            self.check_exclusive(e);
        }
    }

    /// A read-only reference is not accepted where `&mut T` is declared.
    fn check_exclusive(&mut self, e: &SyntaxNode) {
        let e = strip_parens(e);
        let at = span(&e);
        if self.is_read_only(&e)
            && !self
                .diags
                .iter()
                .any(|d| d.span.start >= at.start && d.span.end <= at.end)
        {
            self.push(Diagnostic::error(
                "E0401",
                "mismatched types: expected a mutable reference, found a shared reference",
                at,
            ));
        }
    }

    fn is_read_only(&self, e: &SyntaxNode) -> bool {
        let e = strip_parens(e);
        // A function named as a value is not a reference.
        if e.kind() == K::LAMBDA {
            return false;
        }
        // A binding that copied a field of a read-only value owns the copy.
        let projection = matches!(e.kind(), K::FIELD_EXPR | K::INDEX_EXPR);
        self.borrow_value(&e)
            .is_some_and(|v| v.read_only || (projection && v.shared_projection))
    }

    fn expr_inner(&mut self, e: &SyntaxNode, mode: Mode) {
        if let Some((v, fields)) = self.place(e) {
            if self.captured(v) {
                self.note_capture(e, v);
                self.escaping_capture(v, e, false);
            }
            self.use_place(e, v, fields, mode);
            return;
        }
        match e.kind() {
            K::LITERAL => {}
            K::PAREN_EXPR => {
                if let Some(i) = exprs(e).next() {
                    self.expr(&i, mode);
                }
            }
            K::TEMPLATE => {
                for i in e.descendants().filter(|d| d.kind() == K::INTERPOLATION) {
                    for x in exprs(&i) {
                        self.expr(&x, Mode::Read);
                    }
                }
            }
            K::PATH_EXPR => {}
            K::FIELD_EXPR => {
                // A field of a temporary or of something that is not a place.
                // Reading a field, or taking a copy one, only reads the base.
                let copy = self
                    .facts
                    .expr_copy
                    .get(&span(e))
                    .copied()
                    .flatten()
                    .or_else(|| self.written_copy(e))
                    .or_else(|| {
                        // A field of an indexed element of a known struct type.
                        let base = exprs(e).next()?;
                        let sname = self.index_elem(&strip_parens(&base))?.1?;
                        let fname = e
                            .children_with_tokens()
                            .filter_map(|x| x.into_token())
                            .filter(|t| t.kind() == K::IDENT)
                            .last()?;
                        self.fields
                            .get(&sname)?
                            .get(fname.text())
                            .copied()
                            .flatten()
                    });
                if let Some(b) = exprs(e).next() {
                    let m = if mode == Mode::Read || copy == Some(true) {
                        Mode::Read
                    } else {
                        Mode::Move
                    };
                    self.expr(&b, m);
                }
            }
            K::BLOCK => {
                self.block_with_tail_mode(e, mode);
            }
            K::PREFIX_EXPR => {
                let borrow =
                    first_token(e, K::AMP).is_some() || first_token(e, K::AMP_MUT).is_some();
                let inner = exprs(e).next();
                if let Some(i) = &inner {
                    let tried = first_token(e, K::TRY_KW).is_some();
                    if borrow {
                        let mutable = first_token(e, K::AMP_MUT).is_some();
                        if let Some((v, _)) = self.borrow_place(i) {
                            if mutable {
                                self.check_mut_borrow(v, e);
                            }
                            self.escaping_capture(v, e, !self.borrowish(v));
                        }
                        self.bw.next_acc = Some(if mutable { Acc::Mut } else { Acc::Shared });
                    }
                    self.expr(
                        i,
                        if borrow || !tried {
                            Mode::Read
                        } else {
                            Mode::Move
                        },
                    );
                    self.bw.next_acc = None;
                }
                if first_token(e, K::TRY_KW).is_some() {
                    // The error path runs every open defer and errdefer.
                    let saved = self.state.clone();
                    self.run_exits(0, true);
                    self.state = saved;
                }
            }
            K::BIN_EXPR => self.binary(e),
            K::CALL_EXPR => self.call(e, None),
            K::IF_EXPR => self.if_expr(e, mode),
            K::MATCH_EXPR => self.match_expr(e, mode),
            K::FOR_EXPR | K::WHILE_EXPR | K::LOOP_EXPR => self.loop_expr(e),
            K::RETURN_EXPR => {
                for x in exprs(e) {
                    self.expr(&x, Mode::Move);
                    if self.bw.ret_exclusive && self.lambdas.is_empty() && self.in_defer == 0 {
                        self.check_return_access(&x, self.borrow_value(&x));
                    }
                    if !self.state.dead && !self.lambdas.is_empty() {
                        let shared = self
                            .borrow_value(&x)
                            .is_some_and(|value| value.access == Some(BorrowAccess::Shared));
                        self.lambdas
                            .last_mut()
                            .expect("lambda context")
                            .shared_return |= shared;
                        if self
                            .lambdas
                            .last()
                            .is_some_and(|lambda| lambda.map_result.is_some())
                        {
                            let storage = self.expression_storage(&x);
                            let sources = self.srcs(&x);
                            if let Some(result) =
                                self.lambdas.last_mut().and_then(|l| l.map_result.as_mut())
                            {
                                result.add(storage, sources);
                            }
                        }
                    }
                }
                let saved = self.state.clone();
                let may_fail = !self.facts.success_returns.contains(&span(e));
                self.run_exits(0, may_fail);
                if !self.state.dead {
                    if let Some(exits) = self
                        .lambdas
                        .last_mut()
                        .and_then(|l| l.storage_exits.as_mut())
                    {
                        exits.push(self.state.clone());
                    }
                }
                self.state = saved;
                self.state.dead = true;
            }
            K::BREAK_EXPR | K::CONTINUE_EXPR => {
                for x in exprs(e) {
                    self.expr(&x, Mode::Move);
                }
                let target = jump_target(e)
                    .and_then(|node| self.cx.loops.iter().position(|l| l.node == node));
                let from = target.map_or(0, |i| self.cx.loops[i].frames);
                let saved = self.state.clone();
                self.run_exits(from, false);
                let mut exit = std::mem::replace(&mut self.state, saved);
                if let Some(l) = target.map(|i| &mut self.cx.loops[i]) {
                    // Also the bindings of patterns, which have no block.
                    exit.end_iteration(l.first_local, span(&l.node).end, &self.bw.loans);
                    if e.kind() == K::BREAK_EXPR {
                        l.breaks.push(exit);
                    } else {
                        l.conts.push(exit);
                    }
                }
                self.state.dead = true;
            }
            K::CATCH_EXPR => {
                let mut it = e.children();
                if let Some(l) = it.find(|c| is_expr(c.kind())) {
                    self.expr(&l, Mode::Move);
                }
                if let Some(h) = it.next() {
                    let before = self.state.clone();
                    self.scopes.push(Vec::new());
                    let bound = h.kind() == K::CATCH_HANDLER;
                    let outer = self.plain_fallback;
                    self.plain_fallback |= !bound;
                    if let Some(b) = first_token(&h, K::IDENT).filter(|_| bound) {
                        self.declare(b.text(), false, None, None);
                    }
                    let parts = if bound {
                        h.children().collect()
                    } else {
                        vec![h]
                    };
                    for c in parts {
                        if is_expr(c.kind()) {
                            self.expr(&c, Mode::Move);
                        } else {
                            for b in binders(&c) {
                                self.declare(b.text(), false, None, None);
                            }
                        }
                    }
                    self.plain_fallback = outer;
                    self.scopes.pop();
                    let after = std::mem::take(&mut self.state);
                    self.state = join(before, after);
                }
            }
            K::LAMBDA => {
                self.lambda(e, false, None, false, None);
            }
            K::STRUCT_LIT => {
                let held = self.bw.operands.len();
                for c in e.children() {
                    match c.kind() {
                        K::FIELD_INIT => {
                            if let Some(x) = exprs(&c).next().map(|x| strip_parens(&x)) {
                                if x.kind() == K::LAMBDA {
                                    self.bw.escaping_lambdas.push(span(&x));
                                }
                            }
                            match exprs(&c).next() {
                                Some(x) => {
                                    self.expr(&x, Mode::Own);
                                    self.hold_operand(&x, false);
                                }
                                None => {
                                    // Shorthand `User { name }`.
                                    if let Some(t) = first_token(&c, K::IDENT) {
                                        if let Some(v) = self.lookup(t.text()) {
                                            self.shorthand(&c, v);
                                        }
                                    }
                                }
                            }
                        }
                        K::SPREAD => {
                            for x in exprs(&c) {
                                self.expr(&x, Mode::Own);
                            }
                        }
                        _ => {}
                    }
                }
                self.release_operands(e, held);
            }
            K::INDEX_EXPR => {
                let mut it = exprs(e);
                if let Some(b) = it.next() {
                    self.expr(&b, Mode::Read);
                }
                for x in it {
                    self.expr(&x, Mode::Read);
                }
                let copy = self
                    .facts
                    .expr_copy
                    .get(&span(e))
                    .copied()
                    .flatten()
                    .or_else(|| self.index_elem(e).and_then(|x| x.0))
                    .filter(|_| {
                        !self.plain_fallback || !e.children().any(|c| c.kind() == K::RANGE_EXPR)
                    });
                // Accepted in a plain fallback until every index has its own type.
                if mode != Mode::Read && !copy.unwrap_or(self.plain_fallback) {
                    let mut d = Diagnostic::error(
                        "E0702",
                        format!(
                            "cannot move `{}` out of its collection by index",
                            e.text().to_string().trim()
                        ),
                        span(e),
                    )
                    .with_note("an element is owned by its collection; indexing only borrows it (spec §7.1)")
                    .with_fix(
                        "clone the element",
                        Applicability::MaybeIncorrect,
                        vec![Edit {
                            span: span(e).end..span(e).end,
                            replacement: ".clone()".into(),
                        }],
                    );
                    if copy.is_none() {
                        d = d.with_note("the checker does not know the element type, so it treats it as moved; a copy type (§4.9) would not move");
                    }
                    self.push(d);
                }
            }
            K::LIST_EXPR | K::TUPLE_EXPR => {
                let held = self.bw.operands.len();
                for item in e.children() {
                    if is_expr(item.kind()) {
                        self.expr(&item, Mode::Own);
                        self.hold_operand(&item, false);
                    } else if item.kind() == K::SPREAD {
                        for value in exprs(&item) {
                            self.expr(&value, Mode::Own);
                        }
                    }
                }
                self.release_operands(e, held);
            }
            _ => {
                for c in e.children() {
                    if is_expr(c.kind()) {
                        self.expr(&c, Mode::Move);
                    } else {
                        for x in exprs(&c) {
                            self.expr(&x, Mode::Move);
                        }
                    }
                }
            }
        }
    }

    /// For `xs[i]` with `xs` a binding of a written collection type: the
    /// element's copyness and struct name.
    fn index_elem(&self, e: &SyntaxNode) -> Option<(Option<bool>, Option<String>)> {
        if e.kind() != K::INDEX_EXPR {
            return None;
        }
        let base = exprs(e).next()?;
        if let Some((v, f)) = self.place(&base) {
            if f.is_empty() && self.vars[v].ty.is_none() {
                return self.vars[v].elem.clone();
            }
        }
        let (t, prefix) = self.written_ty(e)?;
        Some((syn_copy(&t), self.struct_of(&t, prefix.as_deref())))
    }

    /// The written type of a place-like expression, followed from a
    /// binding's declared type through struct fields and indexing
    /// (`s.items[0]`, `xs[0][1]`, `ps[0].y`), with the resolved-name prefix
    /// of the module the type was written in (`None`: the checked module).
    fn written_ty(&self, e: &SyntaxNode) -> Option<(SyntaxNode, Option<String>)> {
        let e = strip_parens(e);
        match e.kind() {
            K::PATH_EXPR => {
                let (v, _) = self.place(&e)?;
                Some((self.vars[v].ty.clone()?, None))
            }
            K::FIELD_EXPR => {
                let (base, prefix) = self.written_ty(&exprs(&e).next()?)?;
                let sname = self.struct_of(&base, prefix.as_deref())?;
                let fname = e
                    .children_with_tokens()
                    .filter_map(|x| x.into_token())
                    .filter(|t| t.kind() == K::IDENT)
                    .last()?;
                self.field_tys.get(&sname)?.get(fname.text()).cloned()
            }
            K::INDEX_EXPR => {
                let (base, prefix) = self.written_ty(&exprs(&e).next()?)?;
                let e = elem_type(&base, self.shadow(prefix.as_deref()))?;
                Some((e, prefix))
            }
            _ => None,
        }
    }

    /// The resolved struct name a written type names (through a borrow).
    /// A type written in another module resolves there only when it is an
    /// undotted name.
    fn struct_of(&self, t: &SyntaxNode, prefix: Option<&str>) -> Option<String> {
        let n = type_name(t)?;
        match prefix {
            None => Some(self.canon(&n)),
            Some(_) if n.contains('.') => None,
            Some(p) => Some(format!("{p}.{n}")),
        }
    }

    /// Whether the value of `e` copies, from its written type.
    fn written_copy(&self, e: &SyntaxNode) -> Option<bool> {
        syn_copy(&self.written_ty(e)?.0)
    }

    fn shorthand(&mut self, c: &SyntaxNode, v: usize) {
        self.check_use(v, &[], c);
        if matches!(self.vars[v].storage, Storage::IteratorView(_))
            || self.facts.borrowed_owned_uses.contains_key(&span(c))
        {
            self.reject_owned_use(c);
            self.access(v, Vec::new(), Acc::Read, c);
            return;
        }
        let copy = self.place_copy(c, v, &[]);
        let kind = if copy == Some(true) {
            Acc::Read
        } else {
            Acc::Move
        };
        self.access(v, Vec::new(), kind, c);
        if copy != Some(true) {
            if self.captured(v) {
                self.move_capture_in_body(v, &[], c);
            } else {
                self.move_place(v, Vec::new(), c, copy.is_none(), span(c));
            }
        }
    }

    /// A use inside a lambda of a binding from outside it: E0701 if it was
    /// moved before the lambda; an escaping lambda moves a non-copy
    /// capture in.
    fn note_capture(&mut self, e: &SyntaxNode, v: usize) {
        let copy = self.vars[v]
            .copy
            .or_else(|| self.facts.expr_copy.get(&span(e)).copied().flatten());
        let Some(l) = self.lambdas.last_mut() else {
            return;
        };
        if l.escaping && copy != Some(true) && !l.captures.iter().any(|(c, _)| *c == v) {
            l.captures.push((
                v,
                Mv {
                    at: 0..0,
                    unsure: copy.is_none(),
                    capture: true,
                    joined: false,
                },
            ));
        }
    }

    fn binary(&mut self, e: &SyntaxNode) {
        let op = e
            .children_with_tokens()
            .filter_map(|x| x.into_token())
            .find(|t| !t.kind().is_trivia());
        let ops: Vec<_> = exprs(e).collect();
        let kind = op.map(|t| t.kind());
        // Operators apply to numbers and bools only (no overloading in
        // M1), so operands are read; `|>` passes its left operand on.
        let mode = if kind == Some(K::PIPE_GT) {
            Mode::Move
        } else {
            Mode::Read
        };
        let short = matches!(kind, Some(K::AMP2 | K::PIPE2));
        if let Some(l) = ops.first() {
            self.expr(l, mode);
        }
        if let Some(r) = ops.get(1) {
            if short {
                let before = self.state.clone();
                self.expr(r, mode);
                let after = std::mem::take(&mut self.state);
                self.state = join(before, after);
            } else if kind == Some(K::PIPE_GT) && r.kind() == K::CALL_EXPR {
                self.call(r, ops.first());
            } else {
                self.expr(r, mode);
            }
        }
    }

    /// Report a borrowed value given to a place that takes ownership.
    fn reject_owned_use(&mut self, expr: &SyntaxNode) {
        let at = span(expr);
        let text = expr.text().to_string();
        let text = text.trim();
        // A field or an element is a part of the borrowed value.
        if matches!(expr.kind(), K::FIELD_EXPR | K::INDEX_EXPR) {
            self.push(Diagnostic::error(
                "E0702",
                format!("cannot move `{text}` out of a borrowed value"),
                at,
            ));
            return;
        }
        let clones = self.facts.borrowed_owned_uses.get(&at) == Some(&true);
        let mut d = Diagnostic::error(
            "E0702",
            format!("`{text}` is a borrow, but an owned value is needed here"),
            at.clone(),
        )
        .with_note("a borrow does not own its value, so it cannot give it away (spec §7.1)");
        if clones {
            // `Row { val }` names the field and the binding at once.
            let replacement = if expr.kind() == K::FIELD_INIT {
                format!(": {text}.clone()")
            } else {
                ".clone()".into()
            };
            d = d.with_fix(
                "clone the value",
                Applicability::MaybeIncorrect,
                vec![Edit {
                    span: at.end..at.end,
                    replacement,
                }],
            );
        }
        self.push(d);
    }

    pub(super) fn iterator_view_access(&self, expr: &SyntaxNode) -> Option<BorrowAccess> {
        let expr = strip_parens(expr);
        if let Some(Storage::IteratorView(access)) =
            self.facts.tuple_field_storage.get(&span(&expr))
        {
            return Some(*access);
        }
        if matches!(expr.kind(), K::CALL_EXPR | K::UNWRAP_EXPR) {
            if let Storage::IteratorView(access) = self.expression_storage(&expr) {
                return Some(access);
            }
        }
        let (v, fields) = self.place(&expr)?;
        match (fields.as_slice(), &self.vars[v].storage) {
            ([], Storage::IteratorView(access)) => Some(*access),
            _ => None,
        }
    }

    fn function_value_access(&self, expr: &SyntaxNode) -> Vec<Option<BorrowAccess>> {
        let expr = strip_parens(expr);
        if expr.kind() == K::LAMBDA {
            let params = child(&expr, K::PARAM_LIST).unwrap_or(expr);
            return params
                .children()
                .filter(|p| p.kind() == K::LAMBDA_PARAM)
                .map(|p| self.expanded(param_type(&p)).as_ref().and_then(ref_access))
                .collect();
        }
        if let Some((v, fields)) = self.place(&expr) {
            if fields.is_empty() {
                return self.vars[v].fn_arg_access.clone();
            }
        }
        let name = if expr.kind() == K::PATH_EXPR {
            expr.text().to_string().trim().to_string()
        } else if let Some(name) = self.module_fn(&expr) {
            name
        } else {
            return Vec::new();
        };
        self.sigs.get(&name).map_or_else(Vec::new, |sig| {
            sig.params
                .iter()
                .map(|(_, access, _)| {
                    access.map(|mutable| {
                        if mutable {
                            BorrowAccess::Exclusive
                        } else {
                            BorrowAccess::Shared
                        }
                    })
                })
                .collect()
        })
    }

    /// The written type of the slot that `x` fills, when it is known.
    fn slot_type(&self, x: &SyntaxNode) -> Option<SyntaxNode> {
        let parent = x.parent()?;
        match parent.kind() {
            K::PAREN_EXPR => self.slot_type(&parent),
            K::TUPLE_EXPR => {
                let i = parent.children().position(|c| c == *x)?;
                let t = self.slot_type(&parent)?;
                t.children().filter(|c| c.kind().is_type()).nth(i)
            }
            K::BIN_EXPR if first_token(&parent, K::PIPE_GT).is_some() => {
                self.param_slot(&exprs(&parent).nth(1)?, None, 0)
            }
            K::ARG => {
                let args = parent.parent()?;
                let call = args.parent()?;
                let piped = call.parent().is_some_and(|p| {
                    first_token(&p, K::PIPE_GT).is_some() && p.first_child() != args.parent()
                });
                let name = first_token(&parent, K::COLON).and(first_token(&parent, K::IDENT));
                let i = args.children().position(|a| a == parent)? + usize::from(piped);
                self.param_slot(&call, name.as_ref().map(|n| n.text()), i)
            }
            _ => None,
        }
    }

    /// The written type of a parameter of the function that `call` calls.
    fn param_slot(&self, call: &SyntaxNode, name: Option<&str>, i: usize) -> Option<SyntaxNode> {
        let callee = strip_parens(&exprs(call).next()?);
        let pick = |slots: &[borrows::ParamSlot]| match name {
            Some(_) => slots.iter().find(|s| s.0.as_deref() == name)?.1.clone(),
            None => slots.get(i)?.1.clone(),
        };
        if let Some((v, _)) = self.place(&callee).filter(|(_, path)| path.is_empty()) {
            let t = self.vars[v].ty.as_ref()?;
            return t.children().filter(|c| c.kind().is_type()).nth(i);
        }
        if callee.kind() == K::PATH_EXPR || self.module_fn(&callee).is_some() {
            let name = self.module_fn(&callee);
            let name = name.unwrap_or_else(|| callee.text().to_string().trim().to_string());
            return pick(&self.sigs.get(&name)?.slots);
        }
        let (recv, method) = (exprs(&callee).next()?, last_ident(&callee)?);
        let owner = match self.recv_owner(&recv) {
            Some(Owner::Named(t)) => t,
            _ => self.canon(recv.text().to_string().trim()),
        };
        pick(&self.method_infos.get(&(owner, method))?.params)
    }

    /// What `x` borrows until its call or literal is complete: all of it in a
    /// slot whose type carries a borrow (spec §7.2). In any other slot, and
    /// where the type is not known, `x` may give a copy, so only an operand
    /// that is a borrow itself counts.
    fn operand_srcs(&self, x: &SyntaxNode, by_ref: bool) -> Vec<borrows::Src> {
        let x = strip_parens(x);
        let slot = self.slot_type(&x);
        let carries = by_ref || slot.as_ref().is_some_and(borrows::carrying);
        if matches!(x.kind(), K::TUPLE_EXPR | K::LIST_EXPR | K::STRUCT_LIT)
            || self.facts.prelude_some_calls.contains(&span(&x))
        {
            return parts(&x)
                .flat_map(|x| self.operand_srcs(&x, false))
                .collect();
        }
        let mut ends = Vec::new();
        borrows::tails(&x, &mut ends);
        // Each branch gives its own operand. Names that `x` binds are out of
        // scope here, so then its branches are taken together.
        let branches = ends.first() != Some(&x);
        if branches && !carries && binders(&x).is_empty() {
            return ends
                .iter()
                .flat_map(|x| self.operand_srcs(x, false))
                .collect();
        }
        if !carries && !ends.iter().any(|x| self.is_borrow(x)) {
            return Vec::new();
        }
        let mut srcs = self.srcs(&x);
        if let Some((v, path)) = self.place(&x) {
            // A `&mut` binding passed on is borrowed again.
            if path.is_empty()
                && self.vars[v].borrow
                && self
                    .binding_borrow_value(v)
                    .is_some_and(|b| b.access == Some(BorrowAccess::Exclusive))
            {
                srcs.push(borrows::Src::Reborrow(v, path, true));
            }
        }
        srcs
    }

    /// Whether `x` is a borrow in any slot: a borrow expression, an iterator,
    /// or a reference to a value that does not copy.
    fn is_borrow(&self, x: &SyntaxNode) -> bool {
        x.kind() == K::PREFIX_EXPR && ref_access(x).is_some()
            || self.facts.noncopy_reference_pointees.contains_key(&span(x))
            || matches!(self.expression_storage(x), Storage::Iter(_))
    }

    /// Keep what `x` borrows until the call or literal that `x` is part of
    /// is complete: two uses of one place may not conflict (spec §7.4).
    /// `by_ref` says that the operand fills a slot of a reference type.
    fn hold_operand(&mut self, x: &SyntaxNode, by_ref: bool) {
        let srcs = self.operand_srcs(x, by_ref);
        if srcs.is_empty() {
            return;
        }
        let holder = self.declare("", true, Some(true), None);
        if let Some(scope) = self.scopes.last_mut() {
            scope.pop();
        }
        self.vars[holder].decl = span(x);
        self.hold(holder, &srcs, span(x), false);
        if let Some(loans) = self.state.holds.remove(&holder) {
            self.bw.operands.push((holder, loans));
        }
    }

    /// The call or literal `e` uses its operands, those after the first
    /// `held`, together at its end.
    fn release_operands(&mut self, e: &SyntaxNode, held: usize) {
        let end = span(e).end;
        for (holder, loans) in self.bw.operands.split_off(held) {
            self.bw.uses.push((holder, end..end, e.clone(), loans));
        }
    }

    /// Where an argument of `e` moved the place `v.path`, its receiver, or a
    /// part of it. A move that the checker only assumes does not count, and
    /// neither does a capture, unless the lambda changes the place.
    fn receiver_moved(&self, v: usize, path: &[String], e: &SyntaxNode) -> Option<Span> {
        let mv = match self.state.slots.get(&v)? {
            Slot::Moved(mv) => mv,
            Slot::Partial(list) => {
                &list
                    .iter()
                    .find(|(p, _)| p.starts_with(path) || path.starts_with(p))?
                    .1
            }
        };
        let args = child(e, K::ARG_LIST)?;
        let lambda = args
            .children()
            .filter_map(|a| exprs(&a).next().map(|x| strip_parens(&x)))
            .find(|x| mv.capture && span(x) == mv.at);
        let counts = if let Some(lambda) = lambda {
            self.lambda_mutates(&lambda, v, path)
        } else {
            !mv.capture && !mv.unsure && !self.bw.guessed_moves.contains(&mv.at)
        };
        let args = span(&args);
        (counts && mv.at.start >= args.start && mv.at.end <= args.end).then(|| mv.at.clone())
    }

    fn call(&mut self, e: &SyntaxNode, piped: Option<&SyntaxNode>) {
        let held = self.bw.operands.len();
        let mut receiver = None;
        if let Some(value) = piped {
            self.hold_operand(value, false);
        }
        self.call_parts(e, &mut receiver);
        if let Some((recv, acc)) = receiver {
            if let Some((v, path)) = self.borrow_place(&recv) {
                if let Some(at) = self.receiver_moved(v, &path, e) {
                    let place = self.render(v, &path);
                    self.push(borrows::receiver_conflict(
                        "move",
                        &place,
                        acc == Acc::Mut,
                        span(&recv),
                        at,
                    ));
                }
                // The call borrows its receiver when its arguments are complete.
                self.bw.access_end = Some(span(e).end);
                self.access(v, path, acc, &recv);
                self.bw.access_end = None;
            }
        }
        self.release_operands(e, held);
    }

    fn call_parts(&mut self, e: &SyntaxNode, receiver: &mut Option<(SyntaxNode, Acc)>) {
        let callee = exprs(e).next();
        let mut storage_writes = None;
        let mut fn_name = None;
        let mut fn_arg_access = Vec::new();
        let mut read_only_receiver = None;
        if let Some(c) = &callee {
            let c = strip_parens(c);
            match c.kind() {
                K::PATH_EXPR => {
                    if let Some((v, f)) = self.place(&c) {
                        self.check_use(v, &f, &c);
                        fn_arg_access = self.vars[v].fn_arg_access.clone();
                        storage_writes = self.local_storage_writes.get(&v).cloned();
                    } else {
                        fn_name = Some(c.text().to_string().trim().to_string());
                    }
                }
                K::FIELD_EXPR if self.module_fn(&c).is_some() => {
                    fn_name = self.module_fn(&c);
                }
                K::FIELD_EXPR => {
                    let method = c
                        .children_with_tokens()
                        .filter_map(|x| x.into_token())
                        .filter(|t| t.kind() == K::IDENT)
                        .last()
                        .map(|t| t.text().to_string());
                    if let Some(recv) = exprs(&c).next() {
                        let advances_iterator = method.as_deref() == Some("next")
                            && self.extraction_storage(e, &c, &recv, "next").is_some();
                        let resolved = self.facts.method_ref_results.get(&span(e));
                        let checked_string =
                            self.facts.checked_string_results.contains_key(&span(e));
                        let checked_collection = self
                            .facts
                            .checked_collection_receiver_access
                            .get(&span(e))
                            .copied();
                        let checked_std = self.facts.checked_std_receiver_modes.get(&span(e));
                        let consuming = !advances_iterator
                            && !checked_string
                            && checked_collection.is_none()
                            && !self.facts.option_predicate_calls.contains(&span(e))
                            && !self.facts.shared_clone_calls.contains(&span(e))
                            && resolved.is_none()
                            && checked_std.map_or_else(
                                || method.as_ref().is_none_or(|m| self.consumes(&recv, m)),
                                |mode| *mode == SelfMode::Value,
                            );
                        let mutates = !checked_string
                            && checked_collection.map_or_else(
                                || {
                                    checked_std.map_or_else(
                                        || {
                                            resolved.map_or_else(
                                                || {
                                                    method
                                                        .as_ref()
                                                        .is_some_and(|m| self.mutates(&recv, m))
                                                },
                                                |result| result.mode == SelfMode::Mut,
                                            )
                                        },
                                        |mode| *mode == SelfMode::Mut,
                                    )
                                },
                                |access| access == BorrowAccess::Exclusive,
                            );
                        if !consuming && mutates && !advances_iterator {
                            // After the checks below, which say more.
                            read_only_receiver = self
                                .is_read_only(&recv)
                                .then(|| (strip_parens(&recv), method.clone()));
                        }
                        if !consuming {
                            let acc = if mutates || advances_iterator {
                                Acc::Mut
                            } else {
                                Acc::Shared
                            };
                            *receiver = Some((strip_parens(&recv), acc));
                        }
                        if advances_iterator {
                            // Advancing changes the cursor, even in a let binding.
                            if self.place(&recv).is_some() {
                                self.bw.next_acc = Some(Acc::Write);
                            }
                        } else if !consuming && mutates {
                            if let Some((v, _)) = self.borrow_place(&recv) {
                                let owned = !self.borrowish(v) || self.reference_option_holder(v);
                                if self.checked_access(v).is_some() || owned {
                                    self.check_mut_borrow_via(v, &recv, method.as_deref());
                                }
                                if checked_collection == Some(BorrowAccess::Exclusive)
                                    || checked_std == Some(&SelfMode::Mut)
                                    || self.tracks_borrow_access(v)
                                    || owned
                                    || self.binding_borrow_value(v).is_some_and(|value| {
                                        value.access == Some(BorrowAccess::Exclusive)
                                    })
                                {
                                    self.bw.next_acc = Some(Acc::Write);
                                }
                            }
                        } else if (checked_collection == Some(BorrowAccess::Shared)
                            || checked_std == Some(&SelfMode::Shared)
                            || self.facts.option_predicate_calls.contains(&span(e)))
                            && self.place(&recv).is_some()
                        {
                            self.bw.next_acc = Some(Acc::Shared);
                        }
                        let owns_receiver = consuming
                            && method.as_deref().is_some_and(|method| {
                                self.method_info(&recv, method)
                                    .is_some_and(|info| info.mode == SelfMode::Value)
                                    || (self.std_collection(&recv)
                                        && checked_std.map_or_else(
                                            || std_consuming(method),
                                            |mode| *mode == SelfMode::Value,
                                        ))
                            });
                        if consuming && !owns_receiver {
                            self.bw.guessed_moves.insert(span(&recv));
                        }
                        let moves_referent = owns_receiver
                            && matches!(
                                self.expression_storage(&recv),
                                Storage::CheckedIteratorReference(_)
                            );
                        if moves_referent {
                            self.reject_owned_use(&recv);
                        }
                        self.expr(
                            &recv,
                            if moves_referent {
                                Mode::Read
                            } else if owns_receiver {
                                Mode::Own
                            } else if consuming {
                                Mode::Move
                            } else {
                                Mode::Read
                            },
                        );
                        self.bw.next_acc = None;
                    }
                }
                _ => self.expr(&c, Mode::Move),
            }
        }
        if let Some((recv, method)) = read_only_receiver {
            let at = span(&recv);
            if !self.facts.reported_receivers.contains(&at)
                && !self
                    .diags
                    .iter()
                    .any(|d| d.span.start >= at.start && d.span.end <= at.end)
            {
                self.push(Diagnostic::error(
                    "E0301",
                    format!(
                        "cannot call `{}` through a shared borrow: it takes `&mut self`",
                        method.unwrap_or_default()
                    ),
                    at,
                ));
            }
        }
        self.view_callback_sources.remove(&span(e));
        let sig = fn_name.as_ref().and_then(|n| self.sigs.get(n).cloned());
        let params = fn_name.and_then(|n| self.fns.get(&n).cloned());
        let Some(args) = child(e, K::ARG_LIST) else {
            return;
        };
        for (i, a) in args.children().filter(|c| c.kind() == K::ARG).enumerate() {
            let Some(x) = exprs(&a).next() else {
                continue;
            };
            let x = strip_parens(&x);
            if x.kind() == K::LAMBDA {
                let named = first_token(&a, K::IDENT).filter(|t| {
                    a.children_with_tokens().any(|y| y.kind() == K::COLON)
                        && t.text_range().start() < x.text_range().start()
                });
                let nonesc = params.as_ref().is_some_and(|ps| match &named {
                    Some(n) => ps
                        .iter()
                        .any(|(pn, ne)| *ne && pn.as_deref() == Some(n.text())),
                    None => ps.get(i).is_some_and(|(_, ne)| *ne),
                });
                let esc = sig.as_ref().is_some_and(|s| match &named {
                    Some(n) => s
                        .params
                        .iter()
                        .any(|(pn, _, e)| *e && pn.as_deref() == Some(n.text())),
                    None => s.params.get(i).is_some_and(|p| p.2),
                });
                if esc {
                    self.bw.escaping_lambdas.push(span(&x));
                }
                let map_input = if i == 0
                    && first_token(&a, K::COLON).is_none()
                    && args.children().count() == 1
                {
                    callee.as_ref().and_then(|callee| {
                        let callee = strip_parens(callee);
                        if callee.kind() != K::FIELD_EXPR
                            || !last_ident(&callee).is_some_and(|method| {
                                matches!(method.as_str(), "map" | "flatMap" | "filterMap")
                            })
                            || self.module_fn(&callee).is_some()
                        {
                            return None;
                        }
                        let recv = exprs(&callee).next()?;
                        let (item, eager) = match self.expression_storage(&recv) {
                            Storage::Option(item)
                                if last_ident(&callee).as_deref() == Some("map") =>
                            {
                                (item, true)
                            }
                            Storage::Iter(item) => (item, false),
                            _ => return None,
                        };
                        let sources = self.srcs(&recv);
                        let sources = if eager {
                            sources
                        } else {
                            self.iterator_item_srcs(&sources)
                        };
                        Some((*item, sources, eager))
                    })
                } else {
                    None
                };
                let eager = map_input.as_ref().is_some_and(|(_, _, eager)| *eager);
                let list_view_items = callee.as_ref().and_then(|callee| {
                    let callee = strip_parens(callee);
                    if !self.facts.list_method_callees.contains(&span(&callee))
                        || !last_ident(&callee).is_some_and(|method| {
                            matches!(method.as_str(), "map" | "flatMap" | "filterMap" | "reduce")
                        })
                    {
                        return None;
                    }
                    Some(self.list_view_items(&exprs(&callee).next()?))
                });
                let view_items = list_view_items.as_deref().or_else(|| {
                    self.facts
                        .option_fallback_callbacks
                        .contains(&span(e))
                        .then_some(&[])
                });
                let track_iterator = map_input.is_some();
                if let (Some(result), _) =
                    self.lambda(&x, nonesc || eager, map_input, false, view_items)
                {
                    if view_items.is_some() && !track_iterator {
                        let sources = self.view_callback_sources.entry(span(e)).or_default();
                        sources.extend(result.sources.iter().cloned());
                    }
                    if track_iterator {
                        self.map_results.insert(span(e), result);
                    }
                }
            } else {
                let named = a.children_with_tokens().any(|y| y.kind() == K::COLON);
                let r = sig.as_ref().and_then(|s| {
                    if named {
                        let n = first_token(&a, K::IDENT)?;
                        s.params
                            .iter()
                            .find(|p| p.0.as_deref() == Some(n.text()))?
                            .1
                    } else {
                        s.params.get(i)?.1
                    }
                });
                let access = self
                    .facts
                    .reference_method_args
                    .get(&span(&x))
                    .copied()
                    .or_else(|| fn_arg_access.get(i).copied().flatten());
                let requires_mut = r == Some(true) || access == Some(BorrowAccess::Exclusive);
                if let Some(m) = r {
                    self.check_arg(&x, m);
                } else if requires_mut {
                    self.check_checked_mut_arg(&x);
                }
                let reborrow = (r.is_some() || access.is_some())
                    && self.expression_storage(&x).iterator_access().is_some();
                self.expr(
                    &x,
                    if reborrow {
                        Mode::Read
                    } else if r.is_some() || access.is_some() {
                        Mode::Move
                    } else {
                        Mode::Own
                    },
                );
                self.bw.next_acc = None;
                if requires_mut {
                    if self.place(&x).is_none() {
                        self.check_shared_mut_arg(&x);
                    }
                    self.check_exclusive(&x);
                }
                self.hold_operand(&x, r.is_some() || access.is_some());
            }
        }
        for write in storage_writes.into_iter().flatten() {
            let v = write.binding;
            if let Some(value) = self.state.borrow_values.get_mut(&v) {
                let compatible = (write.string_reference || write.opaque_string_reference)
                    && (write.replaces || value.string_reference || value.opaque_string_reference);
                value.string_reference =
                    write.string_reference && (write.replaces || value.string_reference);
                value.opaque_string_reference = compatible && !value.string_reference;
            }
            if let Some(current) = self.state.storage.get_mut(&v) {
                *current = current.common(&write.storage);
            }
            let mut loans = write.loans;
            if !write.replaces {
                loans.extend(self.state.holds.get(&v).into_iter().flatten().copied());
            }
            self.hold(
                v,
                &loans
                    .into_iter()
                    .map(borrows::Src::Loan)
                    .collect::<Vec<_>>(),
                span(e),
                true,
            );
            if self.captured(v) {
                self.state.storage_writes.insert(v);
                if write.replaces {
                    self.state.storage_replacements.insert(v);
                }
            }
        }
    }

    /// The resolved receiver owner, falling back to its written binding type.
    fn recv_owner(&self, recv: &SyntaxNode) -> Option<Owner> {
        let mut owner = self.facts.expr_owner.get(&span(recv)).cloned();
        if owner.is_none() {
            if let Some((v, f)) = self.place(recv) {
                if f.is_empty() {
                    let var = &self.vars[v];
                    owner = if var.std {
                        Some(Owner::Std)
                    } else {
                        var.ty_name.clone().map(Owner::Named)
                    };
                }
            }
        }
        owner
    }

    /// Unknown receivers move; a named type uses its own implementation,
    /// with only implicit clone borrowing when no implementation is declared.
    fn consumes(&self, recv: &SyntaxNode, m: &str) -> bool {
        if matches!(m, "isSome" | "isNone")
            && self
                .place(recv)
                .is_some_and(|(v, path)| path.is_empty() && self.reference_option_holder(v))
        {
            return false;
        }
        let std_m = STD_BORROWING.contains(&m) || borrows::STD_MUTATING.contains(&m);
        if self.std_collection(recv) {
            return std_consuming(m) || !(std_m || STD_COLLECTION_READING.contains(&m));
        }
        match self.recv_owner(recv) {
            Some(Owner::Std | Owner::StdIter) => !std_m,
            Some(Owner::Cap) => false,
            Some(Owner::Named(t)) => match self.typed_methods.get(&(t, m.to_string())) {
                Some(&by_value) => by_value,
                None => m != "clone",
            },
            None => true,
        }
    }

    /// Whether `recv` is known to be a std collection or string (not an
    /// `Option` or iterator), whose methods read it unless they consume.
    fn std_collection(&self, recv: &SyntaxNode) -> bool {
        if let Some((t, p)) = self.written_ty(recv) {
            return std_collection_type(&t, self.shadow(p.as_deref()));
        }
        // The type checker gives `Std` only for strings, lists and maps.
        matches!(self.facts.expr_owner.get(&span(recv)), Some(Owner::Std))
    }

    /// The std names shadowed in the module with resolved-name prefix `p`.
    fn shadow(&self, p: Option<&str>) -> &HashSet<String> {
        static EMPTY: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
        self.shadowed
            .get(&p.map(str::to_string))
            .unwrap_or_else(|| EMPTY.get_or_init(HashSet::new))
    }

    /// A lambda body is its own function. `nonescaping`: passed straight to
    /// a non-escaping function parameter, so it borrows its captures;
    /// otherwise non-copy captures move in at the lambda (§7.6).
    fn lambda(
        &mut self,
        e: &SyntaxNode,
        nonescaping: bool,
        map_input: Option<(Storage, Vec<borrows::Src>, bool)>,
        track_storage_writes: bool,
        view_items: Option<&[borrows::Src]>,
    ) -> (Option<CallbackResult>, Vec<StorageWrite>) {
        let first_access = self.bw.accesses.len();
        let outer = std::mem::take(&mut self.state);
        self.state.borrow_values = outer.borrow_values.clone();
        self.state.storage = outer.storage.clone();
        let cx = std::mem::take(&mut self.cx);
        let strict = self.bw.escaping_lambdas.contains(&span(e));
        self.lambdas.push(LambdaCtx {
            var_base: self.vars.len(),
            escaping: !nonescaping,
            strict,
            outer: outer.clone(),
            captures: Vec::new(),
            shared_return: false,
            map_result: (map_input.is_some() || view_items.is_some()).then(|| CallbackResult {
                escaping: strict,
                ..CallbackResult::default()
            }),
            storage_exits: track_storage_writes.then(Vec::new),
        });
        self.scopes.push(Vec::new());
        let params = child(e, K::PARAM_LIST).map_or_else(
            || e.children().collect::<Vec<_>>(),
            |l| l.children().collect(),
        );
        for p in params.iter().filter(|c| c.kind() == K::LAMBDA_PARAM) {
            let t = self.expanded(param_type(p));
            let first = self.vars.len();
            self.declare_pattern_vars(p, t.as_ref());
            let storage = map_input
                .as_ref()
                .map_or(&Storage::Unknown, |(storage, _, _)| storage);
            let Some(pat) = self.check_parameter_pattern(p, storage) else {
                continue;
            };
            if let Some(sources) = view_items.filter(|sources| !sources.is_empty()) {
                for id in first..self.vars.len() {
                    self.hold(id, sources, self.vars[id].decl.clone(), true);
                }
            }
            let Some((storage, sources, _)) = &map_input else {
                continue;
            };
            let mut slots = HashMap::new();
            storage.project(&pat, &mut slots);
            for id in first..self.vars.len() {
                let at = self.vars[id].decl.clone();
                let slot = slots.remove(&at).unwrap_or_default();
                if t.is_none()
                    && !self.facts.lambda_bindings.contains_key(&at)
                    && !self.facts.borrowed_pattern_slots.contains_key(&at)
                {
                    if slot.is_reference() {
                        self.vars[id].copy = Some(!matches!(
                            slot,
                            Storage::IteratorReference(BorrowAccess::Exclusive)
                                | Storage::CheckedIteratorReference(BorrowAccess::Exclusive)
                        ));
                    }
                    self.set_storage(id, slot);
                }
                let storage = &self.vars[id].storage;
                if !self.owned_pattern_slot(&at, storage) {
                    self.hold(id, sources, at, true);
                }
            }
        }
        let mut result = None;
        let mut tail = None;
        for b in exprs(e) {
            self.expr(&b, Mode::Move);
            result = self.borrow_value(&b);
            tail = Some(b);
        }
        let tail_result = tail
            .filter(|_| (map_input.is_some() || view_items.is_some()) && !self.state.dead)
            .map(|tail| (self.expression_storage(&tail), self.srcs(&tail)));
        let mut l = self.lambdas.pop().expect("lambda context");
        if let Some(result) = &mut l.map_result {
            if let Some((storage, sources)) = tail_result {
                result.add(storage, sources);
            }
            for var in &mut self.vars[l.var_base..] {
                var.scope_end.get_or_insert(span(e).end);
            }
        }
        self.scopes.pop();
        let shared = l.shared_return
            || (!self.state.dead
                && result.is_some_and(|value| value.access == Some(BorrowAccess::Shared)));
        self.branch_values.insert(
            span(e),
            shared.then_some(BorrowValue {
                access: Some(BorrowAccess::Shared),
                ..BorrowValue::default()
            }),
        );
        let storage_writes = l.storage_exits.take().map_or_else(Vec::new, |mut exits| {
            exits.push(std::mem::take(&mut self.state));
            let state = exits.into_iter().reduce(join).unwrap_or_default();
            state
                .storage_writes
                .iter()
                .filter(|&&id| id < l.var_base)
                .filter_map(|&binding| {
                    Some(StorageWrite {
                        binding,
                        string_reference: state
                            .borrow_values
                            .get(&binding)
                            .is_some_and(|v| v.string_reference),
                        opaque_string_reference: state
                            .borrow_values
                            .get(&binding)
                            .is_some_and(|v| v.opaque_string_reference),
                        storage: state.storage.get(&binding)?.clone(),
                        loans: state.holds.get(&binding).cloned().unwrap_or_default(),
                        replaces: state.storage_replacements.contains(&binding),
                    })
                })
                .collect()
        });
        self.cx = cx;
        self.state = outer;
        // Conservatively associate accesses in the lambda with its creation path.
        if !self.state.dead && self.cx.loops.iter().any(|l| l.tracks_condition) {
            self.state
                .condition_accesses
                .extend(first_access..self.bw.accesses.len());
        }
        for (v, mut mv) in l.captures {
            mv.at = span(e);
            if self.captured(v) {
                // Captured from an enclosing lambda's scope.
                continue;
            }
            self.state.slots.insert(v, Slot::Moved(mv));
        }
        (l.map_result, storage_writes)
    }

    fn if_expr(&mut self, e: &SyntaxNode, mode: Mode) {
        let mut success_binding = None;
        let mut branches = Vec::new();
        let mut sources = Vec::new();
        let mut storage = Vec::new();
        for c in e.children() {
            match c.kind() {
                K::LET_COND => {
                    if let Some(pat) = c
                        .children()
                        .find(|x| !is_expr(x.kind()) && !x.kind().is_type())
                    {
                        let scrutinee = exprs(&c).next();
                        let (srcs, live_holder) =
                            self.pattern_sources(scrutinee.as_ref(), std::slice::from_ref(&pat));
                        success_binding = Some((pat, scrutinee, srcs, live_holder));
                    } else if let Some(scrutinee) = exprs(&c).next() {
                        self.scrutinee(&scrutinee, &[], None);
                    }
                }
                K::BLOCK => {
                    let before = self.state.clone();
                    if let Some((pat, scrutinee, srcs, live_holder)) = success_binding.take() {
                        let first_payload = self.vars.len();
                        self.scopes.push(Vec::new());
                        self.declare_option_binders(&pat, scrutinee.as_ref(), &srcs, live_holder);
                        let payloads = first_payload..self.vars.len();
                        self.block_with_tail_mode(&c, mode);
                        let end = span(&c).end;
                        for id in payloads.clone() {
                            self.vars[id].scope_end = Some(end);
                        }
                        self.scopes.pop();
                        let is_payload = |id| payloads.contains(&id);
                        self.state.end_local_scope(is_payload, end, &self.bw.loans);
                    } else {
                        self.block_with_tail_mode(&c, mode);
                    }
                    if !self.state.dead {
                        sources.extend(self.srcs(&c));
                        storage.push(self.expression_storage(&c));
                    }
                    branches.push((
                        before,
                        std::mem::take(&mut self.state),
                        self.branch_values.get(&span(&c)).copied().flatten(),
                    ));
                    // The else branch starts from the condition's state.
                    self.state = branches.last().map(|b| b.0.clone()).unwrap_or_default();
                }
                K::IF_EXPR => {
                    // `else if`
                    let before = self.state.clone();
                    self.if_expr(&c, mode);
                    if !self.state.dead {
                        sources.extend(self.srcs(&c));
                        storage.push(self.expression_storage(&c));
                    }
                    branches.push((
                        before,
                        std::mem::take(&mut self.state),
                        self.branch_values.get(&span(&c)).copied().flatten(),
                    ));
                }
                k if is_expr(k) => self.expr(&c, Mode::Move),
                _ => {}
            }
        }
        let has_else = first_token(e, K::ELSE_KW).is_some();
        let mut out: Option<State> = None;
        let mut start = None;
        let mut yielded = Vec::new();
        for (before, after, value) in branches {
            if !after.dead {
                yielded.push(value);
            }
            start.get_or_insert(before);
            out = Some(match out {
                None => after,
                Some(o) => join(o, after),
            });
        }
        let mut out = out.unwrap_or_else(|| self.state.clone());
        if !has_else {
            storage.push(Storage::Unknown);
            if let Some(s) = start {
                if !s.dead {
                    yielded.push(None);
                }
                out = join(out, s);
            }
        }
        self.branch_values.insert(
            span(e),
            yielded.into_iter().reduce(BorrowValue::join).flatten(),
        );
        self.branch_sources.insert(span(e), sources);
        self.branch_storage.insert(
            span(e),
            storage
                .into_iter()
                .reduce(|a, b| a.common(&b))
                .unwrap_or_default(),
        );
        self.state = out;
    }

    fn check_borrowed_struct_patterns(&mut self, p: &SyntaxNode) {
        for sub in p.descendants().filter(|sub| sub.kind() == K::STRUCT_PAT) {
            if let Some(storage) = self.facts.borrowed_pattern_slots.get(&span(&sub)).cloned() {
                self.check_reference_destructure(&sub, &storage, false);
            }
        }
    }

    /// Declare a pattern's bindings; they hold what the matched value
    /// borrows (a temporary lives through the whole `if`, `match` or `for`).
    fn declare_binders(&mut self, p: &SyntaxNode, srcs: &[borrows::Src], storage: Storage) {
        self.check_borrowed_struct_patterns(p);
        let mut bindings = HashMap::new();
        storage.project(p, &mut bindings);
        for t in self.pattern_binders(p) {
            let c = self.binder_copy(&t);
            let id = self.declare(t.text(), false, c, None);
            let at = tspan(&t);
            let storage = self
                .facts
                .borrowed_pattern_slots
                .get(&at)
                .cloned()
                .or_else(|| bindings.remove(&at))
                .unwrap_or_default();
            let owned = self.owned_pattern_slot(&at, &storage);
            self.set_storage(id, storage);
            self.establish_iterator_item_access(id);
            self.vars[id].decl = at.clone();
            if !owned {
                self.hold(id, srcs, at, false);
            }
        }
    }

    fn owned_pattern_slot(&self, at: &Span, storage: &Storage) -> bool {
        // The inferred element type can be a scalar even when the slot is
        // a reference to that scalar or its storage is unknown.
        *storage == Storage::OwnedCopy
            || (*storage == Storage::Owned && self.facts.owned_pattern_bindings.contains(at))
    }

    fn pattern_binders(&self, p: &SyntaxNode) -> Vec<SyntaxToken> {
        let mut tokens = binders(p);
        tokens.retain(|t| !self.facts.option_case_patterns.contains(&tspan(t)));
        tokens
    }

    fn scrutinee(
        &mut self,
        s: &SyntaxNode,
        pats: &[SyntaxNode],
        live_sources: Option<&[borrows::Src]>,
    ) {
        let storage = self.expression_storage(s);
        let checked_tuple = pats
            .iter()
            .any(|pat| self.facts.borrowed_match_tuples.contains_key(&span(pat)));
        if checked_tuple || matches!(storage, Storage::IteratorView(_)) {
            self.expr(s, Mode::Read);
            for pat in pats.iter().filter(|pat| pat.kind() == K::STRUCT_PAT) {
                self.check_reference_destructure(pat, &storage, false);
            }
            return;
        }
        // A reference alone does not establish tuple slot storage. Use the
        // ordinary pattern path so unknown slots keep their possible loans.
        let mut moves = false;
        let mut unsure = false;
        for p in pats {
            for t in self.pattern_binders(p) {
                let payload_copy = live_sources.and_then(|sources| {
                    let binding = self.facts.borrowed_option_bindings.get(&tspan(&t))?;
                    let exclusive = binding.access == BorrowAccess::Exclusive;
                    (binding.source.is_value_payload()
                        && self.proves_value_option_source(s, binding, sources))
                    .then_some(!exclusive)
                });
                match payload_copy.or_else(|| self.binder_copy(&t)) {
                    Some(true) => {}
                    Some(false) => moves = true,
                    None => {
                        moves = true;
                        unsure = true;
                    }
                }
            }
        }
        match self.place(s) {
            Some((v, f)) if moves => {
                if self.captured(v) {
                    self.note_capture(s, v);
                }
                self.check_use(v, &f, s);
                if self.captured(v) {
                    self.move_capture_in_body(v, &f, s);
                } else {
                    let copy = self.place_copy(s, v, &f);
                    if copy != Some(true) {
                        self.move_place(v, f, s, unsure || copy.is_none(), span(s));
                    }
                }
            }
            Some(_) => self.expr(s, Mode::Read),
            None => self.expr(s, Mode::Move),
        }
    }

    fn match_expr(&mut self, e: &SyntaxNode, mode: Mode) {
        let arms: Vec<_> = e.children().filter(|c| c.kind() == K::MATCH_ARM).collect();
        let pats: Vec<_> = arms
            .iter()
            .filter_map(|a| {
                a.children()
                    .find(|c| !is_expr(c.kind()) && c.kind() != K::MATCH_GUARD)
            })
            .collect();
        let scrutinee = exprs(e).next();
        let (srcs, live_holder) = self.pattern_sources(scrutinee.as_ref(), &pats);
        let start = self.state.clone();
        let mut out: Option<State> = None;
        let mut yielded = Vec::new();
        let mut sources = Vec::new();
        let mut storage = Vec::new();
        for arm in &arms {
            self.state = start.clone();
            self.scopes.push(Vec::new());
            let first_binding = self.vars.len();
            let mut checked_pattern = false;
            let mut tail = None;
            for c in arm.children() {
                if c.kind() == K::MATCH_GUARD {
                    for x in exprs(&c) {
                        self.expr(&x, Mode::Read);
                    }
                } else if is_expr(c.kind()) {
                    self.expr(&c, mode);
                    tail = Some(c);
                } else {
                    checked_pattern |=
                        self.declare_option_binders(&c, scrutinee.as_ref(), &srcs, live_holder);
                }
            }
            if !self.state.dead {
                if let Some(tail) = tail.filter(|t| !self.facts.never_exprs.contains(&span(t))) {
                    // Resolve the arm value while its pattern bindings still exist.
                    yielded.push(self.borrow_value(&tail));
                    sources.extend(self.srcs(&tail));
                    storage.push(self.expression_storage(&tail));
                }
            }
            let bindings = first_binding..self.vars.len();
            if let Some(scope) = self.scopes.pop() {
                for (_, id) in scope {
                    self.vars[id].scope_end = Some(span(arm).end);
                }
            }
            if checked_pattern {
                let end = span(arm).end;
                let is_local = |id| bindings.contains(&id);
                self.state.end_local_scope(is_local, end, &self.bw.loans);
            }
            let after = std::mem::take(&mut self.state);
            out = Some(match out {
                None => after,
                Some(o) => join(o, after),
            });
        }
        self.branch_values.insert(
            span(e),
            yielded.into_iter().reduce(BorrowValue::join).flatten(),
        );
        self.branch_sources.insert(span(e), sources);
        self.branch_storage.insert(
            span(e),
            storage
                .into_iter()
                .reduce(|a, b| a.common(&b))
                .unwrap_or_default(),
        );
        self.state = out.unwrap_or(start);
    }

    pub(super) fn reference_option_holder(&self, v: usize) -> bool {
        self.facts
            .reference_option_holders
            .contains(&self.vars[v].decl)
    }

    fn pattern_sources(
        &mut self,
        scrutinee: Option<&SyntaxNode>,
        pats: &[SyntaxNode],
    ) -> (Vec<borrows::Src>, bool) {
        let Some(s) = scrutinee else {
            return (Vec::new(), false);
        };
        let place = self.place(s);
        let live_holder = place.as_ref().is_some_and(|(v, path)| {
            path.is_empty() && !self.captured(*v) && !self.state.slots.contains_key(v)
        });
        // A borrowed Option is read through its holder. An Option that
        // contains a reference still moves as an enum.
        let reborrows = || {
            pats.iter()
                .flat_map(|p| self.pattern_binders(p))
                .filter_map(|t| self.facts.borrowed_option_bindings.get(&tspan(&t)))
        };
        let borrowed = place.is_some()
            && reborrows().any(|b| {
                matches!(
                    b.source,
                    OptionBindingSource::Reborrow | OptionBindingSource::ParameterReborrow
                )
            });
        if borrowed {
            if reborrows().any(|b| {
                b.source == OptionBindingSource::ParameterReborrow
                    && b.access == BorrowAccess::Exclusive
            }) {
                self.bw.next_acc = Some(Acc::Mut);
            }
            self.expr(s, Mode::Read);
            self.bw.next_acc = None;
        } else {
            let live_sources = live_holder.then(|| self.srcs(s));
            self.scrutinee(s, pats, live_sources.as_deref());
        }
        let mut sources = self.srcs(s);
        if sources.is_empty() {
            if let Some(access) = pats
                .iter()
                .find_map(|pat| self.facts.borrowed_match_tuples.get(&span(pat)))
            {
                sources = self.borrow_of(s, *access == BorrowAccess::Exclusive);
            }
        }
        (sources, live_holder)
    }

    fn proves_value_option_source(
        &self,
        scrutinee: &SyntaxNode,
        binding: &BorrowedOptionBinding,
        sources: &[borrows::Src],
    ) -> bool {
        if binding.source == OptionBindingSource::CallPayload {
            let mutable = binding.access == BorrowAccess::Exclusive;
            return (!mutable
                || self
                    .borrow_value(scrutinee)
                    .is_some_and(|value| value.access == Some(BorrowAccess::Exclusive)))
                && self.proves_option_call_sources(sources);
        }
        if binding.source == OptionBindingSource::ParameterPayload {
            return matches!(sources, [borrows::Src::Ext])
                && self
                    .place(scrutinee)
                    .is_some_and(|(v, path)| path.is_empty() && self.reference_option_holder(v));
        }
        self.proves_option_payload_source(sources, binding.access == BorrowAccess::Exclusive)
    }

    fn declare_option_binders(
        &mut self,
        pat: &SyntaxNode,
        scrutinee: Option<&SyntaxNode>,
        srcs: &[borrows::Src],
        live_holder: bool,
    ) -> bool {
        if let Some((token, binding, scrutinee)) =
            self.pattern_binders(pat).into_iter().find_map(|token| {
                let binding = self.facts.borrowed_option_bindings.get(&tspan(&token))?;
                Some((token, binding, scrutinee?))
            })
        {
            let mutable = binding.access == BorrowAccess::Exclusive;
            let external = binding.source == OptionBindingSource::ParameterReborrow;
            let is_reborrow = external || binding.source == OptionBindingSource::Reborrow;
            let reborrow;
            let sources = if is_reborrow && self.place(scrutinee).is_some() {
                reborrow = self.borrow_of(scrutinee, mutable);
                &reborrow
            } else {
                srcs
            };
            let proven = if binding.source.is_value_payload() {
                let direct_call = binding.source == OptionBindingSource::CallPayload
                    && self
                        .facts
                        .option_call_results
                        .contains_key(&span(&strip_parens(scrutinee)));
                (live_holder || direct_call)
                    && self.proves_value_option_source(scrutinee, binding, sources)
            } else {
                self.proves_option_match_source(sources, mutable, is_reborrow, external)
            };
            let at = tspan(&token);
            if !self.state.dead {
                self.checked_option_bindings
                    .entry(at.clone())
                    .and_modify(|checked| *checked &= proven)
                    .or_insert(proven);
            }
            if proven {
                let id = self.declare(token.text(), true, None, Some(binding.owner.clone()));
                self.vars[id].decl = at.clone();
                self.state.borrow_values.insert(
                    id,
                    BorrowValue {
                        access: Some(binding.access),
                        read_only: binding.access == BorrowAccess::Shared,
                        checked: true,
                        ..BorrowValue::default()
                    },
                );
                if binding.source == OptionBindingSource::ParameterPayload
                    || (binding.source == OptionBindingSource::CallPayload
                        && matches!(sources, [borrows::Src::Ext]))
                {
                    self.hold_external_reference(id, mutable, at);
                } else {
                    self.hold(id, sources, at, false);
                }
                return true;
            }
        }
        let storage = scrutinee.map_or(Storage::Unknown, |e| self.expression_storage(e));
        self.declare_binders(pat, srcs, storage);
        pat.descendants()
            .any(|p| self.facts.borrowed_match_tuples.contains_key(&span(&p)))
    }

    /// Revisit moves on the second iteration, and propagate iterator loans
    /// across further backedges when outer bindings acquire new sources.
    fn loop_expr(&mut self, e: &SyntaxNode) {
        if let Some(cond) = child(e, K::LET_COND) {
            if let Some(pattern) = cond
                .children()
                .find(|c| !is_expr(c.kind()) && !c.kind().is_type())
            {
                self.while_let(e, &cond, &pattern);
                return;
            }
        }
        let is_loop = e.kind() == K::LOOP_EXPR;
        let body = child(e, K::BLOCK);
        let head: Vec<_> = exprs(e).filter(|c| Some(c) != body.as_ref()).collect();
        let pat = if e.kind() == K::FOR_EXPR {
            e.children()
                .find(|c| !is_expr(c.kind()) && !c.kind().is_type())
        } else {
            None
        };
        // `for`: the iterable is evaluated once, by move. What it borrows
        // stays borrowed through the whole loop.
        let mut srcs = Vec::new();
        if e.kind() == K::FOR_EXPR {
            for h in &head {
                self.expr(h, Mode::Move);
                srcs.extend(self.srcs(h));
            }
        }
        let iterable_storage = head
            .first()
            .filter(|_| pat.is_some())
            .map_or(Storage::Unknown, |e| self.expression_storage(e));
        let item_srcs = match &iterable_storage {
            Storage::Iter(item) if item.owned_iterator_item() => Vec::new(),
            Storage::Iter(_) => self.iterator_item_srcs(&srcs),
            _ if head
                .first()
                .is_some_and(|h| self.facts.string_view_iterables.contains(&span(h))) =>
            {
                self.iterator_item_srcs(&srcs)
            }
            _ => srcs.clone(),
        };
        let item_storage = match iterable_storage {
            Storage::List(item) | Storage::Iter(item) => *item,
            _ => Storage::Unknown,
        };
        let entry = self.state.clone();
        self.cx.loops.push(LoopCtx {
            node: e.clone(),
            breaks: Vec::new(),
            conts: Vec::new(),
            frames: self.cx.frames.len(),
            first_local: self.vars.len(),
            tracks_condition: false,
        });
        let mut exit = if is_loop { None } else { Some(entry.clone()) };
        let outer_bindings = self.vars.len();
        let mut replay = false;
        let mut origins = LoopLoanOrigins::default();
        loop {
            if e.kind() == K::WHILE_EXPR {
                for h in &head {
                    self.expr(h, Mode::Move);
                }
                exit = Some(match exit {
                    None => self.state.clone(),
                    Some(x) => join(x, self.state.clone()),
                });
            }
            self.scopes.push(Vec::new());
            if !srcs.is_empty() {
                if let Some(b) = &body {
                    // The loop's iterator, used again at the end of the body.
                    let it = self.declare("<for>", false, None, None);
                    self.vars[it].decl = span(e).start..span(e).start;
                    self.hold(it, &srcs, span(e), false);
                    let end = span(b).end;
                    self.bw.uses.push((
                        it,
                        end.saturating_sub(1)..end,
                        b.clone(),
                        self.holds_of(it),
                    ));
                }
            }
            if let Some(p) = &pat {
                self.declare_binders(p, &item_srcs, item_storage.clone());
            }
            if let Some(b) = &body {
                self.block(b);
            }
            self.scopes.pop();
            let conts = std::mem::take(&mut self.cx.loops.last_mut().expect("loop").conts);
            let mut end = std::mem::take(&mut self.state);
            for c in conts {
                end = join(end, c);
            }
            if e.kind() == K::FOR_EXPR {
                exit = Some(match exit {
                    None => end.clone(),
                    Some(x) => join(x, end.clone()),
                });
            }
            self.state = join(entry.clone(), end);
            let grew = self.loop_loans_grew(&mut origins, outer_bindings);
            if replay && !grew {
                break;
            }
            replay = true;
        }
        let l = self.cx.loops.pop().expect("loop");
        let mut out = exit;
        for b in l.breaks {
            out = Some(match out {
                None => b,
                Some(x) => join(x, b),
            });
        }
        self.state = out.unwrap_or(State {
            dead: true,
            ..State::default()
        });
    }

    fn while_let(&mut self, e: &SyntaxNode, cond: &SyntaxNode, pattern: &SyntaxNode) {
        let Some(body) = child(e, K::BLOCK) else {
            return;
        };
        let Some(scrutinee) = exprs(cond).next() else {
            return;
        };
        let entry = self.state.clone();
        let owned = self.facts.owned_while_conditions.contains(&span(cond));
        let mut exit = State {
            dead: true,
            ..State::default()
        };
        self.cx.loops.push(LoopCtx {
            node: e.clone(),
            breaks: Vec::new(),
            conts: Vec::new(),
            frames: self.cx.frames.len(),
            first_local: self.vars.len(),
            tracks_condition: true,
        });
        let outer_bindings = self.vars.len();
        let mut replay = false;
        let mut final_condition = false;
        let mut origins = LoopLoanOrigins::default();
        loop {
            let first_local = self.vars.len();
            let patterns = std::slice::from_ref(pattern);
            let (sources, live_holder) = if owned {
                self.scrutinee(&scrutinee, patterns, None);
                (Vec::new(), false)
            } else {
                self.pattern_sources(Some(&scrutinee), patterns)
            };
            let end = span(&body).end;
            let mut failed = self.state.clone();
            failed.end_iteration(first_local, end, &self.bw.loans);
            exit = join(exit, failed);
            if final_condition {
                break;
            }

            let first_payload = self.vars.len();
            self.scopes.push(Vec::new());
            self.declare_option_binders(pattern, Some(&scrutinee), &sources, live_holder);
            let payloads = first_payload..self.vars.len();
            let first_access = self.bw.accesses.len();
            self.block(&body);
            self.scopes.pop();
            for id in payloads {
                self.vars[id].scope_end = Some(end);
            }

            let mut back = std::mem::take(&mut self.state);
            back.end_iteration(first_local, end, &self.bw.loans);
            let loop_ctx = self.cx.loops.last_mut().expect("while let loop");
            for state in loop_ctx.conts.drain(..) {
                back = join(back, state);
            }
            for state in loop_ctx.breaks.drain(..) {
                exit = join(exit, state);
            }
            if back.dead {
                break;
            }
            // Only accesses carried by fallthrough and continue paths can
            // make an earlier condition use live here.
            self.bw
                .record_condition_backedge(&back.condition_accesses, first_access, cond);
            self.state = join(entry.clone(), back);
            // Run the usual second body for moves. Replay new loans that
            // can reach a later condition or an exit through an outer binding.
            let grew = self.loop_loans_grew(&mut origins, outer_bindings);
            final_condition = replay && !grew;
            replay = true;
        }
        self.cx.loops.pop();
        if !self.cx.loops.iter().any(|l| l.tracks_condition) {
            exit.condition_accesses.clear();
        }
        self.state = exit;
    }
}

/// The last identifier of a node (a method name in `x.m`).
fn last_ident(n: &SyntaxNode) -> Option<String> {
    n.children_with_tokens()
        .filter_map(|x| x.into_token())
        .filter(|t| t.kind() == K::IDENT)
        .last()
        .map(|t| t.text().to_string())
}

pub(crate) fn strip_parens(e: &SyntaxNode) -> SyntaxNode {
    let mut e = e.clone();
    while e.kind() == K::PAREN_EXPR {
        match exprs(&e).next() {
            Some(i) => e = i,
            None => break,
        }
    }
    e
}

/// Every name a pattern binds: `x`, and shorthand fields `{ name }`.
pub(super) fn binders(p: &SyntaxNode) -> Vec<SyntaxToken> {
    let mut out = Vec::new();
    for d in std::iter::once(p.clone()).chain(p.descendants().skip(1)) {
        match d.kind() {
            K::IDENT_PAT => {
                if let Some(t) = first_token(&d, K::IDENT) {
                    out.push(t);
                }
            }
            K::FIELD_PAT if d.children().next().is_none() => {
                if let Some(t) = first_token(&d, K::IDENT) {
                    out.push(t);
                }
            }
            K::ERROR_BIND_PAT => {
                if let Some(t) = first_token(&d, K::IDENT) {
                    out.push(t);
                }
            }
            _ => {}
        }
    }
    out
}

fn generic_args(t: &SyntaxNode) -> Vec<SyntaxNode> {
    child(t, K::GENERIC_ARGS)
        .map(|g| g.children().filter(|c| c.kind().is_type()).collect())
        .unwrap_or_default()
}

/// The std name (one of `names`) a written path type refers to: not when
/// the module it is written in declares an item of that name (`shadowed`)
/// or a generic parameter of that name is in scope.
fn std_named(
    t: &SyntaxNode,
    names: &[&'static str],
    shadowed: &HashSet<String>,
) -> Option<&'static str> {
    let head = path_head(t);
    let name = names.iter().copied().find(|&n| n == head)?;
    (!shadowed.contains(name) && !generic_in_scope(t, name)).then_some(name)
}

fn generic_in_scope(t: &SyntaxNode, name: &str) -> bool {
    t.ancestors().any(|a| {
        generic_params(&a).is_some_and(|g| {
            g.children()
                .filter(|c| c.kind() == K::GENERIC_PARAM)
                .any(|c| first_token(&c, K::IDENT).is_some_and(|x| x.text() == name))
        })
    })
}

fn path_head(t: &SyntaxNode) -> String {
    child(t, K::PATH).map_or_else(String::new, |p| p.text().to_string().trim().to_string())
}

/// A written std type (through a borrow): slices, arrays and the std
/// collections and strings.
fn std_type(t: &SyntaxNode, shadowed: &HashSet<String>) -> bool {
    match t.kind() {
        K::SLICE_TYPE | K::ARRAY_TYPE => true,
        K::REF_TYPE => t
            .children()
            .find(|c| c.kind().is_type())
            .is_some_and(|i| std_type(&i, shadowed)),
        K::PATH_TYPE => std_named(t, STD_TYPES, shadowed).is_some(),
        _ => false,
    }
}

/// A written std collection or string type, through a borrow.
fn std_collection_type(t: &SyntaxNode, shadowed: &HashSet<String>) -> bool {
    match t.kind() {
        K::SLICE_TYPE | K::ARRAY_TYPE => true,
        K::REF_TYPE => t
            .children()
            .find(|c| c.kind().is_type())
            .is_some_and(|i| std_collection_type(&i, shadowed)),
        K::PATH_TYPE => std_named(t, STD_COLLECTIONS, shadowed).is_some(),
        _ => false,
    }
}

/// A std collection or string method that consumes its receiver: the
/// `into*` conversions (`intoIter`) and `drain`.
fn std_consuming(m: &str) -> bool {
    m.strip_prefix("into")
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_uppercase()))
        || m == "drain"
}

/// The element type of a written `[]T`, `[N]T`, `List<T>` or `Set<T>`, or
/// the value type of `Map<K, V>`, through a borrow.
fn elem_type(t: &SyntaxNode, shadowed: &HashSet<String>) -> Option<SyntaxNode> {
    match t.kind() {
        K::SLICE_TYPE | K::ARRAY_TYPE => t.children().find(|c| c.kind().is_type()),
        K::REF_TYPE => elem_type(&t.children().find(|c| c.kind().is_type())?, shadowed),
        K::PATH_TYPE => {
            let args = generic_args(t);
            match (std_named(t, STD_COLLECTIONS, shadowed)?, args.as_slice()) {
                ("List" | "Set", [e]) | ("Map", [_, e]) => Some(e.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The values that a literal or `Some(x)` is made of.
fn parts(e: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    let within = child(e, K::ARG_LIST).unwrap_or_else(|| e.clone());
    within.children().filter_map(|c| match c.kind() {
        K::FIELD_INIT | K::ARG => exprs(&c).next(),
        kind => is_expr(kind).then_some(c),
    })
}

fn impl_target(item: &SyntaxNode) -> Option<String> {
    let t = item.children().find(|c| c.kind() == K::PATH_TYPE)?;
    Some(path_head(&t))
}
