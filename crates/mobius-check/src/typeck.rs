//! Name resolution and type checking for the M1 core: functions (with named
//! and default arguments), `let`/`var`, ints, bools and strings, and
//! non-generic structs (spec §3, §4.1–§4.5, §4.8), enums and generic enums
//! (§4.6, §5.2, §9), and error sets and error unions with `try`, `catch`
//! and `x!` (§8.1–§8.4), `defer`/`errdefer` (§8.5), and function types,
//! function values and lambdas (§3, §7.6; capture ownership is left to the
//! ownership slices).
//!
//! Only this subset is typed. Every other expression has the unknown type,
//! which unifies with anything, so constructs that later slices type (generic structs,
//! methods, std) never produce false errors
//! here. Names, though, are resolved everywhere.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use mobius_diagnostics::{Applicability, Diagnostic, Edit, Severity, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken, jump_target};
use rowan::NodeOrToken;

mod cover;
mod patterns;
pub(crate) mod places;
mod stdlib;
mod types;
mod values;

#[cfg(test)]
pub(crate) use stdlib::{declared_functions, matches_call, payload_is_whole, substitutes};

use cover::{Cover, Pat};
use types::{Generic, Over, Types, Whole};
#[cfg(test)]
pub(crate) use types::{STEPS, same_parameters};

use crate::aliases::{GenericDecl, builtin_from_alias, from_alias, generic_decl};
use crate::modules::{Pkg, Vis, vis_of};
use crate::moves::{
    SelfMode, Storage, binders, check_signature, receiver_type, ret_type, self_mode, tails,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Int {
    I8,
    I16,
    I32,
    I64,
    I128,
    Isize,
    U8,
    U16,
    U32,
    U64,
    U128,
    Usize,
}

impl Int {
    fn name(self) -> &'static str {
        use Int::*;
        match self {
            I8 => "i8",
            I16 => "i16",
            I32 => "i32",
            I64 => "i64",
            I128 => "i128",
            Isize => "isize",
            U8 => "u8",
            U16 => "u16",
            U32 => "u32",
            U64 => "u64",
            U128 => "u128",
            Usize => "usize",
        }
    }

    /// Largest value of the type (as u128) and whether it is signed.
    fn max(self) -> u128 {
        use Int::*;
        match self {
            I8 => i8::MAX as u128,
            I16 => i16::MAX as u128,
            I32 => i32::MAX as u128,
            I64 | Isize => i64::MAX as u128,
            I128 => i128::MAX as u128,
            U8 => u8::MAX as u128,
            U16 => u16::MAX as u128,
            U32 => u32::MAX as u128,
            U64 | Usize => u64::MAX as u128,
            U128 => u128::MAX,
        }
    }

    fn signed(self) -> bool {
        use Int::*;
        matches!(self, I8 | I16 | I32 | I64 | I128 | Isize)
    }

    fn holds_literal(self, negative: bool, value: u128) -> bool {
        if negative {
            self.signed() && value <= self.max() + 1 || value == 0
        } else {
            value <= self.max()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Int(Int),
    /// An integer literal whose type is not fixed yet (defaults to `int`).
    IntLit,
    F64,
    Bool,
    Char,
    /// `&str`
    Str,
    String,
    Void,
    Never,
    /// A function type `fn(A) R` by index into the checker's function
    /// type table: a named function used as a value, a lambda, or a
    /// parameter of function type (§3, §7.6).
    Func(u32),
    /// A non-generic struct declared in this file, by index into the
    /// checker's struct table.
    Struct(u32),
    Distinct(u32, Int),
    /// An enum by index into the checker's enum table: a non-generic enum
    /// of this file, or one instance of a generic enum (`Option<i64>`).
    Enum(u32),
    /// An error union `E!T` by index into the checker's union table.
    Union(u32),
    /// A list by index into the element table of `Types`. Values are also
    /// compared as lists where a slice or an array is written.
    List(u32),
    /// `[]T`, `Iter<T>` and `Set<T>` use the same element table.
    Slice(u32),
    Iter(u32),
    Set(u32),
    /// `[N]T` by index into the array table of `Types`.
    Array(u32),
    /// `(A, B)` by index into the tuple table of `Types`.
    Tuple(u32),
    /// A std capability (§10). It fits only the same capability.
    Cap(Cap),
    /// The std `Caps` struct `main` and tests receive (§10, §17).
    Caps,
    /// The std `Map<K, V>` by index into the map table of `Types`.
    Map(u32),
    /// A type parameter of a generic function, by index into the
    /// checker's table of (declaring function, name) (§13). It fits only
    /// itself; a call site substitutes it from the argument types.
    Param(u32),
    /// `&T` or `&mut T`, by index into the reference table of `Types`: in a
    /// whole type, or as the type of a parameter, a binding, a result or
    /// `&x`. `fits` compares it with its pointee; other guards treat it as
    /// `Unknown`.
    Ref(u32),
    /// Outside the typed subset; compatible with everything. It may be a part
    /// of another type, as in `(i64, _)`: two equal types with such a part are
    /// not known to be the same type.
    Unknown,
    /// A generic struct or enum with its type arguments, in a whole type only:
    /// `compared` gives the instance, `Struct` or `Enum`.
    Generic(u32),
}

/// The std capability types (§10). Only the runtime creates them (E1001).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cap {
    Fs,
    Env,
    Clock,
    Stdio,
    Spawn,
    Exec,
    Random,
    Net,
    /// Handles a capability hands out (§18): not capabilities themselves
    /// (no `Caps` field), but unforgeable the same way.
    File,
    Reader,
    Writer,
}

impl Cap {
    const ALL: [Cap; 8] = [
        Cap::Fs,
        Cap::Env,
        Cap::Clock,
        Cap::Stdio,
        Cap::Spawn,
        Cap::Exec,
        Cap::Random,
        Cap::Net,
    ];

    fn name(self) -> &'static str {
        match self {
            Cap::Fs => "Fs",
            Cap::Env => "Env",
            Cap::Clock => "Clock",
            Cap::Stdio => "Stdio",
            Cap::Spawn => "Spawn",
            Cap::Exec => "Exec",
            Cap::Random => "Random",
            Cap::Net => "Net",
            Cap::File => "File",
            Cap::Reader => "Reader",
            Cap::Writer => "Writer",
        }
    }

    fn from_name(name: &str) -> Option<Cap> {
        Cap::ALL
            .into_iter()
            .chain([Cap::File, Cap::Reader, Cap::Writer])
            .find(|c| c.name() == name)
    }

    /// The field of `Caps` that holds it.
    fn field(self) -> &'static str {
        match self {
            Cap::Fs => "fs",
            Cap::Env => "env",
            Cap::Clock => "clock",
            Cap::Stdio => "stdio",
            Cap::Spawn => "spawn",
            Cap::Exec => "exec",
            Cap::Random => "random",
            Cap::Net => "net",
            Cap::File | Cap::Reader | Cap::Writer => "",
        }
    }

    /// The std module that declares it (§18); `Caps` is in the prelude.
    fn module(self) -> &'static str {
        match self {
            Cap::Fs => "fs",
            Cap::Env => "env",
            Cap::Clock => "time",
            Cap::Stdio => "io",
            Cap::Spawn => "process",
            Cap::Exec => "os",
            Cap::Random => "random",
            Cap::Net => "net",
            Cap::File => "fs",
            Cap::Reader | Cap::Writer => "io",
        }
    }
}

/// Std types that carry authority: the capabilities, `Caps`, and the
/// handles only a capability hands out (`File` from `Fs.open`, `Reader`
/// and `Writer` from `Stdio`). User code cannot build any of them (E1001).
const AUTHORITY_TYPES: &[&str] = &[
    "Fs", "Env", "Clock", "Stdio", "Spawn", "Exec", "Random", "Net", "Caps", "File", "Reader",
    "Writer",
];

/// Members of the std I/O modules (§18): their types only. Std I/O has no
/// free functions; it is reached through a capability value.
fn std_io_members(module: &str) -> Option<&'static [&'static str]> {
    Some(match module {
        "fs" => &["Fs", "File", "FsError"],
        "io" => &["Reader", "Writer", "Stdio"],
        "env" => &["Env"],
        "time" => &["Clock", "Instant", "Duration"],
        _ => return None,
    })
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::Int(i) => i.name(),
            Ty::IntLit => "integer",
            Ty::F64 => "f64",
            Ty::Bool => "bool",
            Ty::Char => "char",
            Ty::Str => "&str",
            Ty::String => "String",
            Ty::Void => "void",
            Ty::Never => "never",
            Ty::Func(_) => "a function",
            Ty::Struct(_) => "a struct",
            Ty::Distinct(..) => "a distinct type",
            Ty::Enum(_) => "an enum",
            Ty::Union(_) => "an error union",
            Ty::List(_) => "a list",
            Ty::Slice(_) => "a slice",
            Ty::Iter(_) => "an iterator",
            Ty::Set(_) => "a set",
            Ty::Array(_) => "an array",
            Ty::Tuple(_) => "a tuple",
            Ty::Cap(c) => c.name(),
            Ty::Caps => "Caps",
            Ty::Param(_) => "a type parameter",
            Ty::Map(_) => "a map",
            Ty::Generic(_) => "a generic type",
            Ty::Ref(_) => "_",
            Ty::Unknown => "_",
        }
    }

    fn is_int(self) -> bool {
        matches!(self, Ty::Int(_) | Ty::IntLit)
    }

    /// Unknown, or a reference, which only `fits` reads any further yet.
    fn is_opaque(self) -> bool {
        matches!(self, Ty::Unknown | Ty::Ref(_))
    }

    /// A type stored inside another type, as far as values are compared with
    /// it: references and tuples in a composite are not.
    fn erased(self) -> Ty {
        match self {
            Ty::Ref(_) | Ty::Tuple(_) => Ty::Unknown,
            t => t,
        }
    }

    /// A binding's type: an unfixed literal defaults to `int` (§1.5).
    fn defaulted(self) -> Ty {
        if self == Ty::IntLit {
            Ty::Int(Int::I64)
        } else {
            self
        }
    }
}

/// Whether a value of type `found` may be used where `expected` is required.
fn fits(expected: Ty, found: Ty) -> bool {
    match (expected, found) {
        // A type parameter fits only itself (unknown values are checked by
        // `expect`), and only an unknown expectation takes one.
        (Ty::Param(a), f) => f == Ty::Param(a) || f == Ty::Never,
        (e, Ty::Param(_)) => e.is_opaque(),
        // `Checker::fits` compares a reference with its pointee first.
        (Ty::Unknown | Ty::Ref(_), _) | (_, Ty::Unknown | Ty::Ref(_) | Ty::Never) => true,
        (Ty::Int(_), Ty::IntLit) | (Ty::IntLit, Ty::Int(_)) => true,
        (a, b) => a == b,
    }
}

/// The common type of two operands that must be identical (§4.2).
fn join(a: Ty, b: Ty) -> Option<Ty> {
    match (a, b) {
        (Ty::Param(x), Ty::Param(y)) => (x == y).then_some(a),
        (Ty::Param(_), Ty::Never) | (Ty::Never, Ty::Param(_)) => {
            Some(if a == Ty::Never { b } else { a })
        }
        (Ty::Param(_), _) | (_, Ty::Param(_)) => None,
        (Ty::Unknown | Ty::Ref(_) | Ty::List(_), _)
        | (_, Ty::Unknown | Ty::Ref(_) | Ty::List(_)) => Some(Ty::Unknown),
        (Ty::Never, t) | (t, Ty::Never) => Some(t),
        (Ty::IntLit, t) | (t, Ty::IntLit) if t.is_int() => Some(t),
        (a, b) if a == b => Some(a),
        _ => None,
    }
}

fn prim(name: &str) -> Option<Ty> {
    use Int::*;
    Some(match name {
        "i8" => Ty::Int(I8),
        "i16" => Ty::Int(I16),
        "i32" => Ty::Int(I32),
        "i64" | "int" => Ty::Int(I64),
        "i128" => Ty::Int(I128),
        "isize" => Ty::Int(Isize),
        "u8" => Ty::Int(U8),
        "u16" => Ty::Int(U16),
        "u32" => Ty::Int(U32),
        "u64" => Ty::Int(U64),
        "u128" => Ty::Int(U128),
        "usize" => Ty::Int(Usize),
        "f64" => Ty::F64,
        "bool" => Ty::Bool,
        "char" => Ty::Char,
        "String" => Ty::String,
        "str" => Ty::Str,
        "void" => Ty::Void,
        "never" => Ty::Never,
        _ => return None,
    })
}

const NO_NULL: &str = "Mobius has no null; a value that may be missing is an `Option<T>` \
(`Some(value)` or `None`), handled with `match` (spec §9)";

const PRIM_NAMES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "int", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
    "f32", "f64", "bool", "char", "void", "never", "String", "str",
];

/// Std types usable without an import (spec §4.9, §10, §18). Typed by later
/// slices; until then they are opaque.
const STD_TYPES: &[&str] = &[
    "f32", "f64", "char", "Fs", "Env", "Clock", "Stdio", "Spawn", "Exec", "Random", "Net", "Caps",
    "Duration", "Instant", "Pid", "Inbox", "Id", "Arena", "Secret", "List", "Map", "Set", "Iter",
];

/// The methods that std does not declare for an iterator and that the
/// checker types on one it takes for a list, such as `xs.iter()`.
const LIST_METHODS_ON_ITERATORS: &[&str] = &[
    "len", "isEmpty", "first", "get", "getMut", "indexOf", "contains", "iter", "iterMut",
    "intoIter", "dedup", "reversed", "sorted", "sortedBy", "push", "insert",
];

/// The built-in traits (spec §6.3 to §6.5): known where a trait is named.
const BUILTIN_TRAITS: &[&str] = &[
    "Clone", "Eq", "Ord", "Hash", "Debug", "Display", "Drop", "Iterator", "Add", "Sub", "Mul",
    "Div", "Rem", "Neg", "Index", "Sendable",
];

/// Whether `n` is written where a trait is named: a bound, `dyn`, or the
/// trait of `impl Trait for Type`.
fn names_trait(n: &SyntaxNode) -> bool {
    n.parent().is_some_and(|p| match p.kind() {
        K::BOUND | K::DYN_TYPE => true,
        K::IMPL_DECL => first_token(&p, K::FOR_KW)
            .is_some_and(|f| n.text_range().end() <= f.text_range().start()),
        _ => false,
    })
}

/// A preceding constant, compile-time parameter or generic parameter in
/// scope at `n`.
fn comptime_binding(n: &SyntaxNode, name: &str) -> Option<SyntaxNode> {
    let start = n.text_range().start();
    let is_name = |d: &SyntaxNode| first_token(d, K::IDENT).is_some_and(|t| t.text() == name);
    n.ancestors().find_map(|a| {
        a.children()
            .filter(|c| c.kind() == K::CONST_DECL && c.text_range().end() <= start && is_name(c))
            .last()
            .or_else(|| {
                child(&a, K::PARAM_LIST)?.children().find(|p| {
                    first_token(p, K::COMPTIME_KW).is_some()
                        && child(p, K::IDENT_PAT).is_some_and(|i| is_name(&i))
                })
            })
            .or_else(|| generic_params(&a)?.children().find(is_name))
    })
}

/// For each name, the scopes that may give it a meaning and the declarations
/// that do. A name counts unless its position is known to be a reference or a
/// label, so an unlisted binding form is included.
#[derive(Default)]
struct DeclaredNames(HashMap<String, HashMap<SyntaxNode, Vec<SyntaxNode>>>);

impl DeclaredNames {
    fn new(root: &SyntaxNode) -> Self {
        let mut names = Self::default();
        for element in root.descendants_with_tokens() {
            match element {
                NodeOrToken::Node(scope) => {
                    if matches!(scope.kind(), K::BLOCK | K::SOURCE_FILE) {
                        for declaration in scope.children() {
                            names.add_statement(&scope, &declaration);
                        }
                    }
                }
                NodeOrToken::Token(t) => names.add_header_name(&t),
            }
        }
        names
    }

    fn add(&mut self, name: &str, scope: &SyntaxNode, declaration: &SyntaxNode) {
        let found = self
            .0
            .entry(name.to_string())
            .or_default()
            .entry(scope.clone())
            .or_default();
        if found.last() != Some(declaration) {
            found.push(declaration.clone());
        }
    }

    /// What the statement or item `n` declares in the block or file around it.
    fn add_statement(&mut self, scope: &SyntaxNode, n: &SyntaxNode) {
        let idents = |n: &SyntaxNode| {
            n.descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| t.kind() == K::IDENT)
        };
        match n.kind() {
            K::EXPR_STMT | K::ASSIGN_STMT | K::DEFER_STMT | K::IMPL_DECL | K::TEST_DECL => {}
            K::LET_STMT | K::VAR_STMT => {
                if let Some(pattern) = n.first_child() {
                    for t in idents(&pattern).filter(may_declare) {
                        self.add(t.text(), scope, n);
                    }
                }
            }
            _ => match crate::modules::item_name(n) {
                Some(t) => self.add(t.text(), scope, n),
                None => {
                    for t in idents(n) {
                        self.add(t.text(), scope, n);
                    }
                }
            },
        }
    }

    /// A name in a signature, a loop, a match arm or the like may be bound in
    /// each node around it, up to the scope that closes it.
    fn add_header_name(&mut self, t: &SyntaxToken) {
        if t.kind() != K::IDENT || !may_declare(t) {
            return;
        }
        for scope in t.parent_ancestors() {
            match scope.kind() {
                // Methods need a receiver.
                K::BLOCK | K::ITEM_LIST | K::SOURCE_FILE => return,
                K::LET_STMT | K::VAR_STMT | K::EXPR_STMT | K::COMPTIME_EXPR => {}
                closing => {
                    self.add(t.text(), &scope, &scope);
                    if matches!(closing, K::LAMBDA | K::MATCH_ARM) {
                        return;
                    }
                }
            }
        }
    }

    /// The declarations of `name` in the scopes around `n`, those at the top
    /// of the file last.
    fn around(&self, n: &SyntaxNode, name: &str) -> Vec<&SyntaxNode> {
        let Some(scopes) = self.0.get(name) else {
            return Vec::new();
        };
        let start = n.text_range().start();
        n.ancestors()
            .skip(1)
            .filter_map(|scope| scopes.get(&scope))
            .flatten()
            // A `let` is not in scope before its end.
            .filter(|d| {
                !matches!(d.kind(), K::LET_STMT | K::VAR_STMT) || d.text_range().end() <= start
            })
            .collect()
    }
}

/// Whether the name `t` is not known to be a reference or a label.
fn may_declare(t: &SyntaxToken) -> bool {
    t.parent().is_none_or(|p| match p.kind() {
        K::PATH | K::PATH_EXPR | K::FIELD_EXPR | K::FIELD_INIT | K::ARG => false,
        // `{name: pattern}` binds only what the pattern does.
        K::FIELD_PAT => p.first_child().is_none(),
        _ => true,
    })
}

/// The compile-time block that has the generic argument `n` in the written
/// type of one of its own `let` or `var` statements.
fn argument_block(n: &SyntaxNode) -> Option<SyntaxNode> {
    n.ancestors()
        .find(|a| !matches!(a.kind(), K::PATH_TYPE | K::GENERIC_ARGS))
        .filter(|s| matches!(s.kind(), K::LET_STMT | K::VAR_STMT))?
        .parent()
        .filter(|b| {
            b.kind() == K::BLOCK && b.parent().is_some_and(|p| p.kind() == K::COMPTIME_EXPR)
        })
}

/// The checker has no general evaluation of type-valued expressions. Only
/// classify bindings with a scalar annotation or a literal expression here.
fn is_comptime_value(binding: &SyntaxNode) -> bool {
    if binding.kind() == K::GENERIC_PARAM && first_token(binding, K::COMPTIME_KW).is_none() {
        return false;
    }
    if binding
        .children()
        .find(|t| t.kind().is_type())
        .and_then(|ty| single_ident(&ty))
        .is_some_and(|t| PRIM_NAMES.contains(&t.text()))
    {
        return true;
    }
    binding.kind() == K::CONST_DECL
        && binding
            .children()
            .find(|e| is_expr(e.kind()))
            .is_some_and(|e| {
                e.descendants().all(|part| {
                    matches!(
                        part.kind(),
                        K::LITERAL | K::TEMPLATE | K::PAREN_EXPR | K::PREFIX_EXPR | K::BIN_EXPR
                    )
                })
            })
}

/// Whether a type or trait named `name` is declared inside a body around `n`.
fn declared_locally(n: &SyntaxNode, name: &str) -> bool {
    n.ancestors().filter(|a| a.kind() == K::BLOCK).any(|a| {
        a.children().any(|c| {
            matches!(
                c.kind(),
                K::STRUCT_DECL | K::ENUM_DECL | K::ERROR_DECL | K::TRAIT_DECL | K::TYPE_ALIAS
            ) && first_token(&c, K::IDENT).is_some_and(|t| t.text() == name)
        })
    })
}

/// The type parameter list of the declaration `n`. A node that takes none is
/// not searched: a type may have very many children.
pub(super) fn generic_params(n: &SyntaxNode) -> Option<SyntaxNode> {
    generic_decl(n).and_then(|_| child(n, K::GENERIC_PARAMS))
}

/// The type parameter names a declaration introduces itself.
pub(super) fn own_generics(f: &SyntaxNode) -> Vec<String> {
    generic_params(f)
        .map(|g| {
            g.children()
                .filter_map(|p| first_token(&p, K::IDENT))
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a local binding named `name` is visible at `n`, for use where
/// no scopes are live.
fn bound_before(n: &SyntaxNode, name: &str) -> bool {
    let is_name = |t: SyntaxToken| t.kind() == K::IDENT && t.text() == name;
    let start = n.text_range().start();
    // A binding inside one of these is not visible after it.
    let closes = |x: &SyntaxNode| matches!(x.kind(), K::BLOCK | K::LAMBDA | K::MATCH_ARM);
    for a in n.ancestors().skip(1) {
        // `catch e => ..` and `errdefer |e|` bind a bare token.
        if matches!(a.kind(), K::CATCH_HANDLER | K::DEFER_STMT)
            && a.children_with_tokens()
                .filter_map(|e| e.into_token())
                .any(is_name)
        {
            return true;
        }
        let bound = a
            .children()
            .filter(|c| c.text_range().end() <= start && !closes(c))
            .any(|c| {
                c.descendants().any(|d| {
                    matches!(
                        d.kind(),
                        K::IDENT_PAT | K::FIELD_PAT | K::ERROR_BIND_PAT | K::LAMBDA_PARAM
                    ) && d
                        .children_with_tokens()
                        .filter_map(|e| e.into_token())
                        .any(is_name)
                        && !d.ancestors().take_while(|x| *x != c).any(|x| closes(&x))
                })
            });
        if bound {
            return true;
        }
        if a.kind() == K::FN_DECL || a.parent().is_none_or(|p| p.parent().is_none()) {
            break;
        }
    }
    false
}

fn generic_in_scope(n: &SyntaxNode, name: &str) -> bool {
    n.ancestors().any(|a| {
        generic_params(&a).is_some_and(|g| {
            g.descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|t| t.kind() == K::IDENT && t.text() == name)
        })
    })
}

fn span(n: &SyntaxNode) -> Span {
    let r = n.text_range();
    r.start().into()..r.end().into()
}

pub(super) fn tspan(t: &SyntaxToken) -> Span {
    let r = t.text_range();
    r.start().into()..r.end().into()
}

fn first_token(n: &SyntaxNode, kind: K) -> Option<SyntaxToken> {
    n.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

/// Whether `n` is part of an alias expansion, not of a source file.
fn detached(n: &SyntaxNode) -> bool {
    n.ancestors()
        .last()
        .is_none_or(|root| root.kind() != K::SOURCE_FILE)
}

pub(super) fn child(n: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    n.children().find(|c| c.kind() == kind)
}

/// Whether a name pattern is capitalised, as a case name is.
fn names_capital(pat: &SyntaxNode) -> bool {
    first_token(pat, K::IDENT)
        .is_some_and(|t| t.text().starts_with(|c: char| c.is_ascii_uppercase()))
}

/// The pattern of a match arm: its first child that is neither the guard
/// nor the body.
fn arm_pattern(arm: &SyntaxNode) -> Option<SyntaxNode> {
    arm.children()
        .find(|c| !is_expr(c.kind()) && c.kind() != K::MATCH_GUARD)
}

/// The case name token of a case pattern (`Circle` in `Shape.Circle(r)`).
fn case_name(pat: &SyntaxNode) -> Option<SyntaxToken> {
    path_idents(pat).pop()
}

/// The enum named before the case in a qualified case pattern
/// (`Shape` in `Shape.Circle(r)`).
fn case_qualifier(pat: &SyntaxNode) -> Option<SyntaxToken> {
    let mut ids = path_idents(pat);
    (ids.len() >= 2).then(|| ids.swap_remove(ids.len() - 2))
}

pub(super) fn path_idents(pat: &SyntaxNode) -> Vec<SyntaxToken> {
    match child(pat, K::PATH) {
        Some(p) => p
            .descendants_with_tokens()
            .filter_map(|x| x.into_token())
            .filter(|t| t.kind() == K::IDENT)
            .collect(),
        None => first_token(pat, K::IDENT).into_iter().collect(),
    }
}

/// The payload sub-patterns of a case pattern.
fn case_fields(pat: &SyntaxNode) -> Vec<SyntaxNode> {
    pat.children().filter(|c| c.kind() != K::PATH).collect()
}

/// Pair each payload sub-pattern (other than `..`) with the index of the
/// field it matches, for a case with `n` fields.
fn field_slots(fields: &[SyntaxNode], n: usize) -> Vec<(SyntaxNode, usize)> {
    let rest = fields.iter().position(|f| f.kind() == K::REST_PAT);
    let after = rest.map_or(0, |r| fields.len() - r - 1);
    fields
        .iter()
        .enumerate()
        .filter(|(_, f)| f.kind() != K::REST_PAT)
        .filter_map(|(i, f)| {
            let k = match rest {
                Some(r) if i > r => (n + i).checked_sub(after + r + 1)?,
                _ => i,
            };
            (k < n).then(|| (f.clone(), k))
        })
        .collect()
}

/// Where and what to insert so `arms` follow the match arm `last`, in the
/// layout the match already uses: one arm per line, or `,`-separated.
fn insert_arms(last: &SyntaxNode, arms: &[String]) -> (usize, String) {
    let mut prev = last.prev_sibling_or_token();
    let mut indent = String::new();
    if let Some(t) = prev.as_ref().and_then(|p| p.as_token().cloned()) {
        if t.kind() == K::WHITESPACE {
            indent = t.text().to_string();
            prev = t.prev_sibling_or_token();
        }
    }
    let own_line = prev
        .as_ref()
        .and_then(|p| p.as_token().cloned())
        .is_some_and(|t| t.kind() == K::NEWLINE);
    let mut next = last.next_sibling_or_token();
    let mut comma = None;
    while let Some(t) = next.as_ref().and_then(|n| n.as_token().cloned()) {
        if t.kind() == K::COMMA {
            comma = Some(tspan(&t).end);
            break;
        }
        if t.kind() != K::WHITESPACE {
            break;
        }
        next = t.next_sibling_or_token();
    }
    let lead = if own_line {
        format!("\n{indent}")
    } else {
        " ".to_string()
    };
    match comma {
        Some(end) => (end, arms.iter().map(|a| format!("{lead}{a},")).collect()),
        None if own_line => (
            span(last).end,
            arms.iter().map(|a| format!("{lead}{a}")).collect(),
        ),
        None => (
            span(last).end,
            arms.iter().map(|a| format!(",{lead}{a}")).collect(),
        ),
    }
}

pub(crate) fn is_expr(k: K) -> bool {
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

/// The prelude's generic enums, usable without an import (spec §9).
const PRELUDE: &str = "pub enum Option<T> { Some(value: T), None }\n";

/// How deep generic instances may nest (`Option<Option<...>>`); deeper types,
/// such as a recursive enum or struct that grows its argument, stay unknown.
const MAX_INSTANCE_DEPTH: usize = 32;

/// How many generic enum instances one file may create in all; past it a
/// type is E0311 instead of growing without bound.
const MAX_INSTANCES: usize = 10_000;

/// A longer type name is cut and ends in `...`. A generic type that repeats
/// its argument (`A<Map<T, T>>`) doubles the name at each level.
const MAX_TYPE_NAME: usize = 1000;

fn cut_type_name(mut name: String) -> String {
    if name.len() > MAX_TYPE_NAME {
        let mut end = MAX_TYPE_NAME;
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        name.push_str("...");
    }
    name
}

/// What a written type stands for, as a source or target of `as`.
#[derive(Clone, Copy)]
enum Named {
    /// A number, `bool`, `char` or distinct type; `Unknown` for `f32`,
    /// which is not typed yet.
    Scalar(Ty),
    Other,
    /// It names nothing, which is reported where it is written.
    Unresolved,
}

impl Named {
    fn of(t: Ty) -> Self {
        match t {
            Ty::Int(_) | Ty::F64 | Ty::Bool | Ty::Char | Ty::Distinct(..) => Self::Scalar(t),
            _ => Self::Other,
        }
    }
}

/// Whether `e` is the name `self`.
fn is_self(e: &SyntaxNode) -> bool {
    let mut tokens = e
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia());
    e.kind() == K::PATH_EXPR
        && tokens.next().is_some_and(|t| t.kind() == K::SELF_KW)
        && tokens.next().is_none()
}

/// The type an impl is for, written last: `impl Trait for Type`. A trait
/// has none.
fn implementing_type(owner: &SyntaxNode) -> Option<SyntaxNode> {
    (owner.kind() == K::IMPL_DECL)
        .then(|| owner.children().filter(|c| c.kind().is_type()).last())
        .flatten()
}

/// Reference requirements that survive the value type checker's erasure.
#[derive(Clone)]
enum ReferenceExpectation {
    // A written array or slice type whose owned uses keep their earlier checks.
    ArrayOrSlice,
    Direct {
        written: String,
        /// The written type, when there is one.
        node: Option<SyntaxNode>,
        target: Option<(BorrowAccess, Ty)>,
    },
    Option(Box<Self>),
    /// A written tuple type, whose slots own their values unless they are references.
    Tuple(IteratorItem),
}

#[derive(Clone)]
struct FnSig {
    params: Vec<Ty>,
    ret_ownership: Ownership,
    param_references: Vec<Option<ReferenceExpectation>>,
    /// The whole type each parameter is written with.
    written: Vec<Whole>,
    /// Pointees of written shared parameters in monomorphic direct signatures.
    shared_params: Vec<(Ty, Vec<SequenceKind>)>,
    /// Parameter names, for named arguments (§3).
    names: Vec<Option<String>>,
    /// Whether each parameter has a default value.
    defaults: Vec<bool>,
    /// Parameters without a default value.
    required: usize,
    ret: Ty,
    /// The whole type of the result.
    result: Whole,
    ret_pointee: Ty,
    option_ref_result: Option<((u32, BorrowAccess), usize, bool)>,
    /// The sole borrow parameter of a generic function with a concrete mutable result.
    exclusive_source: Option<usize>,
    iterator_result: Option<IteratorValue>,
    named_iter_list_unshadowed: bool,
}

#[derive(Clone, Copy)]
struct MethodDecl {
    module: usize,
    vis: Vis,
    /// Declared receiver mode and written result of a supported inherent method.
    inherent_result: Option<(SelfMode, Ty)>,
    signature: Option<usize>,
    /// Receiver mode, unless impls of the same type name disagree.
    mode: Option<SelfMode>,
}

struct MethodSignature {
    mode: SelfMode,
    args: FnSig,
    reference: Option<MethodRefSignature>,
}

struct MethodRefSignature {
    access: BorrowAccess,
    generic: bool,
    pointee: Ty,
    ref_params: Vec<Option<(BorrowAccess, Ty)>>,
    bare_generic_params: Vec<bool>,
}

pub(crate) struct CallRefResult {
    pub(crate) access: BorrowAccess,
    pointee: Ty,
    /// Argument whose access establishes the mutable result's access.
    pub(crate) exclusive_source: Option<Span>,
}

pub(crate) struct OptionRefResult {
    payload: (u32, BorrowAccess),
    source: Span,
    pub(crate) source_mutable: bool,
}

impl OptionRefResult {
    pub(crate) fn access(&self) -> BorrowAccess {
        self.payload.1
    }

    pub(crate) fn source_arg(&self, call: &SyntaxNode) -> Option<SyntaxNode> {
        child(call, K::ARG_LIST)?
            .children()
            .find(|arg| span(arg) == self.source)?
            .children()
            .find(|expr| is_expr(expr.kind()))
    }
}

pub(crate) struct MethodRefResult {
    pub(crate) mode: SelfMode,
    pub(crate) access: BorrowAccess,
    pub(crate) generic: bool,
    pointee: Ty,
    pub(crate) ref_args: Vec<(Span, BorrowAccess)>,
}

/// A function type (§2 `type`, §7.6). `escaping` is kept for display;
/// the escaping and pure rules belong to the ownership and effects slices.
#[derive(Clone, PartialEq, Eq, Hash)]
struct FnTy {
    params: Vec<Ty>,
    items: Vec<Option<IteratorItem>>,
    ret: Ty,
    /// The mode of a result that is a reference, which `ret` does not keep
    /// once it is compared. `fn_id` takes it from `ret` where that has it.
    ret_access: Option<BorrowAccess>,
    escaping: bool,
}

impl FnTy {
    fn param_access(&self, i: usize) -> Option<BorrowAccess> {
        match self.items.get(i) {
            Some(Some(IteratorItem::Value(_, access))) => *access,
            _ => None,
        }
    }

    /// Whether `found` asks for `&mut` where this type only gives `&`, or
    /// returns `&` where this type promises `&mut`.
    fn needs_exclusive(&self, found: &FnTy) -> bool {
        (0..found.params.len()).any(|i| {
            self.param_access(i) == Some(BorrowAccess::Shared)
                && found.param_access(i) == Some(BorrowAccess::Exclusive)
        }) || (self.ret_access == Some(BorrowAccess::Exclusive)
            && found.ret_access == Some(BorrowAccess::Shared))
    }
}

struct Field {
    name: String,
    ty: Ty,
    /// The whole type it is declared with.
    written: Whole,
    has_default: bool,
    vis: Vis,
    /// The written type's hint, for members of values held in the field.
    hint: Hint,
    tuple: Option<IteratorItem>,
}

struct StructDef {
    name: String,
    /// The type arguments of an instance of a generic struct.
    args: Vec<Ty>,
    fields: Vec<Field>,
    /// The module that declares the struct.
    module: usize,
}

struct GenericStruct {
    decl: SyntaxNode,
    params: Vec<String>,
    module: usize,
}

/// The borrows a written type holds, with alias parameters left open.
#[derive(Default, Clone, PartialEq)]
struct Holds {
    borrow: bool,
    /// Parameters whose argument the type holds.
    params: BTreeSet<usize>,
}

/// What the target of a `type` alias holds.
#[derive(Default, Clone, PartialEq)]
struct AliasSummary {
    /// Under the rules for a stored value, then for a collection element.
    held: [Holds; 2],
    /// Parameters whose argument is a type argument of a declared generic
    /// type, then of a collection.
    stored: [BTreeSet<usize>; 2],
    /// Parameters whose argument is still there after expansion. Value
    /// parameters always count, and so do all of an endless alias.
    kept: BTreeSet<usize>,
    /// Whether the alias is in a cycle or reaches one, so has no expansion.
    endless: bool,
    /// Whether the target is `&str` or `str`.
    is_str: bool,
}

impl AliasSummary {
    /// Where solving starts: endless and keeping every argument, until
    /// the aliases it names show otherwise.
    fn unsolved(target: &SyntaxNode) -> Self {
        let params = target.parent().map_or(0, |p| own_generics(&p).len());
        AliasSummary {
            kept: (0..params).collect(),
            endless: true,
            ..Default::default()
        }
    }
}

/// A single case (variant) of an enum.
struct EnumCase {
    name: String,
    /// Span of the case name token (for error reporting); None for the
    /// prelude's enums, which are not in the file.
    name_span: Option<Span>,
    /// Payload field types (empty for unit cases like `Empty`).
    payload: Vec<Ty>,
    /// The whole type of each payload field, which `payload` is a part of.
    written: Vec<Whole>,
    /// Payload field names, parallel to `payload`.
    fields: Vec<String>,
}

/// What a generic enum case was built from: its generic, its case and each
/// argument's payload field, type and value.
struct InferredCase {
    generic: u32,
    case: usize,
    args: Vec<(usize, Ty, SyntaxNode)>,
}

/// The enum that the receiver of `q.Case` names.
enum CaseHead {
    Enum(u32),
    /// A generic enum, with those of its arguments that an alias gives.
    Generic(u32, Vec<Option<Ty>>),
}

/// The generic enum case that a name such as `None` or `Option.Some` names.
struct GenericHead {
    tok: SyntaxToken,
    generic: u32,
    case: usize,
    /// The type arguments that an alias gives.
    known: Vec<Option<Ty>>,
    /// Written as `Case` or `Enum.Case`, without an alias or a module.
    direct: bool,
}

/// An enum declaration, stored by index (parallel to structs).
struct EnumDef {
    name: String,
    /// The name with its type arguments (`Option<i64>`), for messages.
    display: String,
    name_span: Option<Span>,
    cases: Vec<EnumCase>,
    /// For an instance of a generic enum: the generic and its arguments.
    generic: Option<(u32, Vec<Ty>)>,
    /// Declared with `error` (an error set, §8.1).
    error_set: bool,
    /// Declared in another module: its cases are not in scope bare.
    foreign: bool,
}

/// An error union `E!T` (§8.2). `set` lists the error sets of `E` (sorted
/// enum ids), or is None when the set is inferred (`!T`) or not known.
#[derive(Clone, PartialEq, Eq, Hash)]
struct UnionDef {
    set: Option<Vec<u32>>,
    ok: Ty,
}

/// A payload field of a generic enum's case: its name, and the type
/// parameter it is when its type is a bare parameter.
type CaseField = (String, Option<usize>);

/// A generic enum declaration (`enum Option<T> { ... }`). Each use with
/// concrete arguments becomes its own `EnumDef` (an instance), so matching
/// and exhaustiveness see an ordinary enum with substituted payload types.
struct GenericEnum {
    name: String,
    name_span: Option<Span>,
    params: Vec<String>,
    decl: SyntaxNode,
    /// Case names with, per payload field, its name and the type parameter
    /// it is when its type is a bare parameter (`Some(value: T)`), for
    /// inferring the arguments from a construction.
    cases: Vec<(String, Vec<CaseField>)>,
    /// The declaring module when it is another module of the package.
    module: Option<usize>,
}

/// A type seen as an item: what is behind its reference, and the access the
/// reference gives. For iterator items, tuple slots and local tuple values.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum IteratorItem {
    Value(Ty, Option<BorrowAccess>),
    /// By the index in [`Ty::Tuple`].
    Tuple(u32, Option<BorrowAccess>),
}

impl IteratorItem {
    /// A value of type `ty`, or a borrow of one. A `&str` is a borrow however
    /// it was read: `str` names no type of its own (§4.3).
    fn value(ty: Ty, access: Option<BorrowAccess>) -> Self {
        let view = (ty == Ty::Str).then_some(BorrowAccess::Shared);
        IteratorItem::Value(ty, access.or(view))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IteratorProjection {
    Payload,
    Borrowed,
    Loop,
}

#[derive(Clone, Copy)]
enum IteratorValue {
    /// A resolved standard Set supplies element and receiver evidence.
    Set(Ty, Option<BorrowAccess>),
    Cursor(IteratorItem),
    Payload(IteratorItem),
    Item(IteratorItem),
}

/// How a value is held. Its type drops this for a borrow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Held {
    /// Not known: never reported.
    #[default]
    Unknown,
    Owned,
    /// A borrow. Owning places report it when the non-copy type behind it is given.
    Borrowed(Option<Ty>),
}

impl Held {
    fn pointee(self) -> Option<Ty> {
        match self {
            Self::Borrowed(pointee) => pointee,
            _ => None,
        }
    }

    /// The branches of a valid program agree, so one known branch decides.
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Borrowed(Some(_)), _) => self,
            (_, Self::Borrowed(Some(_))) => other,
            (Self::Borrowed(None), _) | (_, Self::Unknown) => self,
            _ => other,
        }
    }
}

/// How an expression holds its value, and how that value holds its own
/// content: the payload of an Option, or the items of a collection.
#[derive(Clone, Copy, Debug, Default)]
struct Ownership {
    value: Held,
    content: Held,
}

impl Ownership {
    const OWNED: Self = Self {
        value: Held::Owned,
        content: Held::Owned,
    };

    /// A value taken out of another one.
    fn of(value: Held) -> Self {
        let content = if value == Held::Owned {
            value
        } else {
            Held::Unknown
        };
        Self { value, content }
    }

    /// The value as an item of another one: owned only when it holds no borrow.
    fn as_item(self) -> Held {
        match self.value {
            Held::Owned => {
                if self.content == Held::Owned {
                    Held::Owned
                } else {
                    Held::Unknown
                }
            }
            held => held,
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            value: self.value.join(other.value),
            content: self.content.join(other.content),
        }
    }
}

/// A call that constructs an enum case, with the label and value of each argument.
#[derive(Clone)]
struct CaseCall {
    name: String,
    args: Vec<(Option<String>, SyntaxNode)>,
}

struct Local {
    iterator_value: Option<IteratorValue>,
    /// Receiver evidence for argument checks through simple reference aliases.
    method_receiver: Option<(Ty, BorrowAccess)>,
    string_reference: Option<(Ty, BorrowAccess)>,
    projected_param: Option<(Ty, Option<BorrowAccess>)>,
    generic_self: Option<(u32, SelfMode)>,
    reference_expectation: Option<ReferenceExpectation>,
    tuple_references: Box<[bool]>,
    ownership: Ownership,
    // Field-read evidence for a simple Some binding, separate from its value type.
    borrowed_option_payload: Option<(u32, Span, OptionBindingSource)>,
    option_payload_reference: Option<(u32, BorrowAccess, OptionBindingSource)>,
    option_reference: Option<(Ty, BorrowAccess, OptionBindingSource)>,
    mutable: bool,
    ty: Ty,
    /// The whole type it is declared with, unknown when none is written.
    written: Whole,
    /// The `let` keyword, for the E0301 fix.
    let_kw: Option<Span>,
    /// The type of the value, when `ty` leaves it unknown.
    declared: Ty,
    let_aggregate: Option<LetAggregate>,
    /// An `errdefer |e|` binding whose error set is not known yet: any use
    /// is rejected until inferred and multi-set bindings are typed.
    untyped_err: bool,
    /// Reference information for assignment checks, independent of receiver typing.
    assignment_ref: Option<AssignmentRef>,
    assignment_sequence: AssignmentSequence,
    pointee: SharedPointee,
    call_sequence: Vec<SequenceKind>,
    /// Independent value evidence for named iterator calls only.
    named_iter_value: bool,
    /// Item type of an immutable local holding a resolved string iterator.
    string_item: Option<Ty>,
    /// Ownership identity from a written iterator return, without its item type.
    std_iter: bool,
    checked_callback_return: bool,
    /// For a binding of unknown type: the struct or std type it holds or
    /// borrows, for member visibility and copy facts.
    hint: Hint,
}

#[derive(Clone)]
enum LetAggregate {
    Written(SyntaxNode),
    TupleLiteral(SyntaxNode),
}

#[derive(Clone, Copy)]
enum AssignmentRef {
    Shared(Ty),
    Exclusive,
}

/// The written sequence constructors collapsed into `Ty::List`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SequenceKind {
    List,
    Slice,
    Array(Option<u128>),
}

impl SequenceKind {
    fn matches(self, other: Self) -> bool {
        match (self, other) {
            (Self::Array(None), Self::Array(_)) | (Self::Array(_), Self::Array(None)) => true,
            _ => self == other,
        }
    }
}

/// Sequence evidence follows the resolved type through supported containers.
#[derive(Clone, Default)]
enum AssignmentSequence {
    #[default]
    Unknown,
    Sequence(SequenceKind, Box<Self>),
    Option(Box<Self>),
    Map(Box<Self>, Box<Self>),
    Union(Box<Self>),
}

impl AssignmentSequence {
    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Sequence(a, x), Self::Sequence(b, y)) => a.matches(*b) && x.matches(y),
            (Self::Option(x), Self::Option(y)) | (Self::Union(x), Self::Union(y)) => x.matches(y),
            (Self::Map(k, v), Self::Map(other_k, other_v)) => {
                k.matches(other_k) && v.matches(other_v)
            }
            // The lowered-type check handles container identity. Compare
            // written sequence kinds only at corresponding positions.
            _ => true,
        }
    }

    /// Keep only the written evidence shared by every item of a list literal.
    fn retain_common(&mut self, other: &Self) {
        match (&mut *self, other) {
            (Self::Sequence(a, x), Self::Sequence(b, y)) if a == b => x.retain_common(y),
            (Self::Option(x), Self::Option(y)) | (Self::Union(x), Self::Union(y)) => {
                x.retain_common(y)
            }
            (Self::Map(k, v), Self::Map(other_k, other_v)) => {
                k.retain_common(other_k);
                v.retain_common(other_v);
            }
            _ => *self = Self::Unknown,
        }
    }
}

#[derive(Clone, Copy)]
enum SharedPointee {
    Unknown,
    Resolved(Ty),
    /// A written var parameter proved stable for receiver resolution only.
    StableListParameter(Ty),
    /// An inferred shared struct pointee for fields and supported methods.
    InferredStruct(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hint {
    None,
    Struct(u32),
    /// A known type that is not a struct of the package (std, primitives).
    Std,
    /// A std collection or iterator whose elements have hint
    /// `hint_elems[i]`.
    Coll(u32),
    /// `String` or `&str`.
    Str,
    /// A written standard map whose type has not been resolved.
    Map,
}

impl Hint {
    /// A known std value: no struct of the package applies.
    fn is_std(self) -> bool {
        matches!(self, Hint::Std | Hint::Coll(_) | Hint::Str | Hint::Map)
    }
}

struct Checker<'a> {
    option_predicate_calls: HashSet<Span>,
    iterator_producers: HashMap<Span, Option<BorrowAccess>>,
    iterator_values: HashMap<Span, IteratorValue>,
    shared_clone_calls: HashSet<Span>,
    borrowed_field_receivers: HashMap<Span, (Ty, BorrowAccess)>,
    borrowed_struct_places: HashMap<Span, (u32, BorrowAccess)>,
    checked_option_reads: &'a std::collections::HashSet<Span>,
    borrowed_option_reads: HashMap<Span, Span>,
    borrowed_option_bindings: HashMap<Span, BorrowedOptionBinding>,
    reference_option_holders: HashSet<Span>,
    checked_reference_parameters: HashMap<Span, BorrowAccess>,
    checked_string_reborrows: HashMap<Span, BorrowAccess>,
    string_assignment_tails: HashMap<Span, BorrowAccess>,
    string_local_borrows: HashSet<Span>,
    string_reference_replacements: HashSet<Span>,
    diags: Vec<Diagnostic>,
    pkg: &'a Pkg,
    /// The module being checked.
    me: usize,
    /// While collecting another module's items: that module, whose names
    /// resolve in its own scope.
    cur: Option<usize>,
    /// Methods by resolved owner name and method name.
    method_vis: HashMap<(String, String), MethodDecl>,
    method_signatures: Vec<MethodSignature>,
    /// Calls mapped to a signature index and whether it can also prove a result.
    method_callees: HashMap<Span, (usize, bool)>,
    exclusive_pointees: HashMap<Span, Ty>,
    hidden_exprs: std::collections::HashSet<Span>,
    /// Element hints of `Hint::Coll`; index 0 is a collection of std values.
    hint_elems: Vec<Hint>,
    /// Checked results of inline callbacks used by iterator adapters.
    callback_items: HashMap<Span, IteratorItem>,
    callback_option_items: HashMap<Span, (IteratorItem, Vec<Span>)>,
    prelude_none_values: HashSet<Span>,
    checked_filter_map_empty_tails: HashSet<Span>,
    callback_iterable_items: HashMap<Span, IteratorItem>,
    checked_inner_items: HashMap<Span, IteratorItem>,
    checked_expression_items: HashMap<Span, IteratorItem>,
    /// Storage for parameters checked against a callback signature.
    lambda_bindings: HashMap<Span, (Option<BorrowAccess>, bool)>,
    borrowed_parameter_patterns: HashSet<Span>,
    /// Top-level names of every kind.
    items: HashMap<String, Span>,
    fns: HashMap<String, FnSig>,
    structs: Vec<StructDef>,
    struct_ids: HashMap<String, u32>,
    distinct_types: HashMap<String, Ty>,
    distinct_names: Vec<String>,
    transparent_aliases: HashMap<String, SyntaxNode>,
    /// Keyed by alias target, so each alias is summarised once.
    alias_summaries: HashMap<SyntaxNode, AliasSummary>,
    /// The written type whose alias expansion is being lowered.
    expanding: Option<Span>,
    /// Nodes already reported with E0703, and arguments an alias discards:
    /// nothing inside one reports it.
    borrow_reports: HashSet<SyntaxNode>,
    enums: Vec<EnumDef>,
    enum_ids: HashMap<String, u32>,
    generics: Vec<GenericEnum>,
    generic_ids: HashMap<String, u32>,
    instances: HashMap<(u32, Vec<Ty>), u32>,
    /// Type parameters bound while lowering a generic enum's payload types.
    env: Vec<(String, Ty)>,
    depth: usize,
    /// How deep `struct_instance` is nested, counted apart from `depth` so
    /// that a long chain of structs leaves enum instances their own limit.
    struct_depth: usize,
    /// Set while a generic struct's declaration is checked: its field types
    /// report on their arguments but create no struct or enum instances.
    declaring: bool,
    /// Instances created so far, against `MAX_INSTANCES`.
    instance_count: usize,
    /// Inside a construct the checker does not type (`for`,
    /// `if let`): an uninferred generic case there is not reported.
    loose: usize,
    /// (code, span) of diagnostics reported from code that runs more than
    /// once over the same node, such as type lowering.
    reported: std::collections::HashSet<(&'static str, Span)>,
    /// The pattern being checked cannot name a case: its names are new ones.
    new_names: bool,
    /// Patterns are lowered without a look into a struct, a tuple or a `bool`
    /// (see `readings`).
    blunt_patterns: bool,
    /// The errors and warnings found so far, also those said before or
    /// dropped.
    found: [usize; 2],
    /// The names declared in the checked module, from their first use.
    declared_names: Option<DeclaredNames>,
    /// Callees `fs.subdir`, `fs.readOnly`: the capability their call
    /// returns (narrowing keeps the kind, §10).
    cap_rets: HashMap<Span, Ty>,
    /// Checking a default argument (outside any lambda in it).
    in_default: bool,
    /// Checking a `test` body, where `caps` and `skip` are in scope (§17).
    in_test: bool,
    /// Pointee types recorded when a shared borrow is checked.
    shared_pointees: HashMap<Span, Ty>,
    /// Generic structs (declaration, type parameters), by name, and their
    /// instances by (name, arguments), with display names.
    generic_structs: HashMap<String, GenericStruct>,
    struct_instances: HashMap<(String, Vec<Ty>), u32>,
    struct_display: HashMap<u32, String>,
    instance_of: HashMap<u32, String>,
    /// Callees `xs.m`: the receiver type of a std method call, and the
    /// argument types of each call, for results that depend on a lambda.
    method_recv: HashMap<Span, Ty>,
    /// Checked call results, including unknowns that suppress legacy hints.
    checked_method_results: HashMap<Span, Ty>,
    call_args: HashMap<Span, Vec<Ty>>,
    /// Checked body types before a contextual return type is applied.
    contextual_lambda_bodies: HashMap<Span, Ty>,
    checked_return_lambdas: std::collections::HashSet<Span>,
    /// `xs.enumerate()` calls on a list: the element type, for `for (i, v)`.
    enumerated: HashMap<Span, Ty>,
    /// Break values of the enclosing `loop`s.
    breaks: Vec<Vec<(Ty, SyntaxNode)>>,
    /// Type parameters: their declaring function and name (§13).
    tparams: Vec<(SyntaxNode, String)>,
    /// The function whose body is being checked.
    cur_fn: Option<SyntaxNode>,
    prelude_root: SyntaxNode,
    scopes: Vec<HashMap<String, Local>>,
    ret: Ty,
    return_reference: Option<ReferenceExpectation>,
    return_holds_slice: bool,
    reference_values: HashSet<Span>,
    noncopy_reference_pointees: HashMap<Span, Ty>,
    /// Recorded where each expression is checked, while its names are in scope.
    ownerships: HashMap<Span, Ownership>,
    /// Results of calls whose signature says how they are held.
    call_ownerships: HashMap<Span, Ownership>,
    case_calls: HashMap<Span, CaseCall>,
    /// See [`Facts::borrowed_owned_uses`].
    borrowed_owned_uses: HashMap<Span, bool>,
    /// Inside a method's callback, whose expected type does not say
    /// whether it returns a borrow.
    opaque_callback: bool,
    inferred_reference_bindings: HashSet<Span>,
    option_payload_values: HashMap<Span, SyntaxNode>,
    /// Unit cases, and payload cases typed without an expected type, of
    /// generic enums.
    inferred_cases: HashMap<Span, InferredCase>,
    prelude_some_calls: HashSet<Span>,
    param_values: HashMap<Span, (Ty, Option<BorrowAccess>)>,
    unions: Vec<UnionDef>,
    union_ids: HashMap<UnionDef, u32>,
    /// The enum that stands for a union in pattern matching: `ok(T)` and
    /// one `error.Case` per case of its sets.
    union_enums: HashMap<u32, u32>,
    /// Expressions whose type is an error union, for E0807.
    union_exprs: std::collections::HashSet<Span>,
    fn_tys: Vec<FnTy>,
    fn_ty_ids: HashMap<FnTy, u32>,
    /// `(struct, method)` for every method in an `impl` of a struct.
    methods: std::collections::HashSet<(String, String)>,
    /// Names of functions declared in any `impl` or trait of the package,
    /// collected on first use.
    assoc_fn_names: Option<std::collections::HashSet<String>>,
    /// Field/method clashes already reported.
    clashes: std::collections::HashSet<(String, String)>,
    composites: Types,
    /// Nesting of lambda bodies being checked, so messages about `try`,
    /// `return` and `errdefer` can say "lambda" instead of "function".
    lambdas: usize,
    /// The lambda being checked has no expected type, so its return type
    /// is inferred from the body and `try` cannot know its error set.
    infer_ret: bool,
    /// Every explicit return in the current lambda fits its contextual type.
    lambda_returns_fit: bool,
    /// Per expression span: whether its type is copy (§4.9); `None` when the
    /// type is not known. Read by the move checker.
    expr_copy: HashMap<Span, Option<bool>>,
    never_exprs: HashSet<Span>,
    /// The type of each checked expression, where it is known.
    value_types: HashMap<Span, Ty>,
    /// The branches of each expression that has no type because one of them
    /// has none, with their types.
    untyped_joins: HashMap<Span, Vec<(Ty, SyntaxNode)>>,
    /// The declared result of each call that the checker does not type.
    declared_results: HashMap<Span, Ty>,
    /// The functions declared under each type name and method name, with
    /// their modules, and the signatures read from them so far.
    method_decls: HashMap<(String, String), Vec<(usize, SyntaxNode)>>,
    method_sigs: HashMap<(Ty, String, String), Option<Rc<FnSig>>>,
    /// The lambda arguments whose expected result is a type parameter that the
    /// call has to solve.
    result_param_lambdas: HashSet<Span>,
    /// The operands of the current lambda's `return`s, with their types where
    /// known.
    lambda_returns: Vec<(Option<Ty>, SyntaxNode)>,
    /// Non-enum matches with values that no arm covers.
    open_matches: HashSet<Span>,
    /// Lower a slice pattern as one that matches every value.
    open_slices: bool,
    /// Per pattern binding (its name token): whether the bound type is copy.
    bind_copy: HashMap<Span, Option<bool>>,
    option_case_patterns: std::collections::HashSet<Span>,
    expr_owner: HashMap<Span, Owner>,
    call_ref_access: HashMap<Span, CallRefResult>,
    option_call_results: HashMap<Span, OptionRefResult>,
    checked_collection_lookups: HashMap<Span, Storage>,
    checked_collection_receiver_access: HashMap<Span, BorrowAccess>,
    checked_map_views: HashSet<Span>,
    option_fallback_callbacks: HashSet<Span>,
    list_payload_views: HashSet<Span>,
    checked_std_receiver_modes: HashMap<Span, SelfMode>,
    checked_iterator_next: HashMap<Span, Storage>,
    checked_collection_aliases: HashSet<Span>,
    option_unwrap_access: HashMap<Span, BorrowAccess>,
    option_unwrap_views: HashMap<Span, BorrowAccess>,
    tuple_field_storage: HashMap<Span, Storage>,
    reported_receivers: HashSet<Span>,
    exclusive_values: HashSet<Span>,
    scalar_casts: HashSet<Span>,
    /// Expressions that hold or refer to a tuple, which has no type here.
    tuple_values: HashSet<Span>,
    reference_method_args: HashMap<Span, BorrowAccess>,
    owned_call_results: HashSet<Span>,
    checked_string_results: HashMap<Span, Option<BorrowAccess>>,
    method_ref_results: HashMap<Span, MethodRefResult>,
    named_call_arg_slots: HashMap<Span, usize>,
    pass_through_calls: std::collections::HashSet<Span>,
    split_calls: std::collections::HashSet<Span>,
    string_view_filters: std::collections::HashSet<Span>,
    string_view_iterables: std::collections::HashSet<Span>,
    string_view_receivers: std::collections::HashSet<Span>,
    borrowed_pattern_slots: HashMap<Span, Storage>,
    borrowed_match_tuples: HashMap<Span, BorrowAccess>,
    // Indexing provides a tuple view to a pattern, while value reads still move.
    indexed_tuple_items: HashMap<Span, IteratorItem>,
    owned_value_uses: HashSet<Span>,
    scalar_referents: HashMap<Span, Ty>,
    scalar_reference_reads: HashSet<Span>,
    owned_pattern_bindings: std::collections::HashSet<Span>,
    owned_while_conditions: std::collections::HashSet<Span>,
    /// Whether to record `types` (only `mobius query type-at` needs them).
    record_types: bool,
    types: Vec<(Span, String)>,
}

/// Whose methods a receiver has: a type declared in the file (its `impl`s)
/// or a std type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    Named(String),
    Std,
    /// A standard iterator known through a written result or its adapters.
    StdIter,
    /// A std capability or `Caps` (§10): its methods neither move nor
    /// mutate the receiver.
    Cap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BorrowAccess {
    Shared,
    Exclusive,
}

pub(crate) fn ref_access(node: &SyntaxNode) -> Option<BorrowAccess> {
    if first_token(node, K::AMP_MUT).is_some() {
        Some(BorrowAccess::Exclusive)
    } else if first_token(node, K::AMP).is_some() {
        Some(BorrowAccess::Shared)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionBindingSource {
    DirectBorrow,
    Reborrow,
    ParameterReborrow,
    WrittenPayload,
    InferredPayload,
    ParameterPayload,
    CallPayload,
}

impl OptionBindingSource {
    pub(crate) fn is_value_payload(self) -> bool {
        matches!(
            self,
            Self::WrittenPayload
                | Self::InferredPayload
                | Self::ParameterPayload
                | Self::CallPayload
        )
    }
}

pub(crate) struct BorrowedOptionBinding {
    pub access: BorrowAccess,
    pub owner: String,
    pub source: OptionBindingSource,
}

/// What the move checker needs from type checking.
pub struct Facts {
    /// Candidate member uses and the pattern bindings they depend on.
    pub borrowed_option_reads: HashMap<Span, Span>,
    pub(crate) borrowed_option_bindings: HashMap<Span, BorrowedOptionBinding>,
    pub(crate) reference_option_holders: HashSet<Span>,
    pub(crate) checked_reference_parameters: HashMap<Span, BorrowAccess>,
    pub(crate) checked_string_reborrows: HashMap<Span, BorrowAccess>,
    pub(crate) string_assignment_tails: HashMap<Span, BorrowAccess>,
    pub(crate) string_local_borrows: HashSet<Span>,
    pub(crate) string_reference_replacements: HashSet<Span>,
    pub expr_copy: HashMap<Span, Option<bool>>,
    pub(crate) never_exprs: HashSet<Span>,
    /// Binding tokens for locals inferred to hold a reference.
    pub(crate) inferred_reference_bindings: HashSet<Span>,
    pub(crate) lambda_bindings: HashMap<Span, (Option<BorrowAccess>, bool)>,
    pub(crate) borrowed_parameter_patterns: HashSet<Span>,
    pub bind_copy: HashMap<Span, Option<bool>>,
    /// Bare names resolved to prelude Option cases, which introduce no binding.
    pub option_case_patterns: std::collections::HashSet<Span>,
    /// Per expression span of a known type: whose methods it has.
    pub expr_owner: HashMap<Span, Owner>,
    /// Reference modes from resolved direct calls' written return types.
    pub(crate) call_ref_access: HashMap<Span, CallRefResult>,
    pub(crate) option_call_results: HashMap<Span, OptionRefResult>,
    pub(crate) prelude_some_calls: HashSet<Span>,
    pub(crate) checked_filter_map_empty_tails: HashSet<Span>,
    pub(crate) option_predicate_calls: HashSet<Span>,
    pub(crate) iterator_producers: HashMap<Span, Option<BorrowAccess>>,
    pub(crate) list_method_callees: HashSet<Span>,
    /// Copy or view storage for checked collection lookup payloads.
    pub(super) checked_collection_lookups: HashMap<Span, Storage>,
    /// The checked access on a standard collection receiver.
    /// Map views and lookups can carry a loan, while bool queries do not.
    pub(super) checked_collection_receiver_access: HashMap<Span, BorrowAccess>,
    pub(super) checked_map_views: HashSet<Span>,
    pub(super) option_fallback_callbacks: HashSet<Span>,
    pub(super) list_payload_views: HashSet<Span>,
    pub(super) checked_std_receiver_modes: HashMap<Span, SelfMode>,
    /// Item storage proved by a resolved standard iterator and its next call.
    pub(super) checked_iterator_next: HashMap<Span, Storage>,
    /// Stable local aliases of checked collection reference bindings.
    pub(super) checked_collection_aliases: HashSet<Span>,
    /// Reference payload modes from resolved prelude Option unwraps.
    pub(crate) option_unwrap_access: HashMap<Span, BorrowAccess>,
    /// Unwraps of reference payloads with a checked declaration and source.
    pub(super) option_unwrap_views: HashMap<Span, BorrowAccess>,
    pub(super) tuple_field_storage: HashMap<Span, Storage>,
    pub(crate) reference_method_args: HashMap<Span, BorrowAccess>,
    /// Values given where `&mut T` is declared.
    pub(crate) exclusive_values: HashSet<Span>,
    /// Casts to a number, `bool` or `char`, which give a new value.
    pub(crate) scalar_casts: HashSet<Span>,
    /// Method receivers already reported as shared.
    pub(crate) reported_receivers: HashSet<Span>,
    pub(crate) shared_clone_calls: HashSet<Span>,
    pub(crate) owned_call_results: HashSet<Span>,
    pub(crate) checked_string_results: HashMap<Span, Option<BorrowAccess>>,
    /// Written modes of resolved reference-returning calls with checked arguments.
    pub(crate) method_ref_results: HashMap<Span, MethodRefResult>,
    /// Actual parameter slots for arguments in checked direct calls with names.
    pub named_call_arg_slots: HashMap<Span, usize>,
    /// Resolved std calls whose result carries receiver and argument loans.
    pub pass_through_calls: std::collections::HashSet<Span>,
    /// Resolved split calls retain a distinct separator loan.
    pub split_calls: std::collections::HashSet<Span>,
    /// Checked filters whose predicate loans belong only to the iterator.
    pub string_view_filters: std::collections::HashSet<Span>,
    /// For-loop iterables whose items exclude separator-only loans.
    pub string_view_iterables: std::collections::HashSet<Span>,
    /// Storage of bindings projected from checked borrowed tuples and Option payloads.
    pub(super) borrowed_pattern_slots: HashMap<Span, Storage>,
    /// Borrowed tuple patterns in matches and let conditions.
    pub(super) borrowed_match_tuples: HashMap<Span, BorrowAccess>,
    /// Expressions checked against an owned non-copy type.
    pub(super) owned_value_uses: HashSet<Span>,
    /// Checked pointees recorded before reference types are erased.
    pub(super) noncopy_reference_pointees: HashMap<Span, Ty>,
    /// Borrowed non-copy values given to a place that takes ownership, and
    /// whether `.clone()` on the value gives an owned one.
    pub(super) borrowed_owned_uses: HashMap<Span, bool>,
    /// By-value reads of checked scalar referents.
    pub(super) scalar_reference_reads: HashSet<Span>,
    /// Expressions that refer to a checked copy scalar with exclusive access.
    pub(super) exclusive_scalar_referents: HashSet<Span>,
    /// Scalar bindings whose iterator slot type has no reference access.
    /// Loan checking still requires ownership evidence from the slot storage.
    pub owned_pattern_bindings: std::collections::HashSet<Span>,
    /// While-let conditions that produce an owned prelude Option.
    pub owned_while_conditions: std::collections::HashSet<Span>,
    /// Expressions whose type is an error union.
    pub union_exprs: std::collections::HashSet<Span>,
    /// Member accesses reported as E1505 (the whole `x.f` span).
    pub hidden_exprs: std::collections::HashSet<Span>,
    /// The type of each typed expression and binding, when asked for.
    pub types: Vec<(Span, String)>,
}

/// A checker that has read the declarations `me` can use, its own included.
fn declared<'a>(
    pkg: &'a Pkg,
    me: usize,
    record_types: bool,
    checked_option_reads: &'a std::collections::HashSet<Span>,
) -> Checker<'a> {
    let root = &pkg.mods[me].root;
    let mut c = Checker {
        option_predicate_calls: HashSet::new(),
        iterator_producers: HashMap::new(),
        iterator_values: HashMap::new(),
        shared_clone_calls: HashSet::new(),
        borrowed_field_receivers: HashMap::new(),
        borrowed_struct_places: HashMap::new(),
        checked_option_reads,
        borrowed_option_reads: HashMap::new(),
        borrowed_option_bindings: HashMap::new(),
        reference_option_holders: HashSet::new(),
        checked_reference_parameters: HashMap::new(),
        checked_string_reborrows: HashMap::new(),
        string_assignment_tails: HashMap::new(),
        string_local_borrows: HashSet::new(),
        string_reference_replacements: HashSet::new(),
        diags: Vec::new(),
        pkg,
        me,
        cur: None,
        method_vis: HashMap::new(),
        method_signatures: Vec::new(),
        method_callees: HashMap::new(),
        exclusive_pointees: HashMap::new(),
        hidden_exprs: std::collections::HashSet::new(),
        hint_elems: vec![Hint::Std, Hint::Str],
        callback_items: HashMap::new(),
        callback_option_items: HashMap::new(),
        prelude_none_values: HashSet::new(),
        checked_filter_map_empty_tails: HashSet::new(),
        callback_iterable_items: HashMap::new(),
        checked_inner_items: HashMap::new(),
        checked_expression_items: HashMap::new(),
        lambda_bindings: HashMap::new(),
        borrowed_parameter_patterns: HashSet::new(),
        items: HashMap::new(),
        fns: HashMap::new(),
        structs: Vec::new(),
        struct_ids: HashMap::new(),
        distinct_types: HashMap::new(),
        distinct_names: Vec::new(),
        transparent_aliases: HashMap::new(),
        alias_summaries: HashMap::new(),
        expanding: None,
        borrow_reports: HashSet::new(),
        enums: Vec::new(),
        enum_ids: HashMap::new(),
        generics: Vec::new(),
        generic_ids: HashMap::new(),
        instances: HashMap::new(),
        env: Vec::new(),
        depth: 0,
        struct_depth: 0,
        declaring: false,
        instance_count: 0,
        loose: 0,
        reported: std::collections::HashSet::new(),
        new_names: false,
        blunt_patterns: false,
        found: [0; 2],
        declared_names: None,
        cap_rets: HashMap::new(),
        in_default: false,
        in_test: false,
        tparams: Vec::new(),
        shared_pointees: HashMap::new(),
        generic_structs: HashMap::new(),
        struct_instances: HashMap::new(),
        struct_display: HashMap::new(),
        instance_of: HashMap::new(),
        breaks: Vec::new(),
        method_recv: HashMap::new(),
        checked_method_results: HashMap::new(),
        call_args: HashMap::new(),
        contextual_lambda_bodies: HashMap::new(),
        checked_return_lambdas: std::collections::HashSet::new(),
        enumerated: HashMap::new(),
        cur_fn: None,
        prelude_root: mobius_syntax::parse(PRELUDE).syntax(),
        scopes: Vec::new(),
        ret: Ty::Unknown,
        return_reference: None,
        return_holds_slice: false,
        reference_values: HashSet::new(),
        noncopy_reference_pointees: HashMap::new(),
        ownerships: HashMap::new(),
        call_ownerships: HashMap::new(),
        case_calls: HashMap::new(),
        borrowed_owned_uses: HashMap::new(),
        opaque_callback: false,
        inferred_reference_bindings: HashSet::new(),
        option_payload_values: HashMap::new(),
        inferred_cases: HashMap::new(),
        prelude_some_calls: HashSet::new(),
        param_values: HashMap::new(),
        unions: Vec::new(),
        union_ids: HashMap::new(),
        union_enums: HashMap::new(),
        union_exprs: std::collections::HashSet::new(),
        fn_tys: Vec::new(),
        fn_ty_ids: HashMap::new(),
        composites: Types::default(),
        methods: std::collections::HashSet::new(),
        assoc_fn_names: None,
        clashes: std::collections::HashSet::new(),
        lambdas: 0,
        infer_ret: false,
        lambda_returns_fit: true,
        expr_copy: HashMap::new(),
        never_exprs: HashSet::new(),
        value_types: HashMap::new(),
        untyped_joins: HashMap::new(),
        declared_results: HashMap::new(),
        method_decls: HashMap::new(),
        method_sigs: HashMap::new(),
        result_param_lambdas: HashSet::new(),
        lambda_returns: Vec::new(),
        open_matches: HashSet::new(),
        open_slices: false,
        bind_copy: HashMap::new(),
        option_case_patterns: std::collections::HashSet::new(),
        expr_owner: HashMap::new(),
        call_ref_access: HashMap::new(),
        option_call_results: HashMap::new(),
        checked_collection_lookups: HashMap::new(),
        checked_collection_receiver_access: HashMap::new(),
        checked_map_views: HashSet::new(),
        option_fallback_callbacks: HashSet::new(),
        list_payload_views: HashSet::new(),
        checked_std_receiver_modes: HashMap::new(),
        checked_iterator_next: HashMap::new(),
        checked_collection_aliases: HashSet::new(),
        option_unwrap_access: HashMap::new(),
        option_unwrap_views: HashMap::new(),
        tuple_field_storage: HashMap::new(),
        reference_method_args: HashMap::new(),
        exclusive_values: HashSet::new(),
        reported_receivers: HashSet::new(),
        scalar_casts: HashSet::new(),
        tuple_values: HashSet::new(),
        owned_call_results: HashSet::new(),
        checked_string_results: HashMap::new(),
        method_ref_results: HashMap::new(),
        named_call_arg_slots: HashMap::new(),
        pass_through_calls: std::collections::HashSet::new(),
        split_calls: std::collections::HashSet::new(),
        string_view_filters: std::collections::HashSet::new(),
        string_view_iterables: std::collections::HashSet::new(),
        string_view_receivers: std::collections::HashSet::new(),
        borrowed_pattern_slots: HashMap::new(),
        borrowed_match_tuples: HashMap::new(),
        indexed_tuple_items: HashMap::new(),
        owned_value_uses: HashSet::new(),
        scalar_referents: HashMap::new(),
        scalar_reference_reads: HashSet::new(),
        owned_pattern_bindings: std::collections::HashSet::new(),
        owned_while_conditions: std::collections::HashSet::new(),
        record_types,
        types: Vec::new(),
    };
    c.collect_names(root);
    for m in 0..pkg.mods.len() {
        if m != me {
            c.foreign(m, |c, r| c.collect_names(r));
        }
    }
    c.prelude();
    for m in 0..pkg.mods.len() {
        if m != me {
            c.foreign(m, |c, r| c.collect_types(r));
        }
    }
    c.reported.clear();
    c.collect_types(root);
    c
}

/// Check one parsed file. Run only on files without syntax errors.
/// Check module `me` of `pkg`. Run only on modules without syntax errors.
pub(crate) fn check_module(
    pkg: &Pkg,
    me: usize,
    record_types: bool,
    checked_option_reads: &std::collections::HashSet<Span>,
) -> (Vec<Diagnostic>, Facts) {
    let root = &pkg.mods[me].root;
    let mut c = declared(pkg, me, record_types, checked_option_reads);
    c.leaks(root);
    c.inferred_sets(root);
    for item in root.children() {
        if item.kind() == K::IMPL_DECL {
            c.reused_std_names(&item);
        }
        c.item(&item);
    }
    // After the items: a lowered union words its sets from the resolved type.
    c.check_types(root);
    // A mismatched type is already reported where the value is used.
    let diags = &c.diags;
    c.borrowed_owned_uses.retain(|at, _| {
        !diags.iter().any(|d| {
            d.code == "E0401"
                && (d.span.start <= at.start && at.end <= d.span.end
                    || at.start <= d.span.start && d.span.end <= at.end)
        })
    });
    let facts = Facts {
        borrowed_option_reads: c.borrowed_option_reads,
        borrowed_option_bindings: c.borrowed_option_bindings,
        reference_option_holders: c.reference_option_holders,
        checked_reference_parameters: c.checked_reference_parameters,
        checked_string_reborrows: c.checked_string_reborrows,
        string_assignment_tails: c.string_assignment_tails,
        string_local_borrows: c.string_local_borrows,
        string_reference_replacements: c.string_reference_replacements,
        expr_copy: c.expr_copy,
        never_exprs: c.never_exprs,
        inferred_reference_bindings: c.inferred_reference_bindings,
        lambda_bindings: c.lambda_bindings,
        borrowed_parameter_patterns: c.borrowed_parameter_patterns,
        bind_copy: c.bind_copy,
        option_case_patterns: c.option_case_patterns,
        expr_owner: c.expr_owner,
        call_ref_access: c.call_ref_access,
        option_call_results: c.option_call_results,
        prelude_some_calls: c.prelude_some_calls,
        checked_filter_map_empty_tails: c.checked_filter_map_empty_tails,
        option_predicate_calls: c.option_predicate_calls,
        iterator_producers: c.iterator_producers,
        list_method_callees: c
            .method_recv
            .into_iter()
            .filter_map(|(at, ty)| matches!(ty, Ty::List(_)).then_some(at))
            .collect(),
        checked_collection_lookups: c.checked_collection_lookups,
        checked_collection_receiver_access: c.checked_collection_receiver_access,
        checked_map_views: c.checked_map_views,
        option_fallback_callbacks: c.option_fallback_callbacks,
        list_payload_views: c.list_payload_views,
        checked_std_receiver_modes: c.checked_std_receiver_modes,
        checked_iterator_next: c.checked_iterator_next,
        checked_collection_aliases: c.checked_collection_aliases,
        option_unwrap_access: c.option_unwrap_access,
        option_unwrap_views: c.option_unwrap_views,
        tuple_field_storage: c.tuple_field_storage,
        reference_method_args: c.reference_method_args,
        exclusive_values: c.exclusive_values,
        reported_receivers: c.reported_receivers,
        scalar_casts: c.scalar_casts,
        shared_clone_calls: c.shared_clone_calls,
        owned_call_results: c.owned_call_results,
        checked_string_results: c.checked_string_results,
        method_ref_results: c.method_ref_results,
        named_call_arg_slots: c.named_call_arg_slots,
        pass_through_calls: c.pass_through_calls,
        split_calls: c.split_calls,
        string_view_filters: c.string_view_filters,
        string_view_iterables: c.string_view_iterables,
        borrowed_pattern_slots: c.borrowed_pattern_slots,
        borrowed_match_tuples: c.borrowed_match_tuples,
        owned_value_uses: c.owned_value_uses,
        noncopy_reference_pointees: c.noncopy_reference_pointees,
        borrowed_owned_uses: c.borrowed_owned_uses,
        scalar_reference_reads: c.scalar_reference_reads,
        exclusive_scalar_referents: c.scalar_referents.into_keys().collect(),
        owned_pattern_bindings: c.owned_pattern_bindings,
        owned_while_conditions: c.owned_while_conditions,
        union_exprs: c.union_exprs,
        hidden_exprs: c.hidden_exprs,
        types: c.types,
    };
    (c.diags, facts)
}

impl Checker<'_> {
    /// Whether an error was reported since `self.diags` had `start` entries.
    /// A warning says nothing about whether a check may stay quiet.
    fn errors_since(&self, start: usize) -> bool {
        (self.diags[start..].iter()).any(|d| d.severity == Severity::Error)
    }

    /// Lower with a fresh diagnostic deduplication set, then discard the
    /// diagnostics and restore the set for the enclosing check.
    fn with_discarded_diagnostics<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> (T, bool) {
        let reported = std::mem::take(&mut self.reported);
        let start = self.diags.len();
        let value = f(self);
        let had_errors = self.errors_since(start);
        self.diags.truncate(start);
        self.reported = reported;
        (value, had_errors)
    }

    /// Run `f` over module `m`'s tree with names resolving in its scope and
    /// its diagnostics dropped (they are reported when `m` is checked).
    fn foreign(&mut self, m: usize, f: impl FnOnce(&mut Self, &SyntaxNode)) {
        let saved = self.cur.replace(m);
        let root = self.pkg.mods[m].root.clone();
        self.with_discarded_diagnostics(|c| f(c, &root));
        self.cur = saved;
    }

    /// The table key of an item named `name` declared in the module being
    /// read: the bare name in the checked module, `package.module.name` in
    /// another.
    fn key(&self, name: &str) -> String {
        match self.cur {
            Some(m) => format!("{}.{name}", self.pkg.mods[m].id),
            None => name.to_string(),
        }
    }

    /// A span in the module being read, kept only for the checked module.
    fn here(&self, s: Span) -> Option<Span> {
        self.cur.is_none().then_some(s)
    }

    /// The module whose scope names resolve in.
    fn scope_mod(&self) -> usize {
        self.cur.unwrap_or(self.me)
    }

    /// The std module a std import alias names in the scope module, when no
    /// local binding shadows it (`fs` for `import std.fs`).
    fn std_alias(&self, name: &str) -> Option<&str> {
        self.std_alias_in(self.scope_mod(), name)
    }

    fn std_alias_in(&self, scope: usize, name: &str) -> Option<&str> {
        if scope == self.me && self.cur.is_none() && self.lookup(name).is_some() {
            return None;
        }
        self.pkg.mods[scope]
            .std_aliases
            .iter()
            .find(|(a, _)| a == name)
            .map(|(_, m)| m.as_str())
    }

    /// The std authority type a resolved name denotes at `n` (spec §10):
    /// `Fs`, `Caps`, ... when no item, import or generic parameter of that
    /// name shadows the prelude, or `fs.Fs` through an import of its std
    /// module. A package type named `Fs` is not the capability.
    fn std_authority(&self, n: &SyntaxNode, text: &str) -> Option<&'static str> {
        let name = match text.split_once('.') {
            Some((head, rest)) => {
                let m = self.std_alias(head)?;
                std_io_members(m)?.iter().find(|&&x| x == rest)?;
                rest
            }
            None => {
                if (self.cur.is_none() && self.items.contains_key(text))
                    || self.generic_ids.contains_key(text)
                    || generic_in_scope(n, text)
                {
                    return None;
                }
                text
            }
        };
        AUTHORITY_TYPES.iter().copied().find(|&x| x == name)
    }

    /// The std `Map<K, V>` (no package type named `Map`).
    fn std_map(&mut self, ga: &SyntaxNode, text: &str) -> Option<Whole> {
        let builtin = ga.parent().is_some_and(|n| builtin_from_alias(&n));
        if text != "Map" || (self.cur.is_none() && self.items.contains_key("Map") && !builtin) {
            return None;
        }
        let args: Vec<SyntaxNode> = ga.children().filter(|c| c.kind().is_type()).collect();
        let [k, v] = args.as_slice() else {
            return None;
        };
        let (key, value) = (self.lower_node(k), self.lower_held(v));
        Some(self.whole_map(key, value))
    }

    fn map_of(&mut self, key: Ty, value: Ty, tuple: Option<IteratorItem>) -> Ty {
        let value = match tuple {
            Some(item) => self.item_type(item),
            None => value.erased(),
        };
        Ty::Map(self.composites.maps.id((key.erased(), value)))
    }

    /// The instance of generic struct `name` with type arguments `args` for
    /// the type of a value, which is unknown over a limit.
    fn struct_instance(&mut self, name: &str, args: Vec<Ty>) -> Option<u32> {
        self.build_struct(name, args, &mut Over::default())
    }

    /// The instance of generic struct `name` with type arguments `args`:
    /// its fields with the parameters substituted (§13).
    fn build_struct(&mut self, name: &str, args: Vec<Ty>, over: &mut Over) -> Option<u32> {
        let args: Vec<Ty> = args.into_iter().map(Ty::erased).collect();
        let key = (name.to_string(), args.clone());
        if let Some(&id) = self.struct_instances.get(&key) {
            return Some(id);
        }
        let GenericStruct {
            decl,
            params,
            module,
        } = self.generic_structs.get(name)?;
        if params.len() != args.len() || self.structs.len() > MAX_INSTANCES {
            return None;
        }
        if self.struct_depth >= MAX_INSTANCE_DEPTH {
            over.structs_nest();
            return None;
        }
        let (decl, params, module) = (decl.clone(), params.clone(), *module);
        let id = self.structs.len() as u32;
        self.structs.push(StructDef {
            name: name.to_string(),
            args: args.clone(),
            fields: Vec::new(),
            module,
        });
        self.struct_instances.insert(key, id);
        let display = self.instance_name(name, &args);
        self.struct_display.insert(id, display);
        self.instance_of.insert(id, name.to_string());
        let env = params.into_iter().zip(args).collect();
        let saved = std::mem::replace(&mut self.env, env);
        // The arguments were lowered in the use site's scope. The field
        // types belong to the declaration, just like those of a plain struct.
        let saved_cur = std::mem::replace(&mut self.cur, (module != self.me).then_some(module));
        // Declaration errors are reported once, not per instance.
        self.struct_depth += 1;
        let (fields, _) = self.with_discarded_diagnostics(|c| c.struct_fields(&decl, Some(over)));
        self.struct_depth -= 1;
        self.structs[id as usize].fields = fields;
        self.cur = saved_cur;
        self.env = saved;
        Some(id)
    }

    /// The list type with elements `el`.
    fn list_of(&mut self, el: Ty) -> Ty {
        Ty::List(self.composites.elems.id(el.erased()))
    }

    fn list_of_tuple(&mut self, item: IteratorItem) -> Ty {
        let tuple = self.item_type(item);
        Ty::List(self.composites.elems.id(tuple))
    }

    /// The element type of a list, as far as values are compared with it: a
    /// list of borrows is read as one of what they borrow.
    fn element(&self, list: u32) -> Ty {
        match self.composites.elems[list] {
            Ty::Ref(r) => self.composites.refs[r].1.erased(),
            element => element.erased(),
        }
    }

    /// The key and value types of a map, likewise.
    fn entry(&self, map: u32) -> (Ty, Ty) {
        let (key, value) = self.composites.maps[map];
        (key.erased(), value.erased())
    }

    /// What the name of the path type `n` means where it is written, ahead
    /// of the module's items: a type parameter, or in an imported alias a
    /// primitive the checked module declares an item over.
    fn bound_name(&mut self, n: &SyntaxNode, text: &str) -> Option<Ty> {
        // The parameters around an alias expansion are not the alias's.
        if from_alias(n) {
            return builtin_from_alias(n).then(|| prim(text)).flatten();
        }
        self.type_arg(text).or_else(|| self.type_param(n, text))
    }

    /// The argument that the instance being built has for its parameter.
    fn type_arg(&self, name: &str) -> Option<Ty> {
        let (_, t) = self.env.iter().rev().find(|(p, _)| p == name)?;
        Some(*t)
    }

    /// The type parameter `text` of a declaration around `n` (§13).
    fn type_param(&mut self, n: &SyntaxNode, text: &str) -> Option<Ty> {
        if child(n, K::GENERIC_ARGS).is_some() || text.contains('.') {
            return None;
        }
        let (owner, decl) = (self.pkg.origin(n).ancestors())
            .filter_map(|a| generic_decl(&a).map(|decl| (a, decl)))
            .find(|(a, _)| own_generics(a).iter().any(|g| g == text))?;
        match decl {
            GenericDecl::Fn | GenericDecl::Impl => {}
            // Each use or impl gives the parameter its own type.
            GenericDecl::Struct
            | GenericDecl::Enum
            | GenericDecl::ErrorSet
            | GenericDecl::Trait
            | GenericDecl::Alias
            | GenericDecl::Distinct => return Some(Ty::Unknown),
        }
        Some(Ty::Param(self.param_id(owner, text)))
    }

    /// The id of the type parameter `name` that `owner` declares.
    fn param_id(&mut self, owner: SyntaxNode, name: &str) -> u32 {
        let param = (owner, name.to_string());
        let known = self.tparams.iter().position(|p| *p == param);
        known.unwrap_or_else(|| {
            self.tparams.push(param);
            self.tparams.len() - 1
        }) as u32
    }

    /// The std `List<X>` (no package type named `List`): a list of `X`.
    fn std_list(&mut self, n: &SyntaxNode, text: &str) -> Option<Whole> {
        let shadowed =
            self.cur.is_none() && self.items.contains_key("List") && !builtin_from_alias(n);
        if text != "List" || shadowed {
            return None;
        }
        let ga = child(n, K::GENERIC_ARGS)?;
        let args: Vec<SyntaxNode> = ga.children().filter(|c| c.kind().is_type()).collect();
        let [a] = args.as_slice() else {
            return None;
        };
        let element = self.lower_held(a);
        Some(self.whole_list(element))
    }

    /// Whether `t` mentions a type parameter in `ps`.
    fn mentions_params(&self, t: Ty, ps: &[u32]) -> bool {
        match t {
            // Types share their parts, so a walk can take exponential time.
            _ if !self.has_params(t) => false,
            Ty::Param(p) => ps.contains(&p),
            Ty::Tuple(id) => self.tuple_params(id).iter().any(|p| ps.contains(p)),
            Ty::Func(f) => {
                let items = self.fn_tys[f as usize].items.iter().flatten();
                self.any_part(t, |part| self.mentions_params(part, ps))
                    || (items.copied()).any(|item| self.iterator_item_mentions_params(item, ps))
            }
            _ => self.any_part(t, |part| self.mentions_params(part, ps)),
        }
    }

    fn iterator_item_mentions_params(&self, item: IteratorItem, ps: &[u32]) -> bool {
        match item {
            IteratorItem::Value(ty, _) => self.mentions_params(ty, ps),
            IteratorItem::Tuple(id, _) => self.mentions_params(Ty::Tuple(id), ps),
        }
    }

    /// The type parameters in `ts` that the function being checked does
    /// not declare: a callee's, substituted at the call (§13).
    fn foreign_params(&self, ts: &[Ty]) -> Vec<u32> {
        let mut out = Vec::new();
        for i in 0..self.tparams.len() as u32 {
            let owner = &self.tparams[i as usize].0;
            if !self
                .cur_fn
                .as_ref()
                .is_some_and(|f| f.ancestors().any(|a| &a == owner))
                && ts.iter().any(|&t| self.mentions_params(t, &[i]))
            {
                out.push(i);
            }
        }
        out
    }

    /// `t` with each type parameter in `ps` replaced by its type in `map`,
    /// or the unknown type when it has none.
    fn subst(&mut self, t: Ty, ps: &[u32], map: &HashMap<u32, Ty>) -> Ty {
        if !self.mentions_params(t, ps) {
            return t;
        }
        match t {
            Ty::Param(p) => map.get(&p).copied().unwrap_or(Ty::Unknown),
            Ty::Ref(r) => {
                let (mutable, pointee) = self.composites.refs[r];
                let pointee = self.subst(pointee, ps, map);
                self.ref_of(mutable, pointee)
            }
            Ty::Enum(i) => {
                let Some((g, args)) = self.enums[i as usize].generic.clone() else {
                    return t;
                };
                let args: Vec<Ty> = args.into_iter().map(|a| self.subst(a, ps, map)).collect();
                if args.iter().any(|a| a.is_opaque()) {
                    return Ty::Unknown;
                }
                self.instantiate(g, args).map_or(Ty::Unknown, Ty::Enum)
            }
            Ty::Tuple(id) => {
                let slots = self.composites.tuples[id].clone();
                let slots = slots.iter().map(|&s| self.subst(s, ps, map)).collect();
                Ty::Tuple(self.tuple_type(slots))
            }
            Ty::Slice(i) | Ty::Iter(i) | Ty::Set(i) => {
                let element = self.subst(self.composites.elems[i], ps, map);
                let id = self.composites.elems.id(element);
                match t {
                    Ty::Slice(_) => Ty::Slice(id),
                    Ty::Iter(_) => Ty::Iter(id),
                    _ => Ty::Set(id),
                }
            }
            Ty::Array(i) => {
                let (element, length) = self.composites.arrays[i];
                let element = self.subst(element, ps, map);
                Ty::Array(self.composites.arrays.id((element, length)))
            }
            Ty::Union(u) => {
                let (set, ok) = (
                    self.unions[u as usize].set.clone(),
                    self.unions[u as usize].ok,
                );
                let ok = self.subst(ok, ps, map);
                Ty::Union(self.union(set, ok))
            }
            Ty::List(l) => {
                let el = self.composites.elems[l];
                if matches!(el, Ty::Tuple(_)) {
                    let item = self.type_item(el);
                    return match self.subst_iterator_item(item, ps, map) {
                        Some(item) => self.list_of_tuple(item),
                        None => self.list_of(Ty::Unknown),
                    };
                }
                let el = self.subst(el, ps, map);
                self.list_of(el)
            }
            Ty::Map(m) => {
                let (k, v) = self.composites.maps[m];
                let item =
                    Some(self.type_item(v)).filter(|item| matches!(item, IteratorItem::Tuple(..)));
                let tuple = item.and_then(|item| self.subst_iterator_item(item, ps, map));
                let (k, v) = (self.subst(k, ps, map), self.subst(v.erased(), ps, map));
                self.map_of(k, v, tuple)
            }
            Ty::Struct(i) => {
                let def = &self.structs[i as usize];
                if def.args.is_empty() {
                    return t;
                }
                let (name, args) = (def.name.clone(), def.args.clone());
                let args: Vec<Ty> = args.into_iter().map(|a| self.subst(a, ps, map)).collect();
                if args.iter().any(|a| a.is_opaque()) {
                    return Ty::Unknown;
                }
                self.struct_instance(&name, args)
                    .map_or(Ty::Unknown, Ty::Struct)
            }
            Ty::Func(f) => {
                let mut def = self.fn_tys[f as usize].clone();
                for ty in &mut def.params {
                    *ty = self.subst(*ty, ps, map);
                }
                for item in &mut def.items {
                    *item = item.and_then(|item| self.subst_iterator_item(item, ps, map));
                }
                def.ret = self.subst(def.ret, ps, map);
                self.intern_fn(def)
            }
            _ => t,
        }
    }

    /// The capability type a resolved type name denotes (see
    /// `std_authority`).
    fn std_cap_type(&self, n: &SyntaxNode, text: &str) -> Option<Ty> {
        let name = self.std_authority(n, text)?;
        if name == "Caps" {
            return Some(Ty::Caps);
        }
        Cap::from_name(name).map(Ty::Cap)
    }

    /// Resolve a written path (`User`, `u.User`, `u.Color.Red`) to its table
    /// key: an import alias of the scope module becomes the target module's
    /// prefix, and in another module's tree a bare name it declares gets
    /// its prefix. Anything else is returned as written.
    fn canon(&self, text: &str) -> String {
        let m = self.scope_mod();
        // Only an alias expansion writes `package.module.Name`.
        if let Some((t, name)) = self.pkg.member(m, text) {
            if text.matches('.').count() > 1 {
                return self.qualify(t, name);
            }
        }
        if let Some((head, rest)) = text.split_once('.') {
            if let Some(&t) = self.pkg.mods[m].aliases.get(head) {
                if self.cur.is_some() || self.lookup(head).is_none() {
                    return self.qualify(t, rest);
                }
            }
            return text.to_string();
        }
        if m != self.me && self.pkg.item(m, text).is_some() {
            return self.qualify(m, text);
        }
        text.to_string()
    }

    fn qualify(&self, t: usize, rest: &str) -> String {
        if t == self.me {
            rest.to_string()
        } else {
            format!("{}.{rest}", self.pkg.mods[t].id)
        }
    }

    /// The module an alias names in the checked module, when no local
    /// binding shadows it.
    fn module_alias(&self, name: &str) -> Option<usize> {
        if self.cur.is_some() || self.lookup(name).is_some() {
            return None;
        }
        self.pkg.mods[self.me].aliases.get(name).copied()
    }

    /// `alias.member` in the checked module: the member must be an item of
    /// the module (E0308) visible here (E1505). Returns the member's key.
    fn module_member(&mut self, t: usize, tok: &SyntaxToken) -> Option<String> {
        let name = tok.text();
        let Some(item) = self.pkg.item(t, name) else {
            let candidates: Vec<String> = self.pkg.mods[t]
                .root
                .children()
                .filter(|i| self.pkg.visible(self.me, t, vis_of(i)))
                .filter_map(|i| crate::modules::item_name(&i))
                .map(|t| t.text().to_string())
                .collect();
            let best = closest(name, candidates.iter().map(String::as_str));
            let d = Diagnostic::error(
                "E0308",
                format!("module `{}` has no item `{name}`", self.pkg.mods[t].id),
                tspan(tok),
            );
            let d = with_suggestion(d, tok, best);
            self.say(d);
            return None;
        };
        let vis = vis_of(&item);
        if !self.pkg.visible(self.me, t, vis) {
            let d = Diagnostic::error("E1505", format!("`{name}` is not visible here"), tspan(tok))
                .with_note(self.pkg.hidden_note(t, vis));
            self.say(d);
        }
        Some(self.qualify(t, name))
    }

    /// Check a written multi-segment path whose head is a module alias
    /// (types and patterns). Returns false when the path is not resolved.
    fn check_qualified(&mut self, path: &SyntaxNode) -> bool {
        let toks: Vec<SyntaxToken> = path
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == K::IDENT)
            .collect();
        let [head, member, ..] = toks.as_slice() else {
            return true;
        };
        let Some(t) = self.module_alias(head.text()) else {
            return true;
        };
        self.module_member(t, member).is_some()
    }

    /// E1508: a type in an item's signature less visible than the item.
    fn leaks(&mut self, root: &SyntaxNode) {
        fn rank(v: Vis) -> u8 {
            match v {
                Vis::Private => 0,
                Vis::Pkg => 1,
                Vis::Pub => 2,
            }
        }
        let min = |a: Vis, b: Vis| if rank(a) <= rank(b) { a } else { b };
        // (item visibility, type nodes of its signature)
        let mut sigs: Vec<(Vis, Vec<SyntaxNode>, Vec<String>)> = Vec::new();
        // Names bound by an item's own generic parameter list.
        let generics = |n: &SyntaxNode| -> Vec<String> {
            child(n, K::GENERIC_PARAMS)
                .into_iter()
                .flat_map(|g| g.children().filter(|c| c.kind() == K::GENERIC_PARAM))
                .filter_map(|p| first_token(&p, K::IDENT).map(|t| t.text().to_string()))
                .collect()
        };
        let types_of = |n: &SyntaxNode| -> Vec<SyntaxNode> {
            n.children().filter(|c| c.kind().is_type()).collect()
        };
        let fn_types = |f: &SyntaxNode| -> Vec<SyntaxNode> {
            let mut out = Vec::new();
            if let Some(l) = child(f, K::PARAM_LIST) {
                for p in l.children() {
                    out.extend(types_of(&p));
                }
            }
            if let Some(r) = child(f, K::RET_TYPE) {
                out.extend(types_of(&r));
            }
            out
        };
        for item in root.children() {
            let vis = vis_of(&item);
            match item.kind() {
                K::FN_DECL => sigs.push((vis, fn_types(&item), generics(&item))),
                K::IMPL_DECL => {
                    for list in item.children().filter(|c| c.kind() == K::ITEM_LIST) {
                        for f in list.children().filter(|c| c.kind() == K::FN_DECL) {
                            let mut g = generics(&item);
                            g.extend(generics(&f));
                            sigs.push((vis_of(&f), fn_types(&f), g));
                        }
                    }
                }
                K::STRUCT_DECL => {
                    for f in child(&item, K::FIELD_LIST)
                        .into_iter()
                        .flat_map(|l| l.children().filter(|c| c.kind() == K::FIELD))
                    {
                        sigs.push((min(vis, vis_of(&f)), types_of(&f), generics(&item)));
                    }
                }
                K::ENUM_DECL | K::ERROR_DECL => {
                    for f in item.descendants().filter(|c| c.kind() == K::FIELD) {
                        sigs.push((vis, types_of(&f), generics(&item)));
                    }
                }
                K::TYPE_ALIAS | K::CONST_DECL => sigs.push((vis, types_of(&item), generics(&item))),
                _ => {}
            }
        }
        for (vis, tys, bound) in sigs {
            if vis == Vis::Private {
                continue;
            }
            for t in tys {
                for pt in t.descendants().filter(|d| d.kind() == K::PATH_TYPE) {
                    let Some(path) = child(&pt, K::PATH) else {
                        continue;
                    };
                    let text = path.text().to_string();
                    let text = text.split('<').next().unwrap_or("").trim().to_string();
                    if bound.contains(&text) {
                        continue;
                    }
                    let Some((m, tvis)) = self.type_vis(&text) else {
                        continue;
                    };
                    if rank(tvis) >= rank(vis) {
                        continue;
                    }
                    let what = match tvis {
                        Vis::Private => "private".to_string(),
                        _ => format!("`pub(pkg)` (package `{}`)", self.pkg.mods[m].package),
                    };
                    let item = if vis == Vis::Pub {
                        "`pub`"
                    } else {
                        "`pub(pkg)`"
                    };
                    self.diags.push(
                        Diagnostic::error(
                            "E1508",
                            format!("type `{text}` is {what} but appears in a {item} signature"),
                            span(&pt),
                        )
                        .with_note("a type in an item's signature must be at least as visible as the item, so its users can name it (spec §15)"),
                    );
                }
            }
        }
    }

    /// The declaring module and visibility of the item a written type
    /// path names, when it names an item of a package module.
    fn type_vis(&self, text: &str) -> Option<(usize, Vis)> {
        let key = self.canon(text);
        if !key.contains('.') {
            return Some((self.me, vis_of(&self.pkg.item(self.me, &key)?)));
        }
        let (prefix, name) = key.rsplit_once('.')?;
        let m = self.pkg.mods.iter().position(|x| x.id == prefix)?;
        Some((m, vis_of(&self.pkg.item(m, name)?)))
    }

    /// Whether `name` is an import's name in the checked module.
    fn is_module_name(&self, name: &str) -> bool {
        let m = &self.pkg.mods[self.me];
        m.aliases.contains_key(name) || m.std_aliases.iter().any(|(a, _)| a == name)
    }

    /// `alias.f` as a callee: the resolved name of the imported function.
    fn module_callee(&self, c: &SyntaxNode) -> Option<String> {
        if c.kind() != K::FIELD_EXPR {
            return None;
        }
        let head = c.children().find(|x| is_expr(x.kind()))?;
        let t = self.module_alias(single_ident(&head)?.text())?;
        let name = first_token(c, K::IDENT)?;
        let item = self.pkg.item(t, name.text())?;
        if !self.pkg.visible(self.me, t, vis_of(&item)) {
            return None;
        }
        let key = self.qualify(t, name.text());
        self.fns.contains_key(&key).then_some(key)
    }

    fn prelude(&mut self) {
        // The prelude, unless the file declares a name of its own.
        let prelude = self.prelude_root.clone();
        for item in prelude.children().filter(|c| c.kind() == K::ENUM_DECL) {
            let Some(name) = first_token(&item, K::IDENT) else {
                continue;
            };
            if !self.items.contains_key(name.text()) {
                self.add_generic(name.text().to_string(), None, &item);
            }
        }
    }

    fn collect_names(&mut self, root: &SyntaxNode) {
        for item in root.children() {
            let name = match item.kind() {
                K::FN_DECL
                | K::STRUCT_DECL
                | K::ENUM_DECL
                | K::ERROR_DECL
                | K::TRAIT_DECL
                | K::CONST_DECL
                | K::TYPE_ALIAS
                | K::DISTINCT_DECL => first_token(&item, K::IDENT),
                K::IMPORT => crate::modules::import_parts(&item).map(|(_, alias)| alias),
                _ => None,
            };
            let Some(name) = name else { continue };
            if item.kind() == K::IMPORT && self.cur.is_some() {
                continue;
            }
            let text = self.key(name.text());
            if let Some(prev) = self.items.get(&text) {
                self.diags.push(
                    Diagnostic::error(
                        "E0302",
                        format!("`{text}` is defined more than once"),
                        tspan(&name),
                    )
                    .with_label(prev.clone(), "first defined here")
                    .with_note("Mobius has no overloading: one name per scope (spec §3)"),
                );
                continue;
            }
            self.items.insert(text.clone(), tspan(&name));
            if item.kind() == K::TYPE_ALIAS
                && child(&item, K::GENERIC_PARAMS).is_none()
                && first_token(&item, K::IN_KW).is_none()
            {
                if let Some(target) = item.children().find(|t| t.kind().is_type()) {
                    self.transparent_aliases.insert(text, target);
                }
                continue;
            }
            if item.kind() == K::DISTINCT_DECL {
                let Some(base) = item.children().find(|t| t.kind().is_type()) else {
                    continue;
                };
                if let Some(Ty::Int(i)) = single_ident(&base)
                    .and_then(|t| prim(t.text()))
                    .filter(|t| !matches!(t, Ty::Int(Int::I128 | Int::U128)))
                {
                    let id = self.distinct_names.len() as u32;
                    let module = &self.pkg.mods[self.scope_mod()].id;
                    let display = if module == "." {
                        name.text().to_string()
                    } else {
                        format!("{module}.{}", name.text())
                    };
                    self.distinct_names.push(display);
                    self.distinct_types.insert(text, Ty::Distinct(id, i));
                } else {
                    self.diags.push(Diagnostic::error(
                        "E0401",
                        "a distinct type requires a built-in integer representation of at most 64 bits",
                        span(&base),
                    ));
                }
                continue;
            }
            if item.kind() == K::STRUCT_DECL && child(&item, K::GENERIC_PARAMS).is_some() {
                let params = own_generics(&item);
                self.generic_structs.insert(
                    text.clone(),
                    GenericStruct {
                        decl: item.clone(),
                        params,
                        module: self.scope_mod(),
                    },
                );
            }
            if item.kind() == K::STRUCT_DECL && child(&item, K::GENERIC_PARAMS).is_none() {
                self.struct_ids
                    .insert(text.clone(), self.structs.len() as u32);
                self.structs.push(StructDef {
                    name: text.clone(),
                    args: Vec::new(),
                    fields: Vec::new(),
                    module: self.scope_mod(),
                });
            }
            if matches!(item.kind(), K::ENUM_DECL | K::ERROR_DECL) {
                if item.kind() == K::ENUM_DECL && child(&item, K::GENERIC_PARAMS).is_some() {
                    self.add_generic(text, self.here(tspan(&name)), &item);
                } else if child(&item, K::GENERIC_PARAMS).is_none() {
                    self.enum_ids.insert(text.clone(), self.enums.len() as u32);
                    self.enums.push(EnumDef {
                        display: text.clone(),
                        name: text,
                        name_span: self.here(tspan(&name)),
                        cases: Vec::new(),
                        generic: None,
                        error_set: item.kind() == K::ERROR_DECL,
                        foreign: self.cur.is_some(),
                    });
                }
            }
        }
    }

    fn collect_types(&mut self, root: &SyntaxNode) {
        // Signatures and field types may name any struct of the file. Enum
        // and error cases come first: an error union's sets need them.
        let items: Vec<SyntaxNode> = root
            .children()
            .filter(|i| matches!(i.kind(), K::ENUM_DECL | K::ERROR_DECL))
            .chain(
                root.children()
                    .filter(|i| !matches!(i.kind(), K::ENUM_DECL | K::ERROR_DECL)),
            )
            .collect();
        for item in items {
            if item.kind() == K::IMPL_DECL {
                self.method_field_clash(root, &item);
            }
            let Some(name) = first_token(&item, K::IDENT) else {
                continue;
            };
            let key = self.key(name.text());
            match item.kind() {
                K::FN_DECL if !self.fns.contains_key(&key) => {
                    let sig = self.signature(&item);
                    self.fns.insert(key, sig);
                }
                K::STRUCT_DECL => {
                    if self.items.get(&key) != Some(&tspan(&name)) {
                        continue;
                    }
                    if let Some(&id) = self.struct_ids.get(&key) {
                        self.structs[id as usize].fields = self.struct_fields(&item, None);
                    } else if self.cur.is_none() {
                        // A generic struct's instances report nothing, so
                        // its field types are checked here, once.
                        let params = own_generics(&item);
                        let saved = std::mem::replace(
                            &mut self.env,
                            params.into_iter().map(|p| (p, Ty::Unknown)).collect(),
                        );
                        self.declaring = true;
                        self.struct_fields(&item, None);
                        self.declaring = false;
                        self.env = saved;
                    }
                }
                K::ENUM_DECL | K::ERROR_DECL => {
                    if self.items.get(&key) != Some(&tspan(&name)) {
                        continue;
                    }
                    if let Some(&id) = self.enum_ids.get(&key) {
                        self.enums[id as usize].cases = self.enum_cases(&item, true, None);
                    } else if let Some(&g) = self.generic_ids.get(&key) {
                        // Report repeated cases once, on the declaration.
                        let params = self.generics[g as usize].params.clone();
                        let saved = std::mem::replace(
                            &mut self.env,
                            params.into_iter().map(|p| (p, Ty::Unknown)).collect(),
                        );
                        self.enum_cases(&item, true, None);
                        self.env = saved;
                    }
                }
                _ => {}
            }
        }
    }

    /// A struct's fields, with types lowered under `self.env`: E0302 for a
    /// repeated field name.
    /// `over` takes what is too large, which is reported here without it.
    fn struct_fields(&mut self, decl: &SyntaxNode, mut over: Option<&mut Over>) -> Vec<Field> {
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut fields = Vec::new();
        let Some(list) = child(decl, K::FIELD_LIST) else {
            return fields;
        };
        for f in list.children().filter(|c| c.kind() == K::FIELD) {
            let Some(name) = first_token(&f, K::IDENT) else {
                continue;
            };
            let text = name.text().to_string();
            if let Some(prev) = seen.get(&text) {
                self.diags.push(
                    Diagnostic::error(
                        "E0302",
                        format!("field `{text}` is declared more than once"),
                        tspan(&name),
                    )
                    .with_label(prev.clone(), "first declared here"),
                );
                continue;
            }
            seen.insert(text.clone(), tspan(&name));
            let tnode = f.children().find(|c| c.kind().is_type());
            let ty =
                (tnode.as_ref()).map_or(Ty::Unknown, |t| self.lower_to(t, over.as_deref_mut()));
            let hint = tnode.as_ref().map_or(Hint::None, |t| self.type_hints(t));
            let tuple = (tnode.as_ref())
                .map(|t| self.item_to(t, over.as_deref_mut()))
                .filter(|item| matches!(item, IteratorItem::Tuple(..)));
            let written = tnode.map_or(Whole::UNKNOWN, |t| self.whole(&t));
            fields.push(Field {
                hint,
                tuple,
                name: text,
                ty,
                written,
                has_default: first_token(&f, K::EQ).is_some(),
                vis: vis_of(&f),
            });
        }
        fields
    }

    /// Register a generic enum declaration.
    fn add_generic(&mut self, name: String, name_span: Option<Span>, decl: &SyntaxNode) {
        let params: Vec<String> = child(decl, K::GENERIC_PARAMS)
            .into_iter()
            .flat_map(|g| g.children().filter(|c| c.kind() == K::GENERIC_PARAM))
            .filter_map(|p| first_token(&p, K::IDENT).map(|t| t.text().to_string()))
            .collect();
        let cases = child(decl, K::CASE_LIST)
            .into_iter()
            .flat_map(|l| l.children().filter(|c| c.kind() == K::CASE))
            .filter_map(|c| {
                let name = first_token(&c, K::IDENT)?.text().to_string();
                let fields = child(&c, K::FIELD_LIST)
                    .into_iter()
                    .flat_map(|fl| fl.children().filter(|f| f.kind() == K::FIELD))
                    .map(|f| {
                        let name = first_token(&f, K::IDENT)
                            .map_or_else(String::new, |t| t.text().to_string());
                        let param = f.children().find(|c| c.kind().is_type()).and_then(|t| {
                            let text = t.text().to_string();
                            (t.kind() == K::PATH_TYPE)
                                .then(|| params.iter().position(|p| p == text.trim()))
                                .flatten()
                        });
                        (name, param)
                    })
                    .collect();
                Some((name, fields))
            })
            .collect();
        self.generic_ids
            .insert(name.clone(), self.generics.len() as u32);
        self.generics.push(GenericEnum {
            name,
            name_span,
            params,
            decl: decl.clone(),
            cases,
            module: self.cur,
        });
    }

    /// The instance of generic enum `g` with type arguments `args` for the
    /// type of a value, which is unknown over a limit.
    fn instantiate(&mut self, g: u32, args: Vec<Ty>) -> Option<u32> {
        self.build_enum(g, args, &mut Over::default())
    }

    /// The instance of generic enum `g` with type arguments `args`, created
    /// on first use. None when instances nest too deep.
    fn build_enum(&mut self, g: u32, args: Vec<Ty>, over: &mut Over) -> Option<u32> {
        let args: Vec<Ty> = args.into_iter().map(Ty::erased).collect();
        if let Some(&id) = self.instances.get(&(g, args.clone())) {
            return Some(id);
        }
        if self.depth >= MAX_INSTANCE_DEPTH || self.instance_count >= MAX_INSTANCES {
            over.enums(self.instance_count >= MAX_INSTANCES);
            return None;
        }
        self.instance_count += 1;
        let def = &self.generics[g as usize];
        let (name, name_span, decl) = (def.name.clone(), def.name_span.clone(), def.decl.clone());
        let module = def.module;
        let env = def.params.iter().cloned().zip(args.clone()).collect();
        let id = self.enums.len() as u32;
        self.enums.push(EnumDef {
            display: self.instance_name(&name, &args),
            name,
            name_span,
            cases: Vec::new(),
            generic: Some((g, args.clone())),
            error_set: false,
            foreign: module.is_some(),
        });
        self.instances.insert((g, args), id);
        let saved = std::mem::replace(&mut self.env, env);
        self.depth += 1;
        // What is reported while a generic struct is built is discarded.
        let inside = self.struct_depth > 0;
        let cases = match module {
            Some(m) => {
                let saved_cur = self.cur.replace(m);
                let (cases, _) =
                    self.with_discarded_diagnostics(|c| c.enum_cases(&decl, false, Some(over)));
                self.cur = saved_cur;
                cases
            }
            None => self.enum_cases(&decl, false, inside.then_some(over)),
        };
        self.depth -= 1;
        self.env = saved;
        self.enums[id as usize].cases = cases;
        Some(id)
    }

    /// Follow plain aliases in their declaring modules to a supported type.
    /// Match native alias depth limits.
    fn aliased_type(&mut self, n: &SyntaxNode) -> Option<Ty> {
        if builtin_from_alias(n) {
            return None;
        }
        let mut node = n.clone();
        let mut scope = self.scope_mod();
        let mut imported = None;
        for depth in 0..=33 {
            if node.kind() != K::PATH_TYPE || (depth > 0 && child(&node, K::GENERIC_ARGS).is_some())
            {
                return None;
            }
            let parts = path_idents(&node);
            let (module, name) = match parts.as_slice() {
                [name] => (scope, name),
                [alias, name] => {
                    let &module = self.pkg.mods[scope].aliases.get(alias.text())?;
                    if depth == 0 {
                        imported = Some((module, name.clone()));
                    }
                    (module, name)
                }
                [.., name] => {
                    let written: Vec<&str> = parts.iter().map(|t| t.text()).collect();
                    let (module, _) = self.pkg.member(scope, &written.join("."))?;
                    (module, name)
                }
                [] => return None,
            };
            let key = self.qualify(module, name.text());
            let ty = self.distinct_types.get(&key).copied().or_else(|| {
                (depth > 0)
                    .then(|| self.struct_ids.get(&key).copied().map(Ty::Struct))
                    .flatten()
            });
            if let Some(ty) = ty {
                if let Some((module, name)) = imported {
                    if self.cur.is_none() {
                        self.module_member(module, &name)?;
                    }
                }
                if child(n, K::GENERIC_ARGS).is_some() {
                    return Some(Ty::Unknown);
                }
                return Some(ty);
            }
            node = self.transparent_aliases.get(&key)?.clone();
            scope = module;
        }
        None
    }

    /// Resolve a type written in the source: the M1 core types, the file's
    /// non-generic structs and enums, and instances of generic enums whose
    /// arguments are all known. This is the part of the type that values are
    /// compared with.
    fn lower(&mut self, n: &SyntaxNode) -> Ty {
        self.lower_to(n, None)
    }

    /// `lower`, where `over` takes what is too large in place of a report.
    fn lower_to(&mut self, n: &SyntaxNode, over: Option<&mut Over>) -> Ty {
        // The arguments of an instance are compared types already.
        if !self.env.is_empty() && n.kind() == K::PATH_TYPE && !from_alias(n) {
            if let Some(t) = self.type_arg(n.text().to_string().trim()) {
                return t;
            }
        }
        let whole = self.whole(n);
        let (ty, found) = self.compared(whole);
        self.pass_over(n, found, over);
        ty
    }

    /// Run `f` on the expansion of `n`. What is wrong with the expansion,
    /// such as an argument that makes the alias's target invalid, is
    /// reported at `n`.
    fn in_expansion<T>(&mut self, n: &SyntaxNode, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.expanding.replace(span(n));
        let value = f(self);
        self.expanding = outer;
        value
    }

    /// The whole type that `n` stands for, as a part of another or as
    /// `whole` gives it.
    fn lower_node(&mut self, n: &SyntaxNode) -> Whole {
        #[cfg(test)]
        types::STEPS.set(types::STEPS.get() + 1);
        match n.kind() {
            K::REF_TYPE | K::SLICE_TYPE | K::ARRAY_TYPE | K::TUPLE_TYPE => {
                self.lower_composite(n, false)
            }
            K::PATH_TYPE => {
                // Another module's types are checked with that module, and
                // an expansion's where they are written.
                if self.cur.is_none() && !detached(n) {
                    self.check_type_args(n);
                }
                let text = child(n, K::PATH).map_or_else(String::new, |p| p.text().to_string());
                let text = text.trim();
                // In an alias it has no meaning, and is an error there.
                if text == "Self" && !from_alias(n) {
                    // Use the declaring impl for both signature collection and body checking.
                    if let Some(owner) = self
                        .pkg
                        .origin(n)
                        .ancestors()
                        .find(|a| a.kind() == K::FN_DECL)
                        .and_then(|f| f.parent())
                        .filter(|list| list.kind() == K::ITEM_LIST)
                        .and_then(|list| list.parent())
                        .filter(|imp| first_token(imp, K::FOR_KW).is_none())
                        .and_then(|imp| self.concrete_impl_owner(&imp))
                    {
                        return Ty::Struct(owner).into();
                    }
                }
                if let Some(t) = self.bound_name(n, text) {
                    return self.whole_of(t);
                }
                if let Some(ty) = self.aliased_type(n) {
                    return ty.into();
                }
                if let Some(t) = self.std_list(n, text) {
                    return t;
                }
                if self.cur.is_none() && !detached(n) {
                    if let Some(p) = child(n, K::PATH) {
                        if !self.check_qualified(&p) {
                            return Whole::UNKNOWN;
                        }
                    }
                }
                let before = self.found;
                let alias = self.alias_use(n);
                // While declarations are read, their types are not known yet.
                let keep = !self.declaring;
                if let Some(&ty) = (alias.as_ref().filter(|_| keep))
                    .and_then(|alias| self.composites.aliases.get(alias))
                {
                    return ty;
                }
                let expanded = self.pkg.expand(n);
                if expanded != *n {
                    // The expansion is not in the source, so check the
                    // module members written here.
                    if self.cur.is_none() && !detached(n) {
                        for t in n.descendants().filter(|t| t.kind() == K::PATH_TYPE) {
                            if let Some(path) = child(&t, K::PATH) {
                                self.check_qualified(&path);
                            }
                        }
                    }
                    // What an argument names is found faster without it.
                    if let Some(alias) = alias {
                        let [errors, warnings] = [0, 1].map(|i| self.found[i] > before[i]);
                        let start = self.diags.len();
                        let ty = self.in_expansion(n, |c| c.whole(&expanded));
                        // What is wrong in an argument is said there alone.
                        for d in self.diags.split_off(start) {
                            let error = d.severity == Severity::Error;
                            if errors || warnings && !error {
                                self.reported.remove(&(d.code, d.span));
                            } else {
                                self.diags.push(d);
                            }
                        }
                        if keep && self.found == before {
                            self.composites.aliases.insert(alias, ty);
                        }
                        return ty;
                    }
                }
                let text = &*self.canon(text);
                // A built-in named by another module's alias, whatever this
                // module declares.
                let builtin = builtin_from_alias(n);
                if let Some(ga) = child(n, K::GENERIC_ARGS) {
                    if let Some(t) = self.std_map(&ga, text) {
                        return t;
                    }
                    if matches!(text, "Set" | "Iter")
                        && (builtin || self.prelude_name_unshadowed(text))
                    {
                        if let Some(t) = self.std_items(&ga, text) {
                            return t;
                        }
                    }
                    if !builtin && self.generic_structs.contains_key(text) {
                        let args: Vec<Whole> = ga
                            .children()
                            .filter(|c| c.kind().is_type())
                            .map(|a| self.lower_node(&a))
                            .collect();
                        if self.declaring {
                            return Whole::UNKNOWN;
                        }
                        if self.generic_structs[text].params.len() != args.len() {
                            return Whole::UNKNOWN;
                        }
                        return self.whole_generic(Generic::Struct(text.into()), args);
                    }
                    let Some(&g) = self.generic_ids.get(text).filter(|&&g| {
                        !builtin
                            || self.generics[g as usize].decl.ancestors().last().as_ref()
                                == Some(&self.prelude_root)
                    }) else {
                        return Whole::UNKNOWN;
                    };
                    let args: Vec<Whole> = ga
                        .children()
                        .filter(|c| c.kind().is_type())
                        .map(|a| self.lower_node(&a))
                        .collect();
                    if args.len() != self.generics[g as usize].params.len() {
                        return Whole::UNKNOWN;
                    }
                    if self.declaring {
                        return Whole::UNKNOWN;
                    }
                    return self.whole_generic(Generic::Enum(g), args);
                }
                // Resolve declarations before the prelude: a module's
                // `struct String` is distinct from std String. `canon`
                // keeps that choice in the declaring module's scope.
                self.struct_ids
                    .get(text)
                    .filter(|_| !builtin)
                    .map(|&i| Ty::Struct(i))
                    .or_else(|| {
                        let id = self.enum_ids.get(text).filter(|_| !builtin);
                        id.map(|&i| Ty::Enum(i))
                    })
                    .or_else(|| prim(text))
                    .or_else(|| self.std_cap_type(n, text))
                    .unwrap_or(Ty::Unknown)
                    .into()
            }
            K::ERROR_UNION_TYPE => self.lower_union(n),
            K::FN_TYPE => {
                let params: Vec<SyntaxNode> = n.children().filter(|c| c.kind().is_type()).collect();
                let params = params.iter().map(|t| self.lower_item(t)).collect();
                let written_ret =
                    child(n, K::RET_TYPE).and_then(|r| r.children().find(|c| c.kind().is_type()));
                let ret = match child(n, K::RET_TYPE) {
                    Some(_) => written_ret
                        .as_ref()
                        .map_or(Whole::UNKNOWN, |t| self.lower_node(t)),
                    None => Ty::Void.into(),
                };
                let escaping = first_token(n, K::ESCAPING_KW).is_some();
                self.whole_fn(params, ret, escaping)
            }
            _ => Whole::UNKNOWN,
        }
    }

    /// The type of a written parameter, binding or return type: `lower`,
    /// except that `&T` and `&mut T` are references. No other place holds
    /// a reference type yet.
    fn lower_written(&mut self, n: &SyntaxNode) -> Ty {
        let ty = self.lower(n);
        let whole = self.whole(n);
        let n = &self.pkg.expand(n);
        if ty != Ty::Unknown || n.kind() != K::REF_TYPE {
            return ty;
        }
        if self.refers_to_view(whole) {
            return self.ref_of(true, Ty::Str);
        }
        let Some(inner) = n.children().find(|c| c.kind().is_type()) else {
            return ty;
        };
        let pointee = self.named_pointee(&inner);
        self.ref_of(first_token(n, K::AMP_MUT).is_some(), pointee)
    }

    /// The pointee of `&T` when `T` is a plain name: a type parameter,
    /// primitive, distinct type, struct or enum, or a number through
    /// aliases. It only looks the name up, so writing `&T` reports nothing
    /// about `T`. Anything else, including generic arguments and another
    /// path or alias, is unknown.
    fn named_pointee(&mut self, n: &SyntaxNode) -> Ty {
        if n.kind() != K::PATH_TYPE || child(n, K::GENERIC_ARGS).is_some() {
            return Ty::Unknown;
        }
        let Some(path) = child(n, K::PATH) else {
            return Ty::Unknown;
        };
        let text = path.text().to_string();
        let text = text.trim();
        let number = |c: &Self| {
            let path: Vec<String> = text.split('.').map(|p| p.trim().to_string()).collect();
            c.scalar_named(&path)
                .filter(|t| matches!(t, Ty::Int(_) | Ty::F64))
        };
        if text.contains('.') {
            return number(self).unwrap_or(Ty::Unknown);
        }
        if let Some(t) = self.bound_name(n, text) {
            return t;
        }
        let number = number(self);
        let key = self.qualify(self.scope_mod(), text);
        if let Some(&t) = self.distinct_types.get(&key) {
            return t;
        }
        let text = self.canon(text);
        self.struct_ids
            .get(&text)
            .map(|&i| Ty::Struct(i))
            .or_else(|| self.enum_ids.get(&text).map(|&i| Ty::Enum(i)))
            .or_else(|| prim(&text))
            .or_else(|| self.std_cap_type(n, &text))
            .or(number)
            .unwrap_or(Ty::Unknown)
    }

    fn ungroup_union_payload(t: SyntaxNode) -> SyntaxNode {
        let inner: Vec<SyntaxNode> = t.children().filter(|c| c.kind().is_type()).collect();
        match inner.as_slice() {
            [i] if t.kind() == K::TUPLE_TYPE && first_token(&t, K::COMMA).is_none() => i.clone(),
            _ => t,
        }
    }

    /// `E!T`, `A | B!T` or `!T` (§8.1, §8.2). Each set must be an error
    /// set (E0401), and the sets of a union must not share a case name
    /// (E0801).
    fn lower_union(&mut self, n: &SyntaxNode) -> Whole {
        let bang = first_token(n, K::BANG).map(|t| tspan(&t).start);
        let mut sets: Vec<SyntaxNode> = Vec::new();
        let mut ok = None;
        for c in n.children().filter(|c| c.kind().is_type()) {
            if bang.is_some_and(|b| span(&c).start > b) {
                ok = Some(c);
            } else {
                sets.push(c);
            }
        }
        // `(FsError!i32)`: a parenthesized type is the type inside.
        let ok = ok.map(Self::ungroup_union_payload);
        let ok = match ok {
            Some(t) => {
                let ty = self.lower_node(&t);
                match self.no_success_type(ty) {
                    Some(what) => {
                        let d = Diagnostic::error(
                            "E0401",
                            format!(
                                "mismatched types: the success type after `!` is {what} ({})",
                                self.tn(ty)
                            ),
                            span(&t),
                        )
                        .with_note(
                            "an error union's success type must not be an error set or another error union; list every set before `!`: `A | B!T` (spec §8.2)",
                        );
                        self.report_once(&t, d);
                        Whole::UNKNOWN
                    }
                    None => ty,
                }
            }
            None => Whole::UNKNOWN,
        };
        let mut ids: Vec<u32> = Vec::new();
        let mut known = true;
        for t in &sets {
            // In an expansion only `bound_name` finds a parameter around it.
            let text = t.text().to_string();
            if self.bound_name(t, text.trim()).is_none()
                && self.alias_target(t, self.scope_mod()).is_some()
            {
                known = false;
                self.alias_before_bang(t);
                continue;
            }
            match self.lower(t) {
                Ty::Enum(id) if self.enums[id as usize].error_set => {
                    if ids.contains(&id) {
                        self.duplicate_set(t, id);
                    } else {
                        ids.push(id);
                    }
                }
                Ty::Unknown | Ty::Ref(_) => known = false,
                other => {
                    let found = self.tn(other).to_string();
                    self.not_an_error_set(t, &found);
                    known = false;
                }
            }
        }
        // E0801: one case name in two sets of the union.
        let mut owner: HashMap<String, u32> = HashMap::new();
        for &id in &ids {
            for c in self.enums[id as usize].cases.iter() {
                if let Some(&prev) = owner.get(&c.name) {
                    let (a, b) = (
                        self.enums[prev as usize].name.clone(),
                        self.enums[id as usize].name.clone(),
                    );
                    let mut d = Diagnostic::error(
                        "E0801",
                        format!("error sets `{a}` and `{b}` both have a case `{}`", c.name),
                        span(n),
                    )
                    .with_note("the sets of an error union must not share case names (spec §8.1)");
                    for at in [&self.enums[prev as usize], &self.enums[id as usize]]
                        .iter()
                        .filter_map(|d| d.cases.iter().find(|x| x.name == c.name))
                        .filter_map(|x| x.name_span.clone())
                        .collect::<Vec<_>>()
                    {
                        d = d.with_label(at, "declared here");
                    }
                    self.report_once(n, d);
                    known = false;
                    break;
                }
                owner.insert(c.name.clone(), id);
            }
        }
        ids.sort_unstable();
        let set = (known && bang.is_some() && !sets.is_empty()).then_some(ids);
        self.whole_union(set, ok)
    }

    /// W0801: a set listed twice in one union, with a fix removing the
    /// repeat and the `|` before it.
    fn duplicate_set(&mut self, t: &SyntaxNode, id: u32) {
        let mut start = span(t).start;
        let mut prev = t.prev_sibling_or_token();
        while let Some(x) = prev {
            start = u32::from(x.text_range().start()) as usize;
            if x.kind() == K::PIPE {
                // Take the space before `|` too.
                let mut before = x.prev_sibling_or_token();
                while let Some(w) = before.filter(|w| w.kind().is_trivia()) {
                    start = u32::from(w.text_range().start()) as usize;
                    before = w.prev_sibling_or_token();
                }
                break;
            }
            prev = x.prev_sibling_or_token();
        }
        let name = self.enums[id as usize].name.clone();
        let d = Diagnostic::warning(
            "W0801",
            format!("error set `{name}` is listed more than once"),
            span(t),
        )
        .with_fix(
            "remove the repeated set",
            Applicability::MachineApplicable,
            vec![Edit {
                span: start..span(t).end,
                replacement: String::new(),
            }],
        );
        self.report_once(t, d);
    }

    /// E0401 for a type alias before `!`: the sets must be named directly.
    fn alias_before_bang(&mut self, t: &SyntaxNode) {
        let Some(path) = child(t, K::PATH) else {
            return;
        };
        let name = path.text().to_string().trim().to_string();
        let Some(root) = t.ancestors().last() else {
            return;
        };
        let Some((written, module)) = self.alias_target(t, self.scope_mod()) else {
            return;
        };
        // Another module's target may not resolve where `t` is.
        let target =
            (module == self.scope_mod()).then(|| written.text().to_string().trim().to_string());
        // Offer the inlining only when the alias ends, through any number
        // of aliases, at an error set.
        let mut cur = target.clone();
        let mut ok = false;
        for _ in 0..32 {
            let Some(n) = cur.take() else { break };
            if self
                .enum_ids
                .get(&n)
                .is_some_and(|&i| self.enums[i as usize].error_set)
            {
                ok = true;
                break;
            }
            cur = root
                .children()
                .find(|i| {
                    i.kind() == K::TYPE_ALIAS
                        && first_token(i, K::IDENT).is_some_and(|x| x.text() == n)
                })
                .and_then(|a| a.children().find(|c| c.kind().is_type()))
                .map(|c| c.text().to_string().trim().to_string());
        }
        let target = target.filter(|_| ok);
        let mut d = Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected an error set before `!`, found type alias `{name}`"
            ),
            span(t),
        )
        .with_note("list the error sets themselves before `!` (spec §8.1)");
        if let Some(target) = target {
            d = d.with_fix(
                format!("inline the alias: `{target}`"),
                Applicability::MaybeIncorrect,
                vec![Edit {
                    span: span(t),
                    replacement: target,
                }],
            );
        }
        self.report_once(t, d);
    }

    /// Why a `!T` value cannot become a union with the named sets `want`.
    fn unknown_set_note(&self, want: &[u32]) -> String {
        let shown = want
            .iter()
            .map(|&s| self.enums[s as usize].name.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        format!(
            "the error set is not known: the inferred set of `!T` is not computed yet, so its errors may lie outside `{shown}`; give the callee a named set, or handle the error with `catch` or `match` (spec §8.2, §8.3)"
        )
    }

    /// `have` is a borrowed `String` where `&str`, or an error union that
    /// succeeds with `&str`, is expected (§4.3).
    fn string_as_str(&self, want: Ty, have: Ty) -> bool {
        let want = match want {
            Ty::Union(u) => self.unions[u as usize].ok,
            t => t,
        };
        (want, have) == (Ty::Str, Ty::String)
    }

    /// The union with error set `set` and success type `ok`.
    fn union(&mut self, set: Option<Vec<u32>>, ok: Ty) -> u32 {
        self.union_id(set, ok.erased())
    }

    fn union_id(&mut self, set: Option<Vec<u32>>, ok: Ty) -> u32 {
        let def = UnionDef { set, ok };
        if let Some(&u) = self.union_ids.get(&def) {
            return u;
        }
        let u = self.unions.len() as u32;
        self.unions.push(def.clone());
        self.union_ids.insert(def, u);
        u
    }

    /// The enum standing for union `u` in patterns: case 0 is `ok` with the
    /// success type, then `error.Case` for every case of its sets, or a
    /// single `error e` when the set is not known.
    fn union_enum(&mut self, u: u32) -> u32 {
        if let Some(&id) = self.union_enums.get(&u) {
            return id;
        }
        let def = self.unions[u as usize].clone();
        let mut cases = vec![EnumCase {
            name: "ok".into(),
            name_span: None,
            payload: vec![def.ok],
            written: vec![def.ok.into()],
            fields: vec!["value".into()],
        }];
        match &def.set {
            Some(set) => {
                for &s in set {
                    for c in self.enums[s as usize].cases.iter() {
                        cases.push(EnumCase {
                            name: format!("error.{}", c.name),
                            name_span: c.name_span.clone(),
                            payload: c.payload.clone(),
                            written: c.written.clone(),
                            fields: c.fields.clone(),
                        });
                    }
                }
            }
            None => cases.push(EnumCase {
                name: "error e".into(),
                name_span: None,
                payload: Vec::new(),
                written: Vec::new(),
                fields: Vec::new(),
            }),
        }
        let id = self.enums.len() as u32;
        let display = self.tn(Ty::Union(u));
        self.enums.push(EnumDef {
            name: display.clone(),
            display,
            name_span: None,
            cases,
            generic: None,
            error_set: false,
            foreign: false,
        });
        self.union_enums.insert(u, id);
        id
    }

    /// The type of the error held by union `u`: its set when it has exactly
    /// one, otherwise not known here.
    fn error_ty(&self, u: u32) -> Ty {
        match self.unions[u as usize].set.as_deref() {
            Some([s]) => Ty::Enum(*s),
            _ => Ty::Unknown,
        }
    }

    /// Whether `found` may be used where `expected` is required (§4.2,
    /// §8.2): besides `fits`, a union takes a value of its success type
    /// (wrapped as success), a value of one of its error sets (an error
    /// return) or a union whose sets are a subset of its own.
    fn fits(&self, expected: Ty, found: Ty) -> bool {
        match (expected, found) {
            (_, Ty::Unknown | Ty::Never) | (Ty::Unknown, _) => {}
            // A type parameter fits only itself.
            (Ty::Param(_), Ty::Ref(_)) => {}
            // `&mut` against `&` is left to the access checks. A value where
            // a reference is wanted may come from a place that is not typed
            // as a reference yet, so only its type is compared.
            (Ty::Ref(_), _) => {
                let (want, have) = (self.deref_ty(expected), self.deref_ty(found));
                // `&String` coerces to `&str` (§4.3); a `str` value where
                // `&String` is written is not reported.
                return self.fits(want, have)
                    || self.string_as_str(want, have)
                    || matches!((want, have), (Ty::String, Ty::Str));
            }
            // Copy out of a reference. Moving a value out of one is E0702,
            // which the ownership checks report.
            (_, Ty::Ref(_)) => {
                let have = self.deref_ty(found);
                return self.fits(expected, have) || self.string_as_str(expected, have);
            }
            _ => {}
        }
        // Two lists fit when their elements do, so a list of `Env` is not
        // a list of `Fs`.
        if let (Ty::List(a), Ty::List(b)) = (expected, found) {
            let borrows = |list| matches!(self.composites.elems[list], Ty::Ref(_));
            // A list of borrows is not one of values.
            let owned = borrows(b) && !borrows(a);
            let (a, b) = (self.element(a), self.element(b));
            return (!owned || a == Ty::Unknown) && (a == b || self.fits(a, b));
        }
        if let (Ty::Map(a), Ty::Map(b)) = (expected, found) {
            let ((ak, av), (bk, bv)) = (self.entry(a), self.entry(b));
            return self.fits(ak, bk) && self.fits(av, bv);
        }
        if fits(expected, found) {
            return true;
        }
        if let (Ty::Func(a), Ty::Func(b)) = (expected, found) {
            let (a, b) = (&self.fn_tys[a as usize], &self.fn_tys[b as usize]);
            // Parameters are invariant; the result may coerce (`never`, a
            // set into a wider union).
            return a.params.len() == b.params.len()
                && !a.needs_exclusive(b)
                && a.params
                    .iter()
                    .zip(&b.params)
                    .all(|(&x, &y)| self.fits(x, y) && self.fits(y, x))
                && self.fits(a.ret, b.ret);
        }
        let Ty::Union(u) = expected else {
            return false;
        };
        let def = &self.unions[u as usize];
        match found {
            Ty::Union(v) => {
                let other = &self.unions[v as usize];
                self.fits(def.ok, other.ok)
                    && match (&def.set, &other.set) {
                        (Some(a), Some(b)) => b.iter().all(|s| a.contains(s)),
                        // An inferred set may hold errors outside a named one.
                        (Some(_), None) => false,
                        _ => true,
                    }
            }
            Ty::Enum(id) if self.enums[id as usize].error_set => {
                def.set.as_ref().is_none_or(|s| s.contains(&id)) || self.fits(def.ok, found)
            }
            _ => self.fits(def.ok, found),
        }
    }

    /// The compatibility summary keeps known parts through unknown arms.
    /// The inferred result still uses the conservative unknown fallback.
    fn join_branches(&mut self, a: Ty, b: Ty, retain_known: bool) -> Option<Ty> {
        match (a, b) {
            (Ty::List(a), Ty::List(b)) => {
                if a == b {
                    return Some(Ty::List(a));
                }
                let item = self.join_branches(self.element(a), self.element(b), retain_known)?;
                Some(self.list_of(item))
            }
            (Ty::Unknown | Ty::Ref(_), t) | (t, Ty::Unknown | Ty::Ref(_))
                if retain_known && !matches!(t, Ty::Param(_) | Ty::Never) =>
            {
                Some(t)
            }
            (Ty::List(_), Ty::Never) => Some(a),
            (Ty::Never, Ty::List(_)) => Some(b),
            (Ty::List(_), Ty::Unknown | Ty::Ref(_)) | (Ty::Unknown | Ty::Ref(_), Ty::List(_)) => {
                Some(Ty::Unknown)
            }
            (Ty::List(_), _) | (_, Ty::List(_)) => None,
            _ => join(a, b),
        }
    }

    /// Advance both the inferred result and the known compatibility summary.
    /// On a mismatch, return the earlier type to use in the diagnostic.
    fn join_branch_value(&mut self, known: &mut Ty, inferred: Ty, value: Ty) -> Result<Ty, Ty> {
        let joined = self.join_branches(inferred, value, false).ok_or(inferred)?;
        let compatible = self.join_branches(*known, value, true);
        if compatible.is_none() && (matches!(*known, Ty::List(_)) || matches!(value, Ty::List(_))) {
            return Err(*known);
        }
        *known = compatible.unwrap_or(*known);
        Ok(joined)
    }

    /// Push `d` unless the same code was already reported at its span, and
    /// never for a node of the prelude, whose spans are not in the file.
    fn report_once(&mut self, at: &SyntaxNode, mut d: Diagnostic) {
        if at.ancestors().last().as_ref() == Some(&self.prelude_root) {
            return;
        }
        if let Some(written) = self.expanding.as_ref().filter(|_| detached(at)) {
            d.span = written.clone();
            d.labels.clear();
            d.fixes.clear();
        }
        self.say(d);
    }

    /// Push `d` unless the same code was already reported at its span.
    fn say(&mut self, d: Diagnostic) {
        self.found[usize::from(d.severity != Severity::Error)] += 1;
        if self.reported.insert((d.code, d.span.clone())) {
            self.diags.push(d);
        }
    }

    /// An enum's cases, with payload types lowered under `self.env`.
    /// `report`: E0302 for a repeated case name.
    /// `over` is as in `struct_fields`.
    fn enum_cases(
        &mut self,
        decl: &SyntaxNode,
        report: bool,
        mut over: Option<&mut Over>,
    ) -> Vec<EnumCase> {
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut cases = Vec::new();
        // Both enum and error declarations use CASE_LIST + CASE.
        let Some(list) = child(decl, K::CASE_LIST) else {
            return cases;
        };
        // The prelude is not part of the file: its spans mean nothing there.
        let has_spans =
            self.cur.is_none() && decl.ancestors().last() != Some(self.prelude_root.clone());
        for case_node in list.children().filter(|c| c.kind() == K::CASE) {
            let Some(name_tok) = first_token(&case_node, K::IDENT) else {
                continue;
            };
            let text = name_tok.text().to_string();
            if let Some(prev) = seen.get(&text) {
                if !report {
                    continue;
                }
                self.diags.push(
                    Diagnostic::error(
                        "E0302",
                        format!("case `{text}` is declared more than once"),
                        tspan(&name_tok),
                    )
                    .with_label(prev.clone(), "first declared here"),
                );
                continue;
            }
            seen.insert(text.clone(), tspan(&name_tok));

            // Collect payload field types from the optional FIELD_LIST.
            let nodes: Vec<SyntaxNode> = case_node
                .children()
                .find(|c| c.kind() == K::FIELD_LIST)
                .map_or(Vec::new(), |fl| {
                    fl.children().filter(|f| f.kind() == K::FIELD).collect()
                });
            let payload: Vec<Ty> = nodes
                .iter()
                .map(|f| {
                    f.children()
                        .find(|c| c.kind().is_type())
                        .map_or(Ty::Unknown, |t| self.lower_to(&t, over.as_deref_mut()))
                })
                .collect();
            let written = (nodes.iter())
                .map(|f| {
                    let t = f.children().find(|c| c.kind().is_type());
                    t.map_or(Whole::UNKNOWN, |t| self.whole(&t))
                })
                .collect();
            let fields = nodes
                .iter()
                .map(|f| {
                    first_token(f, K::IDENT).map_or_else(String::new, |t| t.text().to_string())
                })
                .collect();

            cases.push(EnumCase {
                name: text,
                name_span: has_spans.then(|| tspan(&name_tok)),
                payload,
                written,
                fields,
            });
        }
        cases
    }

    fn union_type_name(&self, id: u32, payload: &str) -> String {
        let set = self.unions[id as usize]
            .set
            .as_ref()
            .map_or_else(String::new, |s| {
                s.iter()
                    .map(|&i| self.enums[i as usize].name.clone())
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
        format!("{set}!{payload}")
    }

    /// `&pointee`, or unknown when the pointee is or has no type of its
    /// own yet. A reference to a reference is one reference.
    fn ref_of(&mut self, mutable: bool, pointee: Ty) -> Ty {
        let pointee = self.deref_ty(pointee);
        if matches!(pointee, Ty::Unknown | Ty::Never | Ty::Void | Ty::IntLit) {
            return Ty::Unknown;
        }
        self.reference(mutable, pointee)
    }

    /// The type of `&value` or `&mut value`. It is unknown for a slice,
    /// which is not typed yet (a range index has its element's type), and
    /// for a list literal, whose integers have not taken their width.
    fn borrow_ty(&mut self, mutable: bool, pointee: Ty, value: &SyntaxNode) -> Ty {
        if self.is_slice_or_untyped_list(value) {
            return Ty::Unknown;
        }
        self.ref_of(mutable, pointee)
    }

    /// Whether a result of `value` is a range index or a list literal with
    /// an integer literal in it, directly or in an enum case.
    fn is_slice_or_untyped_list(&self, value: &SyntaxNode) -> bool {
        let mut results = Vec::new();
        tails(value, &mut results);
        results.iter().any(|result| {
            let result = Self::ungroup_expr(result);
            match result.kind() {
                K::INDEX_EXPR => result.children().any(|c| c.kind() == K::RANGE_EXPR),
                K::LIST_EXPR => result
                    .descendants()
                    .any(|d| mobius_syntax::integer_literal(&d).is_some()),
                _ => self
                    .inferred_cases
                    .get(&span(&result))
                    .is_some_and(|built| {
                        built
                            .args
                            .iter()
                            .any(|(.., arg)| self.is_slice_or_untyped_list(arg))
                    }),
            }
        })
    }

    /// The pointee of a reference; any other type as it is.
    fn deref_ty(&self, t: Ty) -> Ty {
        match t {
            Ty::Ref(r) => self.composites.refs[r].1,
            t => t,
        }
    }

    /// The name of an instance of the generic type `name`.
    fn instance_name(&self, name: &str, args: &[Ty]) -> String {
        let mut out = format!("{name}<");
        self.write_tns(args, &mut out);
        out.push('>');
        cut_type_name(out)
    }

    fn write_tns(&self, ts: &[Ty], out: &mut String) {
        for (i, &t) in ts.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.write_tn(t, out);
        }
    }

    /// Appends the name of `t`, until `out` is over `MAX_TYPE_NAME`. Each
    /// type writes before it recurses, so this bounds the walk too.
    fn write_tn(&self, t: Ty, out: &mut String) {
        if out.len() > MAX_TYPE_NAME {
            return;
        }
        match t {
            Ty::Ref(r) => {
                let (mutable, pointee) = self.composites.refs[r];
                out.push_str(if mutable { "&mut " } else { "&" });
                self.write_tn(pointee, out);
            }
            Ty::Param(p) => out.push_str(&self.tparams[p as usize].1),
            Ty::List(l) => {
                out.push_str("List<");
                self.write_tn(self.composites.elems[l], out);
                out.push('>');
            }
            Ty::Slice(i) => {
                out.push_str("[]");
                self.write_tn(self.composites.elems[i], out);
            }
            Ty::Iter(i) | Ty::Set(i) => {
                let set = matches!(t, Ty::Set(_));
                out.push_str(if set { "Set<" } else { "Iter<" });
                self.write_tn(self.composites.elems[i], out);
                out.push('>');
            }
            Ty::Array(i) => {
                let (element, length) = self.composites.arrays[i];
                match length {
                    Some(n) => out.push_str(&format!("[{n}]")),
                    None => out.push_str("[_]"),
                }
                self.write_tn(element, out);
            }
            Ty::Tuple(id) => {
                let slots = &self.composites.tuples[id];
                out.push('(');
                self.write_tns(slots, out);
                out.push_str(if slots.len() == 1 { ",)" } else { ")" });
            }
            Ty::Map(m) => {
                let (k, v) = self.composites.maps[m];
                out.push_str("Map<");
                self.write_tns(&[k, v], out);
                out.push('>');
            }
            Ty::Struct(i) if self.struct_display.contains_key(&i) => {
                out.push_str(&self.struct_display[&i]);
            }
            Ty::Struct(i) => out.push_str(&self.structs[i as usize].name),
            Ty::Enum(i) => out.push_str(&self.enums[i as usize].display),
            Ty::Distinct(i, _) => out.push_str(&self.distinct_names[i as usize]),
            Ty::Union(u) => {
                out.push_str(&self.union_type_name(u, ""));
                self.write_tn(self.unions[u as usize].ok, out);
            }
            Ty::Func(f) => {
                let def = &self.fn_tys[f as usize];
                if def.escaping {
                    out.push_str("escaping ");
                }
                out.push_str("fn(");
                self.write_tns(&def.params, out);
                out.push(')');
                if def.ret != Ty::Void {
                    out.push(' ');
                    self.write_tn(def.ret, out);
                }
            }
            Ty::Generic(i) => {
                let (generic, args) = &self.composites.generics[i];
                out.push_str(match generic {
                    Generic::Sequence => "List",
                    Generic::Struct(name) => name,
                    Generic::Enum(g) => &self.generics[*g as usize].name,
                });
                out.push('<');
                self.write_tns(args, out);
                out.push('>');
            }
            t => out.push_str(t.name()),
        }
    }

    /// The function type `fn(params) ret`, interned.
    fn fn_ty(&mut self, params: Vec<Ty>, ret: Ty, escaping: bool) -> Ty {
        self.intern_fn(FnTy {
            params,
            items: Vec::new(),
            ret,
            ret_access: None,
            escaping,
        })
    }

    fn intern_fn(&mut self, mut def: FnTy) -> Ty {
        for ty in def.params.iter_mut().chain([&mut def.ret]) {
            *ty = ty.erased();
        }
        self.fn_id(def)
    }

    fn fn_id(&mut self, mut def: FnTy) -> Ty {
        def.ret_access = def.ret_access.or(self.result_access(def.ret));
        if def.items.iter().all(Option::is_none) {
            def.items.clear();
        }
        if let Some(&id) = self.fn_ty_ids.get(&def) {
            return Ty::Func(id);
        }
        let id = self.fn_tys.len() as u32;
        self.fn_tys.push(def.clone());
        self.fn_ty_ids.insert(def, id);
        Ty::Func(id)
    }

    /// The type of the named function `name` used as a value: every
    /// parameter, defaults included, in order (§3).
    fn fn_value(&mut self, name: &str) -> Ty {
        let Some(sig) = self.fns.get(name) else {
            return Ty::Unknown;
        };
        let (mut params, mut ret) = (sig.params.clone(), sig.ret);
        let ret_access = sig.result.access(self);
        let items = sig
            .param_references
            .iter()
            .zip(&params)
            .map(|(reference, &ty)| match reference {
                Some(ReferenceExpectation::Direct {
                    target: Some((BorrowAccess::Exclusive, pointee)),
                    ..
                }) => Some(IteratorItem::Value(
                    if ty.is_opaque() { *pointee } else { ty },
                    Some(BorrowAccess::Exclusive),
                )),
                _ => None,
            })
            .collect();
        let mut all = params.clone();
        all.push(ret);
        let foreign = self.foreign_params(&all);
        if !foreign.is_empty() {
            let none = HashMap::new();
            for p in params.iter_mut() {
                *p = self.subst(*p, &foreign, &none);
            }
            ret = self.subst(ret, &foreign, &none);
        }
        self.intern_fn(FnTy {
            params,
            items,
            ret,
            ret_access,
            escaping: false,
        })
    }

    /// Check every written type and type name in an expression, whether or
    /// not anything lowers it: unknown names (E0308), type argument counts
    /// (E0309), the sets of an error union (E0401) and borrows in storage
    /// (E0703). No instance is built.
    fn check_types(&mut self, root: &SyntaxNode) {
        for n in root.descendants() {
            self.skip_discarded_args(&n);
        }
        for n in root.descendants() {
            self.check_written(&n);
            self.check_type_args(&n);
            self.check_stored_args(&n);
            match n.kind() {
                K::FIELD => self.check_stored_field(&n),
                K::CONST_DECL => self.check_const(&n),
                K::BREAK_EXPR | K::CONTINUE_EXPR => self.check_jump(&n),
                K::PATH_TYPE => self.check_type_name(&n),
                K::ERROR_UNION_TYPE => self.check_union_sets(&n),
                _ => {}
            }
        }
        self.check_self_scope(root);
    }

    fn check_self_scope(&mut self, root: &SyntaxNode) {
        for token in root
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == K::SELF_TYPE_KW)
        {
            let method = token.parent().and_then(|n| {
                n.ancestors().find(|a| {
                    matches!(
                        a.kind(),
                        K::FN_DECL
                            | K::IMPL_DECL
                            | K::TRAIT_DECL
                            | K::STRUCT_DECL
                            | K::ENUM_DECL
                            | K::ERROR_DECL
                            | K::TYPE_ALIAS
                    )
                })
            });
            let in_method = method
                .filter(|f| f.kind() == K::FN_DECL)
                .and_then(|f| f.parent())
                .filter(|list| list.kind() == K::ITEM_LIST)
                .and_then(|list| list.parent())
                .is_some_and(|owner| matches!(owner.kind(), K::IMPL_DECL | K::TRAIT_DECL));
            if !in_method {
                self.diags.push(Diagnostic::error(
                    "E0308",
                    "`Self` is only available in functions declared in an impl or trait",
                    tspan(&token),
                ));
            }
        }
    }

    /// Whether the single name `name`, written at `n`, is a type, a trait or
    /// anything else declared or built in.
    fn known_type_name(&self, n: &SyntaxNode, name: &str) -> bool {
        prim(name).is_some()
            || self.items.contains_key(name)
            || STD_TYPES.contains(&name)
            || self.generic_ids.contains_key(name)
            || n.ancestors()
                .any(|a| own_generics(&a).iter().any(|g| g == name))
            || n.parent().is_some_and(|p| p.kind() == K::GENERIC_ARGS)
                && comptime_binding(n, name).is_some()
            || names_trait(n) && (BUILTIN_TRAITS.contains(&name) || AUTHORITY_TYPES.contains(&name))
    }

    /// Whether a locally declared type named at `n` is refused: as the type
    /// of a parameter, result, binding, cast or field, outside the arguments
    /// of anything but a generic enum. Local declarations are not typed yet.
    fn local_type_is_refused(&self, n: &SyntaxNode) -> bool {
        for a in n.ancestors().skip(1) {
            if a.kind() == K::GENERIC_ARGS {
                let base = a.parent().and_then(|p| child(&p, K::PATH));
                let name = base.map(|b| b.text().to_string());
                if !name.is_some_and(|n| self.generic_ids.contains_key(n.trim())) {
                    return false;
                }
            } else if !a.kind().is_type() {
                return matches!(
                    a.kind(),
                    K::PARAM | K::RET_TYPE | K::LET_STMT | K::VAR_STMT | K::CAST_EXPR | K::FIELD
                );
            }
        }
        false
    }

    /// E0308 for a written type name that nothing declares.
    fn check_type_name(&mut self, n: &SyntaxNode) {
        let Some(path) = child(n, K::PATH) else {
            return;
        };
        // `Self` has its own scope check.
        if first_token(&path, K::SELF_TYPE_KW).is_some() {
            return;
        }
        let parts = path_idents(n);
        let Some(head) = parts.first() else { return };
        let name = head.text();
        let lone_argument = parts.len() == 1
            && child(n, K::GENERIC_ARGS).is_none()
            && n.parent().is_some_and(|p| p.kind() == K::GENERIC_ARGS);
        let mut names_local = false;
        if lone_argument && n.ancestors().any(|a| a.kind() == K::COMPTIME_EXPR) {
            let names = self
                .declared_names
                .take()
                .unwrap_or_else(|| DeclaredNames::new(&self.pkg.mods[self.me].root));
            let around = names.around(n, name);
            names_local = around.iter().any(|d| {
                d.text_range().contains_range(n.text_range())
                    || d.parent().is_some_and(|p| p.kind() != K::SOURCE_FILE)
            });
            let refused = self.refuses_comptime_let(n, name, &around, &names);
            self.declared_names = Some(names);
            match refused {
                Some(true) => {
                    self.refuse_local_argument(n, head);
                    return;
                }
                Some(false) => return,
                None => {}
            }
        }
        if self.type_only_argument(n) && self.names_comptime_value(n, &parts) {
            let at = tspan(parts.last().unwrap_or(head));
            if self.reported.insert(("E0308", at.clone())) {
                self.diags.push(Diagnostic::error(
                    "E0308",
                    format!(
                        "expected a type argument, found compile-time value `{}`",
                        path.text().to_string().trim()
                    ),
                    at,
                ));
            }
            return;
        }
        if let Some(member) = parts.get(1) {
            if let Some(&t) = self.pkg.mods[self.me].aliases.get(name) {
                // Visibility is checked where the type is used.
                if self.pkg.item(t, member.text()).is_none() {
                    self.module_member(t, member);
                }
                return;
            }
            if let Some(module) = self.std_alias(name) {
                // The other std modules' types are not listed yet.
                if std_io_members(module).is_some_and(|m| !m.contains(&member.text())) {
                    let message = format!("module `std.{module}` has no item `{}`", member.text());
                    if self.reported.insert(("E0308", tspan(member))) {
                        self.diags
                            .push(Diagnostic::error("E0308", message, tspan(member)));
                    }
                }
                return;
            }
            // `prev.State` names the previous build's type (§12.5).
            if name == "prev" {
                return;
            }
        }
        if self.known_type_name(n, name)
            || declared_locally(n, name) && !self.local_type_is_refused(n)
        {
            return;
        }
        if names_local {
            self.refuse_local_argument(n, head);
            return;
        }
        if !self.reported.insert(("E0308", tspan(head))) {
            return;
        }
        let mut d = Diagnostic::error(
            "E0308",
            format!("cannot find type `{name}` in this scope"),
            tspan(head),
        );
        let len = name.chars().count();
        let limit = if len < 4 { 1 } else { (len / 3).max(2) };
        let best = PRIM_NAMES
            .iter()
            .copied()
            .chain(STD_TYPES.iter().copied())
            .chain(
                self.items
                    .keys()
                    .filter(|k| !k.contains('.'))
                    .map(String::as_str),
            )
            .map(|c| (edit_distance(name, c), c))
            .filter(|&(d, _)| d <= limit)
            .min()
            .map(|(_, c)| c.to_string())
            // The first part of a qualified name is a module, not a type.
            .filter(|_| parts.len() == 1);
        if let Some(best) = best {
            d = d.with_fix(
                format!("did you mean `{best}`?"),
                Applicability::MaybeIncorrect,
                vec![Edit {
                    span: tspan(head),
                    replacement: best,
                }],
            );
        }
        self.diags.push(d);
    }

    /// E0315 for a generic argument that names a local declaration but is not
    /// one [`Self::is_literal_argument`] accepts.
    fn refuse_local_argument(&mut self, n: &SyntaxNode, name: &SyntaxToken) {
        let d = Diagnostic::error(
            "E0315",
            format!("`{}` cannot be used as a generic argument here", name.text()),
            tspan(name),
        )
        .with_note(
            "a local variable is accepted only for a `comptime` value parameter of a declared generic type, written in the type annotation of a `let` or `var`",
        )
        .with_note(
            "an earlier `let` (not `var`) in the same `comptime` block must give it a literal of the parameter's type, within its range, and nothing else in scope may declare its name or the name of that type",
        );
        self.report_once(n, d);
    }

    /// Whether the argument `n` is refused, when a `let` or `var` in a
    /// compile-time block declares its name. None leaves it to the ordinary
    /// checks: no such declaration, or the name is that of a type.
    fn refuses_comptime_let(
        &self,
        n: &SyntaxNode,
        name: &str,
        around: &[&SyntaxNode],
        names: &DeclaredNames,
    ) -> Option<bool> {
        around
            .iter()
            .filter(|d| matches!(d.kind(), K::LET_STMT | K::VAR_STMT))
            .find(|d| d.ancestors().any(|a| a.kind() == K::COMPTIME_EXPR))?;
        if let Some(param) = self.value_parameter(n) {
            return Some(!self.is_literal_argument(n, name, around, names, &param));
        }
        // A constant or a module of the same name does not stand in for it.
        let names_value = around.iter().any(|d| d.kind() == K::CONST_DECL)
            || self.is_module_name(name)
            || comptime_binding(n, name).is_some_and(|b| first_token(&b, K::COMPTIME_KW).is_some());
        names_value.then_some(true)
    }

    /// Whether `name`, written as the argument `n` for `param`, can only be a
    /// scalar literal of the right type. `around` holds the declarations of
    /// `name` around `n`.
    fn is_literal_argument(
        &self,
        n: &SyntaxNode,
        name: &str,
        around: &[&SyntaxNode],
        names: &DeclaredNames,
        param: &SyntaxNode,
    ) -> bool {
        let [binding] = around else { return false };
        let Some(block) = argument_block(n) else {
            return false;
        };
        let Some(owner) = n
            .parent()
            .and_then(|args| path_idents(&args.parent()?).into_iter().next())
        else {
            return false;
        };
        let [declared] = names.around(n, owner.text())[..] else {
            return false;
        };
        binding.kind() == K::LET_STMT
            && binding.parent().as_ref() == Some(&block)
            // The pattern is the name alone, without `var`.
            && child(binding, K::IDENT_PAT)
                .and_then(|p| single_ident(&p))
                .is_some_and(|t| t.text() == name)
            && prim(name).is_none()
            && !STD_TYPES.contains(&name)
            && !self.items.contains_key(name)
            && !self.generic_ids.contains_key(name)
            && declared.parent().is_some_and(|p| p.kind() == K::SOURCE_FILE)
            && self.literal_comptime_argument(binding, param)
    }

    /// Accept only scalar literals with a proven type and no runtime dependencies.
    fn literal_comptime_argument(&self, binding: &SyntaxNode, param: &SyntaxNode) -> bool {
        let primitive = |ty: &SyntaxNode| {
            let token = single_ident(ty)?;
            let name = token.text();
            let root = ty.ancestors().last()?;
            let module = self.pkg.mods.iter().position(|m| m.root == root)?;
            if self.pkg.item(module, name).is_some()
                || ty
                    .ancestors()
                    .any(|a| own_generics(&a).iter().any(|g| g == name))
                || declared_locally(ty, name)
            {
                return None;
            }
            prim(name)
        };
        let Some(want) = param
            .children()
            .find(|t| t.kind().is_type())
            .as_ref()
            .and_then(primitive)
        else {
            return false;
        };
        let declared = binding.children().find(|t| t.kind().is_type());
        if declared
            .as_ref()
            .is_some_and(|t| primitive(t) != Some(want))
        {
            return false;
        }
        let Some(init) = binding.children().find(|e| is_expr(e.kind())) else {
            return false;
        };
        let init = Self::ungroup_expr(&init);
        match want {
            Ty::Int(i) => (declared.is_some() || i == Int::I64) && literal_fits(i, Some(init)),
            Ty::Bool | Ty::Char | Ty::F64 => {
                init.kind() == K::LITERAL
                    && init.first_token().is_some_and(|t| match t.kind() {
                        K::TRUE_KW | K::FALSE_KW => want == Ty::Bool,
                        K::CHAR => want == Ty::Char,
                        K::FLOAT => want == Ty::F64,
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    fn names_comptime_value(&self, n: &SyntaxNode, parts: &[SyntaxToken]) -> bool {
        match parts {
            [head] => {
                let name = head.text();
                let item = self.pkg.item(self.me, name);
                // A type of the same name may be what the argument refers to.
                !PRIM_NAMES.contains(&name)
                    && !STD_TYPES.contains(&name)
                    && !self.generic_ids.contains_key(name)
                    && !declared_locally(n, name)
                    && !n.ancestors().any(|a| {
                        generic_params(&a).is_some_and(|g| {
                            g.children().any(|p| {
                                first_token(&p, K::COMPTIME_KW).is_none()
                                    && first_token(&p, K::IDENT).is_some_and(|t| t.text() == name)
                            })
                        })
                    })
                    && item.as_ref().is_none_or(|i| i.kind() == K::CONST_DECL)
                    && comptime_binding(n, name)
                        .or(item)
                        .is_some_and(|b| is_comptime_value(&b))
            }
            [head, member] => self.pkg.mods[self.me]
                .aliases
                .get(head.text())
                .and_then(|&module| {
                    let item = self.pkg.item(module, member.text())?;
                    self.pkg
                        .visible(self.me, module, vis_of(&item))
                        .then_some(item)
                })
                .is_some_and(|i| i.kind() == K::CONST_DECL && is_comptime_value(&i)),
            _ => false,
        }
    }

    /// The compile-time value parameter that the argument `n` fills, of a
    /// declared generic type or of a function named directly.
    fn value_parameter(&self, n: &SyntaxNode) -> Option<SyntaxNode> {
        let args = n.parent().filter(|a| a.kind() == K::GENERIC_ARGS)?;
        let owner = args.parent()?;
        let written = self.applied_name(&owner)?;
        let written = written.trim();
        let decl = match owner.kind() {
            K::PATH_TYPE => {
                let key = self.canon(written);
                match self.generic_structs.get(&key) {
                    Some(g) => g.decl.clone(),
                    None => {
                        let id = *self.generic_ids.get(&key)?;
                        self.generics[id as usize].decl.clone()
                    }
                }
            }
            K::PATH_EXPR => self
                .pkg
                .item(self.me, written)
                .filter(|item| item.kind() == K::FN_DECL)?,
            _ => return None,
        };
        let index = args
            .children()
            .filter(|c| c.kind().is_type())
            .position(|c| c == *n)?;
        generic_params(&decl)?.children().nth(index).filter(|p| {
            first_token(p, K::COMPTIME_KW).is_some()
                && p.children()
                    .find(|t| t.kind().is_type())
                    .is_some_and(|t| t.text().to_string().trim() != "type")
        })
    }

    /// Whether this direct argument belongs to a type parameter of a
    /// resolved enum, or to a built-in collection's type parameter.
    fn type_only_argument(&self, n: &SyntaxNode) -> bool {
        let Some(args) = n.parent().filter(|a| a.kind() == K::GENERIC_ARGS) else {
            return false;
        };
        let Some(owner) = args.parent().filter(|p| p.kind() == K::PATH_TYPE) else {
            return false;
        };
        let Some(path) = child(&owner, K::PATH) else {
            return false;
        };
        let written = path.text().to_string();
        let written = written.trim();
        if owner
            .ancestors()
            .any(|a| own_generics(&a).iter().any(|g| g == written))
            || declared_locally(&owner, written)
        {
            return false;
        }
        let name = self.canon(written);
        if let Some(&g) = self.generic_ids.get(&name) {
            let index = args
                .children()
                .filter(|c| c.kind().is_type())
                .position(|c| c == *n);
            return index
                .and_then(|i| {
                    child(&self.generics[g as usize].decl, K::GENERIC_PARAMS)?
                        .children()
                        .nth(i)
                })
                .is_some_and(|p| first_token(&p, K::COMPTIME_KW).is_none());
        }
        matches!(written, "List" | "Set" | "Map") && self.prelude_name_unshadowed(written)
    }

    /// E0401 for each set of an error union that is not an error set. A
    /// union that was lowered has reported its sets already.
    fn check_union_sets(&mut self, n: &SyntaxNode) {
        let Some(bang) = first_token(n, K::BANG).map(|t| tspan(&t).start) else {
            return;
        };
        for t in n
            .children()
            .filter(|c| c.kind().is_type() && span(c).start < bang)
        {
            let written = t.text().to_string().trim().to_string();
            match t.kind() {
                K::SLICE_TYPE | K::ARRAY_TYPE | K::FN_TYPE => self.not_an_error_set(&t, &written),
                K::PATH_TYPE => {
                    if let Some(args) = child(&t, K::GENERIC_ARGS) {
                        let Some(path) = child(&t, K::PATH) else {
                            continue;
                        };
                        let name = self.canon(path.text().to_string().trim());
                        let found = args.children().filter(|c| c.kind().is_type()).count();
                        // A wrong count is E0309 alone.
                        if self.declared_arity(&name, found) == Some(found) {
                            self.not_an_error_set(&t, &written);
                        }
                    } else if let Some(owner) =
                        t.ancestors().find(|a| own_generics(a).contains(&written))
                    {
                        // A type's own parameter may stand for an error set.
                        if matches!(owner.kind(), K::FN_DECL | K::IMPL_DECL) {
                            self.not_an_error_set(&t, &written);
                        }
                    } else if self.alias_target(&t, self.scope_mod()).is_some() {
                        self.alias_before_bang(&t);
                    } else {
                        // A plain name, so lowering it builds no instance.
                        match self.lower(&t) {
                            Ty::Enum(id) if self.enums[id as usize].error_set => {}
                            Ty::Unknown | Ty::Ref(_) => {}
                            other => {
                                let found = self.tn(other).to_string();
                                self.not_an_error_set(&t, &found);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn not_an_error_set(&mut self, t: &SyntaxNode, found: &str) {
        let d = Diagnostic::error(
            "E0401",
            format!("mismatched types: expected an error set before `!`, found {found}"),
            span(t),
        )
        .with_note("an error set is declared with `error Name { ... }` (spec §8.1)");
        self.report_once(t, d);
    }

    /// E0309 when `n` names a type with the wrong number of type arguments.
    fn check_type_args(&mut self, n: &SyntaxNode) {
        let args = child(n, K::GENERIC_ARGS);
        // A bare name is wrong only for a generic alias, in a type.
        if args.is_none() && n.kind() != K::PATH_TYPE {
            return;
        }
        let Some(written) = self.applied_name(n) else {
            return;
        };
        let written = written.trim();
        let found = args.as_ref().map_or(0, |args| {
            args.children().filter(|c| c.kind().is_type()).count()
        });
        let alias = self.alias_named(n, written, self.scope_mod());
        let (name, want) = match alias {
            Some((target, _)) => {
                let params = target.parent().map_or(0, |p| own_generics(&p).len());
                (written.to_string(), params)
            }
            None if args.is_some() => {
                let name = self.canon(written);
                let Some(want) = self.declared_arity(&name, found) else {
                    return;
                };
                (name, want)
            }
            None => return,
        };
        // A type parameter hides a declaration of the same name.
        if found == want
            || n.ancestors()
                .any(|a| own_generics(&a).iter().any(|g| g == written))
        {
            return;
        }
        let takes = match want {
            0 => "no type arguments".to_string(),
            1 => format!("1 type argument, found {found}"),
            _ => format!("{want} type arguments, found {found}"),
        };
        let at = span(args.as_ref().unwrap_or(n));
        let d = Diagnostic::error("E0309", format!("`{name}` takes {takes}"), at);
        self.report_once(n, d);
    }

    /// The name that the type arguments under `n` are applied to.
    fn applied_name(&self, n: &SyntaxNode) -> Option<String> {
        match n.kind() {
            K::PATH_TYPE => child(n, K::PATH).map(|p| p.text().to_string()),
            K::PATH_EXPR => first_token(n, K::IDENT).map(|t| t.text().to_string()),
            // `alias.Name<..>`; any other `x.name<..>` is a method.
            K::FIELD_EXPR => n
                .children()
                .find(|c| c.kind() == K::PATH_EXPR)
                .and_then(|head| single_ident(&head))
                .filter(|head| {
                    self.module_alias(head.text()).is_some() && !bound_before(n, head.text())
                })
                .zip(first_token(n, K::IDENT))
                .map(|(head, name)| format!("{}.{}", head.text(), name.text())),
            _ => None,
        }
    }

    /// An argument that an alias discards is not part of the expanded
    /// type, so no borrow in it is stored (§7.2).
    fn skip_discarded_args(&mut self, n: &SyntaxNode) {
        let Some(args) = child(n, K::GENERIC_ARGS) else {
            return;
        };
        let Some(written) = self.applied_name(n) else {
            return;
        };
        let scope = self.scope_mod();
        let Some((target, module)) = self.alias_named(n, written.trim(), scope) else {
            return;
        };
        self.summarise_aliases(target.clone(), module);
        let kept = &self.alias_summaries[&target].kept;
        let args = args.children().filter(|c| c.kind().is_type()).enumerate();
        self.borrow_reports
            .extend(args.filter(|(i, _)| !kept.contains(i)).map(|(_, a)| a));
    }

    /// E0703 for a struct field or a case payload that holds a borrow.
    fn check_stored_field(&mut self, f: &SyntaxNode) {
        let Some(t) = f.children().find(|c| c.kind().is_type()) else {
            return;
        };
        let owner = f
            .ancestors()
            .find(|a| matches!(a.kind(), K::STRUCT_DECL | K::ENUM_DECL | K::ERROR_DECL));
        let in_struct = owner.is_some_and(|o| o.kind() == K::STRUCT_DECL);
        // A struct field is reported for any borrow written in it.
        let direct = in_struct
            .then(|| {
                std::iter::once(t.clone()).chain(t.descendants()).find(|d| {
                    (matches!(d.kind(), K::REF_TYPE | K::SLICE_TYPE)
                        || (d.kind() == K::PATH_TYPE && d.text().to_string().trim() == "str"))
                        && !d.ancestors().any(|a| self.borrow_reports.contains(&a))
                })
            })
            .flatten();
        let at = direct.or_else(|| {
            self.holds_borrow(&t, self.scope_mod(), false)
                .then(|| t.clone())
        });
        let Some(at) = at else { return };
        if !in_struct {
            // The payload is wrong already, whoever may name its type.
            let t = span(&t);
            let inside = |d: &Diagnostic| t.start <= d.span.start && d.span.end <= t.end;
            self.diags.retain(|d| d.code != "E1505" || !inside(d));
        }
        self.borrow_reports.insert(t);
        let what = if in_struct { "field" } else { "payload field" };
        let message = match first_token(f, K::IDENT) {
            Some(name) => format!("{what} `{}` has a borrow type", name.text()),
            None => format!("a {what} has a borrow type"),
        };
        let d = Diagnostic::error("E0703", message, span(&at)).with_note(
            "struct fields and case payloads own their values; store an owned type such as `String` instead of `&str` (spec §7.2)",
        );
        self.report_once(f, d);
    }

    /// E0703 for a borrow given as a type argument to a collection, to a
    /// declared generic struct or enum, or to an alias that puts it in one.
    fn check_stored_args(&mut self, n: &SyntaxNode) {
        let Some(args) = child(n, K::GENERIC_ARGS) else {
            return;
        };
        if n.ancestors().any(|a| self.borrow_reports.contains(&a)) {
            return;
        }
        let Some(written) = self.applied_name(n) else {
            return;
        };
        let written = written.trim();
        let scope = self.scope_mod();
        let args: Vec<SyntaxNode> = args.children().filter(|c| c.kind().is_type()).collect();
        // A field or payload takes a plain `fn` element, as its own check does.
        let element = !n.ancestors().any(|a| a.kind() == K::FIELD);
        let collection = matches!(written, "List" | "Map" | "Set");
        let bad = if collection {
            args.iter()
                .find(|a| self.holds_borrow(a, scope, element))
                .cloned()
        } else if let Some((target, module)) = self.alias_named(n, written, scope) {
            self.summarise_aliases(target.clone(), module);
            let stored = self.alias_summaries[&target].stored.clone();
            args.iter()
                .enumerate()
                .find(|(i, a)| {
                    stored[0].contains(i) && self.holds_borrow(a, scope, false)
                        || stored[1].contains(i) && self.holds_borrow(a, scope, element)
                })
                .map(|(_, a)| a.clone())
        } else if self.is_declared_generic(written, scope) {
            args.iter()
                .find(|a| self.holds_borrow(a, scope, false))
                .cloned()
        } else {
            None
        };
        let Some(bad) = bad else { return };
        let what = if collection {
            "element type"
        } else {
            "type argument"
        };
        let text = bad.text().to_string();
        let d = Diagnostic::error(
            "E0703",
            format!("`{written}` {what} `{}` carries a borrow", text.trim()),
            span(&bad),
        )
        .with_note(
            "stored values are owned; use an owned type such as `String` instead (spec §7.2)",
        );
        self.borrow_reports.insert(bad);
        self.report_once(n, d);
    }

    /// Whether `written`, in module `scope`, names a generic struct or enum
    /// declared outside the prelude, whose `Option` may hold a borrow.
    fn is_declared_generic(&self, written: &str, scope: usize) -> bool {
        let name = match written.split_once('.') {
            Some((head, rest)) => match self.pkg.mods[scope].aliases.get(head) {
                Some(&t) => self.qualify(t, rest),
                None => written.to_string(),
            },
            None if self.pkg.item(scope, written).is_some() => self.qualify(scope, written),
            None => written.to_string(),
        };
        self.generic_structs.contains_key(&name)
            || self.generic_ids.get(&name).is_some_and(|&g| {
                self.generics[g as usize].decl.ancestors().last().as_ref()
                    != Some(&self.prelude_root)
            })
    }

    /// E0703: a `const` may hold a borrow only as a `&str` literal (§7.2).
    fn check_const(&mut self, c: &SyntaxNode) {
        let scope = self.scope_mod();
        let ty = c.children().find(|x| x.kind().is_type());
        let bad_ty =
            ty.filter(|t| self.holds_borrow(t, scope, true) && !self.is_str_type(t, scope));
        let bad_init = c.children().find(|x| is_expr(x.kind())).filter(|e| {
            e.descendants().any(|d| {
                d.kind() == K::PREFIX_EXPR
                    && (first_token(&d, K::AMP).is_some() || first_token(&d, K::AMP_MUT).is_some())
                    && !d.children().any(|i| {
                        i.kind() == K::LITERAL && i.text().to_string().trim_start().starts_with('"')
                    })
            })
        });
        if let Some(at) = bad_ty.or(bad_init) {
            let d = Diagnostic::error("E0703", "`const` holds a borrow", span(&at)).with_note(
                "a `const` may hold a borrow only as a `&str` string literal, which is static (spec §7.2)",
            );
            self.borrow_reports.insert(c.clone());
            self.report_once(c, d);
        }
    }

    /// The written target of the alias `t` names, and the module it is in.
    fn alias_target(&self, t: &SyntaxNode, scope: usize) -> Option<(SyntaxNode, usize)> {
        let parts = path_idents(t);
        match parts.as_slice() {
            [name] => self.alias_named(t, name.text(), scope),
            [alias, name] => {
                self.alias_named(t, &format!("{}.{}", alias.text(), name.text()), scope)
            }
            _ => None,
        }
    }

    /// The written target of the alias that `written`, used at `at` in module
    /// `scope`, names.
    fn alias_named(
        &self,
        at: &SyntaxNode,
        written: &str,
        scope: usize,
    ) -> Option<(SyntaxNode, usize)> {
        self.pkg.alias_target(at, written, scope)
    }

    /// The key of what the alias `written`, used at `at`, names at the end
    /// of its chain, type arguments aside.
    fn alias_head(&self, at: &SyntaxNode, written: &str) -> Option<String> {
        let (end, module, path) = self.alias_end(at, written)?;
        // A parameter names no declaration.
        if end
            .parent()
            .is_some_and(|p| own_generics(&p).contains(&path))
        {
            return None;
        }
        Some(match self.pkg.member(module, &path) {
            Some((m, name)) => self.qualify(m, name),
            None if self.pkg.item(module, &path).is_some() => self.qualify(module, &path),
            None => path,
        })
    }

    /// The last target in the chain of the alias `written`, used at `at`, with
    /// the module that reads it and the name it is headed by.
    fn alias_end(&self, at: &SyntaxNode, written: &str) -> Option<(SyntaxNode, usize, String)> {
        let (mut target, mut module) = self.alias_named(at, written, self.scope_mod())?;
        // As deep as `aliased_type` follows.
        for _ in 0..=33 {
            let path = child(&target, K::PATH).filter(|_| target.kind() == K::PATH_TYPE)?;
            let path: String = path.text().to_string().split_whitespace().collect();
            let Some(next) = self.alias_named(&target, &path, module) else {
                return Some((target, module, path));
            };
            (target, module) = next;
        }
        None
    }

    /// The struct a literal headed by the alias `written` builds.
    fn alias_struct(&mut self, head: &SyntaxNode, written: &str, want: Ty) -> Option<u32> {
        let (target, module) = self.alias_named(head, written, self.scope_mod())?;
        if target.parent().is_some_and(|p| own_generics(&p).is_empty()) {
            let expanded = self.pkg.expand_target(&target, module, self.me)?;
            return match self.in_expansion(head, |c| c.lower(&expanded)) {
                Ty::Struct(id) => Some(id),
                _ => None,
            };
        }
        // A generic alias is given no arguments here: as for a generic
        // struct, the expected type has them.
        let (end, _, path) = self.alias_end(head, written)?;
        if end
            .parent()
            .is_some_and(|p| own_generics(&p).contains(&path))
        {
            // The target is a parameter, not a name to look up.
            return match want {
                Ty::Struct(i) => Some(i),
                _ => None,
            };
        }
        let name = self.alias_head(head, written)?;
        self.struct_ids.get(&name).copied().or_else(|| match want {
            Ty::Struct(i) if self.instance_of.get(&i) == Some(&name) => Some(i),
            _ => None,
        })
    }

    /// Summarise the alias with `target` and every alias it reaches. A
    /// worklist rather than recursion: chains are long and may be cyclic.
    fn summarise_aliases(&mut self, target: SyntaxNode, scope: usize) {
        if self.alias_summaries.contains_key(&target) {
            return;
        }
        self.alias_summaries
            .insert(target.clone(), AliasSummary::unsolved(&target));
        let mut found = vec![(target, scope)];
        let mut users: HashMap<SyntaxNode, Vec<(SyntaxNode, usize)>> = HashMap::new();
        // How many aliases each one names that are not yet known to end.
        let mut open: HashMap<SyntaxNode, usize> = HashMap::new();
        let mut i = 0;
        while let Some((target, scope)) = found.get(i).cloned() {
            i += 1;
            for t in target.descendants().filter(|d| d.kind() == K::PATH_TYPE) {
                let Some((next, module)) = self.alias_target(&t, scope) else {
                    continue;
                };
                users
                    .entry(next.clone())
                    .or_default()
                    .push((target.clone(), scope));
                if !self.alias_summaries.contains_key(&next) {
                    self.alias_summaries
                        .insert(next.clone(), AliasSummary::unsolved(&next));
                    found.push((next.clone(), module));
                }
                if self.alias_summaries[&next].endless {
                    *open.entry(target.clone()).or_default() += 1;
                }
            }
        }
        // An alias ends once all it names do. A cycle never gets there.
        let mut ends: Vec<SyntaxNode> = found
            .iter()
            .filter(|(t, _)| !open.contains_key(t))
            .map(|(t, _)| t.clone())
            .collect();
        while let Some(target) = ends.pop() {
            if let Some(summary) = self.alias_summaries.get_mut(&target) {
                summary.endless = false;
            }
            for (user, _) in users.get(&target).into_iter().flatten() {
                if let Some(count) = open.get_mut(user) {
                    *count -= 1;
                    if *count == 0 {
                        ends.push(user.clone());
                    }
                }
            }
        }
        // Last found first, so a chain is solved from its end. An alias
        // already waiting is not queued again, however often it is used.
        let mut queued: HashSet<SyntaxNode> = found.iter().map(|(t, _)| t.clone()).collect();
        while let Some((target, scope)) = found.pop() {
            queued.remove(&target);
            let summary = self.summary(&target, scope);
            if self.alias_summaries[&target] != summary {
                for user in users.get(&target).into_iter().flatten() {
                    if queued.insert(user.0.clone()) {
                        found.push(user.clone());
                    }
                }
                self.alias_summaries.insert(target, summary);
            }
        }
    }

    /// One alias's summary, from those of the aliases it names.
    fn summary(&self, target: &SyntaxNode, scope: usize) -> AliasSummary {
        let params = target.parent().map_or_else(Vec::new, |p| own_generics(&p));
        let held = [false, true].map(|element| self.held(target, scope, element, &params));
        let mut stored: [BTreeSet<usize>; 2] = Default::default();
        let mut kept: BTreeSet<usize> = target
            .parent()
            .and_then(|p| child(&p, K::GENERIC_PARAMS))
            .into_iter()
            .flat_map(|g| g.children().enumerate())
            .filter(|(_, p)| first_token(p, K::COMPTIME_KW).is_some())
            .map(|(i, _)| i)
            .collect();
        let endless = self.alias_summaries[target].endless;
        if endless {
            kept.extend(0..params.len());
        }
        for n in self.kept_paths(target, scope) {
            let Some(path) = child(&n, K::PATH) else {
                continue;
            };
            let written = path.text().to_string();
            let written = written.trim();
            kept.extend(params.iter().position(|p| p == written));
            let Some(args) = child(&n, K::GENERIC_ARGS) else {
                continue;
            };
            let args: Vec<SyntaxNode> = args.children().filter(|c| c.kind().is_type()).collect();
            let params_of = |a: &SyntaxNode, element| self.held(a, scope, element, &params).params;
            if matches!(written, "List" | "Map" | "Set") {
                for a in &args {
                    stored[1].extend(params_of(a, true));
                }
            } else if let Some((next, _)) = self.alias_target(&n, scope) {
                let inner = &self.alias_summaries[&next].stored;
                for (kind, element) in [(0, false), (1, true)] {
                    for a in inner[kind].iter().filter_map(|&i| args.get(i)) {
                        stored[kind].extend(params_of(a, element));
                    }
                }
            } else if self.is_declared_generic(written, scope) {
                for a in &args {
                    stored[0].extend(params_of(a, false));
                }
            }
        }
        let text = target.text().to_string();
        let is_str = matches!(text.trim(), "&str" | "str")
            || target.kind() == K::PATH_TYPE
                && self
                    .alias_target(target, scope)
                    .is_some_and(|(next, _)| self.alias_summaries[&next].is_str);
        AliasSummary {
            held,
            stored,
            kept,
            endless,
            is_str,
        }
    }

    /// The path types in the written type `t` that remain once its aliases,
    /// which must be summarised, are expanded.
    fn kept_paths(&self, t: &SyntaxNode, scope: usize) -> Vec<SyntaxNode> {
        let mut out = Vec::new();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            if t.kind() == K::PATH_TYPE {
                out.push(t.clone());
                if let Some((target, _)) = self.alias_target(&t, scope) {
                    let kept = &self.alias_summaries[&target].kept;
                    if let Some(args) = child(&t, K::GENERIC_ARGS) {
                        let args = args.children().filter(|c| c.kind().is_type()).enumerate();
                        todo.extend(args.filter(|(i, _)| kept.contains(i)).map(|(_, a)| a));
                    }
                    continue;
                }
            }
            todo.extend(t.children());
        }
        out
    }

    /// The borrows the written type `t` holds, taking `params` as open. An
    /// element may not be a function value or iterator either. The aliases
    /// `t` names must be summarised.
    fn held(&self, t: &SyntaxNode, scope: usize, element: bool, params: &[String]) -> Holds {
        let mut out = Holds::default();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match t.kind() {
                K::REF_TYPE | K::SLICE_TYPE => out.borrow = true,
                // An `escaping fn` owns its captures, and a signature stores
                // nothing, whatever it names.
                K::FN_TYPE => {
                    out.borrow |= element && first_token(&t, K::ESCAPING_KW).is_none();
                    continue;
                }
                K::PATH_TYPE => {
                    let head = child(&t, K::PATH).map(|p| p.text().to_string());
                    let head = head.as_deref().map_or("", str::trim);
                    out.borrow |= head == "str" || element && head == "Iter";
                    if let Some(i) = params.iter().position(|p| p == head) {
                        out.params.insert(i);
                    } else if let Some((target, _)) = self.alias_target(&t, scope) {
                        // Only the arguments the alias holds count.
                        let held = &self.alias_summaries[&target].held[usize::from(element)];
                        out.borrow |= held.borrow;
                        if let Some(args) = child(&t, K::GENERIC_ARGS) {
                            let args = args.children().filter(|c| c.kind().is_type());
                            todo.extend(
                                args.enumerate()
                                    .filter(|(i, _)| held.params.contains(i))
                                    .map(|(_, a)| a),
                            );
                        }
                        continue;
                    }
                }
                _ => {}
            }
            todo.extend(t.children());
        }
        out
    }

    /// Whether the written type `t`, with aliases expanded, holds a borrow.
    fn holds_borrow(&mut self, t: &SyntaxNode, scope: usize, element: bool) -> bool {
        for n in t.descendants().filter(|d| d.kind() == K::PATH_TYPE) {
            if let Some((target, module)) = self.alias_target(&n, scope) {
                self.summarise_aliases(target, module);
            }
        }
        self.held(t, scope, element, &[]).borrow
    }

    /// Whether `t` is `&str` or `str`, possibly through aliases. Its aliases
    /// must be summarised.
    fn is_str_type(&self, t: &SyntaxNode, scope: usize) -> bool {
        matches!(t.text().to_string().trim(), "&str" | "str")
            || t.kind() == K::PATH_TYPE
                && self
                    .alias_target(t, scope)
                    .is_some_and(|(target, _)| self.alias_summaries[&target].is_str)
    }

    /// How many type arguments the type named `name` declares; None when
    /// `name` is not a type whose count is known. `found` is the count
    /// written at the use.
    fn declared_arity(&self, name: &str, found: usize) -> Option<usize> {
        if let Some(&g) = self.generic_ids.get(name) {
            return Some(self.generics[g as usize].params.len());
        }
        if let Some(s) = self.generic_structs.get(name) {
            return Some(s.params.len());
        }
        if self.struct_ids.contains_key(name)
            || self.enum_ids.contains_key(name)
            || self.distinct_types.contains_key(name)
        {
            return Some(0);
        }
        let want = match name {
            "List" | "Set" => 1,
            "Map" => 2,
            _ if PRIM_NAMES.contains(&name) => 0,
            _ => return None,
        };
        // The shadowing lookup is only needed to report a difference.
        (found == want || self.prelude_name_unshadowed(name)).then_some(want)
    }

    /// E0802: an inferred error set `!T` only as the return type of a
    /// private function, or of `main` (§8.2).
    fn inferred_sets(&mut self, root: &SyntaxNode) {
        for t in root
            .descendants()
            .filter(|n| n.kind() == K::ERROR_UNION_TYPE)
        {
            let inferred = t
                .children_with_tokens()
                .find(|x| !x.kind().is_trivia())
                .is_some_and(|x| x.kind() == K::BANG);
            if !inferred {
                continue;
            }
            let f = t
                .parent()
                .filter(|p| p.kind() == K::RET_TYPE)
                .and_then(|p| p.parent())
                .filter(|f| f.kind() == K::FN_DECL);
            let Some(f) = f else {
                self.diags.push(
                    Diagnostic::error(
                        "E0802",
                        "an inferred error set `!T` is only allowed as a function's return type",
                        span(&t),
                    )
                    .with_note("name the error set: `E!T` (spec §8.2)"),
                );
                continue;
            };
            let name = first_token(&f, K::IDENT).map(|n| n.text().to_string());
            if child(&f, K::VISIBILITY).is_some() && name.as_deref() != Some("main") {
                self.diags.push(
                    Diagnostic::error(
                        "E0802",
                        format!(
                            "pub fn `{}` must list its error set",
                            name.unwrap_or_default()
                        ),
                        span(&t),
                    )
                    .with_note(
                        "`!T` infers the error set, which only private functions (and `main`) may do; write `E!T` (spec §8.2)",
                    ),
                );
            }
        }
    }

    fn signature(&mut self, f: &SyntaxNode) -> FnSig {
        let mut params = Vec::new();
        let mut shared_params = Vec::new();
        let mut param_references = Vec::new();
        let mut written_params = Vec::new();
        let monomorphic = own_generics(f).is_empty();
        let mut names = Vec::new();
        let mut defaults = Vec::new();
        let mut required = 0;
        let mut exclusive_source = None;
        let mut borrow_source = None;
        if let Some(list) = child(f, K::PARAM_LIST) {
            for p in list.children() {
                let has_default = first_token(&p, K::EQ).is_some();
                if !has_default {
                    required += 1;
                }
                defaults.push(has_default);
                names.push(if first_token(&p, K::SELF_KW).is_some() {
                    Some("self".to_string())
                } else {
                    match p
                        .children()
                        .find(|c| !c.kind().is_type() && !is_expr(c.kind()))
                    {
                        Some(pat) if pat.kind() == K::IDENT_PAT => {
                            first_token(&pat, K::IDENT).map(|t| t.text().to_string())
                        }
                        _ => None,
                    }
                });
                let written = (p.kind() == K::PARAM)
                    .then(|| p.children().find(|c| c.kind().is_type()))
                    .flatten();
                let ty = written
                    .as_ref()
                    .map_or(Ty::Unknown, |t| self.lower_written(t));
                let whole = written.as_ref().map_or(Whole::UNKNOWN, |t| self.whole(t));
                // What the reference rules read: aliases expanded.
                let written = written.map(|t| self.pkg.expand(&t));
                if !monomorphic
                    && written.as_ref().is_some_and(|t| {
                        t.kind() == K::REF_TYPE && ref_access(t) == Some(BorrowAccess::Exclusive)
                    })
                {
                    exclusive_source = Some(params.len());
                }
                if written.as_ref().is_some_and(crate::moves::carrying) {
                    borrow_source = Some((
                        params.len(),
                        written.as_ref().and_then(ref_access) == Some(BorrowAccess::Exclusive),
                    ));
                }
                params.push(ty);
                written_params.push(whole);
                param_references.push(
                    written
                        .as_ref()
                        .and_then(|t| self.destination_expectation(t)),
                );
                let pointee = if monomorphic && ty.is_opaque() {
                    self.deref_of(written.as_ref())
                } else {
                    Ty::Unknown
                };
                shared_params.push((
                    pointee,
                    self.written_call_sequence(written.as_ref(), pointee),
                ));
            }
        }
        let written_ret =
            child(f, K::RET_TYPE).and_then(|r| r.children().find(|c| c.kind().is_type()));
        let exclusive_source = exclusive_source.filter(|_| {
            written_ret.as_ref().is_some_and(|t| {
                ref_access(t) == Some(BorrowAccess::Exclusive)
                    && !self.concrete_ref_pointee(t, None).is_opaque()
            }) && check_signature(f, self.pkg).is_none()
        });
        let ret = match &written_ret {
            Some(t) => self.lower_written(t),
            // A block body without a return type returns void (§3); an
            // `= expr` body may omit it and infer it (§4.8).
            None if child(f, K::BLOCK).is_some() => Ty::Void,
            None => Ty::Unknown,
        };
        let whole_ret = (written_ret.as_ref()).map_or(Whole::UNKNOWN, |t| self.whole(t));
        let written_ret = written_ret.map(|t| self.pkg.expand(&t));
        let option_ref_result =
            borrow_source
                .filter(|_| monomorphic)
                .and_then(|(source, mutable)| {
                    let reference = self.reference_expectation(written_ret.as_ref()?)?;
                    let payload = self.written_option_payload(ret, Some(&reference))?;
                    check_signature(f, self.pkg)
                        .is_none()
                        .then_some((payload, source, mutable))
                });
        let ret_ownership = written_ret.as_ref().map_or_else(Ownership::default, |t| {
            let reference = self.reference_expectation(t);
            self.written_ownership(t, reference.as_ref(), ret)
        });
        FnSig {
            params,
            ret_ownership,
            param_references,
            written: written_params,
            shared_params,
            names,
            defaults,
            required,
            ret,
            result: whole_ret,
            ret_pointee: match &written_ret {
                _ if ret == Ty::Str => ret,
                Some(t) => self.concrete_ref_pointee(t, None),
                None => Ty::Unknown,
            },
            exclusive_source,
            option_ref_result,
            iterator_result: written_ret
                .as_ref()
                .and_then(|t| self.written_receiver_value(t)),
            named_iter_list_unshadowed: self.prelude_name_unshadowed("List"),
        }
    }

    fn prelude_name_unshadowed(&self, name: &str) -> bool {
        let module = self.scope_mod();
        let scope = &self.pkg.mods[module];
        self.pkg.item(module, name).is_none()
            && !scope.aliases.contains_key(name)
            && !scope.std_aliases.iter().any(|(alias, _)| alias == name)
    }

    fn is_written_std_iter(&self, t: &SyntaxNode) -> bool {
        t.kind() == K::PATH_TYPE
            && child(t, K::PATH).is_some_and(|p| p.text() == "Iter")
            && child(t, K::GENERIC_ARGS)
                .is_some_and(|a| a.children().filter(|c| c.kind().is_type()).count() == 1)
            && self.prelude_name_unshadowed("Iter")
            && !generic_in_scope(t, "Iter")
    }

    fn concrete_impl_owner(&self, imp: &SyntaxNode) -> Option<u32> {
        if imp.kind() != K::IMPL_DECL || child(imp, K::GENERIC_PARAMS).is_some() {
            return None;
        }
        let after_for = first_token(imp, K::FOR_KW).map(|t| t.text_range().end());
        let target = imp
            .children()
            .filter(|c| c.kind().is_type())
            .find(|c| after_for.is_none_or(|end| c.text_range().start() >= end))?;
        if target.kind() != K::PATH_TYPE || child(&target, K::GENERIC_ARGS).is_some() {
            return None;
        }
        let path = child(&target, K::PATH)?;
        self.struct_ids
            .get(&self.canon(path.text().to_string().trim()))
            .copied()
    }

    fn inherent_result(
        &mut self,
        f: &SyntaxNode,
        owner: u32,
        method: &str,
    ) -> Option<(SelfMode, Ty)> {
        if child(f, K::GENERIC_PARAMS).is_some() {
            return None;
        }
        let mut params = child(f, K::PARAM_LIST)?.children();
        let receiver = params.next()?;
        if receiver.kind() != K::SELF_PARAM || params.next().is_some() {
            return None;
        }
        let mode = self_mode(f, self.pkg)?;
        let result = ret_type(f)?;
        if method != "clone" {
            if mode == SelfMode::Mut || first_token(&receiver, K::VAR_KW).is_some() {
                return None;
            }
            if let Some(written) = receiver_type(&receiver, self.pkg) {
                let receiver_ty = match mode {
                    SelfMode::Shared => self.deref_of(Some(&written)),
                    _ => self.lower(&written),
                };
                if receiver_ty != Ty::Struct(owner) {
                    return None;
                }
            }
            // Slices and arrays lower to lists, and references other than
            // &str have no value type. Keep the receiver mode for loan checks.
            if result.descendants().any(|t| match t.kind() {
                K::SLICE_TYPE | K::ARRAY_TYPE => true,
                K::REF_TYPE => self.lower(&t) != Ty::Str,
                // Foreign signatures can lower an unqualified shadowed List as std.
                K::PATH_TYPE => {
                    child(&t, K::GENERIC_ARGS).is_some()
                        && child(&t, K::PATH).is_some_and(|path| path.text() == "List")
                        && !self.prelude_name_unshadowed("List")
                }
                _ => false,
            }) {
                return Some((mode, Ty::Unknown));
            }
        }
        Some((mode, self.lower(&result)))
    }

    fn method_signature(&mut self, f: &SyntaxNode, owner: u32) -> Option<usize> {
        let mut params = child(f, K::PARAM_LIST)?.children();
        let receiver = params.next()?;
        if receiver.kind() != K::SELF_PARAM {
            return None;
        }
        let mode = self_mode(f, self.pkg)?;
        let written = receiver_type(&receiver, self.pkg);
        if let Some(written) = written.as_ref() {
            let receiver_ty = match mode {
                SelfMode::Value => self.lower(written),
                _ => self.ref_pointee(written, Some(owner)),
            };
            if receiver_ty != Ty::Struct(owner) {
                return None;
            }
        }
        let reference = self.method_ref_signature(f, owner, mode, params);
        let args = self.signature(f);
        if reference.is_none()
            && args.param_references.iter().all(Option::is_none)
            && !args
                .params
                .iter()
                .skip(1)
                .any(|ty| matches!(ty, Ty::Func(_)) || self.is_noncopy_value_type(*ty))
        {
            return None;
        }
        let index = self.method_signatures.len();
        self.method_signatures.push(MethodSignature {
            mode,
            args,
            reference,
        });
        Some(index)
    }

    fn method_ref_signature(
        &mut self,
        f: &SyntaxNode,
        owner: u32,
        mode: SelfMode,
        params: impl Iterator<Item = SyntaxNode> + Clone,
    ) -> Option<MethodRefSignature> {
        let generics = own_generics(f);
        let result = ret_type(f).filter(|t| t.kind() == K::REF_TYPE)?;
        let access = ref_access(&result)?;
        if mode == SelfMode::Value
            || (mode == SelfMode::Shared && access == BorrowAccess::Exclusive)
        {
            return None;
        }
        let pointee = if generics.is_empty() {
            self.ref_pointee(&result, Some(owner))
        } else {
            self.concrete_ref_pointee(&result, Some(owner))
        };
        if !generics.is_empty()
            && (access != BorrowAccess::Exclusive
                || pointee.is_opaque()
                || check_signature(f, self.pkg).is_some())
        {
            return None;
        }
        let bare_generic_params = params
            .clone()
            .map(|p| {
                p.children()
                    .find(|t| t.kind() == K::PATH_TYPE && child(t, K::GENERIC_ARGS).is_none())
                    .and_then(|t| child(&t, K::PATH))
                    .is_some_and(|path| generics.iter().any(|name| path.text() == name.as_str()))
            })
            .collect();
        let ref_params = params
            .map(|p| {
                let written = p.children().find(|n| n.kind() == K::REF_TYPE)?;
                Some((
                    ref_access(&written)?,
                    self.ref_pointee(&written, Some(owner)),
                ))
            })
            .collect();
        Some(MethodRefSignature {
            access,
            generic: !generics.is_empty(),
            pointee,
            ref_params,
            bare_generic_params,
        })
    }

    fn concrete_ref_pointee(&mut self, written: &SyntaxNode, owner: Option<u32>) -> Ty {
        if written.descendants().any(|t| {
            t.kind() == K::PATH_TYPE
                && child(&t, K::PATH)
                    .is_some_and(|p| generic_in_scope(&t, p.text().to_string().trim()))
        }) {
            return Ty::Unknown;
        }
        self.ref_pointee(written, owner)
    }

    fn ref_pointee(&mut self, written: &SyntaxNode, owner: Option<u32>) -> Ty {
        if written.kind() != K::REF_TYPE {
            return Ty::Unknown;
        }
        written
            .children()
            .find(|n| n.kind().is_type())
            .map_or(Ty::Unknown, |n| {
                if n.kind() == K::PATH_TYPE
                    && child(&n, K::PATH).is_some_and(|p| p.text().to_string().trim() == "Self")
                {
                    owner.map_or(Ty::Unknown, Ty::Struct)
                } else {
                    self.lower(&n)
                }
            })
    }

    /// E0302 for a method named like a field of its struct: `s.f(x)`
    /// would mean either one (§4.5). The struct is the type after `for` in
    /// a trait impl, found by its path name so generic structs count too.
    /// Each clashing name is reported once, however many impls repeat it.
    /// List the default methods of the trait that `item` implements for
    /// `owner`, except those the impl replaces.
    /// The methods with a body that the trait of the impl `item` gives it,
    /// with the trait's module.
    fn trait_defaults(&self, item: &SyntaxNode) -> Vec<(String, usize, SyntaxNode)> {
        let Some(end) = first_token(item, K::FOR_KW).map(|t| t.text_range().start()) else {
            return Vec::new();
        };
        let scope = self.scope_mod();
        let Some((module, decl)) = item
            .children()
            .find(|c| c.kind().is_type() && c.text_range().end() <= end)
            .and_then(|t| child(&t, K::PATH))
            .and_then(|p| {
                let path = p.text().to_string();
                let path = path.trim();
                let (module, name) = match path.split_once('.') {
                    Some((alias, name)) => (*self.pkg.mods[scope].aliases.get(alias)?, name),
                    None => (scope, path),
                };
                Some((module, self.pkg.item(module, name)?))
            })
            .filter(|(_, decl)| decl.kind() == K::TRAIT_DECL)
        else {
            return Vec::new();
        };
        let methods = |n: &SyntaxNode| -> Vec<(String, SyntaxNode)> {
            n.children()
                .filter(|c| c.kind() == K::ITEM_LIST)
                .flat_map(|l| l.children())
                .filter(|f| f.kind() == K::FN_DECL)
                .filter_map(|f| Some((first_token(&f, K::IDENT)?.text().to_string(), f)))
                .collect()
        };
        let written = methods(item);
        (methods(&decl).into_iter())
            .filter(|(name, f)| {
                let has_body = child(f, K::BLOCK).is_some() || child(f, K::FN_BODY).is_some();
                has_body && !written.iter().any(|(n, _)| n == name)
            })
            .map(|(name, f)| (name, module, f))
            .collect()
    }

    fn default_methods(&mut self, item: &SyntaxNode, owner: &str) {
        for (name, module, f) in self.trait_defaults(item) {
            self.method_decls
                .entry((owner.to_string(), name))
                .or_default()
                .push((module, f));
        }
    }

    /// The blocks of `std.mob` that give methods to the type `t`. A type
    /// parameter stands for any type, and the user's own types have none.
    fn std_blocks(&self, t: Ty) -> &'static [&'static str] {
        match self.deref_ty(t) {
            Ty::Param(_) => &[
                "Seq", "List", "Iter", "Set", "Map", "Option", "Union", "Str", "String", "Number",
                "Scalar", "Clone", "Fs", "Env", "Clock", "Stdio", "File",
            ],
            Ty::List(_) => &["Seq", "List", "Clone"],
            Ty::Slice(_) | Ty::Array(_) => &["Seq", "Clone"],
            Ty::Iter(_) => &["Iter", "Clone"],
            Ty::Set(_) => &["Set", "Clone"],
            Ty::Map(_) => &["Map", "Clone"],
            t if self.is_prelude_option(t) => &["Option", "Clone"],
            Ty::Generic(i) if matches!(self.composites.generics[i].0, Generic::Enum(g) if Some(g) == self.prelude_option_id()) => {
                &["Option", "Clone"]
            }
            Ty::Union(_) => &["Union", "Clone"],
            Ty::String => &["Str", "String", "Clone"],
            Ty::Str => &["Str", "Clone"],
            Ty::Int(_) | Ty::F64 => &["Number", "Clone"],
            Ty::Bool | Ty::Char => &["Scalar", "Clone"],
            Ty::Cap(Cap::Fs) => &["Fs", "Clone"],
            Ty::Cap(Cap::Env) => &["Env", "Clone"],
            Ty::Cap(Cap::Clock) => &["Clock", "Clone"],
            Ty::Cap(Cap::Stdio) => &["Stdio", "Clone"],
            Ty::Cap(Cap::File) => &["File", "Clone"],
            Ty::Cap(_) | Ty::Caps | Ty::Tuple(_) | Ty::Func(_) | Ty::Void | Ty::Never => &["Clone"],
            _ => &[],
        }
    }

    /// [`Self::std_blocks`] for a built-in type that `n` names and the
    /// checker does not type: a generic one without its arguments, or one
    /// of the opaque std types.
    fn opaque_std_blocks(&self, n: &SyntaxNode) -> &'static [&'static str] {
        let Some(path) = child(n, K::PATH).filter(|_| n.kind() == K::PATH_TYPE) else {
            return &[];
        };
        let written: String = path.text().to_string().split_whitespace().collect();
        let name = match written.split_once('.') {
            Some((module, name)) if self.std_alias(module).is_some() => name,
            _ if builtin_from_alias(n) || self.prelude_name_unshadowed(&written) => &written,
            _ => return &[],
        };
        match name {
            "List" => &["Seq", "List", "Clone"],
            "Set" => &["Set", "Clone"],
            "Map" => &["Map", "Clone"],
            "Iter" => &["Iter", "Clone"],
            "Option" => &["Option", "Clone"],
            "f32" => &["Number", "Clone"],
            _ if STD_TYPES.contains(&name) => &["Clone"],
            _ => &[],
        }
    }

    /// E0316 for a method that the impl `item` gives a standard type under a
    /// name that the standard library has on it.
    fn reused_std_names(&mut self, item: &SyntaxNode) {
        let after_for = first_token(item, K::FOR_KW).map(|t| t.text_range().end());
        let Some(target) = item
            .children()
            .filter(|c| c.kind().is_type())
            .find(|c| after_for.is_none_or(|end| c.text_range().start() >= end))
        else {
            return;
        };
        // Decide on what the checker takes the target to be: aliases
        // expanded, and what references and parentheses are around.
        let mut named = self.pkg.expand(&target);
        while matches!(named.kind(), K::REF_TYPE | K::TUPLE_TYPE) {
            let mut inner = named.children().filter(|c| c.kind().is_type());
            match (inner.next(), first_token(&named, K::COMMA)) {
                (Some(only), None) if inner.next().is_none() => named = only,
                _ => break,
            }
        }
        let (ty, _) = self.with_discarded_diagnostics(|c| c.whole(&named));
        let blocks = match ty.part() {
            Ty::Unknown => self.opaque_std_blocks(&named),
            part => self.std_blocks(part),
        };
        let written = (item.children().filter(|c| c.kind() == K::ITEM_LIST))
            .flat_map(|l| l.children())
            .filter_map(|f| first_token(&f, K::IDENT))
            .map(|name| (name.text().to_string(), tspan(&name)));
        let inherited =
            (self.trait_defaults(item).into_iter()).map(|(name, ..)| (name, span(&target)));
        let declared: Vec<(String, Span)> = written.chain(inherited).collect();
        for (name, at) in declared {
            let on_iterator =
                blocks.contains(&"Iter") && LIST_METHODS_ON_ITERATORS.contains(&name.as_str());
            if on_iterator || blocks.iter().any(|block| stdlib::declares(block, &name)) {
                let ty = target.text().to_string();
                self.diags.push(Diagnostic::error(
                    "E0316",
                    format!(
                        "cannot declare `{name}` on `{}`: the standard library has a method of that name",
                        ty.trim()
                    ),
                    at,
                ));
            }
        }
    }

    fn method_field_clash(&mut self, root: &SyntaxNode, item: &SyntaxNode) {
        // The type after `for` in a trait impl, through `&` and other
        // wrappers; otherwise the impl's own type.
        let after_for = first_token(item, K::FOR_KW).map(|t| t.text_range().end());
        let Some(target) = item
            .children()
            .filter(|c| c.kind().is_type())
            .find(|c| after_for.is_none_or(|e| c.text_range().start() >= e))
            .and_then(|t| {
                std::iter::once(t.clone())
                    .chain(t.descendants())
                    .find(|d| d.kind() == K::PATH_TYPE)
            })
        else {
            return;
        };
        let Some(sname) = child(&target, K::PATH).and_then(|p| first_token(&p, K::IDENT)) else {
            return;
        };
        let bare = sname.text().to_string();
        let sname = child(&target, K::PATH).map_or_else(
            || self.key(&bare),
            |p| self.canon(p.text().to_string().trim()),
        );
        let concrete_owner = self.concrete_impl_owner(item);
        // In `impl T for &S` a by-value `self` is a `&S`, which copies.
        let for_reference = after_for.is_some_and(|end| {
            item.children()
                .any(|c| c.kind() == K::REF_TYPE && c.text_range().start() >= end)
        });
        for list in item.children().filter(|c| c.kind() == K::ITEM_LIST) {
            for f in list.children().filter(|c| c.kind() == K::FN_DECL) {
                if let Some(name) = first_token(&f, K::IDENT) {
                    let key = (sname.clone(), name.text().to_string());
                    let unique_owner =
                        concrete_owner.filter(|_| !self.method_vis.contains_key(&key));
                    let inherent_result = unique_owner
                        .filter(|_| after_for.is_none())
                        .and_then(|owner| self.inherent_result(&f, owner, name.text()));
                    let signature = unique_owner.and_then(|owner| self.method_signature(&f, owner));
                    let mode = self_mode(&f, self.pkg)
                        .filter(|_| !for_reference)
                        .filter(|mode| {
                            self.method_vis
                                .get(&key)
                                .is_none_or(|other| other.mode == Some(*mode))
                        });
                    let module = self.scope_mod();
                    self.method_decls
                        .entry(key.clone())
                        .or_default()
                        .push((module, f.clone()));
                    self.method_vis.insert(
                        key,
                        MethodDecl {
                            module: self.scope_mod(),
                            vis: vis_of(&f),
                            inherent_result,
                            signature,
                            mode,
                        },
                    );
                }
            }
        }
        self.default_methods(item, &sname);
        let Some(decl) = root.children().find(|d| {
            d.kind() == K::STRUCT_DECL && first_token(d, K::IDENT).is_some_and(|t| t.text() == bare)
        }) else {
            return;
        };
        let fields: Vec<(String, Span)> = child(&decl, K::FIELD_LIST)
            .into_iter()
            .flat_map(|l| {
                l.children()
                    .filter(|c| c.kind() == K::FIELD)
                    .collect::<Vec<_>>()
            })
            .filter_map(|f| first_token(&f, K::IDENT).map(|t| (t.text().to_string(), tspan(&t))))
            .collect();
        for list in item.children().filter(|c| c.kind() == K::ITEM_LIST) {
            for f in list.children().filter(|c| c.kind() == K::FN_DECL) {
                let Some(name) = first_token(&f, K::IDENT) else {
                    continue;
                };
                self.methods
                    .insert((sname.clone(), name.text().to_string()));
                let Some((_, at)) = fields.iter().find(|(n, _)| n == name.text()) else {
                    continue;
                };
                if !self
                    .clashes
                    .insert((sname.clone(), name.text().to_string()))
                {
                    continue;
                }
                self.diags.push(
                    Diagnostic::error(
                        "E0302",
                        format!(
                            "method `{}` has the same name as a field of `{sname}`",
                            name.text()
                        ),
                        tspan(&name),
                    )
                    .with_label(at.clone(), "field declared here")
                    .with_note("a field and a method of one type share a namespace, since `s.f(x)` could call either (spec §4.5)"),
                );
            }
        }
    }

    fn item(&mut self, item: &SyntaxNode) {
        // The type parameters of the function before it are not in scope.
        self.cur_fn = None;
        match item.kind() {
            K::FN_DECL => self.function(item),
            K::TYPE_ALIAS if item.parent().is_some_and(|p| p.kind() == K::SOURCE_FILE) => {
                if let Some(target) = first_token(item, K::IDENT)
                    .and_then(|name| self.transparent_aliases.get(name.text()).cloned())
                {
                    self.aliased_type(&target);
                }
            }
            K::IMPL_DECL | K::TRAIT_DECL => {
                for list in item.children().filter(|c| c.kind() == K::ITEM_LIST) {
                    for f in list.children() {
                        self.item(&f);
                    }
                }
            }
            K::STRUCT_DECL => {
                let id = first_token(item, K::IDENT)
                    .and_then(|t| self.struct_ids.get(t.text()).copied());
                let Some(list) = child(item, K::FIELD_LIST) else {
                    return;
                };
                self.scopes.push(HashMap::new());
                self.ret = Ty::Unknown;
                for f in list.children().filter(|c| c.kind() == K::FIELD) {
                    let Some(v) = f.children().find(|c| is_expr(c.kind())) else {
                        continue;
                    };
                    let name = first_token(&f, K::IDENT).map(|t| t.text().to_string());
                    let want = id.and_then(|i| {
                        self.structs[i as usize]
                            .fields
                            .iter()
                            .find(|x| Some(&x.name) == name.as_ref())
                            .map(|x| x.ty)
                    });
                    let found = self.expr_as(&v, want.unwrap_or(Ty::Unknown));
                    self.expect(want.unwrap_or(Ty::Unknown), found, &v);
                }
                self.scopes.pop();
            }
            K::CONST_DECL | K::TEST_DECL => {
                self.scopes.push(HashMap::new());
                self.ret = Ty::Unknown;
                if item.kind() == K::TEST_DECL {
                    // A test body has `caps: Caps` in scope (§17).
                    self.bind("caps", Ty::Caps);
                    self.in_test = true;
                }
                let mut values = Vec::new();
                for c in item.children().filter(|c| is_expr(c.kind())) {
                    let written = item.children().find(|t| t.kind().is_type());
                    let want = written.map_or(Ty::Unknown, |ty| {
                        self.with_discarded_diagnostics(|s| s.lower(&ty)).0
                    });
                    let t = self.expr_as(&c, want);
                    // `const_type` refuses a capability.
                    if !self.holds_authority(want) {
                        self.expect_argument(&(want, None, false), t, &c);
                    }
                    values.push((c, t));
                }
                if item.kind() == K::CONST_DECL && !self.const_type(item) {
                    if let Some((c, t)) = values.into_iter().find(|&(_, t)| self.holds_authority(t))
                    {
                        self.comptime_cap(&c, t);
                    }
                }
                self.in_test = false;
                self.scopes.pop();
            }
            _ => {}
        }
    }

    fn function(&mut self, f: &SyntaxNode) {
        self.cur_fn = Some(f.clone());
        let sig = self.signature(f);
        self.main_signature(f, &sig.params);
        // A default is evaluated at each call, before the callee runs (§2.4),
        // so it sees items but not the other parameters.
        self.ret = Ty::Unknown;
        if let Some(list) = child(f, K::PARAM_LIST) {
            for (i, (p, &ty)) in list.children().zip(sig.params.iter()).enumerate() {
                if let Some(d) = p.children().find(|c| is_expr(c.kind())) {
                    self.leaves_default(&d);
                    self.scopes.push(HashMap::new());
                    self.in_default = true;
                    let t = self.expr_as(&d, ty);
                    self.in_default = false;
                    self.expect_reference(ty, sig.param_references[i].as_ref(), t, &d, false);
                    self.scopes.pop();
                }
            }
        }
        self.ret = sig.ret;
        let mut scope = HashMap::new();
        if let Some(list) = child(f, K::PARAM_LIST) {
            for (p, (ty, whole)) in list.children().zip(sig.params.iter().zip(&sig.written)) {
                let mutable = first_token(&p, K::VAR_KW).is_some();
                let written = p
                    .children()
                    .find(|c| c.kind().is_type())
                    .map(|t| self.pkg.expand(&t));
                let (written_ref, assignment_sequence) = if child(&p, K::IDENT_PAT).is_some() {
                    let reference = self.written_reference(written.as_ref());
                    (
                        reference,
                        self.written_sequence(written.as_ref(), *ty, reference),
                    )
                } else {
                    (None, AssignmentSequence::Unknown)
                };
                // A `var` binding can be rebound to an unverified borrow.
                let pointee = match written_ref {
                    Some(AssignmentRef::Shared(t)) if !mutable && !t.is_opaque() => {
                        SharedPointee::Resolved(t)
                    }
                    _ => SharedPointee::Unknown,
                };
                let reference_expectation =
                    written.as_ref().and_then(|t| self.reference_expectation(t));
                let ownership = match &written {
                    Some(written) if child(&p, K::IDENT_PAT).is_some() => {
                        self.written_ownership(written, reference_expectation.as_ref(), *ty)
                    }
                    _ => Ownership::default(),
                };
                let call_sequence = if child(&p, K::IDENT_PAT).is_none() {
                    Vec::new()
                } else {
                    let sequence_ty = match pointee {
                        SharedPointee::Resolved(t) => t,
                        _ => match &reference_expectation {
                            Some(ReferenceExpectation::Direct {
                                target: Some((BorrowAccess::Exclusive, t @ Ty::List(_))),
                                ..
                            }) => *t,
                            _ => *ty,
                        },
                    };
                    self.written_call_sequence(written.as_ref(), sequence_ty)
                };
                let hint = match &written {
                    Some(w) if ty.is_opaque() && idents_of_pat(&p).len() == 1 => self.type_hints(w),
                    _ => Hint::None,
                };
                let option_reference = match reference_expectation.as_ref() {
                    Some(ReferenceExpectation::Direct {
                        target: Some((access, pointee)),
                        ..
                    }) if !mutable
                        && child(&p, K::IDENT_PAT).is_some()
                        && matches!(self.prelude_option_payload(*pointee), Some(Ty::Struct(_))) =>
                    {
                        Some((*pointee, *access, OptionBindingSource::ParameterReborrow))
                    }
                    _ => None,
                };
                let option_payload_reference = if !mutable && child(&p, K::IDENT_PAT).is_some() {
                    self.written_option_payload(*ty, reference_expectation.as_ref())
                        .map(|(id, access)| (id, access, OptionBindingSource::ParameterPayload))
                } else {
                    None
                };
                let tuple_references: Box<[bool]> = written
                    .as_ref()
                    .filter(|t| {
                        !mutable
                            && child(&p, K::IDENT_PAT).is_some()
                            && t.kind() == K::TUPLE_TYPE
                            && first_token(t, K::COMMA).is_some()
                    })
                    .map(|t| {
                        t.children()
                            .filter(|c| c.kind().is_type())
                            .map(|c| c.kind() == K::REF_TYPE)
                            .collect()
                    })
                    .unwrap_or_default();
                let iterator_value = written
                    .as_ref()
                    .filter(|_| child(&p, K::IDENT_PAT).is_some())
                    .and_then(|t| self.written_receiver_value(t))
                    .filter(|v| !mutable || matches!(v, IteratorValue::Cursor(_)));
                for t in idents_of_pat(&p) {
                    if option_payload_reference.is_some() {
                        self.reference_option_holders.insert(tspan(&t));
                    }
                    if let Some((_, access, _)) = option_reference {
                        self.checked_reference_parameters.insert(tspan(&t), access);
                    }
                    if child(&p, K::IDENT_PAT).is_some()
                        && matches!(
                            reference_expectation,
                            Some(ReferenceExpectation::Direct {
                                target: Some((BorrowAccess::Exclusive, Ty::String)),
                                ..
                            })
                        )
                    {
                        self.checked_reference_parameters
                            .insert(tspan(&t), BorrowAccess::Exclusive);
                        self.checked_string_reborrows
                            .insert(tspan(&t), BorrowAccess::Exclusive);
                    }
                    let method_receiver = match &reference_expectation {
                        Some(ReferenceExpectation::Direct {
                            target: Some((access, ty)),
                            ..
                        }) if self.is_prelude_option(*ty)
                            && child(&p, K::IDENT_PAT).is_some()
                            && (!mutable || Self::binding_is_unrebound(&p, t.text())) =>
                        {
                            Some((*ty, *access))
                        }
                        Some(ReferenceExpectation::Direct {
                            target: Some((BorrowAccess::Exclusive, Ty::String)),
                            ..
                        }) if self.checked_reference_parameters.contains_key(&tspan(&t))
                            && (!mutable || Self::binding_is_unrebound(&p, t.text())) =>
                        {
                            Some((Ty::String, BorrowAccess::Exclusive))
                        }
                        Some(ReferenceExpectation::Direct {
                            target: Some((BorrowAccess::Exclusive, ty @ Ty::List(_))),
                            ..
                        }) if call_sequence.first() == Some(&SequenceKind::List)
                            && (!mutable || Self::binding_is_unrebound(&p, t.text())) =>
                        {
                            Some((*ty, BorrowAccess::Exclusive))
                        }
                        Some(ReferenceExpectation::Direct {
                            target: Some((access, ty @ Ty::Map(_))),
                            ..
                        }) if !mutable || Self::binding_is_unrebound(&p, t.text()) => {
                            Some((*ty, *access))
                        }
                        _ => None,
                    };
                    scope.insert(
                        t.text().to_string(),
                        Local {
                            iterator_value,
                            method_receiver,
                            string_reference: Self::string_reference_target(
                                reference_expectation.as_ref(),
                            )
                            .filter(|&(ty, access)| {
                                ty == Ty::String
                                    && access == BorrowAccess::Exclusive
                                    && child(&p, K::IDENT_PAT).is_some()
                            }),
                            projected_param: None,
                            generic_self: None,
                            reference_expectation: reference_expectation.clone(),
                            tuple_references: tuple_references.clone(),
                            ownership,
                            borrowed_option_payload: None,
                            option_payload_reference,
                            option_reference,
                            mutable,
                            ty: child(&p, K::IDENT_PAT).map_or(Ty::Unknown, |_| *ty),
                            written: *whole,
                            let_kw: None,
                            declared: Ty::Unknown,
                            let_aggregate: None,
                            untyped_err: false,
                            assignment_ref: written_ref,
                            assignment_sequence: assignment_sequence.clone(),
                            pointee,
                            call_sequence: call_sequence.clone(),
                            named_iter_value: !mutable && child(&p, K::IDENT_PAT).is_some(),
                            string_item: None,
                            std_iter: matches!(iterator_value, Some(IteratorValue::Cursor(_))),
                            checked_callback_return: false,
                            hint,
                        },
                    );
                }
            }
        }
        self.prove_shared_list_parameters(f, &mut scope);
        self.scopes.push(scope);
        let params: Vec<_> = child(f, K::PARAM_LIST)
            .iter()
            .flat_map(SyntaxNode::children)
            .collect();
        for (p, whole) in params.iter().zip(&sig.written) {
            // A name alone is always a new one, also in a lambda.
            let pattern = |c: &SyntaxNode| !c.kind().is_type() && !is_expr(c.kind());
            if let Some(pat) = p
                .children()
                .find(pattern)
                .filter(|p| p.kind() != K::IDENT_PAT)
            {
                if let Some(t) = p.children().find(|c| c.kind().is_type()) {
                    let t = self.pkg.expand(&t);
                    let item = self.written_item(&t);
                    self.declare_parameter_pattern(&pat, item, false);
                }
                self.check_binding_pattern(&pat, whole.part());
            }
        }
        let ret = ret_type(f).map(|t| self.pkg.expand(&t));
        self.return_reference = ret.as_ref().and_then(|t| self.destination_expectation(t));
        let whole = ret_type(f).map_or(Whole::UNKNOWN, |t| self.whole(&t));
        self.return_holds_slice = self.holds_slice(whole);
        if let Some(body) = child(f, K::BLOCK) {
            let (ty, tail) = self.block_as(&body, sig.ret);
            match tail {
                Some(tail) => self.expect_return(ty, &tail),
                None if ty != Ty::Never && !self.fits(sig.ret, Ty::Void) => {
                    let at = body
                        .last_token()
                        .filter(|t| t.kind() == K::R_BRACE)
                        .map_or_else(|| span(&body), |t| tspan(&t));
                    self.diags.push(
                        Diagnostic::error(
                            "E0401",
                            format!(
                                "mismatched types: expected {}, found void",
                                self.tn(sig.ret)
                            ),
                            at,
                        )
                        .with_note(
                            "the body ends without a value; end it with an expression or `return`",
                        ),
                    );
                }
                None => {}
            }
        } else if let Some(body) = child(f, K::FN_BODY) {
            if let Some(e) = body.children().find(|c| is_expr(c.kind())) {
                let ty = self.expr_as(&e, sig.ret);
                self.expect_return(ty, &e);
            }
        }
        self.return_reference = None;
        self.reference_values.clear();
        self.option_payload_values.clear();
        self.inferred_cases.clear();
        self.param_values.clear();
        self.scopes.pop();
    }

    /// Returns the block's type and its tail expression, if any.
    fn block(&mut self, b: &SyntaxNode) -> (Ty, Option<SyntaxNode>) {
        self.block_as(b, Ty::Unknown)
    }

    /// `block`, with `want` the type the block's value is expected to have.
    fn block_as(&mut self, b: &SyntaxNode, want: Ty) -> (Ty, Option<SyntaxNode>) {
        self.scopes.push(HashMap::new());
        let stmts: Vec<_> = b.children().collect();
        let mut ty = Ty::Void;
        let mut tail = None;
        for (i, s) in stmts.iter().enumerate() {
            let last = i + 1 == stmts.len();
            match s.kind() {
                K::LET_STMT | K::VAR_STMT => {
                    self.binding(s);
                    ty = Ty::Void;
                }
                K::ASSIGN_STMT => {
                    self.assign(s);
                    ty = Ty::Void;
                }
                K::EXPR_STMT => {
                    let e = s.children().find(|c| is_expr(c.kind()));
                    let mut t = match &e {
                        Some(e) if last => self.expr_as(e, want),
                        Some(e) => self.expr(e),
                        None => Ty::Void,
                    };
                    if let Some(e) = &e {
                        if (!last || want == Ty::Void) && self.discarded(e) {
                            t = Ty::Void;
                        }
                    }
                    ty = if last { t } else { Ty::Void };
                    if t == Ty::Never {
                        ty = Ty::Never;
                    }
                    if last {
                        tail = e.filter(|_| t != Ty::Never);
                    }
                }
                K::DEFER_STMT => {
                    self.defer_stmt(s);
                    ty = Ty::Void;
                }
                _ => {
                    if is_expr(s.kind()) {
                        let mut t = if last {
                            self.expr_as(s, want)
                        } else {
                            self.expr(s)
                        };
                        if (!last || want == Ty::Void) && self.discarded(s) {
                            t = Ty::Void;
                        }
                        ty = if last { t } else { Ty::Void };
                        if last {
                            tail = Some(s.clone());
                        }
                    } else {
                        self.walk(s);
                    }
                }
            }
        }
        self.scopes.pop();
        (ty, tail)
    }

    /// `defer` / `errdefer` (§8.5). The body is a void statement list in its
    /// own scope; it may not leave the defer (E0809) or register another
    /// defer (E0810), and `errdefer` needs an error-union function (E0808).
    fn defer_stmt(&mut self, s: &SyntaxNode) {
        let kw = s
            .children_with_tokens()
            .filter_map(|x| x.into_token())
            .find(|t| t.kind() == K::DEFER_KW || t.kind() == K::ERRDEFER_KW);
        let errdefer = kw.as_ref().is_some_and(|t| t.kind() == K::ERRDEFER_KW);
        let kw_span = kw.as_ref().map_or_else(|| span(s), tspan);
        let word = if errdefer { "errdefer" } else { "defer" };
        if errdefer && !matches!(self.ret, Ty::Union(_) | Ty::Unknown | Ty::Ref(_)) {
            let fname = self.fn_label(s);
            self.diags.push(
                Diagnostic::error(
                    "E0808",
                    format!(
                        "`errdefer` in {fname}, which returns {}, not an error union",
                        self.tn(self.ret)
                    ),
                    kw_span.clone(),
                )
                .with_note(
                    "`errdefer` runs only on an error return, so it needs a return type `E!T`; use `defer` instead (spec §8.5)",
                ),
            );
        }
        if s.ancestors()
            .skip(1)
            .take_while(|a| a.kind() != K::LAMBDA)
            .any(|a| a.kind() == K::DEFER_STMT)
        {
            self.diags.push(
                Diagnostic::error(
                    "E0810",
                    format!("`{word}` inside the body of a `defer` or `errdefer`"),
                    kw_span,
                )
                .with_note(
                    "a defer body runs while its block exits, so a defer registered there has nothing left to guard (spec §8.5)",
                ),
            );
        }
        self.scopes.push(HashMap::new());
        if errdefer {
            let bound = s
                .children_with_tokens()
                .filter_map(|x| x.into_token())
                .find(|t| t.kind() == K::IDENT);
            if let Some(b) = bound {
                let ty = match self.ret {
                    Ty::Union(u) => match self.unions[u as usize].set.as_deref() {
                        Some([one]) => Ty::Enum(*one),
                        _ => Ty::Unknown,
                    },
                    _ => Ty::Unknown,
                };
                let untyped_err = ty.is_opaque() && matches!(self.ret, Ty::Union(_));
                self.declare(
                    b.text(),
                    Local {
                        iterator_value: None,
                        method_receiver: None,
                        string_reference: None,
                        projected_param: None,
                        generic_self: None,
                        reference_expectation: None,
                        tuple_references: Box::default(),
                        ownership: Ownership::default(),
                        borrowed_option_payload: None,
                        option_payload_reference: None,
                        option_reference: None,
                        mutable: false,
                        ty,
                        written: Whole::UNKNOWN,
                        let_kw: None,
                        declared: Ty::Unknown,
                        let_aggregate: None,
                        untyped_err,
                        assignment_ref: None,
                        assignment_sequence: AssignmentSequence::Unknown,
                        pointee: SharedPointee::Unknown,
                        call_sequence: Vec::new(),
                        named_iter_value: false,
                        string_item: None,
                        std_iter: false,
                        checked_callback_return: false,
                        hint: Hint::None,
                    },
                );
            }
        }
        self.escapes(s, word);
        // A `return` or `try` here is E0809; do not also check it against
        // the function's return type.
        let ret = std::mem::replace(&mut self.ret, Ty::Unknown);
        let body = child(s, K::BLOCK).unwrap_or_else(|| s.clone());
        self.block_as(&body, Ty::Void);
        self.ret = ret;
        self.scopes.pop();
    }

    /// E0809 for `return` or `try` in a default argument: it runs at the
    /// call site, where neither can leave anything (§3). A lambda is its own
    /// function, so the walk does not enter one.
    fn leaves_default(&mut self, n: &SyntaxNode) {
        let what = match n.kind() {
            K::LAMBDA => return,
            K::RETURN_EXPR => Some(("return", span(n))),
            K::PREFIX_EXPR => first_token(n, K::TRY_KW).map(|t| ("try", tspan(&t))),
            _ => None,
        };
        if let Some((what, at)) = what {
            self.diags.push(
                Diagnostic::error("E0809", format!("`{what}` in a default argument"), at)
                    .with_note("a default is evaluated at the call site, so it must not return or propagate an error (spec §3)"),
            );
        }
        for c in n.children() {
            self.leaves_default(&c);
        }
    }

    /// "a lambda" or "function `name`": the function whose return type
    /// `self.ret` is, for messages about `try`, `return` and `errdefer`.
    fn fn_label(&self, n: &SyntaxNode) -> String {
        if self.lambdas > 0 {
            return "a lambda".to_string();
        }
        n.ancestors()
            .find(|a| a.kind() == K::FN_DECL)
            .and_then(|f| first_token(&f, K::IDENT))
            .map_or_else(
                || "function".to_string(),
                |t| format!("function `{}`", t.text()),
            )
    }

    /// A lambda (§3, §7.6), where a value of type `want` is expected. It is
    /// its own function: parameters without a type take theirs from an
    /// expected `fn(A) R`, and `return`, `try` and `errdefer` in the body
    /// refer to its return type `R`. Without an expected type the result is
    /// the body's type. Captured locals keep their types; the move and
    /// borrow rules for captures are left to the ownership slices.
    fn lambda(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        // A lambda used as a default is its own function (§3): its body
        // may use the capabilities its caller passes it.
        let outer = std::mem::replace(&mut self.in_default, false);
        let t = self.lambda_inner(e, want);
        self.in_default = outer;
        t
    }

    fn lambda_inner(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        let start_diags = self.diags.len();
        self.callback_items.remove(&span(e));
        self.callback_option_items.remove(&span(e));
        self.callback_iterable_items.remove(&span(e));
        let expected = match want {
            Ty::Func(f) => Some(self.fn_tys[f as usize].clone()),
            _ => None,
        };
        let lparams: Vec<SyntaxNode> = child(e, K::PARAM_LIST)
            .map_or_else(
                || e.children().collect::<Vec<_>>(),
                |l| l.children().collect(),
            )
            .into_iter()
            .filter(|c| c.kind() == K::LAMBDA_PARAM)
            .collect();
        let mut reported = false;
        if let Some(x) = &expected {
            if x.params.len() != lparams.len() {
                reported = true;
                let at = child(e, K::PARAM_LIST)
                    .or_else(|| lparams.first().cloned())
                    .map_or_else(|| span(e), |n| span(&n));
                self.diags.push(
                    Diagnostic::error(
                        "E0401",
                        format!(
                            "mismatched types: expected {}, found a lambda taking {}",
                            self.tn(want),
                            plural(lparams.len())
                        ),
                        at,
                    )
                    .with_note(format!(
                        "the lambda must take exactly the {} of the function type (spec §3)",
                        plural(x.params.len())
                    )),
                );
            }
        }
        self.scopes.push(HashMap::new());
        let mut params = Vec::new();
        let mut items = Vec::new();
        for (i, lp) in lparams.iter().enumerate() {
            let from = expected
                .as_ref()
                .and_then(|x| x.params.get(i).copied())
                .unwrap_or(Ty::Unknown);
            // On a mismatch the lambda still counts as the expected type,
            // so the use is not reported a second time.
            let mut as_param = None;
            let written = lp.children().find(|c| c.kind().is_type());
            let ty = match &written {
                Some(t) => {
                    let declared = self.lower_written(t);
                    if !(self.fits(declared, from) && self.fits(from, declared)) {
                        let whole = self.whole(t);
                        self.diags.push(
                            Diagnostic::error(
                                "E0401",
                                format!(
                                    "mismatched types: parameter expected {}, found {}",
                                    self.tn(from),
                                    self.tn(whole)
                                ),
                                span(t),
                            )
                            .with_note(format!("the lambda is used as {}", self.tn(want))),
                        );
                        as_param = Some(from);
                    }
                    declared
                }
                None => from,
            };
            let contextual_item = expected
                .as_ref()
                .and_then(|f| f.items.get(i).copied().flatten());
            // What the reference rules read: aliases expanded.
            let shape = written.as_ref().map(|t| self.pkg.expand(t));
            let written_item = shape.as_ref().and_then(|t| self.callback_parameter_item(t));
            let item = if written.is_some() {
                written_item.or_else(|| Self::value_callback_item(ty))
            } else {
                contextual_item.or_else(|| Self::value_callback_item(ty))
            };
            let contextual_shape = contextual_item.or_else(|| Self::value_callback_item(from));
            if let (Some(written), Some(context), Some(actual)) = (&written, contextual_shape, item)
            {
                if as_param.is_none() && !self.compatible_callback_item(context, actual) {
                    as_param = Some(from);
                    self.diags.push(Diagnostic::error(
                        "E0401",
                        "lambda parameter type or access does not match the callback signature",
                        span(written),
                    ));
                }
            }
            if let Some(pat) = lp.children().find(|c| !c.kind().is_type()) {
                let mutable = first_token(&pat, K::VAR_KW).is_some();
                let item = item.unwrap_or(IteratorItem::Value(Ty::Unknown, None));
                self.declare_parameter_pattern(&pat, item, mutable);
                if pat.kind() != K::IDENT_PAT {
                    let value = self.item_type(item);
                    self.check_binding_pattern(&pat, value);
                } else {
                    let written_ref = self.written_reference(shape.as_ref());
                    let sequence = self.written_sequence(shape.as_ref(), ty, written_ref);
                    let whole = written.as_ref().map_or(Whole::UNKNOWN, |t| self.whole(t));
                    if let Some(local) = first_token(&pat, K::IDENT)
                        .and_then(|name| self.scopes.last_mut()?.get_mut(name.text()))
                    {
                        local.assignment_ref = written_ref;
                        local.written = whole;
                        if mutable
                            && matches!(
                                sequence,
                                AssignmentSequence::Sequence(SequenceKind::List, _)
                            )
                        {
                            local.reference_expectation = None;
                        }
                        local.assignment_sequence = sequence;
                        // Preserve the value type used by the existing adapter
                        // result checks, independently of reference access.
                        local.ty = ty;
                    }
                }
                for name in binders(&pat) {
                    let at = tspan(&name);
                    let Some(local) = self.lookup(name.text()) else {
                        continue;
                    };
                    let access = match &local.reference_expectation {
                        Some(ReferenceExpectation::Direct {
                            target: Some((access, _)),
                            ..
                        }) => Some(*access),
                        _ => match local.iterator_value {
                            Some(IteratorValue::Item(IteratorItem::Tuple(_, access))) => access,
                            _ => None,
                        },
                    };
                    if matches!(
                        local.reference_expectation,
                        Some(ReferenceExpectation::Direct {
                            target: Some((_, Ty::Unknown | Ty::Ref(_))),
                            ..
                        })
                    ) {
                        // Opaque items retain the ownership fallback. Their
                        // access mode does not establish what their fields hold.
                        continue;
                    }
                    if let Some(copy) = self.bind_copy.get(&at).copied().flatten() {
                        self.lambda_bindings.insert(at, (access, copy));
                    }
                }
            }
            items.push(if as_param.is_some() {
                contextual_item
            } else {
                written_item.or(contextual_item)
            });
            params.push(as_param.unwrap_or(ty));
        }
        // A lambda passed straight to a method is left untyped until methods
        // are typed (§3); elsewhere every parameter needs a type.
        let untyped_method = lambda_argument(e)
            .filter(|_| expected.is_none())
            .and_then(|arg| arg.parent()?.parent())
            .filter(|c| c.kind() == K::CALL_EXPR)
            .and_then(|c| c.children().find(|x| is_expr(x.kind())))
            .filter(|callee| callee.kind() == K::FIELD_EXPR);
        let method_arg = untyped_method.is_some();
        let bare: Vec<&SyntaxNode> = lparams
            .iter()
            .filter(|lp| !lp.children().any(|c| c.kind().is_type()))
            .collect();
        if expected.is_none() && !method_arg && !bare.is_empty() {
            let edits = if child(e, K::PARAM_LIST).is_none() {
                let lp = bare[0];
                vec![Edit {
                    span: span(lp),
                    replacement: format!("({}: Type)", lp.text().to_string().trim()),
                }]
            } else {
                bare.iter()
                    .map(|lp| {
                        let end = span(lp).end;
                        Edit {
                            span: end..end,
                            replacement: ": Type".into(),
                        }
                    })
                    .collect()
            };
            self.diags.push(
                Diagnostic::error(
                    "E0401",
                    "cannot infer the lambda parameter type; annotate it or give the binding a fn type",
                    span(bare[0]),
                )
                .with_fix("annotate the parameters", Applicability::HasPlaceholders, edits),
            );
        }
        let ret_want = expected.as_ref().map_or(Ty::Unknown, |x| x.ret);
        let saved = std::mem::replace(&mut self.ret, ret_want);
        let saved_infer = std::mem::replace(&mut self.infer_ret, expected.is_none() && !method_arg);
        let saved_returns_fit = std::mem::replace(&mut self.lambda_returns_fit, true);
        let saved_returns = std::mem::take(&mut self.lambda_returns);
        let opaque = lambda_argument(e)
            .and_then(|arg| arg.parent()?.parent())
            .filter(|call| call.kind() == K::CALL_EXPR)
            .and_then(|call| call.children().find(|c| is_expr(c.kind())))
            .is_some_and(|callee| {
                callee.kind() == K::FIELD_EXPR && self.module_callee(&callee).is_none()
            });
        let saved_opaque = std::mem::replace(&mut self.opaque_callback, opaque);
        self.lambdas += 1;
        let body = e.children().filter(|c| is_expr(c.kind())).last();
        let (found, operand) = match &body {
            Some(b) if b.kind() == K::BLOCK => {
                let (t, tail) = self.block_as(b, ret_want);
                self.expect_result(ret_want, t, tail.as_ref().unwrap_or(b));
                (t, tail)
            }
            Some(b) => {
                let t = self.expr_as(b, ret_want);
                self.expect_result(ret_want, t, b);
                (t, Some(b.clone()))
            }
            None => (Ty::Void, None),
        };
        self.lambdas -= 1;
        let returns = std::mem::replace(&mut self.lambda_returns, saved_returns);
        self.ret = saved;
        self.infer_ret = saved_infer;
        self.opaque_callback = saved_opaque;
        let returns_fit = std::mem::replace(&mut self.lambda_returns_fit, saved_returns_fit);
        if !self.errors_since(start_diags) && returns_fit && !lambda_has_explicit_return(e) {
            if let Some(item) = operand
                .as_ref()
                .and_then(|operand| self.checked_expression_items.get(&span(operand)).copied())
            {
                self.callback_items.insert(span(e), item);
            }
            if lambda_arity(e) == 1 {
                if let Some(&item) = operand.as_ref().and_then(|operand| {
                    self.checked_inner_items
                        .get(&span(&Self::ungroup_expr(operand)))
                }) {
                    self.callback_iterable_items.insert(span(e), item);
                }
                if let Some(result) = operand
                    .as_ref()
                    .and_then(|operand| self.checked_option_callback_result(operand, &lparams[0]))
                {
                    self.callback_option_items.insert(span(e), result);
                }
            }
        }
        self.scopes.pop();
        if !ret_want.is_opaque()
            || untyped_method
                .as_ref()
                .is_some_and(|c| self.has_std_iter_receiver(c))
        {
            self.contextual_lambda_bodies.insert(span(e), found);
        }
        let ret = match ret_want {
            Ty::Unknown | Ty::Ref(_) => {
                // An expected result such as `dyn Trait` has no type here, and
                // the returns need not agree on one.
                let report = (expected.is_none() && !method_arg)
                    || self.result_param_lambdas.contains(&span(e));
                self.lambda_result(returns, found, operand.as_ref(), report)
            }
            r => r,
        };
        let params = params.into_iter().map(Ty::defaulted).collect();
        if method_arg {
            return Ty::Unknown;
        }
        if reported {
            return want;
        }
        // Check the implicit result and each explicit return before
        // publishing evidence for the callback's result type.
        if !self.errors_since(start_diags)
            && returns_fit
            && self.result_operand_fits(ret, found, operand)
        {
            self.checked_return_lambdas.insert(span(e));
        }
        let ret_access = expected.as_ref().and_then(|x| x.ret_access);
        let escaping = expected.is_some_and(|x| x.escaping);
        if ret_access == Some(BorrowAccess::Exclusive) {
            let returned = e
                .descendants()
                .filter(|d| d.kind() == K::RETURN_EXPR)
                .filter(|d| d.ancestors().find(|n| n.kind() == K::LAMBDA).as_ref() == Some(e))
                .filter_map(|d| d.children().find(|c| is_expr(c.kind())));
            for value in body.into_iter().chain(returned) {
                self.require_exclusive_value(&value);
            }
        }
        self.intern_fn(FnTy {
            params,
            items,
            ret,
            ret_access,
            escaping,
        })
    }

    /// E0809 for control flow in `n` that leaves the defer body it is in:
    /// `return`, `try`, and `break`/`continue` not inside a loop of the body.
    /// Lambdas are their own functions and are skipped.
    fn escapes(&mut self, n: &SyntaxNode, word: &str) {
        for c in n.children() {
            let what = match c.kind() {
                K::LAMBDA => continue,
                K::RETURN_EXPR => Some("return"),
                K::PREFIX_EXPR if first_token(&c, K::TRY_KW).is_some() => Some("try"),
                K::BREAK_EXPR | K::CONTINUE_EXPR if jump_target(&c).is_some() => None,
                K::BREAK_EXPR => Some("break"),
                K::CONTINUE_EXPR => Some("continue"),
                _ => None,
            };
            if let Some(what) = what {
                let at = c.first_token().map_or_else(|| span(&c), |t| tspan(&t));
                self.diags.push(
                    Diagnostic::error(
                        "E0809",
                        format!("`{what}` leaves the body of `{word}`"),
                        at,
                    )
                    .with_note(
                        "a defer body runs while its block is already exiting; it cannot return, propagate an error with `try`, or break out of it. Handle errors inside with `catch` (spec §8.5)",
                    ),
                );
            }
            self.escapes(&c, word);
        }
    }

    /// E0809 for a `break` or `continue` with no loop to act on. In a defer
    /// body, [`Self::escapes`] reports it.
    fn check_jump(&mut self, jump: &SyntaxNode) {
        let in_defer = jump
            .ancestors()
            .find(|a| matches!(a.kind(), K::DEFER_STMT | K::LAMBDA))
            .is_some_and(|a| a.kind() == K::DEFER_STMT);
        if in_defer || jump_target(jump).is_some() {
            return;
        }
        let what = match jump.kind() {
            K::BREAK_EXPR => "break",
            _ => "continue",
        };
        self.diags.push(
            Diagnostic::error("E0809", format!("`{what}` is not in a loop"), span(jump))
                .with_note("a lambda, a default value and a constant are not part of a loop around them or around their use (spec §2.3)"),
        );
    }

    /// E0807 when the value of statement-position expression `e` (or of a
    /// branch whose value it is) is an error union (§8.4).
    fn discarded(&mut self, e: &SyntaxNode) -> bool {
        let inner: Vec<SyntaxNode> = match e.kind() {
            K::PAREN_EXPR => e.children().filter(|c| is_expr(c.kind())).collect(),
            K::BLOCK => match e.children().last() {
                Some(s) if s.kind() == K::EXPR_STMT => {
                    s.children().filter(|c| is_expr(c.kind())).collect()
                }
                Some(s) if is_expr(s.kind()) => vec![s],
                _ => Vec::new(),
            },
            K::IF_EXPR => e
                .children()
                .filter(|c| is_expr(c.kind()))
                .skip(usize::from(child(e, K::LET_COND).is_none()))
                .collect(),
            K::MATCH_EXPR => e
                .children()
                .filter(|c| c.kind() == K::MATCH_ARM)
                .filter_map(|a| a.children().filter(|c| is_expr(c.kind())).last())
                .collect(),
            _ => {
                if !self.union_exprs.contains(&span(e)) {
                    return false;
                }
                self.say(
                    Diagnostic::error(
                        "E0807",
                        format!(
                            "error union discarded: `{}` may fail, and its error is not handled",
                            e.text().to_string().trim()
                        ),
                        span(e),
                    )
                    .with_note(
                        "handle the error with `try`, `catch` or `match`, or unwrap it with `!` (spec §8.4)",
                    ),
                );
                return true;
            }
        };
        let mut any = false;
        for i in inner {
            any |= self.discarded(&i);
        }
        any
    }

    /// E0807 when `body`, whose value is thrown away, ends in an error: the
    /// branch of an `if` without `else` and a loop body (§8.4).
    fn check_dropped(&mut self, body: &SyntaxNode) {
        let mut values = Vec::new();
        tails(body, &mut values);
        for v in values {
            let ty = self.value_type(&v);
            let union = v.kind() != K::OK_EXPR && self.union_exprs.contains(&span(&v));
            let bare = v.kind() == K::ERROR_EXPR || self.is_error(ty);
            let union = union && (v.kind() == K::CALL_EXPR || !bare);
            if !union && !bare {
                continue;
            }
            let text = v.text().to_string();
            let text = text.trim();
            let message = if union {
                format!("error union discarded: `{text}` may fail, and its error is not handled")
            } else {
                format!("error value discarded: `{text}` is not returned")
            };
            // The error sets the function returns: `Some(None)` for any set.
            let sets = match self.ret {
                Ty::Union(u) => Some(self.unions[u as usize].set.clone()),
                Ty::Enum(id) if self.enums[id as usize].error_set => Some(Some(vec![id])),
                _ => None,
            };
            let holds =
                |id: &u32| matches!(&sets, Some(s) if s.as_ref().is_none_or(|s| s.contains(id)));
            let returnable = match ty {
                Ty::Enum(id) => holds(&id),
                Ty::Union(u) => {
                    matches!(self.ret, Ty::Union(_))
                        && match &self.unions[u as usize].set {
                            Some(have) => have.iter().all(holds),
                            None => matches!(sets, Some(None)),
                        }
                }
                _ => first_token(&v, K::IDENT).is_some_and(|case| {
                    matches!(&sets, Some(s) if s.as_ref().is_none_or(|s| s.iter().any(|&id| {
                        self.enums[id as usize].cases.iter().any(|c| c.name == case.text())
                    })))
                }),
            };
            // A call's plain error value may be its ordinary result.
            let named = matches!(
                v.kind(),
                K::ERROR_EXPR | K::PATH_EXPR | K::FIELD_EXPR | K::INDEX_EXPR | K::UNWRAP_EXPR
            );
            let fix = match (union, returnable) {
                (true, true) => format!("write `try {text}`"),
                (true, false) => "handle it here with `match`".to_string(),
                (false, true) if named => format!("write `return {text}`"),
                (false, _) if v.kind() == K::ERROR_EXPR => "remove it".to_string(),
                (false, _) => "bind it with `let` and use it".to_string(),
            };
            self.say(
                Diagnostic::error("E0807", message, span(&v))
                    .with_note(format!("this value is thrown away: {fix} (spec §8.4)")),
            );
        }
    }

    fn check_loop_body(&mut self, e: &SyntaxNode) {
        if let Some(body) = child(e, K::BLOCK) {
            self.check_dropped(&body);
        }
    }

    fn binding(&mut self, s: &SyntaxNode) {
        let start_diags = self.diags.len();
        let original_type = s.children().find(|c| c.kind().is_type());
        let declared = original_type.as_ref().map(|t| self.lower_written(t));
        let written = original_type.as_ref().map(|t| self.pkg.expand(t));
        let mut reference_expectation = written
            .as_ref()
            .and_then(|t| self.destination_expectation(t));
        let whole = (original_type.as_ref()).map_or(Whole::UNKNOWN, |t| self.whole(t));
        let init = s.children().find(|c| is_expr(c.kind()));
        let found = init.as_ref().map_or(Ty::Unknown, |e| {
            self.expr_as(e, declared.unwrap_or(Ty::Unknown))
        });
        let projected_param = if declared.is_none() && found.is_opaque() {
            init.as_ref().and_then(|e| {
                let mut results = Vec::new();
                tails(e, &mut results);
                results
                    .iter()
                    .find_map(|e| self.param_values.get(&span(e)).copied())
            })
        } else {
            None
        };
        let ty = match (declared, &init) {
            (Some(d), Some(e)) => {
                let reference = reference_expectation.as_ref();
                if self.holds_slice(whole) {
                    self.record_moved_reference(reference, d, found, e);
                } else {
                    self.record_owned_use(reference, d, found, e);
                }
                self.expect_reference(d, reference_expectation.as_ref(), found, e, true);
                d
            }
            (Some(d), None) => d,
            (None, Some(e)) => {
                if found == Ty::IntLit {
                    self.literal_range(Int::I64, e);
                }
                found.defaulted()
            }
            (None, None) => found.defaulted(),
        };
        let mutable = s.kind() == K::VAR_STMT;
        if let Some(init) = init
            .as_ref()
            .filter(|e| written.is_none() && self.reference_values.contains(&span(e)))
        {
            reference_expectation = Some(ReferenceExpectation::Direct {
                written: "a reference".into(),
                node: None,
                target: if mutable {
                    None
                } else {
                    self.borrowed_struct_receiver(init)
                        .map(|(id, access)| (access, Ty::Struct(id)))
                        .or_else(|| {
                            let IteratorItem::Value(ty, Some(access)) =
                                self.expression_item(init, found)?
                            else {
                                return None;
                            };
                            (Self::scalar_copies(ty) || matches!(ty, Ty::String | Ty::List(_)))
                                .then_some((access, ty))
                        })
                },
            });
        }
        let ownership = match (&written, &init) {
            (Some(written), _) => {
                self.written_ownership(written, reference_expectation.as_ref(), ty)
            }
            (None, Some(init)) => self.ownership_of(init),
            (None, None) => Ownership::default(),
        };
        let let_kw = first_token(s, K::LET_KW).map(|t| tspan(&t));
        let known = init.as_ref().map_or(Ty::Unknown, |e| self.value_type(e));
        let pats: Vec<_> = s
            .children()
            .filter(|c| !c.kind().is_type() && !is_expr(c.kind()))
            .collect();
        let single = pats.len() == 1 && pats[0].kind() == K::IDENT_PAT;
        let stable = single
            && (!mutable
                || first_token(&pats[0], K::IDENT)
                    .is_some_and(|name| Self::binding_is_unrebound(s, name.text())));
        // Assignments to a name of unknown type are not checked.
        let known = if stable { known } else { Ty::Unknown };
        if single
            && written.is_none()
            && init
                .as_ref()
                .is_some_and(|e| self.reference_values.contains(&span(e)))
        {
            if let Some(name) = first_token(&pats[0], K::IDENT) {
                self.inferred_reference_bindings.insert(tspan(&name));
            }
        }
        let iterator_value = if single {
            written
                .as_ref()
                .and_then(|t| self.written_receiver_value(t))
                .filter(|v| !mutable || matches!(v, IteratorValue::Cursor(_)))
                .or_else(|| {
                    (written.is_none() && stable)
                        .then(|| init.as_ref().and_then(|e| self.iterator_value(e)))
                        .flatten()
                })
        } else {
            None
        };
        let rebound_map = if single && mutable && !self.errors_since(start_diags) {
            first_token(&pats[0], K::IDENT).and_then(|name| {
                self.rebound_map_receiver(
                    s,
                    name.text(),
                    init.as_ref()?,
                    reference_expectation.as_ref()?,
                )
            })
        } else {
            None
        };
        let valid = !self.errors_since(start_diags);
        let let_aggregate = if single && !mutable && valid {
            init.as_ref()
                .filter(|e| {
                    !self.reference_values.contains(&span(e))
                        && !matches!(self.ownership_of(e).value, Held::Borrowed(_))
                })
                .and_then(|e| match original_type {
                    Some(t) => {
                        let t = Self::ungroup_aggregate_type(t);
                        matches!(t.kind(), K::TUPLE_TYPE | K::ARRAY_TYPE)
                            .then_some(LetAggregate::Written(t))
                    }
                    None => {
                        let e = Self::ungroup_expr(e);
                        (e.kind() == K::TUPLE_EXPR).then_some(LetAggregate::TupleLiteral(e))
                    }
                })
        } else {
            None
        };
        let string_reference = if single && valid {
            init.as_ref()
                .and_then(|e| self.string_reference_source(e))
                .and_then(|source| {
                    if written.is_none() {
                        Some(source)
                    } else {
                        let target = Self::string_reference_target(reference_expectation.as_ref())?;
                        Self::string_reborrow_compatible(target, source).then_some(target)
                    }
                })
        } else {
            None
        };
        if let Some((_, access)) = string_reference {
            self.checked_string_reborrows.insert(span(s), access);
            if let Some(init) = init
                .as_ref()
                .filter(|e| self.string_local_borrow(e).is_some())
            {
                self.string_local_borrows
                    .insert(span(&Self::ungroup_expr(init)));
            }
        }
        let method_receiver = if rebound_map.is_some() {
            rebound_map
        } else if stable && valid {
            let source = init.as_ref().and_then(|e| self.method_argument_receiver(e));
            if string_reference.is_some() && source.is_some() {
                string_reference
            } else if declared.is_none() {
                source
            } else {
                match (&reference_expectation, source) {
                    (
                        Some(ReferenceExpectation::Direct {
                            target: Some((access, ty)),
                            ..
                        }),
                        Some((pointee, source_access)),
                    ) if (matches!(ty, Ty::Map(_) | Ty::List(_))
                        || self.is_prelude_option(*ty))
                        && *ty == pointee
                        && (*access == BorrowAccess::Shared || *access == source_access) =>
                    {
                        Some((*ty, *access))
                    }
                    _ => None,
                }
            }
        } else {
            None
        };
        if (rebound_map.is_none() && matches!(method_receiver, Some((Ty::Map(_), _))))
            || (!mutable && matches!(method_receiver, Some((Ty::List(_), _))))
            || (declared.is_none()
                && matches!(iterator_value, Some(IteratorValue::Set(_, Some(_)))))
        {
            self.checked_collection_aliases.insert(span(s));
        }
        let generic_self = if single && !mutable && declared.is_none() {
            init.as_ref().and_then(|e| self.generic_self_receiver(e))
        } else {
            None
        };
        // Assignments to rebindable locals do not establish iterator item
        // provenance. Only a stable binding can preserve the split result type.
        let ty = if matches!(ty, Ty::Iter(_)) && (!single || mutable) {
            Ty::Unknown
        } else {
            ty
        };
        let written_ref = if single {
            self.written_reference(written.as_ref())
        } else {
            None
        };
        if pats.len() == 1 && pats[0].kind() == K::WILDCARD_PAT {
            if let Some(e) = &init {
                self.discarded(e);
            }
        }
        // Keep the pointee separate from the borrow's value type.
        let inferred_immutable = single && !mutable && declared.is_none();
        if inferred_immutable {
            if let Some(IteratorItem::Value(ty @ Ty::List(list), Some(access))) = init
                .as_ref()
                .and_then(|expr| self.expression_item(expr, ty))
            {
                if matches!(self.composites.elems[list], Ty::Tuple(_)) {
                    reference_expectation = Some(ReferenceExpectation::Direct {
                        written: "a reference".into(),
                        node: None,
                        target: Some((access, ty)),
                    });
                }
            }
        }
        let pointee = if inferred_immutable {
            match init
                .as_ref()
                .map_or(Ty::Unknown, |e| self.shared_pointee(e))
            {
                Ty::Struct(id) => SharedPointee::InferredStruct(id),
                t @ (Ty::List(_) | Ty::Map(_) | Ty::String) => SharedPointee::Resolved(t),
                _ => SharedPointee::Unknown,
            }
        } else {
            SharedPointee::Unknown
        };
        let (assignment_ref, assignment_sequence) = if !single {
            (None, AssignmentSequence::Unknown)
        } else if inferred_immutable {
            match &init {
                Some(e) => self.assignment_reference(e).map_or_else(
                    || (None, self.expression_sequence(e)),
                    |(reference, shape)| (Some(reference), shape),
                ),
                None => (None, AssignmentSequence::Unknown),
            }
        } else {
            (
                written_ref,
                self.written_sequence(written.as_ref(), ty, written_ref),
            )
        };
        let option_reference = if single && !mutable {
            init.as_ref()
                .and_then(|e| {
                    self.option_borrow(e)
                        .map(|(ty, access)| (ty, access, OptionBindingSource::Reborrow))
                        .or_else(|| {
                            self.lookup(single_ident(&Self::ungroup_expr(e))?.text())?
                                .option_reference
                                .filter(|(_, access, _)| *access == BorrowAccess::Shared)
                        })
                })
                .filter(|(ty, access, _)| {
                    written.as_ref().is_none_or(|t| {
                        t.kind() == K::REF_TYPE
                            && ref_access(t) == Some(*access)
                            && t.children()
                                .find(|c| c.kind().is_type())
                                .is_some_and(|inner| self.lower(&inner) == *ty)
                    })
                })
        } else {
            None
        };
        let option_payload_reference = if single && !mutable && !self.errors_since(start_diags) {
            init.as_ref().and_then(|init| {
                let payload = self.checked_option_value(init);
                if written.is_some() {
                    let (id, access) =
                        self.written_option_payload(ty, reference_expectation.as_ref())?;
                    if let Some((owner, _, source)) = payload {
                        return (owner == id).then_some((id, access, source));
                    }
                    let (owner, _) = self.option_constructor_borrow(init, Some(access))?;
                    (owner == id).then_some((id, access, OptionBindingSource::WrittenPayload))
                } else {
                    self.option_constructor_borrow(init, None)
                        .map(|(id, access)| (id, access, OptionBindingSource::InferredPayload))
                        .or(payload)
                }
            })
        } else {
            None
        };
        if inferred_immutable && reference_expectation.is_none() {
            reference_expectation = init
                .as_ref()
                .and_then(|e| single_ident(&Self::ungroup_expr(e)))
                .and_then(|name| self.lookup(name.text()))
                .and_then(|local| local.reference_expectation.as_ref())
                .filter(|reference| matches!(reference, ReferenceExpectation::Option(_)))
                .cloned();
        }
        // References lower to Unknown. Keep the enum identity and store the
        // payload's pointee and access separately.
        let ty = if inferred_immutable && option_payload_reference.is_some() {
            self.prelude_option_id()
                .and_then(|g| self.instantiate(g, vec![Ty::Unknown]))
                .map_or(ty, Ty::Enum)
        } else {
            ty
        };
        let borrowed_option_payload = if inferred_immutable {
            init.as_ref().and_then(|e| self.option_payload_view(e))
        } else {
            None
        };
        let call_sequence = if inferred_immutable {
            init.as_ref()
                .map_or_else(Vec::new, |e| self.argument_call_sequence(e))
        } else if single && !mutable {
            self.written_call_sequence(written.as_ref(), ty)
        } else {
            Vec::new()
        };
        let named_iter_value = single
            && init.as_ref().is_some_and(|e| {
                self.named_iter_value_has_evidence(e)
                    && declared.is_none_or(|d| {
                        (d == found || matches!((d, found), (Ty::Int(_), Ty::IntLit)))
                            && !found.is_opaque()
                            && self.written_call_sequence(written.as_ref(), d)
                                == self.argument_call_sequence(e)
                    })
            })
            && !self.errors_since(start_diags)
            && (!mutable
                || first_token(&pats[0], K::IDENT)
                    .is_some_and(|name| Self::binding_is_unrebound(s, name.text())));
        let string_item = if inferred_immutable {
            init.as_ref().and_then(|e| self.string_iterator_item(e))
        } else {
            None
        };
        let std_iter = inferred_immutable
            && init
                .as_ref()
                .is_some_and(|e| self.expr_owner.get(&span(e)) == Some(&Owner::StdIter));
        let checked_callback_return = single
            && !mutable
            && matches!(ty, Ty::Func(_))
            && !self.errors_since(start_diags)
            && init
                .as_ref()
                .is_some_and(|e| self.has_checked_callback_return(e));
        let mut hint = Hint::None;
        if single && ty.is_opaque() {
            if let Some(w) = &written {
                hint = self.type_hints(w);
            }
            if let Some(e) = &init {
                if hint == Hint::None {
                    hint = self.expr_hint(e);
                }
            }
        }
        let tuple_references = init
            .as_ref()
            .map(|e| self.tuple_reference_elements(e))
            .unwrap_or_default();
        let pattern_item = written
            .as_ref()
            .and_then(|t| {
                self.written_tuple_value(t).or_else(|| {
                    let access = ref_access(t)?;
                    let ty = self.ref_pointee(t, None);
                    Some(IteratorItem::Value(ty, Some(access)))
                })
            })
            .or_else(|| {
                let init = init.as_ref().filter(|_| written.is_none())?;
                self.borrowed_struct_places
                    .get(&span(&Self::ungroup_expr(init)))
                    .map(|&(id, access)| IteratorItem::Value(Ty::Struct(id), Some(access)))
                    .or_else(|| self.expression_item(init, ty))
            })
            .unwrap_or(IteratorItem::value(ty, None));
        let value = match (self.item_type(pattern_item), &init) {
            (Ty::Unknown, Some(init)) => self.receiver_type(init),
            (t, _) => t,
        };
        for p in &pats {
            if p.kind() == K::TUPLE_PAT && p.children().count() == tuple_references.len() {
                for (element, &reference) in p.children().zip(&tuple_references) {
                    if reference && element.kind() == K::IDENT_PAT {
                        if let Some(name) = first_token(&element, K::IDENT) {
                            self.inferred_reference_bindings.insert(tspan(&name));
                        }
                    }
                }
            }
            if !single {
                if init
                    .as_ref()
                    .is_some_and(|e| self.hidden_exprs.contains(&span(&Self::ungroup_expr(e))))
                {
                    self.hidden_exprs.insert(span(p));
                }
                self.declare_local_pattern(p, pattern_item, mutable, let_kw.as_ref());
                self.check_binding_pattern(p, value);
                continue;
            }
            self.check_binding_pattern(p, value);
            for t in idents_of_pat(p) {
                self.record_type(tspan(&t), whole.or(ty));
                if option_payload_reference.is_some() {
                    self.reference_option_holders.insert(tspan(&t));
                }
                self.declare(
                    t.text(),
                    Local {
                        iterator_value,
                        method_receiver,
                        string_reference,
                        projected_param,
                        generic_self,
                        reference_expectation: reference_expectation.clone(),
                        tuple_references: if single && !mutable {
                            tuple_references.clone()
                        } else {
                            Box::default()
                        },
                        ownership,
                        borrowed_option_payload: borrowed_option_payload.clone(),
                        option_payload_reference,
                        option_reference,
                        mutable,
                        ty,
                        written: whole,
                        let_kw: let_kw.clone(),
                        declared: known,
                        let_aggregate: let_aggregate.clone(),
                        untyped_err: false,
                        assignment_ref,
                        assignment_sequence: assignment_sequence.clone(),
                        pointee,
                        call_sequence: call_sequence.clone(),
                        named_iter_value,
                        string_item,
                        std_iter,
                        checked_callback_return,
                        hint,
                    },
                );
            }
        }
    }

    fn ungroup_aggregate_type(mut ty: SyntaxNode) -> SyntaxNode {
        while ty.kind() == K::TUPLE_TYPE && first_token(&ty, K::COMMA).is_none() {
            let Some(inner) = ty.children().find(|c| c.kind().is_type()) else {
                break;
            };
            ty = inner;
        }
        ty
    }

    /// Tuple shapes are not lowered into Ty. Keep reference evidence for
    /// each position of a literal or an immutable tuple binding.
    fn tuple_reference_elements(&self, e: &SyntaxNode) -> Box<[bool]> {
        let e = Self::ungroup_expr(e);
        match e.kind() {
            K::TUPLE_EXPR => e
                .children()
                .filter(|c| is_expr(c.kind()))
                .map(|c| self.reference_values.contains(&span(&c)))
                .collect(),
            K::PATH_EXPR => single_ident(&e)
                .and_then(|name| self.lookup(name.text()))
                .map(|l| l.tuple_references.clone())
                .unwrap_or_default(),
            _ => Box::default(),
        }
    }

    /// Establish a body-wide invariant without inferring types across joins.
    /// A rebind must be a plain statement in the function's outer block and
    /// copy an immutable, unshadowed parameter with the same written list.
    fn prove_shared_list_parameters(
        &self,
        function: &SyntaxNode,
        scope: &mut HashMap<String, Local>,
    ) {
        if !self.prelude_name_unshadowed("List") || generic_in_scope(function, "List") {
            return;
        }
        let eligible: HashMap<_, _> = child(function, K::PARAM_LIST)
            .into_iter()
            .flat_map(|list| list.children())
            .filter(|p| !p.children().any(|c| is_expr(c.kind())))
            .filter_map(|p| {
                let name = first_token(&child(&p, K::IDENT_PAT)?, K::IDENT)?
                    .text()
                    .to_string();
                let local = scope.get(&name)?;
                let AssignmentRef::Shared(ty @ Ty::List(_)) = local.assignment_ref? else {
                    return None;
                };
                self.proven_list_parameter_shape(ty, &local.assignment_sequence)
                    .then_some((name, (ty, local.mutable)))
            })
            .collect();
        if !eligible.values().any(|(_, mutable)| *mutable) {
            return;
        }
        let body = child(function, K::BLOCK).or_else(|| child(function, K::FN_BODY));
        let Some(body) = body else { return };
        let shadowed: HashSet<_> = body
            .descendants()
            .filter(|node| {
                matches!(
                    node.kind(),
                    K::IDENT_PAT | K::FIELD_PAT | K::ERROR_BIND_PAT | K::LAMBDA_PARAM
                )
            })
            .filter_map(|node| first_token(&node, K::IDENT).map(|t| t.text().to_string()))
            .collect();
        let mentions = |node: &SyntaxNode, name: &str| {
            node.descendants().any(|n| {
                n.kind() == K::PATH_EXPR && single_ident(&n).is_some_and(|t| t.text() == name)
            })
        };
        let directly_borrowed_mutably = |name: &str| {
            body.descendants().any(|node| {
                node.kind() == K::PREFIX_EXPR
                    && first_token(&node, K::AMP_MUT).is_some()
                    && mentions(&node, name)
            })
        };
        let sources: HashMap<_, _> = eligible
            .iter()
            .filter(|(name, (_, mutable))| {
                !mutable && !shadowed.contains(*name) && !directly_borrowed_mutably(name)
            })
            .map(|(name, (ty, _))| (name.as_str(), *ty))
            .collect();
        for (name, &(ty, mutable)) in &eligible {
            if !mutable {
                continue;
            }
            let stable = body.descendants().all(|node| match node.kind() {
                K::ASSIGN_STMT => {
                    let mut exprs = node.children().filter(|c| is_expr(c.kind()));
                    let Some(target) = exprs.next() else {
                        return true;
                    };
                    if !mentions(&target, name) {
                        return true;
                    }
                    let target = Self::ungroup_expr(&target);
                    node.parent().as_ref() == Some(&body)
                        && node.children_with_tokens().any(|c| c.kind() == K::EQ)
                        && target.kind() == K::PATH_EXPR
                        && single_ident(&target).is_some_and(|t| t.text() == name)
                        && exprs.next().is_some_and(|value| {
                            let rhs = Self::ungroup_expr(&value);
                            rhs.kind() == K::PATH_EXPR
                                && single_ident(&rhs)
                                    .is_some_and(|source| sources.get(source.text()) == Some(&ty))
                        })
                }
                K::PREFIX_EXPR if first_token(&node, K::AMP_MUT).is_some() => {
                    !mentions(&node, name)
                }
                _ => true,
            });
            if stable {
                if let Some(local) = scope.get_mut(name) {
                    local.pointee = SharedPointee::StableListParameter(ty);
                }
            }
        }
    }

    /// #99's shape evidence distinguishes lists from collapsed arrays and
    /// slices. Only fully known chains of lists with simple leaves qualify.
    fn proven_list_parameter_shape(&self, ty: Ty, shape: &AssignmentSequence) -> bool {
        match (ty, shape) {
            (Ty::List(i), AssignmentSequence::Sequence(SequenceKind::List, element)) => {
                self.proven_list_parameter_shape(self.element(i), element)
            }
            (
                Ty::Int(_) | Ty::Bool | Ty::Char | Ty::String | Ty::Param(_),
                AssignmentSequence::Unknown,
            ) => true,
            _ => false,
        }
    }

    fn string_local_borrow(&self, expr: &SyntaxNode) -> Option<(Ty, BorrowAccess)> {
        let expr = Self::ungroup_expr(expr);
        if expr.kind() != K::PREFIX_EXPR {
            return None;
        }
        let access = ref_access(&expr)?;
        let target = Self::ungroup_expr(&expr.children().find(|c| is_expr(c.kind()))?);
        let local = self.lookup(single_ident(&target)?.text())?;
        (local.ty == Ty::String
            && local.string_reference.is_none()
            && local.reference_expectation.is_none()
            && local.assignment_ref.is_none()
            && (access == BorrowAccess::Shared || local.mutable))
            .then_some((Ty::String, access))
    }

    fn string_reference_source(&self, expr: &SyntaxNode) -> Option<(Ty, BorrowAccess)> {
        let expr = Self::ungroup_expr(expr);
        if expr.kind() == K::PREFIX_EXPR {
            return self.string_local_borrow(&expr);
        }
        let local = self.lookup(single_ident(&expr)?.text())?;
        local
            .string_reference
            .or_else(|| Self::string_reference_target(local.reference_expectation.as_ref()))
    }

    fn string_reference_target(
        expectation: Option<&ReferenceExpectation>,
    ) -> Option<(Ty, BorrowAccess)> {
        match expectation? {
            ReferenceExpectation::Direct {
                target: Some((access, ty @ (Ty::String | Ty::Str))),
                ..
            } => Some((*ty, *access)),
            _ => None,
        }
    }

    fn string_reborrow_compatible(
        (target, access): (Ty, BorrowAccess),
        (source, source_access): (Ty, BorrowAccess),
    ) -> bool {
        match access {
            BorrowAccess::Exclusive => target == source && source_access == access,
            BorrowAccess::Shared => target == source || (target == Ty::Str && source == Ty::String),
        }
    }

    fn assign(&mut self, s: &SyntaxNode) {
        let start_diags = self.diags.len();
        let mut exprs = s.children().filter(|c| is_expr(c.kind()));
        let (Some(target), value) = (exprs.next(), exprs.next()) else {
            return;
        };
        let op = s
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| {
                matches!(
                    t.kind(),
                    K::EQ | K::PLUS_EQ | K::MINUS_EQ | K::STAR_EQ | K::SLASH_EQ | K::PERCENT_EQ
                )
            });
        let target_ty = self.expr(&target);
        // An element of a map, or of a list behind a reference, has no type yet.
        let want = match target_ty {
            Ty::Unknown => self.element_type(&target),
            _ => target_ty,
        };
        let value_ty = value
            .as_ref()
            .map_or(Ty::Unknown, |v| self.expr_as(v, want));
        // A field or element write through an owned binding requires `var`.
        // Writes through references are checked below.
        let mut root = target.clone();
        let mut through_field = false;
        let mut through_index = false;
        let mut projections = Vec::new();
        while matches!(root.kind(), K::FIELD_EXPR | K::INDEX_EXPR | K::PAREN_EXPR) {
            through_field |= root.kind() == K::FIELD_EXPR;
            through_index |= root.kind() == K::INDEX_EXPR;
            match root.children().find(|c| is_expr(c.kind())) {
                Some(r) => {
                    if root.kind() != K::PAREN_EXPR {
                        projections.push(root);
                    }
                    root = r;
                }
                None => break,
            }
        }
        let mut shared_list = None;
        let mut owned_scalar = false;
        let mut reference_expectation = None;
        let mut string_target = None;
        let projected = through_field || through_index;
        if root.kind() == K::PATH_EXPR {
            if let Some(name) = single_ident(&root) {
                if let Some(local) = self.lookup(name.text()) {
                    if !projected {
                        reference_expectation = local.reference_expectation.clone();
                    }
                    if local.mutable && !projected && op.as_ref().is_some_and(|t| t.kind() == K::EQ)
                    {
                        string_target = local.string_reference.or_else(|| {
                            Self::string_reference_target(local.reference_expectation.as_ref())
                        });
                        owned_scalar = local.reference_expectation.is_none()
                            && local.assignment_ref.is_none()
                            && Self::scalar_copies(target_ty);
                        if let Some(AssignmentRef::Shared(t @ Ty::List(_))) = local.assignment_ref {
                            if matches!(
                                local.assignment_sequence,
                                AssignmentSequence::Sequence(SequenceKind::List, _)
                            ) {
                                shared_list = Some((t, local.assignment_sequence.clone()));
                            }
                        }
                    }
                    let owned_struct =
                        matches!(local.ty, Ty::Struct(_)) && local.reference_expectation.is_none();
                    let owned_list = through_index
                        && matches!(local.ty, Ty::List(_))
                        && local.reference_expectation.is_none()
                        && local.assignment_ref.is_none()
                        && !matches!(local.ownership.value, Held::Borrowed(_))
                        && !matches!(
                            local.assignment_sequence,
                            AssignmentSequence::Sequence(SequenceKind::Slice, _)
                        );
                    if !local.mutable
                        && (!projected
                            || owned_struct
                            || owned_list
                            || local.let_aggregate.as_ref().is_some_and(|aggregate| {
                                self.owns_aggregate_projection(aggregate, &projections)
                            }))
                    {
                        let msg = if through_index {
                            format!(
                                "cannot assign to an element of immutable binding `{}`",
                                name.text()
                            )
                        } else if through_field {
                            format!(
                                "cannot assign to a field of immutable binding `{}`",
                                name.text()
                            )
                        } else {
                            format!("cannot assign twice to immutable binding `{}`", name.text())
                        };
                        let mut d = Diagnostic::error("E0301", msg, span(&target)).with_note(
                            "`let` binds immutably; use `var` for a mutable binding (spec §3)",
                        );
                        if let Some(kw) = local.let_kw.clone() {
                            d = d
                                .with_label(kw.clone(), "declared immutable here")
                                .with_fix(
                                    "declare it with `var`",
                                    Applicability::MachineApplicable,
                                    vec![Edit {
                                        span: kw,
                                        replacement: "var".into(),
                                    }],
                                );
                        }
                        self.diags.push(d);
                    }
                }
            }
        }
        if projected && !self.diags[start_diags..].iter().any(|d| d.code == "E0301") {
            self.check_write_through(&target);
        }
        if let Some(v) = value {
            let owned = self.owned_place(&target, target_ty);
            match &reference_expectation {
                Some(ReferenceExpectation::Tuple(item)) => self.record_tuple_use(*item, &v),
                None => self.record_borrowed_use(owned, &v),
                _ => {}
            }
            if owned_scalar {
                let rhs = Self::ungroup_expr(&v);
                if matches!(
                    self.iterator_value(&rhs),
                    Some(IteratorValue::Item(IteratorItem::Value(ty, Some(_)))) if ty == target_ty
                ) {
                    self.scalar_reference_reads.insert(span(&rhs));
                }
            }
            let compound = op.is_some_and(|t| t.kind() != K::EQ);
            if compound && !want.is_int() && !want.is_opaque() {
                self.diags.push(Diagnostic::error(
                    "E0401",
                    format!(
                        "mismatched types: expected an integer, found {}",
                        self.tn(want)
                    ),
                    span(&target),
                ));
            } else if !self.check_reference(reference_expectation.as_ref(), value_ty, &v, false) {
                if let Some((expected, shape)) = shared_list {
                    self.expect_shared_list_assignment(expected, &shape, value_ty, &v);
                } else {
                    self.expect(want, value_ty, &v);
                }
            }
            if let Some((ty, access)) = string_target {
                let mut values = Vec::new();
                tails(&v, &mut values);
                if !self.errors_since(start_diags) {
                    let mut complete = !values.is_empty();
                    let mut compatible = complete;
                    for value in values {
                        if self.string_reference_source(&value).is_some_and(|source| {
                            Self::string_reborrow_compatible((ty, access), source)
                        }) && single_ident(&value)
                            .zip(single_ident(&root))
                            .is_some_and(|(source, target)| source.text() != target.text())
                        {
                            self.string_assignment_tails.insert(span(&value), access);
                        } else if self.string_local_borrow(&value).is_some_and(|source| {
                            Self::string_reborrow_compatible((ty, access), source)
                        }) {
                            self.string_local_borrows.insert(span(&value));
                        } else {
                            complete = false;
                            compatible &=
                                self.call_ref_access
                                    .get(&span(&value))
                                    .is_some_and(|result| {
                                        Self::string_reborrow_compatible(
                                            (ty, access),
                                            (result.pointee, result.access),
                                        )
                                    });
                        }
                    }
                    if complete {
                        self.checked_string_reborrows.insert(span(s), access);
                    } else if compatible {
                        // The call's signature establishes the replacement type,
                        // while the ordinary call analysis supplies its loans.
                        self.string_reference_replacements.insert(span(s));
                    }
                }
            }
        }
    }

    /// Follow only tuple slots and fixed-array elements of a directly owned `let`.
    /// A reference encountered along the path belongs to the borrow checker.
    fn owns_aggregate_projection(&self, aggregate: &LetAggregate, path: &[SyntaxNode]) -> bool {
        let slot = |projection: &SyntaxNode| {
            first_token(projection, K::INT)?
                .text()
                .parse::<usize>()
                .ok()
        };
        match aggregate {
            LetAggregate::Written(ty) => {
                let element = path.iter().rev().try_fold(ty.clone(), |ty, projection| {
                    let ty = Self::ungroup_aggregate_type(ty);
                    let mut parts = ty.children().filter(|c| c.kind().is_type());
                    match (ty.kind(), projection.kind()) {
                        (K::TUPLE_TYPE, K::FIELD_EXPR) => parts.nth(slot(projection)?),
                        (K::ARRAY_TYPE, K::INDEX_EXPR) => {
                            let index =
                                projection.children().filter(|c| is_expr(c.kind())).nth(1)?;
                            if Self::ungroup_expr(&index).kind() == K::RANGE_EXPR {
                                return None;
                            }
                            parts.next()
                        }
                        _ => None,
                    }
                });
                element.is_some_and(|ty| {
                    let ty = Self::ungroup_aggregate_type(self.pkg.expand(&ty));
                    !matches!(ty.kind(), K::REF_TYPE | K::SLICE_TYPE)
                })
            }
            LetAggregate::TupleLiteral(tuple) => {
                let element = path.iter().rev().try_fold(tuple.clone(), |e, projection| {
                    let e = Self::ungroup_expr(&e);
                    if e.kind() != K::TUPLE_EXPR || projection.kind() != K::FIELD_EXPR {
                        return None;
                    }
                    e.children()
                        .filter(|c| is_expr(c.kind()))
                        .nth(slot(projection)?)
                });
                element.as_ref().is_some_and(Self::is_owned_literal)
            }
        }
    }

    /// Inferred slot types do not always retain their reference access.
    /// A scalar literal, or a tuple built only from such literals, proves ownership.
    fn is_owned_literal(e: &SyntaxNode) -> bool {
        let e = Self::ungroup_expr(e);
        match e.kind() {
            K::LITERAL => e.children_with_tokens().any(|part| {
                matches!(
                    part.kind(),
                    K::INT | K::FLOAT | K::TRUE_KW | K::FALSE_KW | K::CHAR
                )
            }),
            K::TUPLE_EXPR => e
                .children()
                .filter(|c| is_expr(c.kind()))
                .all(|c| Self::is_owned_literal(&c)),
            _ => false,
        }
    }

    fn expect_shared_list_assignment(
        &mut self,
        expected: Ty,
        expected_shape: &AssignmentSequence,
        value_ty: Ty,
        value: &SyntaxNode,
    ) {
        if value_ty == Ty::Never {
            return;
        }
        let rhs = Self::ungroup_expr(value);
        let found = match self.assignment_reference(&rhs) {
            Some((AssignmentRef::Shared(t), shape)) => {
                if expected_shape.matches(&shape) && self.shared_list_elements_match(expected, t) {
                    return;
                }
                if value_ty == Ty::Str {
                    self.tn(value_ty)
                } else {
                    format!("&{}", self.assignment_type_name(t, &shape))
                }
            }
            Some((AssignmentRef::Exclusive, _)) => "an exclusive reference".into(),
            None if !value_ty.is_opaque() => self.tn(value_ty),
            None if rhs.kind() == K::LIST_EXPR => "an owned list".into(),
            None => return,
        };
        self.diags.push(Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected &{}, found {found}",
                self.assignment_type_name(expected, expected_shape)
            ),
            span(value),
        ));
    }

    fn shared_list_elements_match(&self, expected: Ty, found: Ty) -> bool {
        match (expected, found) {
            (Ty::List(a), Ty::List(b)) => {
                self.shared_list_elements_match(self.element(a), self.element(b))
            }
            (Ty::Unknown | Ty::Ref(_), _) | (_, Ty::Unknown | Ty::Ref(_)) => true,
            // A reference cannot perform a value coercion on its elements.
            _ => expected == found,
        }
    }

    fn assignment_type_name(&self, ty: Ty, shape: &AssignmentSequence) -> String {
        match (ty, shape) {
            (Ty::List(i), AssignmentSequence::Sequence(kind, rest)) => {
                let element = self.assignment_type_name(self.element(i), rest);
                match kind {
                    SequenceKind::List => format!("List<{element}>"),
                    SequenceKind::Slice => format!("[]{element}"),
                    SequenceKind::Array(Some(n)) => format!("[{n}]{element}"),
                    SequenceKind::Array(None) => format!("[…]{element}"),
                }
            }
            (Ty::Map(i), AssignmentSequence::Map(key, value)) => {
                let (k, v) = self.entry(i);
                format!(
                    "Map<{}, {}>",
                    self.assignment_type_name(k, key),
                    self.assignment_type_name(v, value)
                )
            }
            (Ty::Enum(_), AssignmentSequence::Option(payload)) => {
                let inner = self.prelude_option_payload(ty).unwrap_or(Ty::Unknown);
                format!("Option<{}>", self.assignment_type_name(inner, payload))
            }
            (Ty::Union(i), AssignmentSequence::Union(payload)) => {
                let inner = self.assignment_type_name(self.unions[i as usize].ok, payload);
                self.union_type_name(i, &inner)
            }
            _ => self.tn(ty),
        }
    }

    fn ungroup_expr(e: &SyntaxNode) -> SyntaxNode {
        let mut e = e.clone();
        while e.kind() == K::PAREN_EXPR {
            let Some(inner) = e.children().find(|c| is_expr(c.kind())) else {
                break;
            };
            e = inner;
        }
        e
    }

    fn assignment_reference(&self, e: &SyntaxNode) -> Option<(AssignmentRef, AssignmentSequence)> {
        let e = Self::ungroup_expr(e);
        match e.kind() {
            K::PATH_EXPR => {
                let local = self.lookup(single_ident(&e)?.text())?;
                if let Some(reference) = local.assignment_ref {
                    return Some((reference, local.assignment_sequence.clone()));
                }
                let pointee = self.shared_pointee(&e);
                (!pointee.is_opaque())
                    .then_some((AssignmentRef::Shared(pointee), AssignmentSequence::Unknown))
            }
            K::PREFIX_EXPR if first_token(&e, K::AMP_MUT).is_some() => {
                Some((AssignmentRef::Exclusive, AssignmentSequence::Unknown))
            }
            K::PREFIX_EXPR if first_token(&e, K::AMP).is_some() => {
                let inner = e.children().find(|c| is_expr(c.kind()))?;
                Some((
                    AssignmentRef::Shared(self.shared_pointee(&e)),
                    self.expression_sequence(&inner),
                ))
            }
            _ => None,
        }
    }

    fn expression_sequence(&self, e: &SyntaxNode) -> AssignmentSequence {
        let e = Self::ungroup_expr(e);
        match e.kind() {
            K::PATH_EXPR => single_ident(&e)
                .and_then(|name| self.lookup(name.text()))
                .filter(|local| local.assignment_ref.is_none())
                .map_or_else(AssignmentSequence::default, |local| {
                    local.assignment_sequence.clone()
                }),
            K::LIST_EXPR => {
                let mut items = e.children().filter(|c| is_expr(c.kind()));
                let mut element = items
                    .next()
                    .map_or_else(AssignmentSequence::default, |first| {
                        self.expression_sequence(&first)
                    });
                for item in items {
                    if matches!(element, AssignmentSequence::Unknown) {
                        break;
                    }
                    element.retain_common(&self.expression_sequence(&item));
                }
                AssignmentSequence::Sequence(SequenceKind::List, Box::new(element))
            }
            _ => AssignmentSequence::Unknown,
        }
    }

    fn declare(&mut self, name: &str, local: Local) {
        if name == "_" {
            return;
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), local);
        }
    }

    fn lookup(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    /// Report E0401 if `found` cannot be used as `expected`.
    fn expect(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) {
        if self.untyped_authority(expected, found, at) {
            return;
        }
        if self.fits(expected, found) {
            if let (Ty::Int(i), Ty::IntLit) = (expected, found) {
                self.literal_range(i, at);
            }
            let reported = self.diags.len();
            self.expect_diverges(expected, found, at);
            if found == Ty::Unknown && !self.errors_since(reported) {
                self.expect_branches(expected, at);
            }
            return;
        }
        // Behind a borrow, a generic case's literals have not taken their
        // type from the destination.
        if matches!(found, Ty::Ref(_)) && self.literals_fit(self.deref_ty(expected), at) {
            return;
        }
        self.type_mismatch(expected, found, at);
    }

    /// Check the branches of `at`, which has no type, that do have one.
    fn expect_branches(&mut self, expected: Ty, at: &SyntaxNode) {
        if matches!(expected, Ty::Unknown | Ty::Void | Ty::Never) {
            return;
        }
        let mut at = Self::ungroup_expr(at);
        while at.kind() == K::BLOCK {
            let last = at.children().last().and_then(|s| {
                if s.kind() == K::EXPR_STMT {
                    s.children().find(|c| is_expr(c.kind()))
                } else {
                    Some(s).filter(|s| is_expr(s.kind()))
                }
            });
            let Some(last) = last else { return };
            at = Self::ungroup_expr(&last);
        }
        for (t, branch) in self
            .untyped_joins
            .get(&span(&at))
            .cloned()
            .unwrap_or_default()
        {
            self.expect_argument(&(expected, None, false), t, &branch);
        }
    }

    /// Whether the literals of a branch that was checked without the expected
    /// type, such as a `break` value, fit `want`.
    fn literal_branch_fits(&self, want: Ty, branch: &SyntaxNode) -> bool {
        let mut results = Vec::new();
        tails(branch, &mut results);
        results.iter().all(|value| match (want, value.kind()) {
            (Ty::Union(u), _) if !self.fits(want, self.value_type(value)) => {
                self.literal_branch_fits(self.unions[u as usize].ok, value)
            }
            (Ty::List(l), K::LIST_EXPR) => value
                .children()
                .filter(|c| is_expr(c.kind()))
                .all(|item| self.literal_branch_fits(self.element(l), &item)),
            (Ty::Int(int), _) if mobius_syntax::integer_literal(value).is_some() => {
                literal_fits(int, Some(value.clone()))
            }
            (Ty::Enum(id), _) if self.inferred_cases.contains_key(&span(value)) => {
                self.case_literals_fit(id, &self.inferred_cases[&span(value)])
            }
            _ => self.fits(want, self.value_type(value)) || self.literals_fit(want, value),
        })
    }

    /// Whether a generic enum case that was checked without the expected type
    /// fits the enum `id`, with the literals in its arguments.
    fn case_literals_fit(&self, id: u32, built: &InferredCase) -> bool {
        let def = &self.enums[id as usize];
        def.generic.as_ref().is_some_and(|g| g.0 == built.generic)
            && built.args.iter().all(|(field, found, arg)| {
                let want = def.cases[built.case].payload[*field];
                (*found != Ty::IntLit && self.fits(want, *found))
                    || self.literal_branch_fits(want, arg)
            })
    }

    fn note_branches(&mut self, e: &SyntaxNode, branches: &[(Ty, SyntaxNode)]) {
        if branches.iter().any(|(t, _)| t.is_opaque()) {
            self.untyped_joins.insert(span(e), branches.to_vec());
        } else {
            self.untyped_joins.remove(&span(e));
        }
    }

    fn destination_expectation(&mut self, written: &SyntaxNode) -> Option<ReferenceExpectation> {
        if matches!(written.kind(), K::ARRAY_TYPE | K::SLICE_TYPE) {
            Some(ReferenceExpectation::ArrayOrSlice)
        } else if written.kind() == K::TUPLE_TYPE {
            self.written_tuple_value(written)
                .map(ReferenceExpectation::Tuple)
        } else {
            self.reference_expectation(written)
        }
    }

    fn reference_expectation(&mut self, written: &SyntaxNode) -> Option<ReferenceExpectation> {
        if written.kind() == K::REF_TYPE {
            return Some(ReferenceExpectation::Direct {
                written: written.text().to_string().trim().into(),
                node: Some(written.clone()),
                target: ref_access(written).map(|access| (access, self.ref_pointee(written, None))),
            });
        }
        let path = child(written, K::PATH)?;
        if path.text() != "Option"
            || !self.prelude_name_unshadowed("Option")
            || generic_in_scope(written, "Option")
        {
            return None;
        }
        let item = child(written, K::GENERIC_ARGS)?
            .children()
            .find(|t| t.kind().is_type())?;
        Some(ReferenceExpectation::Option(Box::new(
            self.reference_expectation(&item)?,
        )))
    }

    fn expect_return(&mut self, found: Ty, value: &SyntaxNode) {
        let reference = self.return_reference.clone().filter(|_| {
            self.lambdas == 0
                && !value
                    .ancestors()
                    .take_while(|n| n.kind() != K::FN_DECL)
                    .any(|n| n.kind() == K::DEFER_STMT)
        });
        if matches!(reference, Some(ReferenceExpectation::ArrayOrSlice)) {
            // Keep the existing move check for a return with a resolved sequence type.
            if self.ret == found {
                self.record_owned_use(None, self.ret, found, value);
            }
        } else {
            if self.opaque_callback || (self.lambdas == 0 && self.return_holds_slice) {
                self.record_moved_reference(reference.as_ref(), self.ret, found, value);
            } else {
                self.record_owned_use(reference.as_ref(), self.ret, found, value);
            }
        }
        self.expect_reference(self.ret, reference.as_ref(), found, value, false);
    }

    fn expect_reference(
        &mut self,
        expected: Ty,
        reference: Option<&ReferenceExpectation>,
        found: Ty,
        value: &SyntaxNode,
        check_pointee: bool,
    ) {
        if self.fits(expected, found) {
            self.expect_diverges(expected, found, value);
        }
        // A tuple's slots are not compared below, but their modes are.
        if let Some(reference @ ReferenceExpectation::Tuple(_)) = reference {
            self.require_exclusive(reference, value);
        }
        let reference = reference.filter(|r| {
            !matches!(
                r,
                ReferenceExpectation::ArrayOrSlice | ReferenceExpectation::Tuple(_)
            )
        });
        let before = self.diags.len();
        if reference.is_none() && !expected.is_opaque() {
            let mut results = Vec::new();
            tails(value, &mut results);
            for result in results {
                let result = Self::ungroup_expr(&result);
                if let Some(&actual) = self.scalar_referents.get(&span(&result)) {
                    self.scalar_reference_reads.insert(span(&result));
                    if !matches!(expected, Ty::Param(_)) && (found.is_opaque() || found == expected)
                    {
                        self.expect(expected, actual, &result);
                    }
                } else if let Some(IteratorValue::Item(IteratorItem::Value(actual, Some(_)))) =
                    self.iterator_value(&result)
                {
                    if actual.is_opaque() || matches!(expected, Ty::Param(_)) {
                        continue;
                    }
                    if Self::scalar_copies(actual) {
                        self.scalar_reference_reads.insert(span(&result));
                    } else if expected == actual && self.copy_of(actual) == Some(false) {
                        self.owned_value_uses.insert(span(&result));
                    }
                    if found.is_opaque() {
                        self.expect(expected, actual, &result);
                    }
                } else if let Some((id, binding, source)) = self.option_payload_view(&result) {
                    if !source.is_value_payload() && expected == Ty::Struct(id) {
                        let at = span(&result);
                        self.borrowed_option_reads.insert(at.clone(), binding);
                        if self.checked_option_reads.contains(&at) {
                            self.owned_value_uses.insert(at);
                        }
                    }
                }
            }
        }
        // A mismatch of the value read through a reference is reported once.
        if !self.check_reference(reference, found, value, check_pointee)
            && !self.errors_since(before)
        {
            self.expect(expected, found, value);
        }
    }

    /// An unconstrained parameter is a value type. The ordinary compatibility
    /// check still handles the resolved types and the existing unknown fallback.
    fn check_reference(
        &mut self,
        reference: Option<&ReferenceExpectation>,
        found: Ty,
        value: &SyntaxNode,
        check_pointee: bool,
    ) -> bool {
        let Some(reference) = reference else {
            return false;
        };
        self.require_exclusive(reference, value);
        let mut results = Vec::new();
        tails(value, &mut results);
        let Some((at, expected, actual)) = results
            .iter()
            .find_map(|result| self.reference_mismatch(reference, found, result, check_pointee))
        else {
            return false;
        };
        let value_span = span(value);
        // Branch unification and the typed constructor may already have
        // reported this mismatch while checking the expression.
        if !self.diags.iter().any(|d| {
            d.code == "E0401" && d.span.start >= value_span.start && d.span.end <= value_span.end
        }) {
            self.diags.push(Diagnostic::error(
                "E0401",
                format!("mismatched types: expected {expected}, found {actual}"),
                at,
            ));
        }
        true
    }

    /// Record every part of `value` that a `&mut T` in the declared type
    /// receives. The borrow checks then reject a read-only one.
    fn require_exclusive(&mut self, reference: &ReferenceExpectation, value: &SyntaxNode) {
        match reference {
            ReferenceExpectation::Direct {
                target: Some((BorrowAccess::Exclusive, _)),
                ..
            } => self.require_exclusive_value(value),
            ReferenceExpectation::Option(item) => self.require_exclusive(item, value),
            ReferenceExpectation::Tuple(item) => self.require_exclusive_slots(item, value),
            _ => {}
        }
    }

    fn require_exclusive_slots(&mut self, item: &IteratorItem, value: &SyntaxNode) {
        match item {
            IteratorItem::Value(_, Some(BorrowAccess::Exclusive)) => {
                self.require_exclusive_value(value);
            }
            &IteratorItem::Tuple(id, _) => {
                let items: Vec<_> = self.slots(id).collect();
                let mut results = Vec::new();
                tails(value, &mut results);
                for result in results {
                    let result = Self::ungroup_expr(&result);
                    if result.kind() == K::TUPLE_EXPR {
                        for (item, part) in items
                            .iter()
                            .zip(result.children().filter(|c| is_expr(c.kind())))
                        {
                            self.require_exclusive_slots(item, &part);
                        }
                    } else if let Some(IteratorValue::Item(have)) = self.iterator_value(&result) {
                        if self.shares_a_slot(IteratorItem::Tuple(id, None), have) {
                            self.report_once(
                                &result,
                                Diagnostic::error(
                                    "E0401",
                                    "mismatched types: expected a mutable reference, found a shared reference",
                                    span(&result),
                                ),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn require_exclusive_value(&mut self, value: &SyntaxNode) {
        let value = Self::ungroup_expr(value);
        self.exclusive_values.insert(span(&value));
        // A loop's value is what its `break`s give.
        if value.kind() == K::LOOP_EXPR {
            for exit in value.descendants().filter(|d| d.kind() == K::BREAK_EXPR) {
                let own = jump_target(&exit).as_ref() == Some(&value);
                if let Some(result) = exit.children().find(|c| is_expr(c.kind())) {
                    if own {
                        self.require_exclusive_value(&result);
                    }
                }
            }
        }
    }

    /// Whether `found` has `&` in a tuple slot where `expected` has `&mut`.
    fn shares_a_slot(&self, expected: IteratorItem, found: IteratorItem) -> bool {
        match (expected, found) {
            (
                IteratorItem::Value(_, Some(BorrowAccess::Exclusive)),
                IteratorItem::Value(_, Some(BorrowAccess::Shared)),
            ) => true,
            (IteratorItem::Tuple(a, _), IteratorItem::Tuple(b, _)) => {
                a != b
                    && self
                        .slots(a)
                        .zip(self.slots(b))
                        .any(|(a, b)| self.shares_a_slot(a, b))
            }
            _ => false,
        }
    }

    fn reference_mismatch<'a>(
        &self,
        reference: &'a ReferenceExpectation,
        found: Ty,
        result: &SyntaxNode,
        check_pointee: bool,
    ) -> Option<(Span, &'a str, String)> {
        match reference {
            ReferenceExpectation::ArrayOrSlice | ReferenceExpectation::Tuple(_) => None,
            ReferenceExpectation::Direct {
                written, target, ..
            } => {
                let at = span(result);
                let (actual, access) = self
                    .param_values
                    .get(&at)
                    .copied()
                    .or_else(|| {
                        let (ty, access) = self.method_argument_receiver(result)?;
                        matches!(ty, Ty::Map(_)).then_some((ty, Some(access)))
                    })
                    .or_else(|| {
                        let result = Self::ungroup_expr(result);
                        if result.kind() == K::PREFIX_EXPR {
                            let IteratorItem::Value(ty, Some(access)) =
                                self.expression_item(&result, found)?
                            else {
                                return None;
                            };
                            return Self::scalar_copies(ty).then_some((ty, Some(access)));
                        }
                        self.scalar_referents
                            .get(&span(&result))
                            .map(|&ty| (ty, Some(BorrowAccess::Exclusive)))
                    })
                    .unwrap_or((found, None));
                if let (true, None, Some((_, pointee))) = (check_pointee, access, *target) {
                    if let Some(actual) = self.incompatible_pointee(pointee, actual, result) {
                        return Some((at, written, actual));
                    }
                }
                let actual = self.incompatible_reference(*target, actual, access)?;
                Some((at, written, actual))
            }
            ReferenceExpectation::Option(item) => {
                let payload = self.prelude_option_payload(found).unwrap_or(Ty::Unknown);
                if let Some(value) = self.option_payload_values.get(&span(result)) {
                    let mut tails_of_payload = Vec::new();
                    tails(value, &mut tails_of_payload);
                    return tails_of_payload
                        .iter()
                        .find_map(|tail| self.reference_mismatch(item, payload, tail, false));
                }
                let local_payload = self.checked_option_value(result);
                if let (
                    Some((id, access, _)),
                    ReferenceExpectation::Direct {
                        written, target, ..
                    },
                ) = (local_payload, item.as_ref())
                {
                    let actual =
                        self.incompatible_reference(*target, Ty::Struct(id), Some(access))?;
                    return Some((span(result), written, actual));
                }
                self.reference_mismatch(item, payload, result, false)
            }
        }
    }

    fn incompatible_reference(
        &self,
        target: Option<(BorrowAccess, Ty)>,
        actual: Ty,
        access: Option<BorrowAccess>,
    ) -> Option<String> {
        let prefix = match access {
            None if matches!(actual, Ty::Param(_)) => "",
            Some(access)
                if target.is_some_and(|(want_access, pointee)| {
                    (want_access == BorrowAccess::Exclusive && access != want_access)
                        || (!pointee.is_opaque() && !self.fits(pointee, actual))
                }) =>
            {
                match access {
                    BorrowAccess::Shared => "&",
                    BorrowAccess::Exclusive => "&mut ",
                }
            }
            _ => return None,
        };
        Some(format!("{prefix}{}", self.tn(self.deref_ty(actual))))
    }

    /// A value whose access mode is not known, passed or bound as `&T`: its
    /// recorded pointee, or else its own type, must fit `T`. Lists, maps,
    /// unions, function types, type parameters, untyped literals and unknown
    /// types are not compared, nor are two instances of one generic type when
    /// a type argument is one of those.
    fn incompatible_pointee(&self, want: Ty, found: Ty, value: &SyntaxNode) -> Option<String> {
        let have = self.deref_ty(self.pointee_of(value).unwrap_or(found));
        let same_generic = self
            .generic_name(want)
            .is_some_and(|name| self.generic_name(have) == Some(name));
        if !Self::is_comparable(want)
            || !Self::is_comparable(have)
            || (same_generic && !(self.is_concrete(want) && self.is_concrete(have)))
            || self.fits(want, have)
            || (want == Ty::Str && have == Ty::String)
            || self.literals_fit(want, value)
        {
            return None;
        }
        // A written `&mut T` binding keeps its mode in the message.
        let exclusive = single_ident(&Self::ungroup_expr(value))
            .and_then(|name| self.lookup(name.text()))
            .is_some_and(|local| {
                matches!(
                    local.reference_expectation,
                    Some(ReferenceExpectation::Direct {
                        target: Some((BorrowAccess::Exclusive, _)),
                        ..
                    })
                )
            });
        let prefix = match self.ownership_of(value).value {
            // A `&str` value is already written with its `&`.
            _ if have == Ty::Str => "",
            Held::Borrowed(_) if exclusive => "&mut ",
            Held::Borrowed(_) => "&",
            _ => "",
        };
        Some(format!("{prefix}{}", self.tn(have)))
    }

    /// Whether `value` is a generic enum case, possibly borrowed, whose type
    /// is not `want` only because its number literals defaulted to `i64`.
    fn literals_fit(&self, want: Ty, value: &SyntaxNode) -> bool {
        let value = Self::ungroup_expr(value);
        if value.kind() == K::PREFIX_EXPR && ref_access(&value).is_some() {
            return value
                .children()
                .find(|c| is_expr(c.kind()))
                .is_some_and(|operand| self.literals_fit(want, &operand));
        }
        let mut results = Vec::new();
        tails(&value, &mut results);
        // A branch that never returns yields no value to compare.
        results.retain(|result| !self.never_exprs.contains(&span(result)));
        !results.is_empty()
            && results.iter().all(|result| {
                if result.kind() == K::PREFIX_EXPR && ref_access(result).is_some() {
                    return self.literals_fit(want, result);
                }
                let (Ty::Enum(id), Some(built)) = (want, self.inferred_cases.get(&span(result)))
                else {
                    return false;
                };
                let def = &self.enums[id as usize];
                if def.generic.as_ref().is_none_or(|g| g.0 != built.generic) {
                    return false;
                }
                built.args.iter().all(|(field, found, arg)| {
                    let want = def.cases[built.case].payload[*field];
                    match (want, *found) {
                        (Ty::Int(int), Ty::IntLit) => {
                            let mut literals = Vec::new();
                            tails(arg, &mut literals);
                            literals.into_iter().all(|literal| {
                                mobius_syntax::integer_literal(&literal).is_none()
                                    || literal_fits(int, Some(literal))
                            })
                        }
                        (_, Ty::IntLit) => false,
                        _ => self.fits(want, *found) || self.literals_fit(want, arg),
                    }
                })
            })
    }

    fn is_comparable(ty: Ty) -> bool {
        matches!(
            ty,
            Ty::Int(_)
                | Ty::F64
                | Ty::Bool
                | Ty::Char
                | Ty::Str
                | Ty::String
                | Ty::Distinct(..)
                | Ty::Cap(_)
                | Ty::Caps
                | Ty::Struct(_)
                | Ty::Enum(_)
        )
    }

    /// The generic struct or enum that `ty` instantiates.
    fn generic_name(&self, ty: Ty) -> Option<&str> {
        match ty {
            Ty::Struct(id) => {
                let def = &self.structs[id as usize];
                (!def.args.is_empty()).then_some(def.name.as_str())
            }
            Ty::Enum(id) => {
                let (generic, _) = self.enums[id as usize].generic.as_ref()?;
                Some(self.generics[*generic as usize].name.as_str())
            }
            _ => None,
        }
    }

    /// Whether a type and all its type arguments are comparable.
    fn is_concrete(&self, ty: Ty) -> bool {
        Self::is_comparable(ty)
            && match ty {
                Ty::Struct(id) => {
                    let args = &self.structs[id as usize].args;
                    args.iter().all(|&arg| self.is_concrete(arg))
                }
                Ty::Enum(id) => self.enums[id as usize]
                    .generic
                    .as_ref()
                    .is_none_or(|(_, args)| args.iter().all(|&arg| self.is_concrete(arg))),
                _ => true,
            }
    }

    fn type_mismatch(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) {
        let mut d = Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected {}, found {}",
                self.tn(expected),
                self.tn(found)
            ),
            span(at),
        );
        if let (Ty::Func(a), Ty::Func(b)) = (expected, found) {
            if self.fn_tys[a as usize].needs_exclusive(&self.fn_tys[b as usize]) {
                d = Diagnostic::error(
                    "E0401",
                    "mismatched types: the function uses `&mut` where the declared type has `&`",
                    span(at),
                );
            }
        }
        let text = at.text().to_string();
        match (expected, found) {
            (Ty::Int(e), Ty::Int(_)) => {
                let simple = matches!(
                    at.kind(),
                    K::PATH_EXPR | K::LITERAL | K::PAREN_EXPR | K::CALL_EXPR | K::FIELD_EXPR
                );
                let replacement = if simple {
                    format!("{text} as {}", e.name())
                } else {
                    format!("({text}) as {}", e.name())
                };
                d = d.with_fix(
                    format!("convert with `as {}`", e.name()),
                    Applicability::MaybeIncorrect,
                    vec![Edit {
                        span: span(at),
                        replacement,
                    }],
                );
            }
            (Ty::Union(a), Ty::Union(b)) => {
                if let (Some(want), None) = (
                    self.unions[a as usize].set.clone(),
                    &self.unions[b as usize].set,
                ) {
                    d = d.with_note(self.unknown_set_note(&want));
                } else if let (Some(want), Some(have)) = (
                    self.unions[a as usize].set.clone(),
                    self.unions[b as usize].set.clone(),
                ) {
                    let extra: Vec<String> = have
                        .iter()
                        .filter(|s| !want.contains(s))
                        .map(|&s| format!("`{}`", self.enums[s as usize].name))
                        .collect();
                    if !extra.is_empty() {
                        let (s, are) = if extra.len() == 1 {
                            ("", "is")
                        } else {
                            ("s", "are")
                        };
                        d = d.with_note(format!(
                            "error set{s} {} {are} not in {}; a union converts only to one that lists all of its sets (spec §8.2)",
                            extra.join(", "),
                            self.tn(expected)
                        ));
                    }
                }
            }
            (Ty::String, Ty::Str) if at.kind() == K::LITERAL => {
                d = d.with_fix(
                    "make an owned String",
                    Applicability::MachineApplicable,
                    vec![Edit {
                        span: span(at),
                        replacement: format!("{text}.toString()"),
                    }],
                );
            }
            _ => {}
        }
        self.diags.push(d);
    }

    /// E0101: an integer literal (possibly negated) must fit its type.
    fn literal_range(&mut self, ty: Int, at: &SyntaxNode) {
        let (neg, lit) = match at.kind() {
            K::LITERAL => (false, at.clone()),
            K::PREFIX_EXPR if first_token(at, K::MINUS).is_some() => {
                match at.children().find(|c| c.kind() == K::LITERAL) {
                    Some(l) => (true, l),
                    None => return,
                }
            }
            _ => return,
        };
        let Some(tok) = first_token(&lit, K::INT) else {
            return;
        };
        let Some(v) = int_value(tok.text()) else {
            return;
        };
        self.check_literal_range(ty, at, neg, v);
    }

    fn check_literal_range(&mut self, ty: Int, at: &SyntaxNode, neg: bool, v: u128) -> bool {
        let ok = ty.holds_literal(neg, v);
        if !ok {
            self.diags.push(Diagnostic::error(
                "E0101",
                format!("literal out of range for {}", ty.name()),
                span(at),
            ));
        }
        ok
    }

    /// Walk any node, typing the expressions found inside it.
    fn walk(&mut self, n: &SyntaxNode) {
        for c in n.children() {
            if is_expr(c.kind()) {
                self.expr(&c);
            } else {
                self.walk(&c);
            }
        }
    }

    /// The type of `e`, where a value of type `want` is expected (or
    /// `Ty::Unknown`): the expected type fixes the arguments of a generic
    /// enum case such as `None`.
    fn expr_as(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        let t = self.expr_as_inner(e, want);
        self.record_case_call(e);
        self.record_reference_value(e, t);
        if self.lambdas > 0 {
            // Record the checked tail before a block can pop its bindings.
            // A merge with unknown storage cannot prove a callback's item.
            let inner = Self::ungroup_expr(e);
            if inner.kind() != K::LIST_EXPR {
                self.checked_inner_items.remove(&span(&inner));
                // A callback may produce a fresh cursor over the same
                // source repeatedly. Exclusive items need separate proof.
                if let Some(IteratorValue::Cursor(
                    item @ IteratorItem::Value(ty, Some(BorrowAccess::Shared)),
                )) = self.iterator_value(&inner)
                {
                    if !matches!(ty, Ty::Unknown | Ty::Ref(_) | Ty::Never | Ty::Param(_)) {
                        self.checked_inner_items.insert(span(&inner), item);
                    }
                }
            }
            let item = if matches!(inner.kind(), K::BLOCK | K::IF_EXPR | K::MATCH_EXPR) {
                let mut results = Vec::new();
                tails(&inner, &mut results);
                results.first().and_then(|first| {
                    let item = *self.checked_expression_items.get(&span(first))?;
                    results
                        .iter()
                        .all(|result| {
                            self.checked_expression_items
                                .get(&span(result))
                                .is_some_and(|&other| item == other)
                        })
                        .then_some(item)
                })
            } else {
                self.expression_item(e, t.defaulted())
            };
            if let Some(item) = item {
                self.checked_expression_items.insert(span(e), item);
            } else {
                self.checked_expression_items.remove(&span(e));
            }
        }
        self.record_value_type(e, t);
        self.record_type(span(e), self.shown_type(e, t));
        self.note_union(e, t);
        self.default_cap(e, t);
        t
    }

    fn expr(&mut self, e: &SyntaxNode) -> Ty {
        let t = self.expr_inner(e);
        self.record_case_call(e);
        if t == Ty::Never {
            self.never_exprs.insert(span(e));
        }
        self.record_reference_value(e, t);
        self.record_value_type(e, t);
        self.record_type(span(e), self.shown_type(e, t));
        self.note_union(e, t);
        self.default_cap(e, t);
        self.compare_in_place(e, t);
        t
    }

    fn record_value_type(&mut self, e: &SyntaxNode, t: Ty) {
        let t = if t.is_opaque() {
            self.declared_type(e)
        } else {
            t
        };
        if t.is_opaque() {
            self.value_types.remove(&span(e));
        } else {
            self.value_types.insert(span(e), t);
        }
    }

    fn value_type(&self, e: &SyntaxNode) -> Ty {
        self.value_types
            .get(&span(e))
            .copied()
            .unwrap_or(Ty::Unknown)
    }

    /// E0301 for a write to a field or element of `target` that goes through
    /// a shared borrow (spec §7.2), or through an owned `self`.
    fn check_write_through(&mut self, target: &SyntaxNode) {
        // From the target inwards, without the target itself.
        let mut bases = Vec::new();
        let mut at = Self::ungroup_expr(target);
        while matches!(at.kind(), K::FIELD_EXPR | K::INDEX_EXPR) {
            let Some(base) = at.children().find(|c| is_expr(c.kind())) else {
                return;
            };
            at = Self::ungroup_expr(&base);
            bases.push(at.clone());
        }
        let shared = bases.iter().find(|e| self.reads_only(e));
        let Some(e) = shared.or_else(|| bases.last().filter(|_| self.owned_self_keeps(&bases)))
        else {
            return;
        };
        let text = e.text().to_string();
        self.diags.push(
            Diagnostic::error(
                "E0301",
                format!("cannot assign through `{text}`: it is not a mutable borrow"),
                span(target),
            )
            .with_note("a write needs an owned `var` value or a `&mut` borrow (spec §7.2)"),
        );
    }

    /// The type of an immutable `self`, with `Self` resolved. A trait gives none.
    fn self_type(&self, e: &SyntaxNode) -> Option<SyntaxNode> {
        let method = e.ancestors().find(|n| n.kind() == K::FN_DECL)?;
        let params = child(&method, K::PARAM_LIST)?;
        let param = params.children().find(|p| p.kind() == K::SELF_PARAM)?;
        if first_token(&param, K::VAR_KW).is_some() {
            return None;
        }
        let expand = |t: SyntaxNode| {
            let t = self.pkg.expand(&Self::ungroup_aggregate_type(t));
            Self::ungroup_aggregate_type(t)
        };
        let written = param.children().find(|c| c.kind().is_type()).map(expand);
        match written {
            Some(t) if t.text() != "Self" => Some(t),
            _ => implementing_type(&method.parent()?.parent()?).map(expand),
        }
    }

    /// Whether a write through `bases`, which end in an owned `self`, stays
    /// in that value: no tuple slot or element on the way is a `&mut`.
    fn owned_self_keeps(&self, bases: &[SyntaxNode]) -> bool {
        let root = bases.last().filter(|e| is_self(e));
        let Some(mut ty) = root.and_then(|e| self.self_type(e)) else {
            return false;
        };
        for projection in bases.iter().rev().skip(1) {
            let args = child(&ty, K::GENERIC_ARGS);
            let parts = args.as_ref().unwrap_or(&ty).children();
            let mut parts = parts.filter(|c| c.kind().is_type());
            let slot = first_token(projection, K::INT).and_then(|t| t.text().parse().ok());
            let part = match (ty.kind(), projection.kind()) {
                (K::REF_TYPE, _) => break,
                (K::TUPLE_TYPE, K::FIELD_EXPR) => slot.and_then(|n| parts.nth(n)),
                (_, K::INDEX_EXPR) => parts.last(),
                _ => None,
            };
            let Some(part) = part else { return true };
            ty = Self::ungroup_aggregate_type(self.pkg.expand(&part));
        }
        ref_access(&ty) != Some(BorrowAccess::Exclusive)
    }

    /// Whether `e` is known to be a shared borrow.
    fn reads_only(&self, e: &SyntaxNode) -> bool {
        if is_self(e) {
            let ty = self.self_type(e);
            return ty.is_some_and(|t| ref_access(&t) == Some(BorrowAccess::Shared));
        }
        let at = span(e);
        let access = self
            .call_ref_access
            .get(&at)
            .map(|r| r.access)
            .or_else(|| self.method_ref_results.get(&at).map(|r| r.access))
            .or_else(|| self.option_unwrap_access.get(&at).copied());
        if access.is_some() {
            return access == Some(BorrowAccess::Shared);
        }
        single_ident(e)
            .filter(|_| e.kind() == K::PATH_EXPR)
            .and_then(|name| self.lookup(name.text()))
            .is_some_and(|local| {
                matches!(local.assignment_ref, Some(AssignmentRef::Shared(_)))
                    || matches!(
                        local.assignment_sequence,
                        AssignmentSequence::Sequence(SequenceKind::Slice, _)
                    )
                    || matches!(
                        local.reference_expectation,
                        Some(ReferenceExpectation::Direct {
                            target: Some((BorrowAccess::Shared, _)),
                            ..
                        })
                    )
            })
    }

    /// The type that declarations give `e`, which the checker does not type.
    /// Used to prove `never` and to find methods.
    fn declared_type(&mut self, e: &SyntaxNode) -> Ty {
        let inner = e.children().find(|c| is_expr(c.kind()));
        match (e.kind(), inner) {
            (K::PATH_EXPR, _) => single_ident(e)
                .and_then(|name| self.lookup(name.text()))
                .map_or(Ty::Unknown, |local| {
                    if local.ty == Ty::Unknown {
                        local.declared
                    } else {
                        local.ty
                    }
                }),
            (K::PAREN_EXPR | K::COMPTIME_EXPR, Some(inner)) => self.value_type(&inner),
            (K::PREFIX_EXPR, Some(inner)) if ref_access(e).is_some() => {
                // Enough to find the methods of a struct behind `&`.
                match self.value_type(&inner) {
                    t @ Ty::Struct(_) => t,
                    _ => Ty::Unknown,
                }
            }
            (K::STRUCT_LIT, Some(head)) => {
                let path: String = head.text().to_string().split_whitespace().collect();
                let name = self
                    .alias_head(&head, &path)
                    .unwrap_or_else(|| self.canon(&path));
                self.open_instance(&name)
            }
            (K::BLOCK, _) => match e.last_child() {
                Some(s) if s.kind() == K::EXPR_STMT => s
                    .children()
                    .find(|c| is_expr(c.kind()))
                    .map_or(Ty::Unknown, |x| self.value_type(&x)),
                Some(x) if is_expr(x.kind()) => self.value_type(&x),
                _ => Ty::Unknown,
            },
            (K::IF_EXPR, _) => {
                let mut branches: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
                if child(e, K::LET_COND).is_none() {
                    branches.remove(0);
                }
                if branches.len() == 2 {
                    self.shared_type(&branches)
                } else {
                    Ty::Unknown
                }
            }
            (K::MATCH_EXPR, _) => {
                let bodies: Vec<_> = e
                    .children()
                    .filter(|c| c.kind() == K::MATCH_ARM)
                    .filter_map(|arm| arm.children().filter(|c| is_expr(c.kind())).last())
                    .collect();
                let t = self.shared_type(&bodies);
                // No arm may run, so errors in all of them prove nothing.
                if self.is_error(t) && self.open_matches.contains(&span(e)) {
                    Ty::Unknown
                } else {
                    t
                }
            }
            (K::FIELD_EXPR, Some(recv)) => {
                let Some(name) = first_token(e, K::IDENT) else {
                    return Ty::Unknown;
                };
                match self.receiver_type(&recv) {
                    Ty::Struct(id) => self.structs[id as usize]
                        .fields
                        .iter()
                        .find(|f| f.name == name.text())
                        .map_or(Ty::Unknown, |f| f.ty),
                    _ => Ty::Unknown,
                }
            }
            (K::CALL_EXPR, Some(callee)) => {
                if let Some(&t) = self.declared_results.get(&span(e)) {
                    return t;
                }
                self.cloned_type(e, &Self::ungroup_expr(&callee))
            }
            (K::BIN_EXPR | K::LOOP_EXPR, _) => self
                .declared_results
                .get(&span(e))
                .copied()
                .unwrap_or(Ty::Unknown),
            (K::UNWRAP_EXPR, Some(inner)) => self.success_type(&inner),
            (K::PREFIX_EXPR, Some(inner)) if first_token(e, K::TRY_KW).is_some() => {
                self.success_type(&inner)
            }
            // The fallback may give a value where the call gives none.
            (K::CATCH_EXPR, Some(inner)) => Some(self.success_type(&inner))
                .filter(|&t| !self.never_unproven(t, Ty::Unknown))
                .unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }

    /// `o.unwrapOr(x)` may give `x`, also where the type `o` holds is not known.
    fn note_fallback(&mut self, call: &SyntaxNode, callee: &SyntaxNode) {
        let std = callee.kind() == K::FIELD_EXPR
            && first_token(callee, K::IDENT).is_some_and(|name| name.text() == "unwrapOr")
            && callee
                .children()
                .find(|c| is_expr(c.kind()))
                .is_some_and(|recv| {
                    let t = self.receiver_type(&recv);
                    self.is_prelude_option(t) || matches!(t, Ty::Union(_))
                });
        let Some(value) = first_call_argument(call).filter(|_| std) else {
            return;
        };
        if let Some(&[t]) = self.call_args.get(&span(call)).map(Vec::as_slice) {
            self.untyped_joins.insert(span(call), vec![(t, value)]);
        }
    }

    /// The type of `x.clone()` where `x` has no `clone` of its own.
    fn cloned_type(&mut self, call: &SyntaxNode, callee: &SyntaxNode) -> Ty {
        let clone = callee.kind() == K::FIELD_EXPR
            && first_token(callee, K::IDENT).is_some_and(|name| name.text() == "clone")
            && child(call, K::ARG_LIST).is_some_and(|args| args.children().next().is_none());
        let Some(recv) = callee
            .children()
            .find(|c| is_expr(c.kind()))
            .filter(|_| clone)
        else {
            return Ty::Unknown;
        };
        if self.declared_callee(callee).is_some() {
            return Ty::Unknown;
        }
        match self.receiver_type(&recv) {
            t @ (Ty::Struct(_) | Ty::Enum(_)) => t,
            _ => Ty::Unknown,
        }
    }

    /// The type all of `values` that do not diverge have. A type that
    /// promises `never` is left to `proves_never`.
    fn shared_type(&self, values: &[SyntaxNode]) -> Ty {
        let mut types = values
            .iter()
            .map(|v| self.value_type(v))
            .filter(|&t| t != Ty::Never);
        let Some(first) = types.next() else {
            return Ty::Unknown;
        };
        if types.all(|t| t == first) && !self.never_unproven(first, Ty::Unknown) {
            first
        } else {
            Ty::Unknown
        }
    }

    /// What `e!` and `try e` give.
    fn success_type(&self, e: &SyntaxNode) -> Ty {
        match self.value_type(e) {
            Ty::Union(u) => self.unions[u as usize].ok,
            t => self.prelude_option_payload(t).unwrap_or(Ty::Unknown),
        }
    }

    /// Whether `t` is an error, or a union that holds no success value.
    fn is_error(&self, t: Ty) -> bool {
        match t {
            Ty::Enum(id) => self.enums[id as usize].error_set,
            Ty::Union(u) => self.unions[u as usize].ok == Ty::Never,
            _ => false,
        }
    }

    /// The type of an error of union type `of`, or of an unknown one. An
    /// error whose set is not known is a union without a success value.
    fn declared_error(&mut self, of: Ty) -> Ty {
        let set = match of {
            Ty::Union(u) => match self.error_ty(u) {
                Ty::Unknown => self.unions[u as usize].set.clone(),
                known => return known,
            },
            _ => None,
        };
        Ty::Union(self.union(set, Ty::Never))
    }

    /// The type of a value that a lambda returns. An error value has the type
    /// of a union that is not known here.
    fn known_return(&self, found: Ty, value: &SyntaxNode) -> Option<Ty> {
        let t = if found.is_opaque() {
            self.value_type(value)
        } else {
            found
        };
        let error = self.is_error(t) || Self::ungroup_expr(value).kind() == K::ERROR_EXPR;
        (!error && self.fully_known(t)).then_some(t)
    }

    /// The result of a lambda without an expected one: the type that all the
    /// values it returns fit, or unknown if one of them has no known type.
    fn lambda_result(
        &mut self,
        mut returns: Vec<(Option<Ty>, SyntaxNode)>,
        tail: Ty,
        value: Option<&SyntaxNode>,
        report: bool,
    ) -> Ty {
        if let Some(value) = value.filter(|_| !matches!(tail, Ty::Never | Ty::Void)) {
            returns.push((self.known_return(tail, value), value.clone()));
        }
        // Beside a return of unknown type, the last value does not prove `never`.
        let fallback = if tail == Ty::Never || self.never_unproven(tail, Ty::Unknown) {
            Ty::Unknown
        } else {
            tail.defaulted()
        };
        let mut result = Ty::Never;
        let mut known = tail != Ty::Void && !tail.is_opaque();
        for (i, (t, value)) in returns.iter().enumerate() {
            let Some(t) = *t else {
                known = false;
                continue;
            };
            known &= !t.is_opaque();
            let joined = if result.is_opaque() || t.is_opaque() {
                None
            } else {
                self.join_branches(result, t, true)
            };
            result = if let Some(joined) = joined {
                joined
            } else if self.return_fits(result, t, value) {
                result
            } else if returns[..i]
                .iter()
                .all(|(have, value)| have.is_none_or(|have| self.return_fits(t, have, value)))
            {
                t
            } else {
                if report {
                    self.type_mismatch(result.defaulted(), t.defaulted(), value);
                }
                return fallback;
            };
        }
        if known { result.defaulted() } else { fallback }
    }

    /// Whether a lambda with the result `want` may return `value`.
    fn return_fits(&self, want: Ty, have: Ty, value: &SyntaxNode) -> bool {
        self.fits(want, have) || have != Ty::Void && self.literal_branch_fits(want, value)
    }

    /// The non-generic enum whose case `recv.name` is, and whether the case
    /// has a payload.
    fn named_case(&mut self, recv: &SyntaxNode, name: &str) -> Option<(u32, bool)> {
        let CaseHead::Enum(id) = self.case_head(recv)? else {
            return None;
        };
        let case = self.case_index(id, name)?;
        Some((id, !self.enums[id as usize].cases[case].payload.is_empty()))
    }

    /// The type of a method's receiver, through references.
    fn receiver_type(&mut self, recv: &SyntaxNode) -> Ty {
        let recv = Self::ungroup_expr(recv);
        if is_self(&recv) {
            let owner = recv
                .ancestors()
                .find(|n| matches!(n.kind(), K::IMPL_DECL | K::TRAIT_DECL))
                .and_then(|owner| implementing_type(&owner));
            let Some(mut owner) = owner else {
                return Ty::Unknown;
            };
            while owner.kind() == K::REF_TYPE {
                let Some(inner) = owner.children().find(|c| c.kind().is_type()) else {
                    return Ty::Unknown;
                };
                owner = inner;
            }
            return self.with_discarded_diagnostics(|c| c.lower(&owner)).0;
        }
        let known = match self.value_type(&recv) {
            Ty::Unknown => self.declared_type(&recv),
            t => t,
        };
        if !known.is_opaque() {
            return known;
        }
        if let Some(t) = self.pointee_of(&recv).filter(|t| !t.is_opaque()) {
            return t;
        }
        single_ident(&recv)
            .and_then(|name| self.lookup(name.text()))
            .and_then(|local| match local.reference_expectation {
                Some(ReferenceExpectation::Direct { target, .. }) => target,
                _ => None,
            })
            .map(|(_, t)| t)
            .or_else(|| match self.expression_item(&recv, known)? {
                IteratorItem::Value(t, _) => Some(t),
                IteratorItem::Tuple(..) => None,
            })
            .filter(|t| !t.is_opaque())
            .or_else(|| Some(self.element_type(&recv)).filter(|&t| t != Ty::Unknown))
            .map_or_else(|| self.deref_ty(known), |t| self.deref_ty(t))
    }

    /// The type of `e`, an element of a list or map, also behind references.
    fn element_type(&mut self, e: &SyntaxNode) -> Ty {
        let e = Self::ungroup_expr(e);
        let parts: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
        let (K::INDEX_EXPR, [base, index]) = (e.kind(), parts.as_slice()) else {
            return Ty::Unknown;
        };
        let t = self.receiver_type(base);
        match self.deref_ty(t) {
            t @ Ty::List(_) if Self::ungroup_expr(index).kind() == K::RANGE_EXPR => t,
            Ty::List(list) => self.element(list),
            Ty::Map(map) => self.entry(map).1,
            _ => Ty::Unknown,
        }
    }

    /// The signature of the function `callee` names, a method or a function
    /// of a type, and how many of its parameters the receiver fills.
    fn declared_callee(&mut self, callee: &SyntaxNode) -> Option<(Rc<FnSig>, usize)> {
        if callee.kind() != K::FIELD_EXPR {
            return None;
        }
        let recv = callee.children().find(|c| is_expr(c.kind()))?;
        let method = first_token(callee, K::IDENT)?.text().to_string();
        let receiver = self.receiver_type(&recv);
        if let Some(owner) = self.owner_name(receiver) {
            return Some((self.declared_signature(owner, method, receiver)?, 1));
        }
        // `Type.method(...)`
        if !matches!(recv.kind(), K::PATH_EXPR | K::FIELD_EXPR) {
            return None;
        }
        let path: String = recv.text().to_string().split_whitespace().collect();
        let root = path.split('.').next().unwrap_or(&path);
        if self.lookup(root).is_some() {
            return None;
        }
        let owner = self
            .alias_head(&recv, &path)
            .unwrap_or_else(|| self.canon(&path));
        Some((self.declared_signature(owner, method, Ty::Unknown)?, 0))
    }

    /// The name that the methods of `t`, a declared type, are declared under.
    fn owner_name(&self, t: Ty) -> Option<String> {
        match t {
            Ty::Struct(id) => Some(self.structs[id as usize].name.clone()),
            Ty::Enum(id) => {
                let def = &self.enums[id as usize];
                Some(match &def.generic {
                    Some((g, _)) => self.generics[*g as usize].name.clone(),
                    None => def.name.clone(),
                })
            }
            Ty::Distinct(id, _) => Some(self.distinct_names[id as usize].clone()),
            _ => None,
        }
    }

    /// The generic type `name` with unknown type arguments, enough to find
    /// its methods.
    fn open_instance(&mut self, name: &str) -> Ty {
        if let Some(count) = self.generic_structs.get(name).map(|s| s.params.len()) {
            return self
                .struct_instance(name, vec![Ty::Unknown; count])
                .map_or(Ty::Unknown, Ty::Struct);
        }
        let Some(&g) = self.generic_ids.get(name) else {
            return Ty::Unknown;
        };
        let count = self.generics[g as usize].params.len();
        self.instantiate(g, vec![Ty::Unknown; count])
            .map_or(Ty::Unknown, Ty::Enum)
    }

    /// The signature of `owner`'s function `name`, if it is declared once, with
    /// the type arguments of `receiver` where that is an instance of `owner`.
    fn declared_signature(
        &mut self,
        owner: String,
        name: String,
        receiver: Ty,
    ) -> Option<Rc<FnSig>> {
        let args = match receiver {
            Ty::Struct(id) => self.structs[id as usize].args.clone(),
            Ty::Enum(id) => (self.enums[id as usize].generic.clone()).map_or(Vec::new(), |g| g.1),
            _ => Vec::new(),
        };
        let receiver = (!args.is_empty()).then_some(receiver);
        let cached = (receiver.unwrap_or(Ty::Unknown), owner.clone(), name.clone());
        if let Some(known) = self.method_sigs.get(&cached) {
            return known.clone();
        }
        let key = (owner, name);
        let sig = match self.method_decls.get(&key).map(Vec::as_slice) {
            Some([(module, f)]) => {
                let (module, f) = (*module, f.clone());
                let owner = self
                    .struct_ids
                    .get(&key.0)
                    .map(|&id| Ty::Struct(id))
                    .or_else(|| self.enum_ids.get(&key.0).map(|&id| Ty::Enum(id)))
                    .or_else(|| self.distinct_types.get(&key.0).copied())
                    .or(receiver)
                    .unwrap_or_else(|| self.open_instance(&key.0));
                // A parameter of the impl or trait is the argument where the
                // impl names it, and not filled in elsewhere.
                let own = own_generics(&f);
                let holder =
                    (f.ancestors()).find(|n| matches!(n.kind(), K::IMPL_DECL | K::TRAIT_DECL));
                let target = holder.as_ref().and_then(implementing_type);
                let target = target.and_then(|t| child(&t, K::GENERIC_ARGS));
                let named: Vec<String> = (target.iter().flat_map(|args| args.children()))
                    .filter(|a| a.kind().is_type())
                    .map(|a| a.text().to_string().trim().to_string())
                    .collect();
                let params = holder
                    .and_then(|n| child(&n, K::GENERIC_PARAMS))
                    .into_iter()
                    .flat_map(|params| params.children().collect::<Vec<_>>())
                    .filter_map(|p| Some(first_token(&p, K::IDENT)?.text().to_string()))
                    .filter(|name| !own.contains(name))
                    .map(|name| {
                        let at = named.iter().position(|n| *n == name);
                        let arg = at.and_then(|i| args.get(i).copied());
                        (name, arg.unwrap_or(Ty::Unknown))
                    });
                let env = std::iter::once(("Self".to_string(), owner))
                    .chain(params)
                    .collect();
                let env = std::mem::replace(&mut self.env, env);
                let cur = std::mem::replace(&mut self.cur, (module != self.me).then_some(module));
                let (sig, _) = self.with_discarded_diagnostics(|c| c.signature(&f));
                self.cur = cur;
                self.env = env;
                Some(Rc::new(sig))
            }
            _ => None,
        };
        self.method_sigs.insert(cached, sig.clone());
        sig
    }

    /// Record the result that `sig` declares for a call the checker does not
    /// type. The first `skip` parameters are filled already. Arguments for
    /// parameters that promise `never` are checked; when they cannot be
    /// matched, the call has no result to rely on.
    fn declared_call(
        &mut self,
        e: &SyntaxNode,
        sig: &FnSig,
        skip: usize,
        args: &[(Option<SyntaxToken>, Option<SyntaxNode>)],
        clean: bool,
    ) {
        let promises: Vec<bool> = sig
            .params
            .iter()
            .map(|&p| self.never_unproven(p, Ty::Unknown))
            .collect();
        let slots = argument_slots(sig, skip, args.iter().map(|(label, _)| label.as_ref()));
        if slots.is_none() && promises.contains(&true) {
            return;
        }
        let mut filled = Vec::new();
        for (slot, (_, value)) in slots.iter().flatten().zip(args) {
            let Some(value) = value else { continue };
            let (param, value) = (sig.params[*slot], &Self::ungroup_expr(value));
            let found = self.value_type(value);
            filled.push((*slot, found));
            if clean && promises[*slot] {
                self.expect(param, found, value);
            }
        }
        let foreign = self.foreign_params(&[sig.ret]);
        let ret = match sig.ret {
            Ty::Param(p) if self.generic_never(p, &sig.params, &filled) => Ty::Never,
            ret => self.subst(ret, &foreign, &HashMap::new()),
        };
        self.declared_results.insert(span(e), ret);
    }

    /// `x |> f(a)` is `f(x, a)` (§2.1).
    fn pipe(&mut self, e: &SyntaxNode, value: &SyntaxNode, call: &SyntaxNode) {
        self.declared_results.remove(&span(e));
        let list = child(call, K::ARG_LIST).filter(|_| call.kind() == K::CALL_EXPR);
        let spread = |l: &SyntaxNode| l.children().any(|c| c.kind() == K::SPREAD);
        let (Some(callee), Some(list)) = (
            call.children().find(|c| is_expr(c.kind())),
            list.clone().filter(|l| !spread(l)),
        ) else {
            self.expr(value);
            self.walk(list.as_ref().unwrap_or(call));
            return;
        };
        let name = self.module_callee(&callee).or_else(|| {
            single_ident(&callee)
                .map(|t| t.text().to_string())
                .filter(|n| self.lookup(n).is_none())
        });
        let receiver = callee.children().find(|c| is_expr(c.kind()));
        if let Some(receiver) = receiver.filter(|_| name.is_none()) {
            self.expr(&receiver);
        }
        let args: Vec<_> = std::iter::once((None, Some(value.clone())))
            .chain(call_arguments(&list))
            .collect();
        let labels: Vec<_> = args.iter().map(|(label, _)| label.clone()).collect();
        let function = name.and_then(|n| self.fns.get(&n)).cloned().map(Rc::new);
        let wanted = self.wanted_arguments(function.clone(), &callee, &labels);
        let before = self.diags.len();
        let nothing = std::iter::repeat((Ty::Unknown, None, false));
        for ((_, value), wanted) in args.iter().zip(wanted.into_iter().chain(nothing)) {
            let Some(value) = value else { continue };
            let found = self.expr_as(value, wanted.0);
            self.expect_argument(&wanted, found, value);
        }
        let clean = !self.errors_since(before);
        let target = function.map(|sig| (sig, 0));
        if let Some((sig, skip)) = target.or_else(|| self.declared_callee(&callee)) {
            self.declared_call(e, &sig, skip, &args, clean);
        }
    }

    /// Whether the arguments solve the bare type parameter `p`, which a call
    /// returns, as `never`: some parameters mention `p`, and each takes a
    /// diverging value or a function returning `never`.
    fn generic_never(&self, p: u32, params: &[Ty], filled: &[(usize, Ty)]) -> bool {
        let (owner, name) = &self.tparams[p as usize];
        // The value of an `impl`'s parameter may come from `self`.
        if owner.kind() != K::FN_DECL {
            return false;
        }
        let names = |n: &SyntaxNode| {
            n.descendants()
                .any(|t| t.kind() == K::PATH_TYPE && t.text().to_string().trim() == name)
        };
        // Another parameter's bound may give it a value, as `S: Src<T>` does.
        if child(owner, K::GENERIC_PARAMS).is_some_and(|params| names(&params)) {
            return false;
        }
        let written: Vec<_> = child(owner, K::PARAM_LIST)
            .map(|list| list.children().collect())
            .unwrap_or_default();
        let mut sources = 0;
        for (i, &param) in params.iter().enumerate() {
            if !self.mentions_params(param, &[p]) {
                // The type of a tuple, for one, is not known.
                if written.get(i).is_some_and(names) {
                    return false;
                }
                continue;
            }
            let Some(&(_, found)) = filled.iter().find(|(slot, _)| *slot == i) else {
                return false;
            };
            let never = match (param, found) {
                (Ty::Param(_), Ty::Never) => true,
                (Ty::Func(want), Ty::Func(have)) => {
                    let want = &self.fn_tys[want as usize];
                    want.ret == Ty::Param(p)
                        && self.fn_tys[have as usize].ret == Ty::Never
                        && !want.params.iter().any(|&t| self.mentions_params(t, &[p]))
                }
                _ => false,
            };
            if !never {
                return false;
            }
            sources += 1;
        }
        sources > 0
    }

    /// Whether `expected` promises `never` where the type of `found` is not
    /// known, so that `fits` accepts it without proof.
    fn never_unproven(&self, expected: Ty, found: Ty) -> bool {
        // Types share their parts, so a walk can take exponential time.
        if !self.holds_default(expected).1 {
            return false;
        }
        let found = self.deref_ty(found);
        match (self.deref_ty(expected), found) {
            (Ty::Never, _) => found.is_opaque(),
            (Ty::Func(a), Ty::Func(b)) => {
                self.never_unproven(self.fn_tys[a as usize].ret, self.fn_tys[b as usize].ret)
            }
            (Ty::Func(a), _) if found.is_opaque() => {
                self.never_unproven(self.fn_tys[a as usize].ret, found)
            }
            (Ty::Union(a), Ty::Union(b)) => {
                self.never_unproven(self.unions[a as usize].ok, self.unions[b as usize].ok)
            }
            (Ty::Union(a), _) => self.never_unproven(self.unions[a as usize].ok, found),
            (Ty::List(a), Ty::List(b)) => self.never_unproven(self.element(a), self.element(b)),
            (Ty::List(a), _) if found.is_opaque() => self.never_unproven(self.element(a), found),
            (Ty::Map(a), Ty::Map(b)) => self.never_unproven(self.entry(a).1, self.entry(b).1),
            (Ty::Map(a), _) if found.is_opaque() => self.never_unproven(self.entry(a).1, found),
            (Ty::Enum(a), _) if found.is_opaque() => self.enums[a as usize]
                .generic
                .as_ref()
                .is_some_and(|(_, args)| args.iter().any(|&t| self.never_unproven(t, found))),
            (Ty::Struct(a), _) if found.is_opaque() => {
                let args = &self.structs[a as usize].args;
                args.iter().any(|&t| self.never_unproven(t, found))
            }
            _ => false,
        }
    }

    /// Whether every way through `e` diverges or gives a value whose type is
    /// known to fit `expected`.
    fn proves_never(&self, expected: Ty, e: &SyntaxNode) -> bool {
        if let Some(&t) = self.value_types.get(&span(e)) {
            if t == Ty::Never
                || (self.fits(expected, t) && !self.never_unproven(expected, t))
                || (matches!(self.deref_ty(expected), Ty::Union(_)) && self.is_error(t))
            {
                return true;
            }
        }
        let exprs: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
        let first_diverges = || {
            exprs
                .first()
                .is_some_and(|x| self.proves_never(Ty::Never, x))
        };
        match e.kind() {
            K::PAREN_EXPR => exprs
                .first()
                .is_some_and(|x| self.proves_never(expected, x)),
            K::BLOCK => {
                let mut stmts: Vec<_> = e.children().collect();
                let last = stmts.pop();
                last.is_some_and(|s| match s.kind() {
                    K::EXPR_STMT => s
                        .children()
                        .find(|c| is_expr(c.kind()))
                        .is_some_and(|x| self.proves_never(expected, &x)),
                    k if is_expr(k) => self.proves_never(expected, &s),
                    _ => self.statement_diverges(&s),
                }) || stmts.iter().any(|s| self.statement_diverges(s))
            }
            K::IF_EXPR => {
                let (cond, branches) = match child(e, K::LET_COND) {
                    Some(c) => (c.children().find(|c| is_expr(c.kind())), &exprs[..]),
                    None => (exprs.first().cloned(), exprs.get(1..).unwrap_or_default()),
                };
                cond.is_some_and(|c| self.proves_never(Ty::Never, &c))
                    || (branches.len() == 2
                        && branches.iter().all(|b| self.proves_never(expected, b)))
            }
            K::MATCH_EXPR => {
                first_diverges()
                    || (!self.open_matches.contains(&span(e)) && self.arms_prove(expected, e))
            }
            K::CATCH_EXPR => {
                let handler = child(e, K::CATCH_HANDLER)
                    .and_then(|h| h.children().find(|c| is_expr(c.kind())))
                    .or_else(|| exprs.get(1).cloned());
                first_diverges()
                    || (exprs.first().is_some_and(|x| {
                        let ok = self.success_type(x);
                        self.fits(expected, ok) && !self.never_unproven(expected, ok)
                    }) && handler.is_some_and(|x| self.proves_never(expected, &x)))
            }
            K::UNWRAP_EXPR | K::FOR_EXPR => first_diverges(),
            K::CALL_EXPR => child(e, K::ARG_LIST).is_some_and(|args| {
                // The message of `assert` may not be evaluated.
                let assert = exprs
                    .first()
                    .and_then(single_ident)
                    .is_some_and(|name| name.text() == "assert");
                call_arguments(&args)
                    .take(if assert { 1 } else { usize::MAX })
                    .filter_map(|(_, x)| x)
                    .any(|x| self.proves_never(Ty::Never, &x))
            }),
            K::ERROR_EXPR => matches!(self.deref_ty(expected), Ty::Union(_)),
            _ => false,
        }
    }

    fn statement_diverges(&self, s: &SyntaxNode) -> bool {
        match s.kind() {
            K::EXPR_STMT | K::LET_STMT | K::VAR_STMT => s
                .children()
                .find(|c| is_expr(c.kind()))
                .is_some_and(|x| self.proves_never(Ty::Never, &x)),
            k => is_expr(k) && self.proves_never(Ty::Never, s),
        }
    }

    /// Whether an earlier statement of an enclosing block always diverges,
    /// so that `e` is never evaluated.
    fn unreachable(&self, e: &SyntaxNode) -> bool {
        e.ancestors()
            .take_while(|n| !matches!(n.kind(), K::LAMBDA | K::FN_DECL))
            .filter(|n| n.parent().is_some_and(|p| p.kind() == K::BLOCK))
            .any(|n| {
                std::iter::successors(n.prev_sibling(), SyntaxNode::prev_sibling)
                    .any(|s| self.statement_diverges(&s))
            })
    }

    fn arms_prove(&self, expected: Ty, e: &SyntaxNode) -> bool {
        let mut arms = e.children().filter(|c| c.kind() == K::MATCH_ARM).peekable();
        arms.peek().is_some()
            && arms.all(|arm| {
                arm.children()
                    .filter(|c| is_expr(c.kind()))
                    .last()
                    .is_some_and(|x| self.proves_never(expected, &x))
            })
    }

    /// Report E0401 where `never` is promised and `value`, of unknown type,
    /// is not shown to diverge.
    fn expect_diverges(&mut self, expected: Ty, found: Ty, value: &SyntaxNode) {
        if !self.never_unproven(expected, found)
            || self.proves_never(expected, value)
            || self.unreachable(value)
        {
            return;
        }
        let open_match = value
            .descendants()
            .any(|n| self.open_matches.contains(&span(&n)) && self.arms_prove(expected, &n));
        let (what, note) = match self.deref_ty(expected) {
            Ty::Func(_) => (
                "this function is not shown to diverge",
                "give the function a `never` return type, or end it with `panic(...)`",
            ),
            _ if open_match => (
                "this is not shown to diverge",
                "the `match` is not shown to cover every value; add a last arm `_ => panic(...)`",
            ),
            _ => (
                "this is not shown to diverge",
                "every path must diverge; end it with `panic(...)`",
            ),
        };
        let d = Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected {}, but {what}",
                self.tn(expected)
            ),
            span(value),
        )
        .with_note(note);
        self.report_once(value, d);
    }

    fn record_reference_value(&mut self, e: &SyntaxNode, ty: Ty) {
        let ownership = self.ownership(e, ty);
        self.ownerships.insert(span(e), ownership);
        if ty.is_opaque() {
            if let Some(IteratorItem::Tuple(..)) = self.expression_item(e, ty) {
                self.tuple_values.insert(span(e));
            }
            let pointee = single_ident(e)
                .filter(|_| e.kind() == K::PATH_EXPR)
                .and_then(|name| self.lookup(name.text()))
                .and_then(|local| match &local.reference_expectation {
                    Some(ReferenceExpectation::Direct {
                        target: Some((_, pointee)),
                        ..
                    }) => Some(*pointee),
                    _ => None,
                })
                .or_else(|| match self.expression_item(e, ty) {
                    Some(IteratorItem::Value(pointee, Some(_))) => Some(pointee),
                    _ => None,
                })
                .or_else(|| match self.self_field_receiver(e) {
                    Some((id, SelfMode::Shared | SelfMode::Mut)) => Some(Ty::Struct(id)),
                    _ => None,
                });
            if let Some(pointee) = pointee.filter(|&ty| self.is_noncopy_value_type(ty)) {
                self.noncopy_reference_pointees.insert(span(e), pointee);
            }
        }
        if (ty.is_opaque() || Self::scalar_copies(ty))
            && matches!(e.kind(), K::PATH_EXPR | K::CALL_EXPR | K::UNWRAP_EXPR)
        {
            let at = span(e);
            match self.expression_item(e, ty) {
                Some(IteratorItem::Value(pointee, Some(BorrowAccess::Exclusive)))
                    if Self::scalar_copies(pointee) =>
                {
                    self.scalar_referents.insert(at, pointee);
                }
                _ => {
                    self.scalar_referents.remove(&at);
                }
            }
        }
        let at = span(e);
        if matches!(ty, Ty::Param(_)) {
            self.param_values.insert(at.clone(), (ty, None));
        }
        if e.kind() == K::PATH_EXPR {
            if let Some(param) = single_ident(e)
                .and_then(|name| self.lookup(name.text()))
                .and_then(|local| local.projected_param)
            {
                self.param_values.insert(at.clone(), param);
            }
        }
        let reference = ty == Ty::Str
            || matches!(
                self.iterator_value(e),
                Some(IteratorValue::Item(IteratorItem::Value(_, Some(_))))
            )
            || self.option_unwrap_access.contains_key(&at)
            || self
                .param_values
                .get(&at)
                .is_some_and(|(_, access)| access.is_some())
            || match e.kind() {
                K::PREFIX_EXPR => {
                    first_token(e, K::AMP).is_some() || first_token(e, K::AMP_MUT).is_some()
                }
                K::CALL_EXPR => {
                    self.call_ref_access.contains_key(&at)
                        || self.method_ref_results.contains_key(&at)
                }
                K::PATH_EXPR => single_ident(e).is_some_and(|name| {
                    self.lookup(name.text()).is_some_and(|local| {
                        matches!(
                            local.reference_expectation,
                            Some(ReferenceExpectation::Direct { .. })
                        ) || local.borrowed_option_payload.is_some()
                    })
                }),
                K::PAREN_EXPR | K::BLOCK | K::IF_EXPR | K::MATCH_EXPR => {
                    let mut results = Vec::new();
                    tails(e, &mut results);
                    !results.is_empty()
                        && results
                            .iter()
                            .all(|r| self.reference_values.contains(&span(r)))
                }
                _ => false,
            };
        if reference {
            self.reference_values.insert(at);
        }
    }

    fn record_type(&mut self, at: Span, t: impl Into<Whole>) {
        let t = t.into();
        if self.record_types && t.named() {
            let name = self.tn(t);
            self.types.push((at, name));
        }
    }

    /// E0307 for a value that holds a capability inside a default
    /// argument: a default is evaluated at the call site and must be pure,
    /// so it may not use capabilities (§3, §3.1).
    fn default_cap(&mut self, e: &SyntaxNode, t: Ty) {
        if !self.in_default || !self.holds_authority(t) {
            return;
        }
        let d = Diagnostic::error(
            "E0307",
            format!("a default argument uses a capability (`{}`)", self.tn(t)),
            span(e),
        )
        .with_note(
            "a default is evaluated at each call and must be pure; take the capability as a \
parameter without a default and let the caller pass it (spec §3, §10)",
        );
        if self.reported.insert(("E0307", span(e))) {
            self.diags.push(d);
        }
    }

    /// Whether values of `t` are copied rather than moved (§4.9), or `None`
    /// when the type is not known. A non-escaping function value is
    /// borrow-carrying (§7.6) and so copies like `&T`.
    fn copy_of(&self, t: Ty) -> Option<bool> {
        match t {
            Ty::Int(_)
            | Ty::IntLit
            | Ty::Distinct(..)
            | Ty::F64
            | Ty::Bool
            | Ty::Char
            | Ty::Str
            | Ty::Void
            | Ty::Never => Some(true),
            Ty::Func(f) => Some(!self.fn_tys[f as usize].escaping),
            Ty::String | Ty::Struct(_) | Ty::Enum(_) | Ty::Union(_) => Some(false),
            Ty::Cap(_) => Some(true),
            Ty::Caps | Ty::Param(_) | Ty::Map(_) | Ty::Iter(_) | Ty::Set(_) => Some(false),
            Ty::Slice(_) => Some(true),
            Ty::Array(i) => self.copy_of(self.composites.arrays[i].0),
            Ty::Tuple(id) => self.tuple_copies(id).then_some(true),
            Ty::List(_) | Ty::Unknown | Ty::Ref(_) | Ty::Generic(_) => None,
        }
    }

    fn scalar_copies(t: Ty) -> bool {
        matches!(
            t,
            Ty::Int(_) | Ty::Distinct(..) | Ty::Bool | Ty::Char | Ty::F64
        )
    }

    fn note_union(&mut self, e: &SyntaxNode, t: Ty) {
        if e.kind() == K::CALL_EXPR {
            let at = span(e);
            if !matches!(
                self.iterator_value(e),
                Some(IteratorValue::Item(IteratorItem::Value(_, Some(_))))
            ) && matches!(
                t,
                Ty::Int(_)
                    | Ty::IntLit
                    | Ty::Distinct(..)
                    | Ty::F64
                    | Ty::Bool
                    | Ty::Char
                    | Ty::String
                    | Ty::Struct(_)
                    | Ty::Cap(_)
                    | Ty::Caps
                    | Ty::Void
                    | Ty::Never
            ) {
                self.owned_call_results.insert(at);
            } else {
                self.owned_call_results.remove(&at);
            }
        }
        let copy = self.copy_of(t);
        // A copy fact already found for an expression of unknown type (a
        // field through a borrow) is kept.
        if copy.is_some() || !self.expr_copy.contains_key(&span(e)) {
            self.expr_copy.insert(span(e), copy);
        }
        let owner = match t {
            Ty::Unknown | Ty::Ref(_)
                if e.kind() == K::PATH_EXPR
                    && matches!(
                        self.expression_item(e, t),
                        Some(IteratorItem::Value(Ty::String, Some(_)))
                    ) =>
            {
                Some(Owner::Std)
            }
            Ty::Unknown | Ty::Ref(_)
                if matches!(self.iterator_value(e), Some(IteratorValue::Set(..))) =>
            {
                Some(Owner::Std)
            }
            Ty::Struct(id) => Some(Owner::Named(self.structs[id as usize].name.clone())),
            Ty::Enum(id) => Some(Owner::Named(match &self.enums[id as usize].generic {
                Some((g, _)) => self.generics[*g as usize].name.clone(),
                None => self.enums[id as usize].name.clone(),
            })),
            Ty::String | Ty::Str | Ty::List(_) | Ty::Map(_) => Some(Owner::Std),
            Ty::Cap(_) | Ty::Caps => Some(Owner::Cap),
            Ty::Iter(_) => {
                self.string_view_receivers.insert(span(e));
                Some(Owner::StdIter)
            }
            Ty::Unknown | Ty::Ref(_) if e.kind() == K::PATH_EXPR => single_ident(e)
                .and_then(|name| self.lookup(name.text()))
                .and_then(|local| local.std_iter.then_some(Owner::StdIter)),
            Ty::Unknown | Ty::Ref(_) if e.kind() == K::PAREN_EXPR => e
                .children()
                .find(|c| is_expr(c.kind()))
                .and_then(|inner| self.expr_owner.get(&span(&inner)))
                .filter(|owner| **owner == Owner::StdIter)
                .cloned(),
            _ => None,
        };
        if let Some(o) = owner {
            self.expr_owner.insert(span(e), o);
        }
        if matches!(t, Ty::Union(_)) {
            self.union_exprs.insert(span(e));
        }
    }

    fn expr_as_inner(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        match e.kind() {
            K::PAREN_EXPR => match e.children().find(|c| is_expr(c.kind())) {
                Some(i) => self.expr_as(&i, want),
                None => Ty::Unknown,
            },
            K::BLOCK => self.block_as(e, want).0,
            K::IF_EXPR => self.if_expr(e, want),
            K::MATCH_EXPR => self.match_expr(e, want),
            K::LOOP_EXPR if matches!(want, Ty::Union(_)) => self.loop_expr(e, want),
            K::STRUCT_LIT => self.struct_lit(e, want),
            K::CATCH_EXPR => self.catch_expr(e, want),
            K::ERROR_EXPR => self.error_expr(e, want),
            K::OK_EXPR => self.ok_expr(e, want),
            K::LAMBDA => self.lambda(e, want),
            K::LIST_EXPR if matches!(want, Ty::List(_)) => {
                let Ty::List(i) = want else { unreachable!() };
                let el = self.element(i);
                for c in e.children() {
                    if is_expr(c.kind()) {
                        let t = self.expr_as(&c, el);
                        self.expect(el, t, &c);
                    } else {
                        self.walk(&c);
                    }
                }
                want
            }
            // A generic case where a union is expected is its success value.
            _ => match self.generic_ctor(
                e,
                match want {
                    Ty::Union(u) => self.unions[u as usize].ok,
                    t => t,
                },
            ) {
                Some(t) => t,
                None if e.kind() == K::CALL_EXPR
                    && (self.prelude_option_payload(want).is_some()
                        || self.bare_case(e, want).is_some()) =>
                {
                    self.typed_call(e, want)
                }
                None => self.expr(e),
            },
        }
    }

    fn expr_inner(&mut self, e: &SyntaxNode) -> Ty {
        if let Some(t) = self.generic_ctor(e, Ty::Unknown) {
            return t;
        }
        match e.kind() {
            K::LITERAL => {
                let Some(t) = e.first_token() else {
                    return Ty::Unknown;
                };
                match t.kind() {
                    K::INT => Ty::IntLit,
                    K::FLOAT => Ty::F64,
                    K::STRING | K::RAW_STRING => Ty::Str,
                    K::TRUE_KW | K::FALSE_KW => Ty::Bool,
                    K::CHAR => Ty::Char,
                    _ => Ty::Unknown,
                }
            }
            K::TUPLE_EXPR => {
                let items = e
                    .children()
                    .filter(|c| is_expr(c.kind()))
                    .map(|element| {
                        let ty = self.expr(&element).defaulted();
                        self.expression_item(&element, ty)
                            .unwrap_or(IteratorItem::value(ty, None))
                    })
                    .collect();
                let tuple = self.iterator_tuple(items, None);
                self.iterator_values
                    .insert(span(e), IteratorValue::Item(tuple));
                Ty::Unknown
            }
            K::TEMPLATE => {
                self.walk(e);
                Ty::String
            }
            K::PATH_EXPR => self.path(e),
            K::PAREN_EXPR => match e.children().find(|c| is_expr(c.kind())) {
                Some(i) => self.expr(&i),
                None => Ty::Unknown,
            },
            K::BLOCK => self.block(e).0,
            K::PREFIX_EXPR => self.prefix(e),
            K::BIN_EXPR => self.binary(e),
            K::CAST_EXPR => self.cast(e),
            K::CALL_EXPR => self.typed_call(e, Ty::Unknown),
            K::STRUCT_LIT => self.struct_lit(e, Ty::Unknown),
            K::FIELD_EXPR => self.field(e),
            K::UNWRAP_EXPR => {
                self.iterator_values.remove(&span(e));
                self.option_unwrap_access.remove(&span(e));
                self.option_unwrap_views.remove(&span(e));
                let Some(value) = e.children().find(|c| is_expr(c.kind())) else {
                    return Ty::Unknown;
                };
                let t = self.expr(&value);
                if let Ty::Union(u) = t {
                    return self.unions[u as usize].ok;
                }
                // `o!` unwraps an `Option` too (§9).
                if let Some(p) = self.checked_option_unwrap(e, &value, t) {
                    return p;
                }
                if !matches!(t, Ty::Unknown | Ty::Ref(_) | Ty::Never) {
                    self.diags.push(Diagnostic::error(
                        "E0401",
                        format!(
                            "mismatched types: `!` unwraps an error union or prelude Option, found {}",
                            self.tn(t)
                        ),
                        span(e),
                    ));
                }
                Ty::Unknown
            }
            K::RETURN_EXPR => {
                let operand = e.children().find(|c| is_expr(c.kind()));
                let found = if let Some(v) = &operand {
                    let t = self.expr_as(v, self.ret);
                    self.expect_return(t, v);
                    t
                } else {
                    self.expect(self.ret, Ty::Void, e);
                    Ty::Void
                };
                if self.lambdas > 0 {
                    let at = operand.as_ref().unwrap_or(e);
                    let known = self.known_return(found, at);
                    self.lambda_returns.push((known, at.clone()));
                    self.lambda_returns_fit &=
                        !self.ret.is_opaque() && self.result_operand_fits(self.ret, found, operand);
                }
                Ty::Never
            }
            K::BREAK_EXPR | K::CONTINUE_EXPR => {
                let v = e.children().find(|c| is_expr(c.kind()));
                // Only breaks targeting this kind of loop contribute an exit.
                let in_loop = jump_target(e).is_some_and(|a| a.kind() == K::LOOP_EXPR);
                if e.kind() == K::BREAK_EXPR && in_loop && !self.breaks.is_empty() {
                    let (t, site) = match v {
                        Some(v) => (self.expr(&v), v),
                        None => (Ty::Void, e.clone()),
                    };
                    if let Some(b) = self.breaks.last_mut() {
                        b.push((t, site));
                    }
                } else {
                    self.walk(e);
                }
                Ty::Never
            }
            K::LOOP_EXPR => self.loop_expr(e, Ty::Unknown),
            K::IF_EXPR => self.if_expr(e, Ty::Unknown),
            K::WHILE_EXPR => {
                if let Some(cond) = child(e, K::LET_COND) {
                    self.while_let(e, &cond);
                } else {
                    self.scoped_with_patterns(e);
                }
                self.check_loop_body(e);
                Ty::Void
            }
            K::CATCH_EXPR => self.catch_expr(e, Ty::Unknown),
            K::ERROR_EXPR => self.error_expr(e, Ty::Unknown),
            K::OK_EXPR => self.ok_expr(e, Ty::Unknown),
            K::LAMBDA => self.lambda(e, Ty::Unknown),
            K::FOR_EXPR => {
                self.scoped_with_patterns(e);
                self.check_loop_body(e);
                Ty::Unknown
            }
            K::MATCH_EXPR => self.match_expr(e, Ty::Unknown),
            K::INDEX_EXPR => {
                let mut it = e.children().filter(|c| is_expr(c.kind()));
                let Some(b) = it.next() else {
                    return Ty::Unknown;
                };
                let base = self.expr(&b);
                let mut index = Ty::Unknown;
                for i in it {
                    index = self.expr(&i);
                }
                if index.is_int() {
                    if let Some(IteratorItem::Value(Ty::List(list), access)) =
                        self.expression_item(&b, base)
                    {
                        if let Ty::Tuple(id) = self.composites.elems[list] {
                            self.indexed_tuple_items
                                .insert(span(e), IteratorItem::Tuple(id, access));
                        }
                    }
                }
                let base = if base.is_opaque() && index.is_int() {
                    self.shared_collection(&b)
                } else {
                    base
                };
                match base {
                    Ty::List(i) => self.element(i),
                    _ => Ty::Unknown,
                }
            }
            K::LIST_EXPR => {
                // Infer the element type locally, including deferred enum cases.
                // An empty list retains an unknown element type.
                let mut first = Ty::Unknown;
                let mut late = Vec::new();
                let mut owned_items = self.lambdas > 0;
                if owned_items {
                    self.checked_inner_items.remove(&span(e));
                }
                for c in e.children() {
                    if is_expr(c.kind()) && self.defers(&c) {
                        late.push(c);
                    } else if is_expr(c.kind()) {
                        let t = self.expr(&c);
                        if owned_items {
                            owned_items = matches!(
                                self.expression_item(&c, t),
                                Some(IteratorItem::Value(ty, None))
                                    if Self::scalar_copies(ty) || matches!(ty, Ty::String | Ty::Struct(_))
                            );
                        }
                        if first.is_opaque() && !matches!(t, Ty::Unknown | Ty::Ref(_) | Ty::Never) {
                            first = t;
                        } else {
                            self.expect(first.defaulted(), t, &c);
                        }
                    } else {
                        self.walk(&c);
                    }
                }
                if owned_items && late.is_empty() && !first.is_opaque() {
                    self.checked_inner_items
                        .insert(span(e), IteratorItem::value(first.defaulted(), None));
                }
                for c in late {
                    let t = self.deferred(&c, first);
                    self.expect(first.defaulted(), t, &c);
                }
                if !first.is_opaque() {
                    self.list_of(first.defaulted())
                } else {
                    let mut items = e.children().map(|c| self.iterator_value(&c));
                    match items.next() {
                        Some(Some(IteratorValue::Item(item @ IteratorItem::Tuple(_, None))))
                            if items.all(|other| {
                                matches!(other, Some(IteratorValue::Item(other))
                                    if item == other)
                            }) =>
                        {
                            self.list_of_tuple(item)
                        }
                        _ => Ty::Unknown,
                    }
                }
            }
            _ => {
                self.walk(e);
                Ty::Unknown
            }
        }
    }

    fn while_let(&mut self, e: &SyntaxNode, cond: &SyntaxNode) {
        self.loose += 1;
        let pat = cond
            .children()
            .find(|c| !is_expr(c.kind()) && !c.kind().is_type());
        let scrutinee = cond.children().find(|c| is_expr(c.kind()));
        let (ty, iterator, known) = self.pattern_scrutinee(cond);
        let owned = pat.as_ref().zip(scrutinee.as_ref()).is_some_and(|(p, s)| {
            self.simple_some_binding(p).is_some() && self.owned_option_condition(s, ty)
        });
        let payload = self
            .value_option_match_payload(cond)
            .or_else(|| self.borrowed_match_payload(cond));
        let held = self.scrutinee_payload(cond);
        self.scopes.push(HashMap::new());
        if let Some(pat) = pat {
            self.declare_option_pattern(&pat, ty, payload, iterator);
            self.lower_pattern(&pat, known);
            self.declare_known(&pat, known);
            self.declare_payload(&pat, held);
            if owned {
                self.owned_while_conditions.insert(span(cond));
            }
        }
        if let Some(body) = child(e, K::BLOCK) {
            self.block(&body);
        }
        self.scopes.pop();
        self.loose -= 1;
    }

    fn owned_option_condition(&self, scrutinee: &SyntaxNode, ty: Ty) -> bool {
        if !matches!(
            self.prelude_option_payload(ty),
            Some(Ty::Int(_) | Ty::Bool | Ty::Char | Ty::F64 | Ty::String)
        ) {
            return false;
        }
        // The payload type alone also fits methods that return borrowed items.
        // Require a direct signature or a constructor with an owned expression.
        let call = Self::ungroup_expr(scrutinee);
        if call.kind() != K::CALL_EXPR {
            return false;
        }
        let Some(callee) = call.children().find(|c| is_expr(c.kind())) else {
            return false;
        };
        let Some(name) = single_ident(&callee) else {
            return false;
        };
        if self.lookup(name.text()).is_none()
            && self.fns.get(name.text()).is_some_and(|sig| sig.ret == ty)
        {
            return true;
        }
        name.text() == "Some"
            && self
                .generic_case(name.text())
                .is_some_and(|(id, _)| Some(id) == self.prelude_option_id())
            && first_call_argument(&call).is_some_and(|value| {
                matches!(Self::ungroup_expr(&value).kind(), K::LITERAL | K::TEMPLATE)
            })
    }

    /// Constructs outside the typed subset that bind names in patterns:
    /// their names are declared before their bodies are walked.
    fn scoped_with_patterns(&mut self, e: &SyntaxNode) {
        let iterable = (e.kind() == K::FOR_EXPR)
            .then(|| e.children().find(|c| is_expr(c.kind())))
            .flatten();
        self.loose += 1;
        // Check the iterable before introducing the loop and body bindings.
        // Resolve element hints here as well, while the same names are visible.
        if let Some(iterable) = iterable {
            self.for_pattern(e, &iterable);
            self.loose -= 1;
            return;
        }
        self.scopes.push(HashMap::new());
        for d in e.descendants() {
            if d.kind() == K::IDENT_PAT || d.kind() == K::LAMBDA_PARAM {
                if let Some(t) = first_token(&d, K::IDENT) {
                    self.declare(
                        t.text(),
                        Local {
                            iterator_value: None,
                            method_receiver: None,
                            string_reference: None,
                            projected_param: None,
                            generic_self: None,
                            reference_expectation: None,
                            tuple_references: Box::default(),
                            ownership: Ownership::default(),
                            borrowed_option_payload: None,
                            option_payload_reference: None,
                            option_reference: None,
                            mutable: true,
                            ty: Ty::Unknown,
                            written: Whole::UNKNOWN,
                            let_kw: None,
                            declared: Ty::Unknown,
                            let_aggregate: None,
                            untyped_err: false,
                            assignment_ref: None,
                            assignment_sequence: AssignmentSequence::Unknown,
                            pointee: SharedPointee::Unknown,
                            call_sequence: Vec::new(),
                            named_iter_value: false,
                            string_item: None,
                            std_iter: false,
                            checked_callback_return: false,
                            hint: Hint::None,
                        },
                    );
                }
            }
            if d.kind() == K::CATCH_HANDLER || d.kind() == K::ERROR_BIND_PAT {
                for t in d.children_with_tokens().filter_map(|x| x.into_token()) {
                    if t.kind() == K::IDENT {
                        self.declare(
                            t.text(),
                            Local {
                                iterator_value: None,
                                method_receiver: None,
                                string_reference: None,
                                projected_param: None,
                                generic_self: None,
                                reference_expectation: None,
                                tuple_references: Box::default(),
                                ownership: Ownership::default(),
                                borrowed_option_payload: None,
                                option_payload_reference: None,
                                option_reference: None,
                                mutable: false,
                                ty: Ty::Unknown,
                                written: Whole::UNKNOWN,
                                let_kw: None,
                                declared: Ty::Unknown,
                                let_aggregate: None,
                                untyped_err: false,
                                assignment_ref: None,
                                assignment_sequence: AssignmentSequence::Unknown,
                                pointee: SharedPointee::Unknown,
                                call_sequence: Vec::new(),
                                named_iter_value: false,
                                string_item: None,
                                std_iter: false,
                                checked_callback_return: false,
                                hint: Hint::None,
                            },
                        );
                    }
                }
            }
        }
        for c in e.children() {
            if is_expr(c.kind()) {
                self.expr(&c);
            } else {
                self.walk(&c);
            }
        }
        self.loose -= 1;
        self.scopes.pop();
    }

    fn for_pattern(&mut self, e: &SyntaxNode, iterable: &SyntaxNode) {
        let ty = self.expr(iterable);
        let shared = self.shared_collection(iterable);
        let item = self.for_item(iterable, ty, shared);
        if matches!(ty, Ty::Iter(_)) {
            self.string_view_iterables.insert(span(iterable));
        }
        self.scopes.push(HashMap::new());
        if let Some(pat) = e
            .children()
            .find(|c| !is_expr(c.kind()) && !c.kind().is_type())
        {
            if let Some(item) = item {
                self.declare_pattern(&pat, Ty::Unknown);
                self.project_iterator_item(&pat, item, IteratorProjection::Loop, None);
                let ty = self.item_type(item);
                self.check_binding_pattern(&pat, ty);
            } else if let Some(&ty) = self.enumerated.get(&span(&Self::ungroup_expr(iterable))) {
                self.declare_pattern(&pat, Ty::Unknown);
                self.type_enumerated_bindings(&pat, ty);
                let item = Ty::Tuple(self.tuple_type(vec![Ty::Int(Int::I64), ty]));
                self.check_binding_pattern(&pat, item);
            } else {
                let el = match ty {
                    Ty::List(id) => self.element(id),
                    _ if iterable.kind() == K::RANGE_EXPR => Ty::Int(Int::I64),
                    _ => Ty::Unknown,
                };
                let hint = (el.is_opaque()).then(|| self.expr_elem(iterable));
                self.declare_pattern(&pat, el);
                let over = match ty {
                    Ty::Ref(_) | Ty::Unknown => self.receiver_type(iterable),
                    _ => ty,
                };
                let item = match over {
                    Ty::Map(map) => {
                        let (key, value) = self.entry(map);
                        let pair = Ty::Tuple(self.tuple_type(vec![key, value]));
                        self.reference(false, pair)
                    }
                    _ => el,
                };
                self.check_binding_pattern(&pat, item);
                if let (Some(name), Some(hint)) = (single_ident(&pat), hint) {
                    if let Some(local) = self.scopes.last_mut().and_then(|s| s.get_mut(name.text()))
                    {
                        local.hint = hint;
                    }
                }
            }
        }
        for body in e
            .children()
            .filter(|c| *c != *iterable && is_expr(c.kind()))
        {
            self.expr(&body);
        }
        self.scopes.pop();
    }

    fn for_item(&self, iterable: &SyntaxNode, ty: Ty, shared: Ty) -> Option<IteratorItem> {
        self.iterable_item(iterable).or_else(|| {
            let (list, access) = match self.expression_item(iterable, ty) {
                Some(IteratorItem::Value(Ty::List(list), access)) => (list, access),
                _ => match shared {
                    Ty::List(list) => (list, Some(BorrowAccess::Shared)),
                    _ => return None,
                },
            };
            Some(self.list_iteration_item(list, access))
        })
    }

    fn list_iteration_item(&self, list: u32, access: Option<BorrowAccess>) -> IteratorItem {
        match self.composites.elems[list] {
            Ty::Tuple(id) => IteratorItem::Tuple(id, access),
            _ => IteratorItem::value(self.element(list), access),
        }
    }

    fn type_enumerated_bindings(&mut self, pattern: &SyntaxNode, item: Ty) {
        let slots: Vec<_> = pattern.children().collect();
        let [index, element] = slots.as_slice() else {
            return;
        };
        if slots
            .iter()
            .any(|slot| !matches!(slot.kind(), K::IDENT_PAT | K::WILDCARD_PAT))
        {
            return;
        }
        for (slot, ty) in [(index, Ty::Int(Int::I64)), (element, item)] {
            let Some(name) = first_token(slot, K::IDENT) else {
                continue;
            };
            if let Some(local) = self.scopes.last_mut().and_then(|s| s.get_mut(name.text())) {
                local.ty = ty;
            }
            let at = tspan(&name);
            if slot == index {
                self.bind_copy.insert(at.clone(), Some(true));
            }
            self.record_type(at, ty);
        }
    }

    /// `try e` (§8.3): `e` must be an error union, the function must return
    /// one (E0804), and `e`'s sets must be among the function's (E0803).
    fn try_expr(&mut self, e: &SyntaxNode, t: Ty) -> Ty {
        let kw = first_token(e, K::TRY_KW).map_or_else(|| span(e), |t| tspan(&t));
        let ret = self.ret;
        if self.lambdas > 0 && self.infer_ret && ret.is_opaque() {
            self.diags.push(
                Diagnostic::error(
                    "E0401",
                    "cannot infer the lambda's error type for `try`; give the binding a fn type",
                    kw.clone(),
                )
                .with_note("`try` returns from the lambda, so its return type `E!T` must be known (spec §3)"),
            );
        }
        match ret {
            Ty::Union(_) | Ty::Unknown | Ty::Ref(_) => {}
            other => {
                let fname = self.fn_label(e);
                self.diags.push(
                    Diagnostic::error(
                        "E0804",
                        format!(
                            "`try` in {fname}, which returns {}, not an error union",
                            self.tn(other)
                        ),
                        kw,
                    )
                    .with_note(
                        "`try` returns the error from the current function, so it needs a return type `E!T`; handle the error here with `catch` or `match` instead (spec §8.3)",
                    ),
                );
            }
        }
        match t {
            Ty::Union(u) => {
                let named_ret = match ret {
                    Ty::Union(r) => self.unions[r as usize].set.clone(),
                    _ => None,
                };
                if let (Some(want), None) = (&named_ret, &self.unions[u as usize].set) {
                    let note = self.unknown_set_note(want);
                    self.diags.push(
                        Diagnostic::error(
                            "E0803",
                            format!(
                                "`try` on {}, whose error set is not known, in a function returning {}",
                                self.tn(t),
                                self.tn(ret)
                            ),
                            span(e),
                        )
                        .with_label(span(e), "error set not known")
                        .with_note(note),
                    );
                }
                if let (Ty::Union(r), Some(have)) = (ret, self.unions[u as usize].set.clone()) {
                    if let Some(want) = self.unions[r as usize].set.clone() {
                        let missing: Vec<String> = have
                            .iter()
                            .filter(|s| !want.contains(s))
                            .map(|&s| format!("`{}`", self.enums[s as usize].name))
                            .collect();
                        if !missing.is_empty() {
                            let (s, are) = if missing.len() == 1 {
                                ("", "is")
                            } else {
                                ("s", "are")
                            };
                            self.diags.push(
                                Diagnostic::error(
                                    "E0803",
                                    format!(
                                        "error set{s} {} {are} not part of the function's error type {}",
                                        missing.join(", "),
                                        self.tn(ret)
                                    ),
                                    span(e),
                                )
                                .with_note(
                                    "`try` returns the operand's error from this function; add the set to the return type (`A | B!T`) or handle it with `catch` (spec §8.3)",
                                ),
                            );
                        }
                    }
                }
                self.unions[u as usize].ok
            }
            Ty::Unknown | Ty::Ref(_) | Ty::Never => Ty::Unknown,
            other => {
                self.diags.push(Diagnostic::error(
                    "E0401",
                    format!(
                        "mismatched types: `try` needs an error union, found {}",
                        self.tn(other)
                    ),
                    span(e),
                ));
                other
            }
        }
    }

    /// `e catch fallback` and `e catch err => body` (§8.4).
    fn catch_expr(&mut self, e: &SyntaxNode, _want: Ty) -> Ty {
        let exprs: Vec<SyntaxNode> = e.children().filter(|c| is_expr(c.kind())).collect();
        let Some(left) = exprs.first() else {
            self.walk(e);
            return Ty::Unknown;
        };
        let handler = child(e, K::CATCH_HANDLER);
        let lt = self.expr(left);
        let (ok, err, union) = match lt {
            Ty::Union(u) => (self.unions[u as usize].ok, self.error_ty(u), true),
            Ty::Unknown | Ty::Ref(_) | Ty::Never => (Ty::Unknown, Ty::Unknown, false),
            other => {
                let mut d = Diagnostic::error(
                    "E0805",
                    format!(
                        "`catch` needs an error union on its left, found {}",
                        self.tn(other)
                    ),
                    span(left),
                );
                if let Some(kw) = (left.kind() == K::PREFIX_EXPR)
                    .then(|| first_token(left, K::TRY_KW))
                    .flatten()
                {
                    let end = left
                        .children()
                        .find(|c| is_expr(c.kind()))
                        .map_or_else(|| tspan(&kw).end, |i| span(&i).start);
                    d = d
                        .with_note("`try a catch b` is `(try a) catch b`: `try` already unwrapped the union (spec §8.4)")
                        .with_fix(
                            "remove `try`",
                            Applicability::MachineApplicable,
                            vec![Edit {
                                span: tspan(&kw).start..end,
                                replacement: String::new(),
                            }],
                        );
                }
                self.diags.push(d);
                (Ty::Unknown, Ty::Unknown, false)
            }
        };
        let (name, body) = match &handler {
            Some(h) => (
                h.children_with_tokens()
                    .filter_map(|x| x.into_token())
                    .find(|t| matches!(t.kind(), K::IDENT | K::UNDERSCORE))
                    .map(|t| t.text().to_string()),
                h.children().find(|c| is_expr(c.kind())),
            ),
            None => (None, exprs.get(1).cloned()),
        };
        self.scopes.push(HashMap::new());
        if let Some(n) = &name {
            self.bind(n, err);
            let declared = self.declared_error(match lt {
                Ty::Union(_) => lt,
                _ => self.value_type(left),
            });
            if let Some(local) = self.scopes.last_mut().and_then(|s| s.get_mut(n)) {
                local.declared = declared;
            }
        }
        let empty = body.as_ref().is_some_and(|b| {
            matches!(b.kind(), K::BLOCK | K::TUPLE_EXPR) && b.children().next().is_none()
        });
        let bt = match &body {
            Some(b) if !empty => self.expr_as(b, ok),
            Some(b) => {
                self.walk(b);
                Ty::Void
            }
            None => Ty::Unknown,
        };
        self.scopes.pop();
        let used = match (&name, &body) {
            (Some(n), Some(b)) if n != "_" => uses_meaningfully(b, n),
            _ => false,
        };
        let swallows = union && (empty || (ok == Ty::Void && bt != Ty::Never && !used));
        if swallows {
            let at = body.as_ref().map_or_else(|| span(e), span);
            let what = if empty {
                "the handler does nothing".to_string()
            } else if name.as_deref().is_some_and(|n| n != "_") {
                "the handler neither diverges nor uses the error".to_string()
            } else {
                format!(
                    "on {} the handler must diverge or use the error",
                    self.tn(lt)
                )
            };
            self.diags.push(
                Diagnostic::error("E0806", format!("`catch` swallows the error: {what}"), at)
                    .with_note(
                        "a catch must produce a fallback value, diverge (`return`, `panic`, ...), or use the bound error: log, wrap or rethrow it (spec §8.4)",
                    ),
            );
        } else if let Some(b) = &body {
            self.expect_owned(ok, bt, b);
            if ok == Ty::Unknown {
                self.untyped_joins.insert(span(e), vec![(bt, b.clone())]);
            }
        }
        ok
    }

    /// `error.Case(args)` (§8.2): the case is looked up in the expected
    /// error set or union; the value has the type of the set that has it.
    fn error_expr(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        let args: Vec<SyntaxNode> = child(e, K::ARG_LIST)
            .map(|l| l.children().filter(|c| c.kind() == K::ARG).collect())
            .unwrap_or_default();
        let sets = match want {
            Ty::Union(u) => self.unions[u as usize].set.clone(),
            Ty::Enum(id) if self.enums[id as usize].error_set => Some(vec![id]),
            Ty::Unknown | Ty::Ref(_) | Ty::Never => None,
            other => {
                self.walk(e);
                self.diags.push(Diagnostic::error(
                    "E0401",
                    format!(
                        "mismatched types: expected {}, found an error",
                        self.tn(other)
                    ),
                    span(e),
                ));
                return Ty::Unknown;
            }
        };
        let (Some(sets), Some(tok)) = (sets, first_token(e, K::IDENT)) else {
            self.walk(e);
            return Ty::Unknown;
        };
        let found = sets.iter().find_map(|&s| {
            self.enums[s as usize]
                .cases
                .iter()
                .position(|c| c.name == tok.text())
                .map(|c| (s, c))
        });
        let Some((s, c)) = found else {
            self.walk(e);
            let names: Vec<String> = sets
                .iter()
                .flat_map(|&s| self.enums[s as usize].cases.iter().map(|c| c.name.clone()))
                .collect();
            let best = closest(tok.text(), names.iter().map(String::as_str));
            let d = Diagnostic::error(
                "E0308",
                format!("{} has no error `{}`", self.tn(want), tok.text()),
                tspan(&tok),
            );
            let d = with_suggestion(d, &tok, best);
            self.diags.push(d);
            return Ty::Unknown;
        };
        let case = &self.enums[s as usize].cases[c];
        let (payload, fields) = (case.payload.clone(), case.fields.clone());
        let mut positional = 0;
        let mut ok = args.len() == payload.len();
        let mut typed = Vec::new();
        for a in &args {
            let label = first_token(a, K::COLON).and_then(|_| first_token(a, K::IDENT));
            let slot = match label {
                Some(l) => fields.iter().position(|n| n == l.text()),
                None => {
                    positional += 1;
                    Some(positional - 1).filter(|&k| k < payload.len())
                }
            };
            ok &= slot.is_some();
            typed.push((a.children().find(|c| is_expr(c.kind())), slot));
        }
        if !ok {
            for a in &args {
                self.walk(a);
            }
            self.diags.push(Diagnostic::error(
                "E0309",
                format!(
                    "error `{}` takes {}, found {}",
                    tok.text(),
                    plural(payload.len()),
                    args.len()
                ),
                child(e, K::ARG_LIST).map_or_else(|| span(e), |l| span(&l)),
            ));
            return Ty::Enum(s);
        }
        for (v, k) in typed {
            let (Some(v), Some(k)) = (v, k) else { continue };
            let t = self.expr_as(&v, payload[k]);
            self.expect_owned(payload[k], t, &v);
        }
        Ty::Enum(s)
    }

    /// `ok(v)`: success of the expected union, even when `v`'s type is one
    /// of its error sets (§8.2).
    fn ok_expr(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        let Ty::Union(u) = want else {
            self.walk(e);
            return Ty::Unknown;
        };
        let args: Vec<SyntaxNode> = child(e, K::ARG_LIST)
            .map(|l| l.children().filter(|c| c.kind() == K::ARG).collect())
            .unwrap_or_default();
        let okt = self.unions[u as usize].ok;
        match args.as_slice() {
            [a] => {
                if let Some(v) = a.children().find(|c| is_expr(c.kind())) {
                    let t = self.expr_as(&v, okt);
                    self.expect_owned(okt, t, &v);
                }
            }
            _ => {
                self.walk(e);
                self.diags.push(Diagnostic::error(
                    "E0309",
                    format!("`ok` takes 1 argument, found {}", args.len()),
                    child(e, K::ARG_LIST).map_or_else(|| span(e), |l| span(&l)),
                ));
            }
        }
        want
    }

    fn path(&mut self, e: &SyntaxNode) -> Ty {
        let Some(first) = e
            .descendants_with_tokens()
            .filter_map(|x| x.into_token())
            .find(|t| !t.kind().is_trivia())
        else {
            return Ty::Unknown;
        };
        if first.kind() != K::IDENT {
            return Ty::Unknown;
        }
        let name = first.text();
        let simple = single_ident(e).is_some();
        if self.lookup(name).is_none() && self.is_module_name(name) {
            let receiver = e.parent().is_some_and(|p| {
                p.kind() == K::FIELD_EXPR
                    && p.children().find(|c| is_expr(c.kind())).as_ref() == Some(e)
            });
            if !receiver {
                self.diags.push(
                    Diagnostic::error(
                        "E0308",
                        format!("`{name}` is a module, not a value"),
                        tspan(&first),
                    )
                    .with_note("use one of its items: `module.item` (spec §15)"),
                );
            }
            return Ty::Unknown;
        }
        if let Some(l) = self.lookup(name) {
            if l.untyped_err {
                self.diags.push(
                    Diagnostic::error(
                        "E0401",
                        format!("the type of `errdefer` binding `{name}` is not known"),
                        tspan(&first),
                    )
                    .with_note(
                        "error type not known yet; use catch or name one error set (spec §8.5)",
                    ),
                );
                return Ty::Unknown;
            }
            return if simple { l.ty } else { Ty::Unknown };
        }
        if simple && self.fns.contains_key(name) {
            return self.fn_value(name);
        }
        if let Some(t) = self.case_value(name) {
            return if simple { t } else { Ty::Unknown };
        }
        if self.items.contains_key(name)
            || self.generic_ids.contains_key(name)
            || stdlib::declares("Builtin", name)
            || stdlib::declares("Ambient", name)
            || prim(name).is_some()
            || name == "std"
        {
            return Ty::Unknown;
        }
        if let Some(t) = self.std_authority(e, name) {
            self.forged(t, &first);
            return Ty::Unknown;
        }
        self.unknown_name(&first);
        Ty::Unknown
    }

    /// E1001 for a std authority type `t` named as a value at `tok`: a
    /// literal, a call or a static member of it would make a capability
    /// (or a handle one hands out) out of nothing (spec §10).
    fn forged(&mut self, t: &str, tok: &SyntaxToken) {
        let what = match t {
            "Caps" => "`Caps` holds the program's capabilities",
            "File" | "Reader" | "Writer" => "only a capability hands out this handle",
            _ => "it is a capability",
        };
        let d = Diagnostic::error(
            "E1001",
            format!("user code cannot create or name `{t}` as a value: {what}"),
            tspan(tok),
        )
        .with_note(
            "only the runtime creates capabilities: `main(caps: Caps)` and tests receive them; \
pass one on as a parameter (`fn load(fs: Fs)`) and call its methods (`fs.readToString(path)`) \
(spec §10)",
        );
        if self.reported.insert(("E1001", tspan(tok))) {
            self.diags.push(d);
        }
    }

    fn unknown_name(&mut self, tok: &SyntaxToken) {
        let name = tok.text();
        let mut d = Diagnostic::error(
            "E0308",
            format!("cannot find `{name}` in this scope"),
            tspan(tok),
        );
        if name == "null" {
            d = d.with_note(NO_NULL);
        }
        let d = with_suggestion(d, tok, self.suggest(name));
        self.diags.push(d);
    }

    /// The type of a shorthand field initializer `U { name }`: the binding
    /// `name` in scope.
    fn shorthand(&mut self, tok: &SyntaxToken) -> Ty {
        let name = tok.text();
        if let Some(l) = self.lookup(name) {
            return l.ty;
        }
        if self.fns.contains_key(name) {
            return self.fn_value(name);
        }
        if !self.items.contains_key(name) {
            self.unknown_name(tok);
        }
        Ty::Unknown
    }

    /// `S { f: v, g, ...old }` (§4.5): every field named once, each value of
    /// its field's type, and every field without a default given unless a
    /// spread fills the rest.
    fn struct_lit(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        let path = e.children().find(|c| is_expr(c.kind()));
        if let Some(p) = &path {
            self.expr(p);
        }
        let id = path
            .as_ref()
            .and_then(single_ident)
            .filter(|t| self.lookup(t.text()).is_none())
            .and_then(|t| {
                self.struct_ids
                    .get(t.text())
                    .copied()
                    .or_else(|| match want {
                        // A generic struct takes its type arguments from the
                        // expected type (§13).
                        Ty::Struct(i)
                            if self.instance_of.get(&i).map(String::as_str) == Some(t.text()) =>
                        {
                            Some(i)
                        }
                        _ => None,
                    })
            })
            .or_else(|| {
                // `alias.S { ... }`: a struct of an imported module.
                let p = path.as_ref().filter(|p| p.kind() == K::FIELD_EXPR)?;
                let head = p.children().find(|c| is_expr(c.kind()))?;
                let t = self.module_alias(single_ident(&head)?.text())?;
                let name = first_token(p, K::IDENT)?;
                self.struct_ids.get(&self.qualify(t, name.text())).copied()
            })
            .or_else(|| {
                // `A { ... }` or `alias.A { ... }`: a struct through a type alias.
                let p = path.as_ref()?;
                let written = match single_ident(p) {
                    Some(name) if self.lookup(name.text()).is_none() => name.text().to_string(),
                    Some(_) => return None,
                    None => {
                        let head = p.children().find(|c| is_expr(c.kind()))?;
                        let head = single_ident(&head)?;
                        self.module_alias(head.text())?;
                        format!("{}.{}", head.text(), first_token(p, K::IDENT)?.text())
                    }
                };
                self.alias_struct(p, &written, want)
            });
        let generic = path.as_ref().filter(|_| id.is_none());
        let generic = generic.and_then(|p| self.generic_literal(p, want));
        let id = id.or(generic);
        // Where nothing gives the type arguments, the values of the fields do.
        let open = generic.filter(|&id| !self.is_known(Ty::Struct(id)));
        let open = open.and_then(|id| self.struct_template(id));
        let mut given = Vec::new();
        if let (Some(id), Some(p)) = (id, &path) {
            let def = &self.structs[id as usize];
            if let Some(f) = def
                .fields
                .iter()
                .find(|f| !self.pkg.visible(self.me, def.module, f.vis))
            {
                let d = Diagnostic::error(
                    "E1505",
                    format!(
                        "cannot build `{}` here: field `{}` is not visible",
                        def.name, f.name
                    ),
                    span(p),
                )
                .with_note(self.pkg.hidden_note(def.module, f.vis))
                .with_note("a struct literal needs every field visible; call a constructor function of its module instead (spec §15)");
                self.diags.push(d);
                for c in e.children().filter(|c| c.kind() != K::FIELD_EXPR) {
                    self.walk(&c);
                }
                return Ty::Struct(id);
            }
        }
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut spread = false;
        for c in e.children() {
            match c.kind() {
                K::FIELD_INIT => {
                    let Some(tok) = first_token(&c, K::IDENT) else {
                        continue;
                    };
                    let value = c.children().find(|x| is_expr(x.kind()));
                    let field = |c: &Self, id: u32| {
                        let mut fields = c.structs[id as usize].fields.iter();
                        fields.find(|f| f.name == tok.text()).map(|f| f.ty)
                    };
                    // What an open field says is compared when all are seen.
                    let solves = open.as_ref().and_then(|(template, ids)| {
                        field(self, *template).filter(|&t| self.mentions_params(t, ids))
                    });
                    let field_ty = match solves {
                        Some(_) => Ty::Unknown,
                        None => id.and_then(|id| field(self, id)).unwrap_or(Ty::Unknown),
                    };
                    let found = match &value {
                        Some(v) => self.expr_as(v, field_ty),
                        None => {
                            let found = self.shorthand(&tok);
                            self.expr_copy.insert(span(&c), self.copy_of(found));
                            found
                        }
                    };
                    let Some(id) = id else { continue };
                    let name = tok.text().to_string();
                    let def = &self.structs[id as usize];
                    let Some(field) = def.fields.iter().find(|f| f.name == name) else {
                        let best = closest(&name, def.fields.iter().map(|f| f.name.as_str()));
                        let d = Diagnostic::error(
                            "E0308",
                            format!("struct `{}` has no field named `{name}`", def.name),
                            tspan(&tok),
                        );
                        let d = with_suggestion(d, &tok, best);
                        self.diags.push(d);
                        continue;
                    };
                    let want = field.ty;
                    let tuple = field.tuple;
                    if let Some(prev) = seen.get(&name) {
                        self.diags.push(
                            Diagnostic::error(
                                "E0310",
                                format!("field `{name}` is given more than once"),
                                tspan(&tok),
                            )
                            .with_label(prev.clone(), "first given here"),
                        );
                        continue;
                    }
                    seen.insert(name, tspan(&tok));
                    match &value {
                        Some(value) => {
                            if let Some(item) = tuple {
                                self.record_tuple_use(item, value);
                                self.expect_capabilities(item, value);
                            }
                        }
                        None => {
                            let ownership = self
                                .lookup(tok.text())
                                .map(|local| local.ownership)
                                .unwrap_or_default();
                            self.ownerships.insert(span(&c), ownership);
                        }
                    }
                    let value = value.unwrap_or(c);
                    match solves {
                        Some(field) => given.push((field, found, value)),
                        None => self.expect_owned(want, found, &value),
                    }
                }
                K::SPREAD => {
                    spread = true;
                    if let Some(v) = c.children().find(|x| is_expr(x.kind())) {
                        let t = self.expr(&v);
                        if let Some(id) = id.filter(|_| open.is_none()) {
                            self.expect_owned(Ty::Struct(id), t, &v);
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(id) = id else {
            return Ty::Unknown;
        };
        if !spread {
            let def = &self.structs[id as usize];
            let missing: Vec<String> = def
                .fields
                .iter()
                .filter(|f| !f.has_default && !seen.contains_key(&f.name))
                .map(|f| format!("`{}`", f.name))
                .collect();
            if !missing.is_empty() {
                let s = if missing.len() == 1 { "" } else { "s" };
                let d = Diagnostic::error(
                    "E0404",
                    format!(
                        "missing field{s} {} in `{}` literal",
                        missing.join(", "),
                        def.name
                    ),
                    path.as_ref().map_or_else(|| span(e), span),
                )
                .with_note(
                    "every field without a default must be given; a `...old` spread fills the rest (spec §4.5)",
                );
                self.diags.push(d);
            }
        }
        match open {
            Some(_) if spread => Ty::Unknown,
            Some((_, ids)) => self.solve_literal(id, &ids, &given),
            None => Ty::Struct(id),
        }
    }

    /// Resolve fields and supported method callees on a struct value.
    fn field(&mut self, e: &SyntaxNode) -> Ty {
        let start_diags = self.diags.len();
        self.cap_rets.remove(&span(e));
        let recv = e.children().find(|c| is_expr(c.kind()));
        if let Some(head) = recv.as_ref().and_then(single_ident) {
            if let Some(m) = self.std_alias(head.text()).map(str::to_string) {
                self.std_member(&m, e);
                return Ty::Unknown;
            }
        }
        if let Some(t) = recv
            .as_ref()
            .and_then(single_ident)
            .and_then(|h| self.module_alias(h.text()))
        {
            let Some(tok) = first_token(e, K::IDENT) else {
                return Ty::Unknown;
            };
            let Some(key) = self.module_member(t, &tok) else {
                return Ty::Unknown;
            };
            if self.fns.contains_key(&key) {
                return self.fn_value(&key);
            }
            return Ty::Unknown;
        }
        let rt = recv.as_ref().map_or(Ty::Unknown, |r| self.expr(r));
        let call = e.parent().filter(|p| {
            p.kind() == K::CALL_EXPR && p.children().find(|c| is_expr(c.kind())).as_ref() == Some(e)
        });
        let callee = call.is_some();
        if let Some(t) = recv.as_ref().and_then(|r| self.error_case_value(r, e)) {
            return t;
        }
        if let Some(index) = first_token(e, K::INT).and_then(|t| t.text().parse::<usize>().ok()) {
            return recv
                .as_ref()
                .map_or(Ty::Unknown, |r| self.tuple_field(e, r, index));
        }
        let Some(tok) = first_token(e, K::IDENT) else {
            return Ty::Unknown;
        };
        let case = (recv.as_ref()).and_then(|r| self.named_case(r, tok.text()));
        if let Some((id, false)) = case {
            return Ty::Enum(id);
        }
        if recv.as_ref().is_some_and(|r| self.missing_case(r, &tok)) {
            return Ty::Unknown;
        }
        let projected = recv.as_ref().and_then(|r| {
            let at = span(&Self::ungroup_expr(r));
            self.borrowed_field_receivers
                .get(&at)
                .copied()
                .or_else(|| {
                    self.borrowed_struct_places
                        .get(&at)
                        .map(|&(id, access)| (Ty::Struct(id), access))
                })
                .or_else(|| match self.iterator_value(r) {
                    Some(IteratorValue::Item(IteratorItem::Value(ty, Some(access)))) => {
                        Some((ty, access))
                    }
                    _ => None,
                })
        });
        let receiver_projection = !callee && Self::is_method_receiver(e);
        if !callee && !(receiver_projection && projected.is_some()) {
            let borrowed_struct = recv.as_ref().and_then(|r| {
                let r = Self::ungroup_expr(r);
                self.borrowed_struct_places
                    .get(&span(&r))
                    .copied()
                    .map(|(id, access)| (Ty::Struct(id), access))
                    .or(projected)
                    .or_else(|| self.method_argument_receiver(&r))
                    .or_else(|| match self.self_field_receiver(&r)? {
                        (id, SelfMode::Shared) => Some((Ty::Struct(id), BorrowAccess::Shared)),
                        (id, SelfMode::Mut) => Some((Ty::Struct(id), BorrowAccess::Exclusive)),
                        (_, SelfMode::Value) => None,
                    })
            });
            if let Some((Ty::Struct(id), access)) = borrowed_struct {
                let at = span(e);
                if recv
                    .as_ref()
                    .is_some_and(|r| self.hidden_exprs.contains(&span(&Self::ungroup_expr(r))))
                {
                    self.hidden_exprs.insert(at);
                    return Ty::Unknown;
                }
                let Some((ty, tuple)) = self.checked_field(id, &tok) else {
                    self.hidden_exprs.insert(at);
                    return Ty::Unknown;
                };
                if let Some(IteratorItem::Tuple(tuple, inner)) = tuple {
                    let access = if inner == Some(BorrowAccess::Shared) {
                        BorrowAccess::Shared
                    } else {
                        access
                    };
                    self.iterator_values.insert(
                        at,
                        IteratorValue::Item(IteratorItem::Tuple(tuple, Some(access))),
                    );
                } else if let Ty::Struct(field) = ty {
                    self.borrowed_struct_places.insert(at, (field, access));
                } else if projected.is_some()
                    || recv.as_ref().is_some_and(|r| {
                        self.borrowed_struct_places
                            .contains_key(&span(&Self::ungroup_expr(r)))
                    })
                {
                    let copy = self.copy_of(ty);
                    self.expr_copy.insert(at, copy);
                    if !Self::is_method_receiver(e) {
                        return if copy == Some(true) { ty } else { Ty::Unknown };
                    }
                }
            }
        }
        if let Some((ty, access)) = projected {
            if let Some(recv) = recv
                .as_ref()
                .filter(|r| self.hidden_exprs.contains(&span(&Self::ungroup_expr(r))))
            {
                self.hidden_exprs.insert(span(recv));
                self.hidden_exprs.insert(span(e));
                if receiver_projection {
                    self.borrowed_field_receivers.insert(span(e), (ty, access));
                }
                return Ty::Unknown;
            }
        }
        if receiver_projection {
            let base = projected.or_else(|| {
                let (id, binding, _) = self.option_payload_view(recv.as_ref()?)?;
                let at = span(e);
                self.borrowed_option_reads
                    .insert(at.clone(), binding.clone());
                self.checked_option_reads.contains(&at).then(|| {
                    (
                        Ty::Struct(id),
                        self.borrowed_option_bindings[&binding].access,
                    )
                })
            });
            if let Some((ty, access)) = base {
                let field_ty = if let Ty::Struct(id) = ty {
                    self.checked_field(id, &tok)
                        .map(|(ty, _)| ty)
                        .unwrap_or_else(|| {
                            self.hidden_exprs.insert(span(e));
                            Ty::Unknown
                        })
                } else {
                    Ty::Unknown
                };
                self.expr_copy.insert(span(e), self.copy_of(field_ty));
                self.borrowed_field_receivers
                    .insert(span(e), (field_ty, access));
                return Ty::Unknown;
            }
        }
        // Also behind a reference, which has no type as a receiver.
        let capability = match (rt, &recv) {
            (Ty::Unknown | Ty::Ref(_), Some(recv)) => {
                let known = self.receiver_type(recv);
                self.deref_ty(known)
            }
            _ => rt,
        };
        if matches!(capability, Ty::Cap(_) | Ty::Caps) {
            return self.cap_member(capability, &tok, e, callee);
        }
        let zero_args = call
            .as_ref()
            .is_some_and(|call| has_positional_args(call, 0));
        let zero_arg_clone = tok.text() == "clone" && zero_args;
        let reference_receiver = recv
            .as_ref()
            .and_then(|r| self.method_ref_results.get(&span(&Self::ungroup_expr(r))));
        let (rt, through_shared) = if let Some((ty, access)) = projected {
            let receiver = recv.as_ref().expect("projected receiver");
            let owner = match ty {
                Ty::Struct(id) => Some(Owner::Named(self.structs[id as usize].name.clone())),
                Ty::Enum(id) if !self.is_prelude_option(ty) => {
                    let def = &self.enums[id as usize];
                    let name = def
                        .generic
                        .as_ref()
                        .map_or(&def.name, |(g, _)| &self.generics[*g as usize].name);
                    Some(Owner::Named(name.clone()))
                }
                Ty::String | Ty::Str | Ty::List(_) | Ty::Map(_) => Some(Owner::Std),
                _ => None,
            };
            if let Some(owner) = owner {
                self.expr_owner.insert(span(receiver), owner);
            }
            (ty, access == BorrowAccess::Shared)
        } else if let Some(result) = reference_receiver {
            (result.pointee, result.access == BorrowAccess::Shared)
        } else if !rt.is_opaque() {
            (rt, false)
        } else if callee {
            (
                recv.as_ref().map_or(rt, |r| {
                    self.shared_method_receiver(r, tok.text(), zero_arg_clone)
                }),
                true,
            )
        } else {
            match recv.as_ref().and_then(|r| self.self_field_receiver(r)) {
                Some((owner, SelfMode::Value)) => (Ty::Struct(owner), false),
                Some((owner, SelfMode::Shared)) => (Ty::Struct(owner), true),
                _ => match recv.as_ref().map_or(rt, |r| self.shared_pointee(r)) {
                    t @ Ty::Struct(_) => (t, true),
                    _ => (rt, false),
                },
            }
        };
        if let Some(call) = call {
            let argument_receiver = if rt.is_opaque() {
                recv.as_ref().and_then(|r| self.method_argument_receiver(r))
            } else {
                None
            };
            let access = if through_shared {
                BorrowAccess::Shared
            } else {
                BorrowAccess::Exclusive
            };
            if let (Ty::Param(param), access) = argument_receiver.unwrap_or((rt, access)) {
                if let Some((module, trait_method, mode)) = self
                    .bound_method(param, tok.text(), &call)
                    .filter(|_| !zero_arg_clone)
                {
                    self.checked_method_results.insert(span(&call), Ty::Unknown);
                    if (access != BorrowAccess::Shared || mode == SelfMode::Shared)
                        && !self.errors_since(start_diags)
                    {
                        let saved =
                            std::mem::replace(&mut self.cur, (module != self.me).then_some(module));
                        let (args, had_errors) =
                            self.with_discarded_diagnostics(|c| c.signature(&trait_method));
                        self.cur = saved;
                        if !had_errors
                            && (args.param_references.iter().any(Option::is_some)
                                || args
                                    .params
                                    .iter()
                                    .skip(1)
                                    .any(|&ty| self.is_noncopy_value_type(ty)))
                        {
                            let index = self.method_signatures.len();
                            self.method_signatures.push(MethodSignature {
                                mode,
                                args,
                                reference: None,
                            });
                            self.method_callees.insert(span(&call), (index, false));
                        }
                    }
                    return Ty::Unknown;
                }
            }
            // Additional borrow evidence supports reference signatures without
            // enabling ordinary result inference on previously untyped receivers.
            let borrowed_method_receiver = recv
                .as_ref()
                .filter(|_| rt.is_opaque() && reference_receiver.is_none())
                .and_then(|r| self.borrowed_struct_receiver(r))
                .filter(|&(id, _)| {
                    self.user_method(id, tok.text())
                        .is_some_and(|method| method.signature.is_some())
                });
            let argument_receiver = argument_receiver.filter(|(ty, _)| match ty {
                Ty::Struct(id) => self
                    .user_method(*id, tok.text())
                    .is_some_and(|method| method.signature.is_some()),
                _ => false,
            });
            let argument_only = borrowed_method_receiver.is_none() && argument_receiver.is_some();
            let (rt, through_shared) = borrowed_method_receiver
                .map(|(id, access)| (Ty::Struct(id), access == BorrowAccess::Shared))
                .or_else(|| {
                    argument_receiver.map(|(ty, access)| (ty, access == BorrowAccess::Shared))
                })
                .unwrap_or((rt, through_shared));
            if let Ty::Struct(id) = rt {
                if let Some(method) = self.user_method(id, tok.text()) {
                    let mut checked_result = Ty::Unknown;
                    if !self.member_visible(id, &tok, true) {
                        self.hidden_exprs.insert(span(e));
                        if let Some(recv) = recv.as_ref().filter(|_| projected.is_some()) {
                            self.hidden_exprs.insert(span(recv));
                        }
                    } else {
                        let result = method.inherent_result.filter(|&(mode, _)| {
                            !argument_only
                                && borrowed_method_receiver.is_none()
                                && zero_args
                                && (tok.text() == "clone"
                                    || !through_shared
                                    || mode == SelfMode::Shared)
                        });
                        if !argument_only && borrowed_method_receiver.is_none() {
                            if let Some(recv) = &recv {
                                self.expr_owner.insert(
                                    span(recv),
                                    Owner::Named(self.structs[id as usize].name.clone()),
                                );
                            }
                        }
                        if let Some((_, ret)) = result {
                            checked_result = ret;
                            self.cap_rets.insert(span(e), ret);
                        }
                        if let Some(index) = method.signature {
                            if (!through_shared
                                || self.method_signatures[index].mode == SelfMode::Shared)
                                && !self.errors_since(start_diags)
                            {
                                self.method_callees
                                    .insert(span(&call), (index, !argument_only));
                            }
                        }
                    }
                    self.checked_method_results
                        .insert(span(&call), checked_result);
                    return Ty::Unknown;
                }
            }
            if matches!(rt, Ty::Enum(_)) && !self.is_prelude_option(rt) {
                if let Some(receiver) = &recv {
                    if let Some(Owner::Named(name)) = self.expr_owner.get(&span(receiver)).cloned()
                    {
                        if tok.text() != "clone"
                            || projected.is_some()
                            || self
                                .method_vis
                                .contains_key(&(name.clone(), tok.text().to_string()))
                        {
                            self.checked_method_results.insert(span(&call), Ty::Unknown);
                            if !self.method_visible(&name, &tok) {
                                self.hidden_exprs.insert(span(receiver));
                                self.hidden_exprs.insert(span(e));
                            }
                            return Ty::Unknown;
                        }
                    }
                }
            }
            if recv
                .as_ref()
                .is_some_and(|r| self.expr_owner.get(&span(r)) == Some(&Owner::StdIter))
            {
                return Ty::Unknown;
            }
            let rt = if rt.is_opaque()
                && (matches!(tok.text(), "contains" | "containsKey")
                    || stdlib::gives_index(tok.text())
                    || (zero_args
                        && matches!(
                            tok.text(),
                            "isEmpty" | "keys" | "values" | "clone" | "isSome" | "isNone"
                        )))
            {
                recv.as_ref()
                    .and_then(|r| {
                        self.method_argument_receiver(r).or_else(|| {
                            if !matches!(tok.text(), "isSome" | "isNone") {
                                return None;
                            }
                            let r = Self::ungroup_expr(r);
                            self.option_borrow(&r).or_else(|| {
                                let local = self.lookup(single_ident(&r)?.text())?;
                                let (ty, access, _) = local.option_reference?;
                                Some((ty, access))
                            })
                        })
                    })
                    .map_or(rt, |(pointee, _)| match (pointee, tok.text()) {
                        (Ty::List(_), "contains" | "isEmpty" | "clone")
                        | (Ty::Map(_), "containsKey" | "isEmpty" | "keys" | "values" | "clone") => {
                            pointee
                        }
                        (ty, "isSome" | "isNone") if self.is_prelude_option(ty) => ty,
                        (Ty::List(_) | Ty::Map(_), method) if stdlib::gives_index(method) => {
                            pointee
                        }
                        _ => rt,
                    })
            } else {
                rt
            };
            let (rt, through_shared) = if rt.is_opaque()
                && matches!(tok.text(), "first" | "last" | "get" | "getMut")
            {
                match recv.as_ref().and_then(|r| self.expression_item(r, rt)) {
                    Some(IteratorItem::Value(ty, Some(access)))
                        if (matches!(ty, Ty::Map(_)) && matches!(tok.text(), "get" | "getMut"))
                            || self.tuple_lookup_slot(ty, tok.text()).is_some() =>
                    {
                        (ty, access == BorrowAccess::Shared)
                    }
                    _ => {
                        match recv.as_ref().and_then(|r| {
                            single_ident(&Self::ungroup_expr(r))?;
                            self.method_argument_receiver(r)
                        }) {
                            Some((ty @ Ty::List(_), BorrowAccess::Exclusive)) => (ty, false),
                            _ => (rt, through_shared),
                        }
                    }
                }
            } else {
                (rt, through_shared)
            };
            if through_shared && tok.text() == "getMut" && matches!(rt, Ty::List(_) | Ty::Map(_)) {
                if let Some(recv) = &recv {
                    self.reported_receivers
                        .insert(span(&Self::ungroup_expr(recv)));
                }
                self.diags.push(Diagnostic::error(
                    "E0301",
                    "cannot call getMut through a shared reference",
                    tspan(&tok),
                ));
                return Ty::Unknown;
            }
            let map_or_option = matches!(rt, Ty::Map(_)) || self.is_prelude_option(rt);
            if map_or_option {
                self.method_recv.insert(span(e), rt);
                if projected.is_some()
                    && self.is_prelude_option(rt)
                    && zero_args
                    && matches!(tok.text(), "isSome" | "isNone")
                {
                    self.option_predicate_calls.insert(span(&call));
                }
            }
            if tok.text() == "clone" && !matches!(rt, Ty::Unknown | Ty::Ref(_) | Ty::Never) {
                if zero_arg_clone {
                    if projected.is_some() && self.is_prelude_option(rt) {
                        self.shared_clone_calls.insert(span(&call));
                    }
                    if matches!(rt, Ty::List(_) | Ty::Map(_)) {
                        self.checked_std_receiver_modes
                            .insert(span(&call), SelfMode::Shared);
                    }
                    self.cap_rets.insert(span(e), rt);
                } else {
                    self.diags.push(Diagnostic::error(
                        "E0309",
                        "implicit `clone` takes no arguments",
                        child(&call, K::ARG_LIST).map_or_else(|| span(&call), |args| span(&args)),
                    ));
                }
                return Ty::Unknown;
            }
            if match rt {
                Ty::Map(_) => matches!(tok.text(), "get" | "getMut" | "isEmpty"),
                _ if map_or_option => {
                    matches!(
                        tok.text(),
                        "isSome" | "isNone" | "unwrap" | "expect" | "unwrapOr"
                    )
                }
                _ => false,
            } {
                return Ty::Unknown;
            }
            if matches!(rt, Ty::String | Ty::Str)
                && matches!(
                    tok.text(),
                    "bytes" | "chars" | "lines" | "splitWhitespace" | "split"
                )
            {
                self.method_recv.insert(span(e), rt);
                return Ty::Unknown;
            }
            if matches!(rt, Ty::List(_)) {
                self.method_recv.insert(span(e), rt);
            }
            let string_receiver = if rt.is_opaque() {
                recv.as_ref().and_then(|receiver| {
                    let receiver = Self::ungroup_expr(receiver);
                    single_ident(&receiver)?;
                    match self.expression_item(&receiver, rt) {
                        Some(IteratorItem::Value(ty @ (Ty::String | Ty::Str), Some(_))) => Some(ty),
                        _ => None,
                    }
                })
            } else {
                Some(rt)
            };
            if let Some(ty) = string_receiver.filter(|&ty| {
                self.string_result(ty, tok.text()).is_some()
                    || (matches!(ty, Ty::String | Ty::Str)
                        && matches!(tok.text(), "startsWith" | "endsWith"))
            }) {
                self.method_recv.insert(span(e), ty);
                return Ty::Unknown;
            }
            let number = matches!(rt, Ty::Int(_) | Ty::IntLit | Ty::Bool);
            let zero_arg_ret = number
                .then(|| {
                    let block = if rt == Ty::Bool { "Scalar" } else { "Number" };
                    self.std_signature(block, tok.text(), &[("Self", rt)])
                })
                .flatten()
                .filter(|sig| sig.params.is_empty() && sig.result.part() == Ty::String)
                .map(|_| Ty::String);
            let ret = zero_arg_ret
                .filter(|_| {
                    child(&call, K::ARG_LIST).is_some_and(|args| args.children().next().is_none())
                })
                .or_else(|| {
                    (matches!(rt, Ty::List(_)) && matches!(tok.text(), "iter" | "intoIter"))
                        .then_some(rt)
                });
            if let Some(r) = ret {
                self.cap_rets.insert(span(e), r);
                return Ty::Unknown;
            }
        }
        let Ty::Struct(id) = rt else {
            // The payload's declaration supplies members once the move pass
            // verifies its source loan.
            if let Some((id, binding, _)) = recv.as_ref().and_then(|r| self.option_payload_view(r))
            {
                let at = span(e);
                self.borrowed_option_reads.insert(at.clone(), binding);
                if self.checked_option_reads.contains(&at) {
                    if !self.member_visible(id, &tok, callee) {
                        self.hidden_exprs.insert(at);
                        return Ty::Unknown;
                    }
                    if !callee {
                        if let Some(field) = self.structs[id as usize]
                            .fields
                            .iter()
                            .find(|f| f.name == tok.text())
                        {
                            self.expr_copy.insert(at, self.copy_of(field.ty));
                        }
                        if let Some((_, ty, _)) = recv
                            .as_ref()
                            .and_then(|r| self.borrowed_option_copy_field(e, r, tok.text()))
                        {
                            return ty;
                        }
                    }
                    return Ty::Unknown;
                }
            }
            // The type is not known (a borrow, a loop element): check
            // visibility through the written type, else by name.
            let hint = recv.as_ref().map_or(Hint::None, |r| self.expr_hint(r));
            let known = match hint {
                Hint::Struct(id) => Some(id),
                _ => recv.as_ref().and_then(|r| self.written_struct(r)),
            };
            if hint.is_std() {
                // A std or primitive receiver: no struct's members apply.
                return Ty::Unknown;
            }
            // Whether the field copies, when every candidate agrees: the
            // move checker needs it to read a field through a borrow. The
            // candidates are the package's structs only (std types are not
            // in the table), so a std receiver with a field of the same
            // name could disagree; that is accepted until borrows are typed.
            if !callee {
                let candidates = match known {
                    Some(id) => std::slice::from_ref(&self.structs[id as usize]),
                    None => self.structs.as_slice(),
                };
                let mut copies = candidates
                    .iter()
                    .flat_map(|def| def.fields.iter())
                    .filter(|f| f.name == tok.text())
                    .map(|f| self.field_copy(f.ty, f.tuple));
                if let Some(Some(copy)) = copies.next() {
                    if copies.all(|c| c == Some(copy)) {
                        self.expr_copy.insert(span(e), Some(copy));
                    }
                }
            }
            let visible = match known {
                Some(id) => self.member_visible(id, &tok, callee),
                None => self.member_visible_by_name(&tok),
            };
            if !visible {
                self.hidden_exprs.insert(span(e));
            }
            if visible && !callee {
                if let Some((id, mode)) = recv.as_ref().and_then(|r| self.generic_self_receiver(r))
                {
                    if let Some(field) = self.structs[id as usize]
                        .fields
                        .iter()
                        .find(|f| f.name == tok.text() && matches!(f.ty, Ty::Param(_)))
                    {
                        let access = match mode {
                            SelfMode::Value => return field.ty,
                            SelfMode::Shared => BorrowAccess::Shared,
                            SelfMode::Mut => BorrowAccess::Exclusive,
                        };
                        self.param_values.insert(span(e), (field.ty, Some(access)));
                    }
                }
            }
            return Ty::Unknown;
        };
        if !self.member_visible(id, &tok, callee) {
            self.hidden_exprs.insert(span(e));
            return Ty::Unknown;
        }
        let def = &self.structs[id as usize];
        // `s.f(x)` calls a fn-typed field (§3); any other call through a
        // field is a method call, which is not typed yet.
        if callee {
            let Some(f) = def.fields.iter().find(|f| f.name == tok.text()) else {
                return Ty::Unknown;
            };
            let ty = f.ty;
            // A method of the same name is E0302 on the impl; do not also
            // call the field.
            if self
                .methods
                .contains(&(def.name.clone(), tok.text().to_string()))
            {
                return Ty::Unknown;
            }
            if matches!(ty, Ty::Func(_) | Ty::Unknown | Ty::Ref(_) | Ty::List(_)) {
                return ty;
            }
            // Any other field, `Option<fn>` included, is not callable.
            self.diags.push(Diagnostic::error(
                "E0401",
                format!(
                    "mismatched types: expected a function, found {}",
                    self.tn(ty)
                ),
                tspan(&tok),
            ));
            return Ty::Unknown;
        }
        if let Some(f) = def.fields.iter().find(|f| f.name == tok.text()) {
            let ty = f.ty;
            if let Some(IteratorItem::Tuple(tuple, access)) = f.tuple {
                let access = if through_shared {
                    Some(BorrowAccess::Shared)
                } else {
                    access
                };
                self.iterator_values
                    .entry(span(e))
                    .or_insert(IteratorValue::Item(IteratorItem::Tuple(tuple, access)));
            }
            let copy = self.field_copy(ty, f.tuple);
            if through_shared && copy != Some(true) {
                // Keep non-copy projections on the existing borrow path.
                self.expr_copy.insert(span(e), copy);
                return Ty::Unknown;
            }
            if ty == Ty::Unknown && copy == Some(true) {
                self.expr_copy.insert(span(e), copy);
            }
            return ty;
        }
        let best = closest(tok.text(), def.fields.iter().map(|f| f.name.as_str()));
        let d = Diagnostic::error(
            "E0308",
            format!("no field `{}` on type `{}`", tok.text(), def.name),
            tspan(&tok),
        );
        let d = with_suggestion(d, &tok, best);
        self.diags.push(d);
        Ty::Unknown
    }

    /// Whether this field is part of a method receiver projection.
    fn is_method_receiver(e: &SyntaxNode) -> bool {
        let mut receiver = e.clone();
        while let Some(parent) = receiver.parent() {
            let first = parent.children().find(|c| is_expr(c.kind())).as_ref() == Some(&receiver);
            match parent.kind() {
                K::PAREN_EXPR | K::FIELD_EXPR if first => receiver = parent,
                K::CALL_EXPR => return first && receiver.kind() == K::FIELD_EXPR,
                _ => return false,
            }
        }
        false
    }

    fn borrowed_option_copy_field(
        &self,
        field: &SyntaxNode,
        receiver: &SyntaxNode,
        name: &str,
    ) -> Option<(u32, Ty, Span)> {
        let (id, binding, _) = self.option_payload_view(receiver)?;
        let def = &self.structs[id as usize];
        let member = def.fields.iter().find(|f| f.name == name)?;
        if self.copy_of(member.ty) != Some(true) {
            return None;
        }

        // A place used as a target, explicit borrow, callee or receiver
        // must keep the existing untyped path, even through parentheses.
        let mut node = field.clone();
        while let Some(parent) = node.parent() {
            let first_operand =
                parent.children().find(|c| is_expr(c.kind())).as_ref() == Some(&node);
            match parent.kind() {
                K::PAREN_EXPR => node = parent,
                K::PREFIX_EXPR
                    if first_token(&parent, K::AMP).is_some()
                        || first_token(&parent, K::AMP_MUT).is_some() =>
                {
                    return None;
                }
                K::ASSIGN_STMT | K::FIELD_EXPR | K::INDEX_EXPR | K::CALL_EXPR if first_operand => {
                    return None;
                }
                K::BIN_EXPR if first_operand && first_token(&parent, K::PIPE_GT).is_some() => {
                    return None;
                }
                _ => break,
            }
        }
        Some((id, member.ty, binding))
    }

    /// Resolve the instantiated receiver for a generic `self` projection.
    fn generic_self_receiver(&mut self, recv: &SyntaxNode) -> Option<(u32, SelfMode)> {
        let recv = Self::ungroup_expr(recv);
        if self.in_default || recv.kind() != K::PATH_EXPR {
            return None;
        }
        if let Some(name) = single_ident(&recv) {
            return self.lookup(name.text())?.generic_self;
        }
        let token = recv.first_token()?;
        if token.kind() != K::SELF_KW || recv.last_token()? != token {
            return None;
        }
        let function = self.cur_fn.as_ref()?;
        let imp = function.parent()?.parent()?;
        if imp.kind() != K::IMPL_DECL || child(&imp, K::GENERIC_PARAMS).is_none() {
            return None;
        }
        let receiver = child(function, K::PARAM_LIST)?.children().next()?;
        if receiver.kind() != K::SELF_PARAM {
            return None;
        }
        let mode = self_mode(function, self.pkg)?;
        let after_for = first_token(&imp, K::FOR_KW).map(|t| t.text_range().end());
        let target = imp
            .children()
            .filter(|c| c.kind().is_type())
            .find(|t| after_for.is_none_or(|end| t.text_range().start() >= end))?;
        let Ty::Struct(id) = self.lower(&target) else {
            return None;
        };
        if let Some(written) = receiver_type(&receiver, self.pkg) {
            let receiver_ty = match mode {
                SelfMode::Value if written.text() == "Self" => Ty::Struct(id),
                SelfMode::Value => self.lower(&written),
                _ => self.ref_pointee(&written, Some(id)),
            };
            if receiver_ty != Ty::Struct(id) {
                return None;
            }
        }
        Some((id, mode))
    }

    /// Resolve a direct `self` field receiver in a concrete inherent impl.
    /// The method's general signature still follows the existing checks.
    fn self_field_receiver(&self, recv: &SyntaxNode) -> Option<(u32, SelfMode)> {
        match self.self_receiver(recv)? {
            (Ty::Struct(id), mode) => Some((id, mode)),
            _ => None,
        }
    }

    /// The type of `self` in an inherent method of a struct or an enum.
    fn self_receiver(&self, recv: &SyntaxNode) -> Option<(Ty, SelfMode)> {
        let mut recv = recv.clone();
        while recv.kind() == K::PAREN_EXPR {
            recv = recv.children().find(|c| is_expr(c.kind()))?;
        }
        if self.in_default || recv.kind() != K::PATH_EXPR {
            return None;
        }
        let mut tokens = recv
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| !t.kind().is_trivia());
        if tokens.next()?.kind() != K::SELF_KW || tokens.next().is_some() {
            return None;
        }
        let function = recv.ancestors().find(|n| n.kind() == K::FN_DECL)?;
        let imp = function.parent()?.parent()?;
        if imp.kind() != K::IMPL_DECL
            || first_token(&imp, K::FOR_KW).is_some()
            || child(&imp, K::GENERIC_PARAMS).is_some()
        {
            return None;
        }
        let target = imp.children().find(|c| c.kind().is_type())?;
        let name = single_ident(&child(&target, K::PATH)?)?;
        if child(&target, K::GENERIC_ARGS).is_some() {
            return None;
        }
        let owner = match self.struct_ids.get(name.text()) {
            Some(&id) => Ty::Struct(id),
            None => Ty::Enum(*self.enum_ids.get(name.text())?),
        };
        let param = child(&function, K::PARAM_LIST)?.children().next()?;
        if param.kind() != K::SELF_PARAM || first_token(&param, K::VAR_KW).is_some() {
            return None;
        }
        let Some(mut written) = receiver_type(&param, self.pkg) else {
            return Some((owner, SelfMode::Value));
        };
        let mode = match ref_access(&written) {
            Some(BorrowAccess::Shared) => SelfMode::Shared,
            Some(BorrowAccess::Exclusive) => SelfMode::Mut,
            None => SelfMode::Value,
        };
        if mode != SelfMode::Value {
            written = written.children().find(|c| c.kind().is_type())?;
        }
        if child(&written, K::GENERIC_ARGS).is_some() {
            return None;
        }
        let path = child(&written, K::PATH)?;
        let matches_owner =
            path.text() == "Self" || single_ident(&path).is_some_and(|t| t.text() == name.text());
        matches_owner.then_some((owner, mode))
    }

    /// The pointee of a shared collection borrow or an immutable alias.
    fn shared_collection(&self, e: &SyntaxNode) -> Ty {
        match self.shared_pointee(e) {
            t @ (Ty::List(_) | Ty::Map(_)) => t,
            _ => Ty::Unknown,
        }
    }

    fn shared_method_receiver(
        &self,
        e: &SyntaxNode,
        method: &str,
        allow_implicit_clone: bool,
    ) -> Ty {
        let struct_method = |id| allow_implicit_clone || self.user_method(id, method).is_some();
        match e.kind() {
            K::PATH_EXPR => {
                single_ident(e)
                    .and_then(|n| self.lookup(n.text()))
                    .map_or(Ty::Unknown, |l| match l.pointee {
                        SharedPointee::Resolved(t) | SharedPointee::StableListParameter(t) => t,
                        SharedPointee::InferredStruct(id) if struct_method(id) => Ty::Struct(id),
                        _ => Ty::Unknown,
                    })
            }
            K::PAREN_EXPR => match e
                .children()
                .find(|c| is_expr(c.kind()))
                .map_or(Ty::Unknown, |inner| {
                    self.shared_method_receiver(&inner, method, allow_implicit_clone)
                }) {
                t @ (Ty::String | Ty::List(_) | Ty::Map(_)) => t,
                t @ Ty::Struct(id) if struct_method(id) => t,
                t if matches!(method, "isSome" | "isNone")
                    && self.prelude_option_payload(t).is_some() =>
                {
                    t
                }
                _ => Ty::Unknown,
            },
            K::PREFIX_EXPR => match self.shared_pointee(e) {
                t @ (Ty::String | Ty::List(_) | Ty::Map(_)) => t,
                t @ Ty::Struct(id) if struct_method(id) => t,
                _ => Ty::Unknown,
            },
            _ => Ty::Unknown,
        }
    }

    fn shared_pointee(&self, e: &SyntaxNode) -> Ty {
        match e.kind() {
            K::PAREN_EXPR => e
                .children()
                .find(|c| is_expr(c.kind()))
                .map_or(Ty::Unknown, |inner| self.shared_pointee(&inner)),
            K::PATH_EXPR => {
                single_ident(e)
                    .and_then(|n| self.lookup(n.text()))
                    .map_or(Ty::Unknown, |l| match l.pointee {
                        SharedPointee::Resolved(t) => t,
                        SharedPointee::InferredStruct(id) => Ty::Struct(id),
                        SharedPointee::Unknown | SharedPointee::StableListParameter(_) => {
                            Ty::Unknown
                        }
                    })
            }
            K::PREFIX_EXPR => self
                .shared_pointees
                .get(&span(e))
                .copied()
                .unwrap_or(Ty::Unknown),
            K::CALL_EXPR => self
                .method_ref_results
                .get(&span(e))
                .filter(|result| result.access == BorrowAccess::Shared)
                .map_or(Ty::Unknown, |result| result.pointee),
            _ => Ty::Unknown,
        }
    }

    /// Whether a field copies. A tuple field has no compared type.
    fn field_copy(&self, ty: Ty, tuple: Option<IteratorItem>) -> Option<bool> {
        match tuple {
            Some(IteratorItem::Tuple(id, None)) => self.copy_of(Ty::Tuple(id)),
            _ => self.copy_of(ty),
        }
    }

    fn user_method(&self, id: u32, method: &str) -> Option<MethodDecl> {
        self.method_vis
            .get(&(self.structs[id as usize].name.clone(), method.to_string()))
            .copied()
    }

    /// Select a receiver method only after resolving every written bound.
    fn bound_method(
        &self,
        param: u32,
        name: &str,
        call: &SyntaxNode,
    ) -> Option<(usize, SyntaxNode, SelfMode)> {
        let (owner, param_name) = self.tparams.get(param as usize)?;
        if !call.ancestors().any(|n| n == *owner) {
            return None;
        }
        let param = child(owner, K::GENERIC_PARAMS)?.children().find(|n| {
            n.kind() == K::GENERIC_PARAM
                && first_token(n, K::IDENT).is_some_and(|t| t.text() == param_name)
        })?;
        let scope = self.scope_mod();
        let mut found = None;
        for bound in child(&param, K::BOUND)?.children() {
            if child(&bound, K::GENERIC_ARGS).is_some() {
                return None;
            }
            let path = child(&bound, K::PATH)?;
            let text = path.text().to_string();
            let (module, trait_name) = match text.trim().split_once('.') {
                Some((alias, name)) => (
                    *self.pkg.mods[scope].aliases.get(alias.trim())?,
                    name.trim(),
                ),
                None => (scope, text.trim()),
            };
            let decl = self.pkg.item(module, trait_name)?;
            if decl.kind() != K::TRAIT_DECL
                || child(&decl, K::GENERIC_PARAMS).is_some()
                || !self.pkg.visible(scope, module, vis_of(&decl))
                || (!text.contains('.')
                    && bound
                        .ancestors()
                        .any(|n| own_generics(&n).iter().any(|p| p == trait_name)))
            {
                return None;
            }
            for method in child(&decl, K::ITEM_LIST)?.children().filter(|n| {
                n.kind() == K::FN_DECL && first_token(n, K::IDENT).is_some_and(|t| t.text() == name)
            }) {
                if found.is_some() {
                    return None;
                }
                let receiver = child(&method, K::PARAM_LIST)?.children().next()?;
                if receiver.kind() != K::SELF_PARAM {
                    return None;
                }
                if let Some(written) = receiver_type(&receiver, self.pkg) {
                    let target = if written.kind() == K::REF_TYPE {
                        written.children().find(|n| n.kind().is_type())?
                    } else {
                        written
                    };
                    if target.text().to_string().trim() != "Self" {
                        return None;
                    }
                }
                let mode = self_mode(&method, self.pkg)?;
                found = Some((module, method, mode));
            }
        }
        found
    }

    /// Borrow evidence used only to select a method's argument signature.
    fn method_argument_receiver(&self, e: &SyntaxNode) -> Option<(Ty, BorrowAccess)> {
        let e = Self::ungroup_expr(e);
        if let Some((id, access)) = self.borrowed_struct_receiver(&e) {
            return Some((Ty::Struct(id), access));
        }
        match e.kind() {
            K::PATH_EXPR => {
                let local = self.lookup(single_ident(&e)?.text())?;
                local
                    .method_receiver
                    .or(match &local.reference_expectation {
                        Some(ReferenceExpectation::Direct {
                            target: Some((access, ty @ Ty::Param(_))),
                            ..
                        }) if !local.mutable => Some((*ty, *access)),
                        _ => None,
                    })
            }
            K::PREFIX_EXPR => {
                let access = if first_token(&e, K::AMP_MUT).is_some() {
                    BorrowAccess::Exclusive
                } else if first_token(&e, K::AMP).is_some() {
                    BorrowAccess::Shared
                } else {
                    return None;
                };
                let place = Self::ungroup_expr(&e.children().find(|c| is_expr(c.kind()))?);
                if place.kind() != K::FIELD_EXPR {
                    return None;
                }
                let (ty, base_access) = self.method_field_place(&place)?;
                (access == BorrowAccess::Shared || base_access == BorrowAccess::Exclusive)
                    .then_some((ty, access))
            }
            _ => None,
        }
    }

    fn method_field_place(&self, place: &SyntaxNode) -> Option<(Ty, BorrowAccess)> {
        let place = Self::ungroup_expr(place);
        match place.kind() {
            K::PATH_EXPR => {
                let local = self.lookup(single_ident(&place)?.text())?;
                if let Some(receiver) = self.method_argument_receiver(&place) {
                    Some(receiver)
                } else if matches!(local.ty, Ty::Struct(_)) {
                    let access = if local.mutable {
                        BorrowAccess::Exclusive
                    } else {
                        BorrowAccess::Shared
                    };
                    Some((local.ty, access))
                } else {
                    None
                }
            }
            K::FIELD_EXPR => {
                let base = place.children().find(|c| is_expr(c.kind()))?;
                let (Ty::Struct(owner), access) = self.method_field_place(&base)? else {
                    return None;
                };
                let def = &self.structs[owner as usize];
                let name = first_token(&place, K::IDENT)?;
                let field = def.fields.iter().find(|f| f.name == name.text())?;
                self.pkg
                    .visible(self.me, def.module, field.vis)
                    .then_some((field.ty, access))
            }
            _ => None,
        }
    }

    /// Use checked borrow types, never name hints, to select a method owner.
    fn borrowed_struct_receiver(&self, e: &SyntaxNode) -> Option<(u32, BorrowAccess)> {
        let e = Self::ungroup_expr(e);
        let at = span(&e);
        let (access, ty) = match e.kind() {
            K::PATH_EXPR => {
                let local = self.lookup(single_ident(&e)?.text())?;
                match local.reference_expectation.as_ref()? {
                    ReferenceExpectation::Direct {
                        target: Some(target),
                        ..
                    } if !local.mutable => *target,
                    _ => return None,
                }
            }
            K::PREFIX_EXPR => {
                if let Some(&ty) = self.exclusive_pointees.get(&at) {
                    (BorrowAccess::Exclusive, ty)
                } else {
                    (BorrowAccess::Shared, *self.shared_pointees.get(&at)?)
                }
            }
            K::CALL_EXPR => {
                if let Some(result) = self.method_ref_results.get(&at) {
                    (result.access, result.pointee)
                } else {
                    let result = self.call_ref_access.get(&at)?;
                    (result.access, result.pointee)
                }
            }
            _ => return None,
        };
        match ty {
            Ty::Struct(id) => Some((id, access)),
            _ => None,
        }
    }

    fn written_reference(&mut self, t: Option<&SyntaxNode>) -> Option<AssignmentRef> {
        let t = t.filter(|t| t.kind() == K::REF_TYPE)?;
        Some(if first_token(t, K::AMP_MUT).is_some() {
            AssignmentRef::Exclusive
        } else {
            AssignmentRef::Shared(self.deref_of(Some(t)))
        })
    }

    /// `T` of a written `&T` (not `&str`), lowered.
    fn deref_of(&mut self, t: Option<&SyntaxNode>) -> Ty {
        match t {
            Some(r) if r.kind() == K::REF_TYPE && first_token(r, K::AMP_MUT).is_none() => r
                .children()
                .find(|c| c.kind().is_type())
                .map_or(Ty::Unknown, |i| self.lower(&i)),
            _ => Ty::Unknown,
        }
    }

    fn written_sequence(
        &self,
        t: Option<&SyntaxNode>,
        value_ty: Ty,
        reference: Option<AssignmentRef>,
    ) -> AssignmentSequence {
        let Some(t) = t else {
            return AssignmentSequence::Unknown;
        };
        match reference {
            Some(AssignmentRef::Shared(pointee)) => t
                .children()
                .find(|c| c.kind().is_type())
                .map_or(AssignmentSequence::Unknown, |inner| {
                    self.assignment_type_sequence(&inner, pointee)
                }),
            Some(AssignmentRef::Exclusive) => AssignmentSequence::Unknown,
            None => self.assignment_type_sequence(t, value_ty),
        }
    }

    fn assignment_type_sequence(&self, t: &SyntaxNode, ty: Ty) -> AssignmentSequence {
        let nested = |node: &SyntaxNode, ty| Box::new(self.assignment_type_sequence(node, ty));
        match (t.kind(), ty) {
            (_, Ty::List(i)) => Self::written_sequence_element(t).map_or(
                AssignmentSequence::Unknown,
                |(kind, element)| {
                    let element = element.as_ref().map_or_else(
                        || Box::new(AssignmentSequence::Unknown),
                        |node| nested(node, self.element(i)),
                    );
                    AssignmentSequence::Sequence(kind, element)
                },
            ),
            (K::PATH_TYPE, Ty::Map(i)) => {
                if let Some(args) = child(t, K::GENERIC_ARGS) {
                    let mut types = args.children().filter(|c| c.kind().is_type());
                    if let (Some(k), Some(v)) = (types.next(), types.next()) {
                        let (key, value) = self.entry(i);
                        return AssignmentSequence::Map(nested(&k, key), nested(&v, value));
                    }
                }
                AssignmentSequence::Unknown
            }
            (K::PATH_TYPE, Ty::Enum(_)) => {
                if let Some(payload) = self.prelude_option_payload(ty) {
                    if let Some(inner) = child(t, K::GENERIC_ARGS)
                        .and_then(|args| args.children().find(|c| c.kind().is_type()))
                    {
                        return AssignmentSequence::Option(nested(&inner, payload));
                    }
                }
                AssignmentSequence::Unknown
            }
            (K::ERROR_UNION_TYPE, Ty::Union(i)) => {
                let Some(bang) = first_token(t, K::BANG) else {
                    return AssignmentSequence::Unknown;
                };
                t.children()
                    .filter(|c| c.kind().is_type() && span(c).start > tspan(&bang).start)
                    .last()
                    .map(Self::ungroup_union_payload)
                    .map_or(AssignmentSequence::Unknown, |inner| {
                        AssignmentSequence::Union(nested(&inner, self.unions[i as usize].ok))
                    })
            }
            _ => AssignmentSequence::Unknown,
        }
    }

    fn written_sequence_element(t: &SyntaxNode) -> Option<(SequenceKind, Option<SyntaxNode>)> {
        Some(match t.kind() {
            K::PATH_TYPE if child(t, K::PATH).is_some_and(|p| p.text() == "List") => (
                SequenceKind::List,
                child(t, K::GENERIC_ARGS)
                    .and_then(|args| args.children().find(|c| c.kind().is_type())),
            ),
            K::SLICE_TYPE => (
                SequenceKind::Slice,
                t.children().find(|c| c.kind().is_type()),
            ),
            K::ARRAY_TYPE => {
                let length = t
                    .children()
                    .find(|c| is_expr(c.kind()))
                    .filter(|e| e.kind() == K::LITERAL)
                    .and_then(|e| first_token(&e, K::INT))
                    .and_then(|n| int_value(n.text()));
                (
                    SequenceKind::Array(length),
                    t.children().find(|c| c.kind().is_type()),
                )
            }
            _ => return None,
        })
    }

    fn written_call_sequence(&self, written: Option<&SyntaxNode>, mut ty: Ty) -> Vec<SequenceKind> {
        let mut node = written.and_then(|t| {
            if t.kind() == K::REF_TYPE {
                t.children().find(|c| c.kind().is_type())
            } else {
                Some(t.clone())
            }
        });
        let mut shape = Vec::new();
        while let (Some(t), Ty::List(i)) = (node, ty) {
            let Some((kind, element)) = Self::written_sequence_element(&t) else {
                break;
            };
            shape.push(kind);
            node = element;
            ty = self.element(i);
        }
        shape
    }

    fn argument_call_sequence(&self, e: &SyntaxNode) -> Vec<SequenceKind> {
        match e.kind() {
            K::PATH_EXPR => single_ident(e)
                .and_then(|name| self.lookup(name.text()))
                .map_or_else(Vec::new, |local| local.call_sequence.clone()),
            K::PAREN_EXPR | K::PREFIX_EXPR
                if e.kind() == K::PAREN_EXPR || first_token(e, K::AMP).is_some() =>
            {
                e.children()
                    .find(|c| is_expr(c.kind()))
                    .map_or_else(Vec::new, |inner| self.argument_call_sequence(&inner))
            }
            K::LIST_EXPR => vec![SequenceKind::List],
            _ => Vec::new(),
        }
    }

    fn check_shared_argument(
        &mut self,
        (expected, shape): &(Ty, Vec<SequenceKind>),
        argument: &SyntaxNode,
    ) {
        let expected = *expected;
        if expected.is_opaque() {
            return;
        }
        let found = self.shared_pointee(argument);
        if found.is_opaque() {
            return;
        }
        let incompatible_shape = shape
            .iter()
            .zip(self.argument_call_sequence(argument))
            .any(|(expected, found)| !expected.matches(found));
        if incompatible_shape {
            self.diags.push(Diagnostic::error(
                "E0401",
                "mismatched types: shared argument has a different sequence kind or array length",
                span(argument),
            ));
        } else if !self.shared_argument_pointees_fit(expected, found) {
            let at = span(argument);
            let message = format!(
                "mismatched types: expected &{}, found &{}",
                self.tn(expected),
                self.tn(found)
            );
            // The reference check of the same argument may have reported it.
            if !self
                .diags
                .iter()
                .any(|d| d.message == message && d.span.start >= at.start && d.span.end <= at.end)
            {
                self.diags.push(Diagnostic::error("E0401", message, at));
            }
        }
    }

    fn shared_argument_pointees_fit(&self, expected: Ty, found: Ty) -> bool {
        match (expected, found) {
            (Ty::Unknown | Ty::Ref(_) | Ty::Param(_), _)
            | (_, Ty::Unknown | Ty::Ref(_) | Ty::Param(_)) => true,
            (Ty::List(a), Ty::List(b)) => {
                self.shared_argument_pointees_fit(self.element(a), self.element(b))
            }
            // A reference keeps the type of the value it refers to.
            _ => self.fits(expected, found) && self.fits(found, expected),
        }
    }

    /// Named iterator identity requires a fully known shared source. In
    /// particular `Ty::List` alone cannot distinguish a list from an array.
    fn is_proven_iter_source(&self, ty: Ty, shape: &[SequenceKind]) -> bool {
        match (ty, shape) {
            (Ty::List(i), [SequenceKind::List, rest @ ..]) => {
                self.is_proven_iter_source(self.element(i), rest)
            }
            (Ty::Int(_) | Ty::Bool | Ty::Char | Ty::String, []) => true,
            _ => false,
        }
    }

    fn named_iter_value_has_evidence(&self, e: &SyntaxNode) -> bool {
        match e.kind() {
            K::PATH_EXPR => single_ident(e)
                .and_then(|name| self.lookup(name.text()))
                .is_some_and(|local| local.named_iter_value),
            K::PAREN_EXPR | K::PREFIX_EXPR
                if e.kind() == K::PAREN_EXPR || first_token(e, K::AMP).is_some() =>
            {
                e.children()
                    .find(|c| is_expr(c.kind()))
                    .is_some_and(|inner| self.named_iter_value_has_evidence(&inner))
            }
            K::LITERAL => true,
            K::LIST_EXPR => e
                .children()
                .filter(|c| is_expr(c.kind()))
                .all(|item| self.named_iter_value_has_evidence(&item)),
            _ => false,
        }
    }

    /// A mutable local can supply its initializer's evidence only if it is
    /// never rebound. Count same-name assignments conservatively, even in
    /// nested scopes, rather than trying to track the value through control flow.
    fn binding_is_unrebound(binding: &SyntaxNode, name: &str) -> bool {
        binding
            .ancestors()
            .find(|n| n.kind() == K::FN_DECL)
            .is_some_and(|function| {
                !function
                    .descendants()
                    .filter(|n| n.kind() == K::ASSIGN_STMT)
                    .any(|assign| {
                        let Some(mut target) = assign.children().find(|c| is_expr(c.kind())) else {
                            return false;
                        };
                        while target.kind() == K::PAREN_EXPR {
                            let Some(inner) = target.children().find(|c| is_expr(c.kind())) else {
                                return false;
                            };
                            target = inner;
                        }
                        target.kind() == K::PATH_EXPR
                            && single_ident(&target).is_some_and(|t| t.text() == name)
                    })
            })
    }

    /// A written reference keeps its receiver type through straight-line
    /// rebinding to previously resolved whole, owned Maps. The move pass
    /// takes the current source from the binding's loans.
    fn rebound_map_receiver(
        &self,
        binding: &SyntaxNode,
        name: &str,
        init: &SyntaxNode,
        reference: &ReferenceExpectation,
    ) -> Option<(Ty, BorrowAccess)> {
        let ReferenceExpectation::Direct {
            target: Some((access, ty @ Ty::Map(_))),
            ..
        } = reference
        else {
            return None;
        };
        let block = binding.parent().filter(|node| node.kind() == K::BLOCK)?;
        let start = binding.text_range().end();
        let direct_source = |rhs: &SyntaxNode| {
            let rhs = Self::ungroup_expr(rhs);
            if rhs.kind() != K::PREFIX_EXPR || ref_access(&rhs) != Some(*access) {
                return false;
            }
            let Some(source) = rhs
                .children()
                .find(|node| is_expr(node.kind()))
                .and_then(|node| single_ident(&Self::ungroup_expr(&node)))
            else {
                return false;
            };
            self.lookup(source.text()).is_some_and(|local| {
                local.ty == *ty
                    && local.reference_expectation.is_none()
                    && local.assignment_ref.is_none()
                    && (*access == BorrowAccess::Shared || local.mutable)
            }) && !block.descendants().any(|node| {
                node.text_range().start() >= start
                    && matches!(node.kind(), K::IDENT_PAT | K::FIELD_PAT)
                    && first_token(&node, K::IDENT)
                        .is_some_and(|token| token.text() == source.text())
            })
        };
        if !direct_source(init) {
            return None;
        }
        let mut rebound = false;
        for assignment in block
            .descendants()
            .filter(|node| node.kind() == K::ASSIGN_STMT && node.text_range().start() >= start)
        {
            let mut expressions = assignment.children().filter(|node| is_expr(node.kind()));
            let Some(target) = expressions.next() else {
                continue;
            };
            if single_ident(&Self::ungroup_expr(&target)).is_none_or(|token| token.text() != name) {
                continue;
            }
            if assignment.parent().as_ref() != Some(&block)
                || first_token(&assignment, K::EQ).is_none()
                || !expressions.next().as_ref().is_some_and(direct_source)
            {
                return None;
            }
            rebound = true;
        }
        rebound.then_some((*ty, *access))
    }

    fn named_iter_arg_is_proven(
        &self,
        expected: Ty,
        (pointee, shape): &(Ty, Vec<SequenceKind>),
        found: Ty,
        arg: &SyntaxNode,
    ) -> bool {
        if !self.named_iter_value_has_evidence(arg) {
            return false;
        }
        if !pointee.is_opaque() {
            return self.is_proven_iter_source(*pointee, shape)
                && self.shared_pointee(arg) == *pointee
                && self.argument_call_sequence(arg) == *shape;
        }
        matches!(expected, Ty::Int(_) | Ty::Bool | Ty::Char)
            && (expected == found || matches!((expected, found), (Ty::Int(_), Ty::IntLit)))
    }

    /// The result of a string method that takes no argument and gives one
    /// value.
    fn string_result(&mut self, receiver: Ty, method: &str) -> Option<Ty> {
        let block = match receiver {
            Ty::String if stdlib::declares("String", method) => "String",
            Ty::String | Ty::Str => "Str",
            _ => return None,
        };
        let sig = self.std_signature(block, method, &[("Self", receiver)])?;
        let result = sig.result.part();
        let value = matches!(result, Ty::Bool | Ty::Int(_) | Ty::Str | Ty::String);
        (sig.params.is_empty() && value).then_some(result)
    }

    /// The receiver type and method name of a std method callee.
    fn std_callee(&self, callee: Option<&SyntaxNode>) -> Option<(Ty, String)> {
        let c = callee.filter(|c| c.kind() == K::FIELD_EXPR)?;
        let rt = *self.method_recv.get(&span(c))?;
        Some((rt, first_token(c, K::IDENT)?.text().to_string()))
    }

    fn written_receiver_value(&mut self, written: &SyntaxNode) -> Option<IteratorValue> {
        let collection = if written.kind() == K::REF_TYPE {
            written.children().find(|c| c.kind().is_type())?
        } else {
            written.clone()
        };
        if collection.kind() == K::PATH_TYPE
            && child(&collection, K::PATH).is_some_and(|p| p.text() == "Set")
            && self.prelude_name_unshadowed("Set")
            && !generic_in_scope(&collection, "Set")
        {
            let args = child(&collection, K::GENERIC_ARGS)?;
            let mut items = args.children().filter(|c| c.kind().is_type());
            let item = items.next()?;
            if items.next().is_none() {
                let ty = self.lower(&item);
                return (!ty.is_opaque()).then_some(IteratorValue::Set(ty, ref_access(written)));
            }
        }
        if !self.is_written_std_iter(written) {
            return self.written_tuple_value(written).map(IteratorValue::Item);
        }
        let item = child(written, K::GENERIC_ARGS)?
            .children()
            .find(|t| t.kind().is_type())?;
        Some(IteratorValue::Cursor(self.written_item(&item)))
    }

    fn written_tuple_value(&mut self, written: &SyntaxNode) -> Option<IteratorItem> {
        Some(self.written_item(written)).filter(|item| matches!(item, IteratorItem::Tuple(..)))
    }

    fn value_callback_item(ty: Ty) -> Option<IteratorItem> {
        (!ty.is_opaque()).then_some(IteratorItem::value(ty, None))
    }

    fn callback_parameter_item(&mut self, written: &SyntaxNode) -> Option<IteratorItem> {
        let item = self.written_item(written);
        (!matches!(item, IteratorItem::Value(_, None))).then_some(item)
    }

    fn compatible_callback_item(&self, expected: IteratorItem, found: IteratorItem) -> bool {
        match (expected, found) {
            (IteratorItem::Value(a, aa), IteratorItem::Value(b, ba)) => {
                aa == ba && self.fits(a, b) && self.fits(b, a)
            }
            (IteratorItem::Tuple(a, aa), IteratorItem::Tuple(b, ba)) => {
                let same_length =
                    self.composites.tuples[a].len() == self.composites.tuples[b].len();
                aa == ba
                    && (a == b
                        || same_length
                            && self
                                .slots(a)
                                .zip(self.slots(b))
                                .all(|(a, b)| self.compatible_callback_item(a, b)))
            }
            _ => false,
        }
    }

    fn iterator_tuple(
        &mut self,
        items: Vec<IteratorItem>,
        access: Option<BorrowAccess>,
    ) -> IteratorItem {
        let slots = items
            .into_iter()
            .map(|item| {
                self.item_type(match item {
                    IteratorItem::Value(ty, access) => IteratorItem::Value(ty.erased(), access),
                    tuple => tuple,
                })
            })
            .collect();
        IteratorItem::Tuple(self.tuple_type(slots), access)
    }

    fn subst_iterator_item(
        &mut self,
        item: IteratorItem,
        ps: &[u32],
        map: &HashMap<u32, Ty>,
    ) -> Option<IteratorItem> {
        match item {
            IteratorItem::Value(ty, access) => {
                let ty = self.subst(ty, ps, map);
                (!matches!(ty, Ty::Unknown | Ty::Ref(_) | Ty::Param(_)))
                    .then_some(IteratorItem::value(ty, access))
            }
            IteratorItem::Tuple(id, access) => {
                let slots: Vec<_> = self.slots(id).collect();
                let slots = slots
                    .into_iter()
                    .map(|slot| self.subst_iterator_item(slot, ps, map))
                    .collect::<Option<Vec<_>>>()?;
                Some(self.iterator_tuple(slots, access))
            }
        }
    }

    fn iterable_item(&self, expr: &SyntaxNode) -> Option<IteratorItem> {
        if let Some(IteratorValue::Cursor(item)) = self.iterator_value(expr) {
            return Some(item);
        }
        let ty = self.string_iterator_item(expr).or_else(|| {
            self.string_view_receivers
                .contains(&span(expr))
                .then_some(Ty::Str)
        })?;
        Some(IteratorItem::value(ty, None))
    }

    fn project_iterator_item(
        &mut self,
        pat: &SyntaxNode,
        item: IteratorItem,
        projection: IteratorProjection,
        tuple_access: Option<BorrowAccess>,
    ) {
        let project_views = projection != IteratorProjection::Payload;
        let original = item;
        let item = if let Some(access) = tuple_access {
            self.borrowed_tuple_slot(item, access)
        } else {
            item
        };
        match (pat.kind(), item) {
            (K::TUPLE_PAT, IteratorItem::Tuple(id, access))
                if pat.children().count() == self.composites.tuples[id].len() =>
            {
                let slots: Vec<_> = self.slots(id).collect();
                for (pat, slot) in pat.children().zip(slots) {
                    self.project_iterator_item(
                        &pat,
                        slot,
                        projection,
                        if project_views {
                            access.or(tuple_access)
                        } else {
                            None
                        },
                    );
                }
            }
            (K::IDENT_PAT, _) => {
                if let Some(name) = single_ident(pat) {
                    if tuple_access.is_some() {
                        let storage = match item {
                            IteratorItem::Value(_, Some(access))
                            | IteratorItem::Tuple(_, Some(access)) => {
                                let already_reference = matches!(
                                    original,
                                    IteratorItem::Value(_, Some(_))
                                        | IteratorItem::Tuple(_, Some(_))
                                );
                                Some(if already_reference {
                                    Storage::IteratorReference(access)
                                } else {
                                    Storage::IteratorView(access)
                                })
                            }
                            _ if self.iterator_item_is_owned_copy(item) => Some(Storage::OwnedCopy),
                            _ => None,
                        };
                        if let Some(storage) = storage {
                            self.borrowed_pattern_slots.insert(tspan(&name), storage);
                        }
                    } else if projection == IteratorProjection::Loop {
                        let storage = match item {
                            IteratorItem::Value(ty, Some(access)) if !ty.is_opaque() => {
                                Some(Storage::CheckedIteratorReference(access))
                            }
                            _ if self.iterator_item_is_owned_copy(item) => Some(Storage::OwnedCopy),
                            _ => None,
                        };
                        if let Some(storage) = storage {
                            self.borrowed_pattern_slots.insert(tspan(&name), storage);
                        }
                    }
                    self.type_pattern_binding(&name, item, false, None, project_views);
                }
            }
            (K::STRUCT_PAT, _) => {
                self.declare_local_pattern(pat, item, false, None);
                if let IteratorItem::Value(Ty::Struct(_), Some(access)) = item {
                    if tuple_access.is_none() && projection != IteratorProjection::Loop {
                        return;
                    }
                    self.borrowed_pattern_slots
                        .insert(span(pat), Storage::IteratorReference(access));
                    if projection == IteratorProjection::Loop {
                        for name in binders(pat) {
                            let at = tspan(&name);
                            if self.owned_pattern_bindings.contains(&at)
                                && self.bind_copy.get(&at) == Some(&Some(true))
                            {
                                self.borrowed_pattern_slots.insert(at, Storage::OwnedCopy);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn borrowed_tuple_slot(&self, item: IteratorItem, access: BorrowAccess) -> IteratorItem {
        // Copy slots keep their own storage or written reference mode.
        if self.iterator_item_copies(item) {
            return item;
        }
        let reborrow = |inner| {
            if inner == Some(BorrowAccess::Shared) {
                BorrowAccess::Shared
            } else {
                access
            }
        };
        match item {
            IteratorItem::Value(Ty::Unknown | Ty::Ref(_) | Ty::Param(_), None) => item,
            IteratorItem::Value(ty, inner) => IteratorItem::Value(ty, Some(reborrow(inner))),
            IteratorItem::Tuple(id, inner) => IteratorItem::Tuple(id, Some(reborrow(inner))),
        }
    }

    fn type_pattern_binding(
        &mut self,
        name: &SyntaxToken,
        item: IteratorItem,
        mutable: bool,
        let_kw: Option<&Span>,
        project_views: bool,
    ) {
        let Some(local) = self.scopes.last_mut().and_then(|s| s.get_mut(name.text())) else {
            return;
        };
        local.mutable = mutable;
        local.let_kw = let_kw.cloned();
        let IteratorItem::Value(ty, access) = item else {
            if !mutable {
                local.iterator_value = Some(IteratorValue::Item(item));
            }
            let copy = self.iterator_item_copies(item);
            self.bind_copy.insert(tspan(name), Some(copy));
            return;
        };
        let at = tspan(name);
        let copy = if let Some(access) = access {
            if !mutable {
                local.iterator_value = Some(IteratorValue::Item(item));
                if ty == Ty::Str || project_views {
                    local.ty = ty;
                }
            }
            local.reference_expectation = Some(ReferenceExpectation::Direct {
                written: "a reference".into(),
                node: None,
                target: Some((access, ty)),
            });
            self.inferred_reference_bindings.insert(at.clone());
            Some(access == BorrowAccess::Shared)
        } else {
            local.ty = ty;
            if ty.is_opaque() && self.inferred_reference_bindings.contains(&at) {
                local.reference_expectation = Some(ReferenceExpectation::Direct {
                    written: "a reference".into(),
                    node: None,
                    target: None,
                });
            }
            if matches!(
                ty,
                Ty::Int(_) | Ty::Distinct(..) | Ty::Bool | Ty::Char | Ty::F64
            ) {
                self.owned_pattern_bindings.insert(at.clone());
            }
            self.copy_of(ty)
        };
        self.bind_copy.insert(at.clone(), copy);
        self.record_type(at, ty);
    }

    fn expression_item(&self, e: &SyntaxNode, ty: Ty) -> Option<IteratorItem> {
        if let Some(IteratorValue::Item(item)) = self.iterator_value(e) {
            return Some(item);
        }
        if let Some((ty, access)) = self.method_argument_receiver(e) {
            return Some(IteratorItem::Value(ty, Some(access)));
        }
        let e = Self::ungroup_expr(e);
        let at = span(&e);
        let reference = match e.kind() {
            K::PREFIX_EXPR => self
                .shared_pointees
                .get(&at)
                .map(|&ty| (ty, BorrowAccess::Shared))
                .or_else(|| {
                    self.exclusive_pointees
                        .get(&at)
                        .map(|&ty| (ty, BorrowAccess::Exclusive))
                }),
            K::PATH_EXPR => single_ident(&e)
                .and_then(|name| self.lookup(name.text()))
                .and_then(|local| {
                    if local.mutable {
                        return None;
                    }
                    match &local.reference_expectation {
                        Some(ReferenceExpectation::Direct {
                            target: Some((access, ty)),
                            ..
                        }) => Some((*ty, *access)),
                        _ => match local.assignment_ref {
                            Some(AssignmentRef::Shared(ty)) if !ty.is_opaque() => {
                                Some((ty, BorrowAccess::Shared))
                            }
                            _ => None,
                        },
                    }
                }),
            K::CALL_EXPR => self
                .call_ref_access
                .get(&at)
                .map(|result| (result.pointee, result.access))
                .or_else(|| {
                    self.method_ref_results
                        .get(&at)
                        .map(|result| (result.pointee, result.access))
                }),
            _ => None,
        };
        if let Some((ty, access)) = reference {
            return Some(IteratorItem::Value(ty, Some(access)));
        }
        if self.reference_values.contains(&at) && ty != Ty::Str {
            return None;
        }
        Some(IteratorItem::value(ty, None))
    }

    fn iterator_item_is_owned_copy(&self, item: IteratorItem) -> bool {
        match item {
            IteratorItem::Value(ty, None) => self.copy_of(ty) == Some(true),
            IteratorItem::Tuple(id, None) => self.tuple_is_owned_copy(id),
            _ => false,
        }
    }

    fn iterator_item_copies(&self, item: IteratorItem) -> bool {
        match item {
            IteratorItem::Value(ty, None) => self.copy_of(ty) == Some(true),
            IteratorItem::Value(_, Some(access)) | IteratorItem::Tuple(_, Some(access)) => {
                access == BorrowAccess::Shared
            }
            IteratorItem::Tuple(id, None) => self.tuple_copies(id),
        }
    }

    fn tuple_field(&mut self, e: &SyntaxNode, receiver: &SyntaxNode, index: usize) -> Ty {
        let Some(IteratorValue::Item(IteratorItem::Tuple(id, access))) =
            self.iterator_value(receiver)
        else {
            return Ty::Unknown;
        };
        let Some(slot) = self.slot(id, index) else {
            return Ty::Unknown;
        };
        let copy = self.iterator_item_copies(slot);
        let at = span(e);
        self.expr_copy.insert(at.clone(), Some(copy));
        match slot {
            IteratorItem::Value(ty, None) if access.is_none() || copy => ty,
            IteratorItem::Value(ty, None)
                if !matches!(ty, Ty::Unknown | Ty::Ref(_) | Ty::Param(_)) =>
            {
                if let Some(mode) = access {
                    self.tuple_field_storage
                        .insert(at.clone(), Storage::IteratorView(mode));
                    self.iterator_values
                        .insert(at, IteratorValue::Item(IteratorItem::Value(ty, access)));
                }
                Ty::Unknown
            }
            IteratorItem::Value(..) if access.is_some() && !copy => Ty::Unknown,
            IteratorItem::Tuple(id, inner) => {
                let slot = IteratorItem::Tuple(id, if copy { inner } else { inner.or(access) });
                if let Some(mode) = inner.filter(|_| access.is_none() || copy) {
                    self.tuple_field_storage
                        .insert(at.clone(), Storage::IteratorReference(mode));
                } else if let Some(mode) = access.filter(|_| inner.is_none() && !copy) {
                    self.tuple_field_storage
                        .insert(at.clone(), Storage::IteratorView(mode));
                }
                self.iterator_values.insert(at, IteratorValue::Item(slot));
                Ty::Unknown
            }
            IteratorItem::Value(ty, Some(mode)) => {
                self.tuple_field_storage
                    .insert(at.clone(), Storage::IteratorReference(mode));
                self.iterator_values.insert(at, IteratorValue::Item(slot));
                if ty == Ty::Str { ty } else { Ty::Unknown }
            }
            IteratorItem::Value(..) => Ty::Unknown,
        }
    }

    fn iterator_value(&self, expr: &SyntaxNode) -> Option<IteratorValue> {
        let expr = Self::ungroup_expr(expr);
        if let Some(name) = single_ident(&expr) {
            return self.lookup(name.text())?.iterator_value;
        }
        self.iterator_values.get(&span(&expr)).copied()
    }

    /// The item type can be known even though the iterator itself is not typed.
    fn string_iterator_item(&self, iterable: &SyntaxNode) -> Option<Ty> {
        let mut call = iterable.clone();
        while call.kind() == K::PAREN_EXPR {
            call = call.children().find(|c| is_expr(c.kind()))?;
        }
        if call.kind() == K::PATH_EXPR {
            return self.lookup(single_ident(&call)?.text())?.string_item;
        }
        if call.kind() != K::CALL_EXPR || child(&call, K::ARG_LIST)?.children().next().is_some() {
            return None;
        }
        let (recv, method) =
            self.std_callee(call.children().find(|c| is_expr(c.kind())).as_ref())?;
        match (recv, method.as_str()) {
            (Ty::String | Ty::Str, "bytes") => Some(Ty::Int(Int::U8)),
            (Ty::String | Ty::Str, "chars") => Some(Ty::Char),
            (Ty::String | Ty::Str, "lines" | "splitWhitespace") => Some(Ty::Str),
            _ => None,
        }
    }

    fn option_of(&mut self, t: Ty) -> Option<Ty> {
        if t.is_opaque() {
            return None;
        }
        let g = self.prelude_option_id()?;
        self.instantiate(g, vec![t]).map(Ty::Enum)
    }

    /// `T` of an `Option<T>`.
    fn option_payload(&self, t: Ty) -> Option<Ty> {
        let Ty::Enum(i) = t else { return None };
        let (g, args) = self.enums[i as usize].generic.as_ref()?;
        (self.generics[*g as usize].name == "Option" && args.len() == 1).then(|| args[0])
    }

    fn prelude_option_id(&self) -> Option<u32> {
        let g = *self.generic_ids.get("Option")?;
        let def = &self.generics[g as usize];
        (def.name_span.is_none() && def.module.is_none()).then_some(g)
    }

    fn is_prelude_option(&self, t: Ty) -> bool {
        let Ty::Enum(id) = t else { return false };
        self.enums[id as usize]
            .generic
            .as_ref()
            .is_some_and(|(g, _)| Some(*g) == self.prelude_option_id())
    }

    /// The resolved payload of the prelude Option.
    fn prelude_option_payload(&self, t: Ty) -> Option<Ty> {
        self.is_prelude_option(t)
            .then(|| self.option_payload(t))?
            .filter(|&p| !p.is_opaque())
    }

    /// A string view retains its source even inside a prelude option.
    fn carries_string_view(&self, mut t: Ty) -> bool {
        while let Some(payload) = self.prelude_option_payload(t) {
            t = payload;
        }
        t == Ty::Str
    }

    /// Use the checked body of an inline callback instead of the return
    /// type imposed by its context. Named callbacks use their signature.
    fn callback_return(&self, call: &SyntaxNode, signature: &FnTy) -> Ty {
        first_call_argument(call)
            .and_then(ungrouped_lambda)
            .and_then(|lambda| self.contextual_lambda_bodies.get(&span(&lambda)))
            .copied()
            .unwrap_or(signature.ret)
    }

    /// Result inference needs a known operand and, for integer literals,
    /// evidence that the literal fits its destination width.
    fn result_operand_fits(&self, mut want: Ty, found: Ty, operand: Option<SyntaxNode>) -> bool {
        if found.is_opaque() || !self.fits(want, found) {
            return false;
        }
        if found != Ty::IntLit {
            return true;
        }
        while let Ty::Union(id) = want {
            want = self.unions[id as usize].ok;
        }
        matches!(want, Ty::Int(ty) if literal_fits(ty, operand))
    }

    fn callback_result_fits(&self, call: &SyntaxNode, want: Ty, found: Ty) -> bool {
        let operand = (found == Ty::IntLit)
            .then(|| {
                let lambda = ungrouped_lambda(first_call_argument(call)?)?;
                let body = lambda.children().filter(|c| is_expr(c.kind())).last()?;
                if body.kind() != K::BLOCK {
                    return Some(body);
                }
                let tail = body.last_child()?;
                if tail.kind() == K::EXPR_STMT {
                    tail.children().find(|c| is_expr(c.kind()))
                } else {
                    Some(tail)
                }
            })
            .flatten();
        self.result_operand_fits(want, found, operand)
    }

    /// A resolved collection can supply a value type and separate access
    /// evidence. The current List representation also covers list iterators.
    fn collection_callback_item(
        &mut self,
        callee: &SyntaxNode,
    ) -> Option<(Ty, Option<IteratorItem>)> {
        let receiver = callee.children().find(|c| is_expr(c.kind()))?;
        let item = self.iterable_item(&receiver);
        if let Some((Ty::List(list), _)) = self.std_callee(Some(callee)) {
            let ty = self.element(list);
            let method = first_token(callee, K::IDENT)?;
            let lent = item.is_none() && self.lends_items(method.text(), ty).is_some();
            let item = item.or_else(|| match self.composites.elems[list] {
                Ty::Tuple(id) => {
                    let access = self.lends_items(method.text(), Ty::Tuple(id));
                    Some(IteratorItem::Tuple(
                        id,
                        access.map(|_| BorrowAccess::Shared),
                    ))
                }
                _ => lent.then(|| IteratorItem::value(ty, Some(BorrowAccess::Shared))),
            });
            return (!ty.is_opaque() || item.is_some()).then_some((ty, item));
        }
        let ty = match item? {
            IteratorItem::Value(ty, None) | IteratorItem::Value(ty @ Ty::Str, _) => ty,
            _ => Ty::Unknown,
        };
        Some((ty, item))
    }

    /// Infer inline callback parameters from the identified argument slot
    /// of a resolved standard receiver.
    fn lambda_want(
        &mut self,
        call: &SyntaxNode,
        callee: Option<&SyntaxNode>,
        arg: Option<&SyntaxNode>,
    ) -> Option<Ty> {
        let lambda = ungrouped_lambda(arg?.clone())?;
        let callee = callee.filter(|c| c.kind() == K::FIELD_EXPR)?;
        let method = first_token(callee, K::IDENT)?;
        let m = method.text();
        let positional = has_single_positional_arg(call);
        let receiver = callee.children().find(|c| is_expr(c.kind()))?;
        let set_element = match self.iterator_value(&receiver) {
            Some(IteratorValue::Set(ty, _)) => Some(ty),
            _ => None,
        };
        let element = self
            .collection_callback_item(callee)
            .or_else(|| set_element.map(|ty| (ty, None)));
        let (params, items, ret) = if let Some((ty, item)) = element {
            if !positional {
                let label = match m {
                    "reduce" => "callback",
                    "filter" => "pred",
                    _ => return None,
                };
                let [callback] = standard_callback_args(call, [label])?;
                if Some(callback) != lambda_argument(&lambda) {
                    return None;
                }
            }
            let (arity, ret) = match m {
                "reduce" if set_element.is_some() => (2, Ty::Unknown),
                "reduce" => (2, ty),
                "any" | "all" | "position" if self.std_callee(Some(callee)).is_some() => {
                    (1, Ty::Bool)
                }
                "filter" | "find" | "any" | "all" | "position" | "takeWhile" | "skipWhile"
                | "map" | "flatMap" | "filterMap" | "forEach" | "inspect" | "sortedBy" => {
                    (1, Ty::Unknown)
                }
                _ => return None,
            };
            (
                vec![ty; arity],
                vec![item; arity],
                if positional { ret } else { Ty::Unknown },
            )
        } else {
            if !positional {
                return None;
            }
            let (rt, _) = self.std_callee(Some(callee))?;
            if !self.is_prelude_option(rt) {
                return None;
            }
            let reference = self
                .checked_option_value(&receiver)
                .map(|(id, access, _)| IteratorItem::Value(Ty::Struct(id), Some(access)))
                .or_else(|| match self.iterator_value(&receiver) {
                    Some(IteratorValue::Payload(item)) => Some(item),
                    _ => None,
                });
            let el = self.prelude_option_payload(rt).unwrap_or(Ty::Unknown);
            if reference.is_none() && el.is_opaque() {
                return None;
            }
            match m {
                "map" | "andThen" | "filter" => (vec![el], vec![reference], Ty::Unknown),
                "orElse" => (vec![], vec![], rt),
                "unwrapOrElse" => (vec![], vec![], el),
                _ => return None,
            }
        };
        (lambda_arity(&lambda) == params.len()).then(|| {
            self.intern_fn(FnTy {
                params,
                items,
                ret,
                ret_access: None,
                escaping: false,
            })
        })
    }

    /// Checked element evidence for map. List-shaped receivers with an
    /// unresolved element keep the existing fallback for reference types.
    fn checked_list_map_element(&self, callee: &SyntaxNode) -> Option<Ty> {
        let (Ty::List(list), method) = self.std_callee(Some(callee))? else {
            return None;
        };
        let element = self.element(list);
        (method == "map" && !element.is_opaque()).then_some(element)
    }

    fn checked_list_map_result(&mut self, call: &SyntaxNode, element: Ty) -> Option<Ty> {
        if !has_single_positional_arg(call)
            || !self.has_checked_callback_return(&first_call_argument(call)?)
        {
            return None;
        }
        let [Ty::Func(fun)] = self.call_args.get(&span(call))?.as_slice() else {
            return None;
        };
        let callback = &self.fn_tys[*fun as usize];
        if !self.takes_items(callback, &[element])
            || matches!(callback.ret, Ty::Unknown | Ty::Ref(_) | Ty::Never)
        {
            return None;
        }
        let ret = callback.ret;
        let lambda = ungrouped_lambda(first_call_argument(call)?);
        let returned = lambda.and_then(|l| self.callback_items.get(&span(&l)).copied());
        let list = (call.first_child())
            .and_then(|callee| callee.children().find(|c| is_expr(c.kind())))
            .is_some_and(|receiver| self.iterable_item(&receiver).is_none());
        if let (Some(IteratorItem::Value(ty, Some(_))), true) = (returned, list) {
            if ty == ret && ty != Ty::Str && !Self::scalar_copies(ty) {
                let borrowed = self.reference(false, ret);
                return Some(Ty::List(self.composites.elems.id(borrowed)));
            }
        }
        Some(self.list_of(ret))
    }

    /// The result of a std method whose type follows the receiver and its
    /// arguments (§18), such as list adapters that map the element type.
    fn lambda_method_ret(&mut self, e: &SyntaxNode, c: &SyntaxNode) -> Option<Ty> {
        let (rt, m) = self.std_callee(Some(c))?;
        let args = self.call_args.get(&span(e)).cloned().unwrap_or_default();
        match rt {
            Ty::List(l) => {
                let el = self.element(l);
                match m.as_str() {
                    "filter" | "sorted" | "sortedBy" | "reversed" | "rev" | "dedup" | "take"
                    | "skip" | "takeWhile" | "skipWhile" | "iter" | "iterMut" | "intoIter"
                    | "copied" | "cloned" | "collect" | "toList" | "inspect" => Some(rt),
                    "flatMap" | "filterMap" => {
                        let [Ty::Func(f)] = args.as_slice() else {
                            return None;
                        };
                        let f = &self.fn_tys[*f as usize];
                        if !has_single_positional_arg(e)
                            || el.is_opaque()
                            || !self.takes_items(f, &[el])
                        {
                            return None;
                        }
                        if m == "flatMap" {
                            return matches!(f.ret, Ty::List(_)).then_some(f.ret);
                        }
                        let payload = self.prelude_option_payload(f.ret)?;
                        self.pass_through_calls.insert(span(e));
                        Some(self.list_of(payload))
                    }
                    "find" => self.option_of(el),
                    "contains" if has_matching_positional_arg(e, &args, el) => {
                        self.checked_collection_receiver_access
                            .insert(span(e), BorrowAccess::Shared);
                        Some(Ty::Bool)
                    }
                    "any" | "all" | "position"
                        if !el.is_opaque() && has_single_positional_arg(e) =>
                    {
                        let [Ty::Func(f)] = args.as_slice() else {
                            return None;
                        };
                        let f = &self.fn_tys[*f as usize];
                        if !self.takes_items(f, &[el])
                            || !matches!(self.callback_return(e, f), Ty::Bool | Ty::Never)
                        {
                            return None;
                        }
                        let result = self.std_signature("Seq", &m, &[("T", el)])?.result;
                        Some(self.compared(result).0)
                    }
                    "reduce" if !el.is_opaque() && has_single_positional_arg(e) => {
                        let [Ty::Func(f)] = args.as_slice() else {
                            return None;
                        };
                        let f = &self.fn_tys[*f as usize];
                        let ret = self.callback_return(e, f);
                        if !self.takes_items(f, &[el, el]) || !self.callback_result_fits(e, el, ret)
                        {
                            return None;
                        }
                        let g = self.prelude_option_id()?;
                        self.instantiate(g, vec![el]).map(Ty::Enum)
                    }
                    "min" | "max"
                        if args.is_empty()
                            && child(e, K::ARG_LIST)
                                .is_some_and(|l| !l.children().any(|c| c.kind() == K::SPREAD)) =>
                    {
                        self.option_of(el)
                    }
                    "enumerate" if has_positional_args(e, 0) => {
                        self.enumerated.insert(span(e), el);
                        None
                    }
                    _ => None,
                }
            }
            Ty::String | Ty::Str
                if matches!(m.as_str(), "startsWith" | "endsWith" | "split")
                    && has_single_positional_arg(e) =>
            {
                let [arg] = args.as_slice() else {
                    return None;
                };
                let argument = child(e, K::ARG_LIST)
                    .and_then(|list| child(&list, K::ARG))
                    .and_then(|arg| arg.children().find(|c| is_expr(c.kind())))?;
                let pointee = if arg.is_opaque() {
                    self.shared_pointee(&argument)
                } else {
                    Ty::Unknown
                };
                let shared_string = pointee == Ty::String;
                if m == "split" {
                    if *arg == Ty::Str || shared_string {
                        self.split_calls.insert(span(e));
                        Some(Ty::Iter(self.composites.elems.id(Ty::Str)))
                    } else {
                        if !pointee.is_opaque() {
                            self.type_mismatch(Ty::Str, pointee, &argument);
                        } else {
                            self.expect(Ty::Str, *arg, &argument);
                        }
                        None
                    }
                } else {
                    let found = if arg.is_opaque() { pointee } else { *arg };
                    // A borrow of a `String` may be typed as a `String`, so
                    // only a `char` is certainly no `&str`.
                    if found == Ty::Char {
                        self.type_mismatch(Ty::Str, found, &argument);
                    }
                    (*arg == Ty::Str || shared_string).then_some(Ty::Bool)
                }
            }
            _ => None,
        }
    }

    fn tuple_lookup_slot(&self, receiver: Ty, method: &str) -> Option<u32> {
        let slot = match (receiver, method) {
            (Ty::List(id), "first" | "last" | "get" | "getMut") => self.composites.elems[id],
            (Ty::Map(id), "get" | "getMut") => self.composites.maps[id].1,
            _ => return None,
        };
        match slot {
            Ty::Tuple(id) => Some(id),
            _ => None,
        }
    }

    fn tuple_lookup_result(&mut self, call: &SyntaxNode, id: u32, method: &str) -> Option<Ty> {
        let option = self.prelude_option_id()?;
        let ty = self.instantiate(option, vec![Ty::Unknown])?;
        let access = if method == "getMut" {
            BorrowAccess::Exclusive
        } else {
            BorrowAccess::Shared
        };
        self.checked_collection_receiver_access
            .insert(span(call), access);
        self.iterator_values.insert(
            span(call),
            IteratorValue::Payload(IteratorItem::Tuple(id, Some(access))),
        );
        Some(Ty::Enum(ty))
    }

    fn checked_list_lookup(
        &mut self,
        call: &SyntaxNode,
        callee: &SyntaxNode,
        list: u32,
        method: &str,
    ) -> Option<Ty> {
        let valid = if matches!(method, "first" | "last") {
            has_positional_args(call, 0)
        } else {
            has_single_positional_arg(call)
                && matches!(self.call_args.get(&span(call))?.as_slice(), [index] if index.is_int())
        };
        if !valid {
            return None;
        }
        if let Some(id) = self.tuple_lookup_slot(Ty::List(list), method) {
            let result = self.tuple_lookup_result(call, id, method)?;
            self.list_payload_views.insert(span(call));
            return Some(result);
        }
        let item = self.element(list);
        if item.is_opaque() {
            return None;
        }
        let option = self.prelude_option_id()?;
        let result = self.instantiate(option, vec![item]).map(Ty::Enum)?;
        if method == "getMut" || !Self::scalar_copies(item) {
            self.list_payload_views.insert(span(call));
        }
        let receiver = callee.children().find(|n| is_expr(n.kind()))?;
        if self
            .method_argument_receiver(&receiver)
            .is_some_and(|(ty, _)| ty == Ty::List(list))
            || self.shared_pointee(&receiver) == Ty::List(list)
        {
            let access = if method == "getMut" {
                BorrowAccess::Exclusive
            } else {
                BorrowAccess::Shared
            };
            self.record_collection_lookup(call, item, access);
        }
        Some(result)
    }

    fn record_collection_lookup(&mut self, call: &SyntaxNode, item: Ty, access: BorrowAccess) {
        self.checked_collection_receiver_access
            .insert(span(call), access);
        let (storage, access) = if access == BorrowAccess::Shared && Self::scalar_copies(item) {
            (Storage::OwnedCopy, None)
        } else {
            (Storage::IteratorView(access), Some(access))
        };
        self.checked_collection_lookups.insert(span(call), storage);
        self.iterator_values.insert(
            span(call),
            IteratorValue::Payload(IteratorItem::Value(item, access)),
        );
    }

    /// Whether `found` is a borrow of a key of type `key`, which a lookup
    /// takes as the key: `&str` is one for a `String`.
    fn borrows_key(&self, key: Ty, found: Ty) -> bool {
        match found {
            Ty::Str => key == Ty::String,
            Ty::Ref(_) => !key.is_opaque() && self.deref_ty(found) == key,
            _ => false,
        }
    }

    /// The result of a std method that gives a length, an index or a
    /// position, which are `i64` (§4.1), on a call with its arguments.
    fn std_index_result(&mut self, call: &SyntaxNode, rt: Ty, method: &str) -> Option<Ty> {
        let block = match rt {
            Ty::List(_) => "Seq",
            Ty::Map(_) => "Map",
            _ => return None,
        };
        let sig = self.std_signature(block, method, &[])?;
        let mut params = sig.params.iter();
        if params.any(|p| matches!(p.part(), Ty::Func(_)))
            || !has_positional_args(call, sig.params.len())
            || has_positional_args(call, sig.params.len() + 1)
        {
            return None;
        }
        let (result, _) = self.compared(sig.result);
        let index = self.option_of(Ty::Int(Int::I64));
        (result == Ty::Int(Int::I64) || Some(result) == index).then_some(result)
    }

    /// Whether the callback `f` takes items of the types `items`, by value
    /// or as a borrow of each.
    fn takes_items(&self, f: &FnTy, items: &[Ty]) -> bool {
        f.params.len() == items.len()
            && items.iter().enumerate().all(|(i, &item)| {
                let lent = matches!(
                    f.items.get(i),
                    Some(Some(IteratorItem::Value(ty, Some(_)))) if *ty == item
                );
                lent || f.params[i] == item
            })
    }

    /// Whether the callback of the list method `method` gets a borrow of an
    /// item of type `item`: it is written `&T`, and no number, `bool` or
    /// `char`, which are passed as copies.
    fn lends_items(&mut self, method: &str, item: Ty) -> Option<usize> {
        // A fixed array is typed as a list here, and may copy.
        if item.is_opaque() || self.copy_of(item) == Some(true) || matches!(item, Ty::List(_)) {
            return None;
        }
        let borrowed = self.reference(false, item);
        let sig = self.std_signature("Seq", method, &[("T", item)])?;
        sig.params.iter().find_map(|p| match p.part() {
            Ty::Func(f) => (self.fn_tys[f as usize].params.iter()).position(|&p| p == borrowed),
            _ => None,
        })
    }

    /// E0401 for a function that takes by value the item that the callback
    /// of a list method lends it.
    fn check_lent_item(&mut self, callee: &SyntaxNode, args: &[Option<(Ty, SyntaxNode)>]) {
        let Some((Ty::List(list), method)) = self.std_callee(Some(callee)) else {
            return;
        };
        let receiver = callee.children().find(|c| is_expr(c.kind()));
        if receiver.is_none_or(|r| self.iterable_item(&r).is_some()) {
            return;
        }
        let item = self.element(list);
        // A type parameter may stand for a type that copies.
        if matches!(item, Ty::Param(_)) {
            return;
        }
        let Some(position) = self.lends_items(&method, item) else {
            return;
        };
        for (found, arg) in args.iter().flatten() {
            let Ty::Func(f) = *found else { continue };
            // A lambda's written parameter type is compared with its item.
            let def = &self.fn_tys[f as usize];
            let by_value = ungrouped_lambda(arg.clone()).is_none()
                && def.params.get(position) == Some(&item)
                && def.param_access(position).is_none();
            if by_value {
                let name = self.tn(item);
                self.diags.push(
                    Diagnostic::error(
                        "E0401",
                        format!("mismatched types: expected &{name}, found {name}"),
                        span(arg),
                    )
                    .with_note(
                        "the callback of a list method gets a borrow of each item (spec §4.8)",
                    ),
                );
            }
        }
    }

    /// A Map or prelude Option result needs evidence from the checked arguments.
    fn map_option_result(&mut self, call: &SyntaxNode, rt: Ty, method: &str) -> Option<Ty> {
        let args = self.call_args.get(&span(call))?.as_slice();
        if let Ty::Map(i) = rt {
            let (key, value) = self.entry(i);
            return match method {
                "keys" | "values" if has_positional_args(call, 0) => {
                    let element = if method == "keys" { key } else { value };
                    if element.is_opaque() {
                        return None;
                    }
                    self.checked_collection_receiver_access
                        .insert(span(call), BorrowAccess::Shared);
                    self.checked_map_views.insert(span(call));
                    Some(self.list_of(element))
                }
                "containsKey"
                    if has_matching_positional_arg(call, args, key)
                        || matches!(args, [arg] if self.borrows_key(key, *arg)) =>
                {
                    self.checked_collection_receiver_access
                        .insert(span(call), BorrowAccess::Shared);
                    Some(Ty::Bool)
                }
                "get" | "getMut" if !key.is_opaque() && has_single_positional_arg(call) => {
                    let [arg] = args else { return None };
                    if !self.result_operand_fits(key, *arg, first_call_argument(call)) {
                        return None;
                    }
                    let access = if method == "getMut" {
                        BorrowAccess::Exclusive
                    } else {
                        BorrowAccess::Shared
                    };
                    let option = if let Some(id) = self.tuple_lookup_slot(rt, method) {
                        self.tuple_lookup_result(call, id, method)?
                    } else {
                        let option = self.option_of(value)?;
                        self.record_collection_lookup(call, value, access);
                        option
                    };
                    Some(option)
                }
                _ => None,
            };
        }

        if self.is_prelude_option(rt)
            && matches!(method, "isSome" | "isNone")
            && has_positional_args(call, 0)
        {
            self.option_predicate_calls.insert(span(call));
            return Some(Ty::Bool);
        }
        let payload = self.prelude_option_payload(rt)?;
        if !has_single_positional_arg(call) {
            return None;
        }
        let [arg] = args else { return None };
        match method {
            "expect" if matches!(arg, Ty::Str | Ty::String) => Some(payload),
            "unwrapOr" if self.result_operand_fits(payload, *arg, first_call_argument(call)) => {
                Some(payload)
            }
            "okOr" => match *arg {
                Ty::Enum(id) if self.enums[id as usize].error_set => {
                    Some(Ty::Union(self.union(Some(vec![id]), payload)))
                }
                _ => None,
            },
            "map" | "andThen" | "filter" | "orElse" | "unwrapOrElse" => {
                let Ty::Func(f) = *arg else { return None };
                let signature = &self.fn_tys[f as usize];
                let params = match method {
                    "orElse" | "unwrapOrElse" => &[][..],
                    _ => std::slice::from_ref(&payload),
                };
                if signature.params != params {
                    return None;
                }
                let ret = self.callback_return(call, signature);
                let argument = first_call_argument(call)?;
                match method {
                    "map" | "andThen"
                        if ungrouped_lambda(argument.clone())
                            .is_some_and(|lambda| lambda_has_explicit_return(&lambda)) =>
                    {
                        None
                    }
                    "map" if !ret.is_opaque() => self.option_of(ret),
                    "andThen" if self.prelude_option_payload(ret).is_some() => Some(ret),
                    "filter"
                        if matches!(ret, Ty::Bool | Ty::Never)
                            && self.has_checked_callback_return(&argument) =>
                    {
                        Some(rt)
                    }
                    "orElse" if ret == rt || ret == Ty::Never => Some(rt),
                    "unwrapOrElse" if self.callback_result_fits(call, payload, ret) => {
                        self.option_fallback_callbacks.insert(span(call));
                        Some(payload)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `caps.fs` and `fs.readToString(...)` (§10, §18): `Caps` has one
    /// field per capability and no methods; a capability has no fields,
    /// and the M1 capabilities have exactly the std methods (narrowing
    /// ones return the same capability). Anything else is E0308.
    fn cap_member(&mut self, rt: Ty, tok: &SyntaxToken, e: &SyntaxNode, callee: bool) -> Ty {
        let name = tok.text();
        let (found, known): (Option<Ty>, Vec<String>) = match rt {
            Ty::Caps if !callee => (
                Cap::ALL
                    .into_iter()
                    .find(|c| c.field() == name)
                    .map(Ty::Cap),
                Cap::ALL.iter().map(|c| c.field().to_string()).collect(),
            ),
            Ty::Cap(c) if callee => {
                let methods = stdlib::names(c.name());
                if methods.is_empty() {
                    // Spawn, Exec, Random and Net: their APIs are M2 and
                    // later, not typed yet.
                    return Ty::Unknown;
                }
                let sig = self.std_signature(c.name(), name, &[]);
                // Only the capability or handle that a method returns is
                // typed.
                let result = sig.and_then(|sig| match sig.result.part() {
                    t @ Ty::Cap(_) => Some(t),
                    Ty::Union(u) if matches!(self.unions[u as usize].ok, Ty::Cap(_)) => {
                        Some(Ty::Union(u))
                    }
                    _ => None,
                });
                if let Some(t) = result {
                    self.cap_rets.insert(span(e), t);
                }
                (
                    methods.iter().any(|m| m == name).then_some(Ty::Unknown),
                    methods,
                )
            }
            _ => (None, Vec::new()),
        };
        if let Some(t) = found {
            return t;
        }
        let what = if callee { "method" } else { "field" };
        let d = Diagnostic::error(
            "E0308",
            format!("no {what} `{name}` on type `{}`", rt.name()),
            tspan(tok),
        );
        let d = with_suggestion(d, tok, closest(name, known.iter().map(String::as_str)));
        self.diags.push(d);
        Ty::Unknown
    }

    /// Whether values of `t` hold a capability or `Caps`, directly or in a
    /// struct field or enum payload (§3.1 lists the places).
    fn holds_authority(&self, t: Ty) -> bool {
        let mut seen = std::collections::HashSet::new();
        self.holds_authority_in(t, &mut seen)
    }

    fn holds_authority_in(&self, t: Ty, seen: &mut std::collections::HashSet<Ty>) -> bool {
        if !seen.insert(t) {
            return false;
        }
        match t {
            Ty::Cap(_) | Ty::Caps => true,
            Ty::Struct(i) => self.structs[i as usize]
                .fields
                .iter()
                .any(|f| self.holds_authority_in(f.ty, seen)),
            Ty::Enum(i) => self.enums[i as usize]
                .cases
                .iter()
                .any(|c| c.payload.iter().any(|&p| self.holds_authority_in(p, seen))),
            Ty::Union(u) => self.holds_authority_in(self.unions[u as usize].ok, seen),
            Ty::List(l) => self.holds_authority_in(self.element(l), seen),
            Ty::Map(m) => {
                let (k, v) = self.entry(m);
                self.holds_authority_in(k, seen) || self.holds_authority_in(v, seen)
            }
            // A function value that takes or returns a capability holds
            // none; a lambda that captures one cannot be built at comptime.
            _ => false,
        }
    }

    /// E1403 for a `const` whose written type names a capability or `Caps`
    /// anywhere (`List<Fs>`, `Option<Caps>`) or holds one in a field: a
    /// const is evaluated at comptime, which has no capabilities (§14).
    /// Returns whether it reported.
    fn const_type(&mut self, item: &SyntaxNode) -> bool {
        let Some(ty) = item.children().find(|c| c.kind().is_type()) else {
            return false;
        };
        for t in ty
            .descendants()
            .filter(|n| n.kind() == K::PATH_TYPE)
            .filter(|n| !n.ancestors().any(|a| a.kind() == K::FN_TYPE))
            .collect::<Vec<_>>()
        {
            let Some(path) = child(&t, K::PATH) else {
                continue;
            };
            let text = self.canon(path.text().to_string().trim());
            if self.std_authority(&t, &text).is_some() {
                let d = self.comptime_cap_diag(&t, &text);
                self.report_once(&t, d);
                return true;
            }
        }
        let lowered = self.lower(&ty);
        if self.holds_authority(lowered) {
            self.comptime_cap(&ty, lowered);
            return true;
        }
        false
    }

    fn comptime_cap(&mut self, at: &SyntaxNode, t: Ty) {
        let d = self.comptime_cap_diag(at, &self.tn(t));
        self.report_once(at, d);
    }

    fn comptime_cap_diag(&self, at: &SyntaxNode, what: &str) -> Diagnostic {
        Diagnostic::error(
            "E1403",
            format!("a `const` cannot hold a capability (`{what}`)"),
            span(at),
        )
        .with_note(
            "a const is evaluated at compile time, which has no capabilities; pass the \
capability as a parameter or store it in a struct value at run time (spec §10, §14)",
        )
    }

    /// E0401 for a value of unknown type where a capability, `Caps` or a
    /// handle is expected (§10): only a value whose type resolves to it
    /// fits, so nothing untyped can stand in for one. A diverging
    /// expression (`todo()`, `return`) fits; a binding of type `never`
    /// does not. Returns whether it reported.
    fn untyped_authority(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) -> bool {
        // Also through `Option<Fs>`, `E!Fs`, lists and struct fields; and
        // a type parameter, which nothing untyped may become (§13).
        let all: Vec<u32> = (0..self.tparams.len() as u32).collect();
        if matches!(expected, Ty::Ref(_))
            || (!self.holds_authority(expected) && !self.mentions_params(expected, &all))
        {
            return false;
        }
        let coll = found.is_opaque()
            && matches!(self.expr_hint(at), Hint::Coll(_) | Hint::Map | Hint::Str);
        if (matches!(found, Ty::List(_)) || coll) && !matches!(expected, Ty::List(_)) {
            // A list is never a capability: a plain mismatch.
            let shown = if matches!(found, Ty::List(_)) {
                self.tn(found)
            } else {
                "a list".to_string()
            };
            let msg = format!(
                "mismatched types: expected {}, found {shown}",
                self.tn(expected)
            );
            if self.reported.insert(("E0401", span(at))) {
                self.diags.push(Diagnostic::error("E0401", msg, span(at)));
            }
            return true;
        }
        let untyped = match found {
            // A list of capabilities passed as one: checked by `fits`.
            Ty::List(_) => false,
            Ty::Unknown | Ty::Ref(_) => true,
            Ty::Never => matches!(at.kind(), K::PATH_EXPR | K::FIELD_EXPR),
            _ => false,
        };
        if !untyped {
            return false;
        }
        // A forged capability (E1001) or a mismatch (E0401) inside it is
        // reported already.
        let at_span = span(at);
        if self
            .reported
            .iter()
            .any(|(c, sp)| *c == "E1001" && at_span.start <= sp.start && sp.end <= at_span.end)
            || self.diags.iter().any(|d| {
                d.code == "E0401" && at_span.start <= d.span.start && d.span.end <= at_span.end
            })
        {
            return true;
        }
        let d = Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected {}, found a value whose type is not known",
                self.tn(expected)
            ),
            span(at),
        )
        .with_note(format!(
            "only a value whose type is `{0}` fits a `{0}`: pass on the one you were given, \
or annotate the binding it comes from (`let x: {0} = ...`) (spec §10)",
            self.tn(expected)
        ));
        if self.reported.insert(("E0401", span(at))) {
            self.diags.push(d);
        }
        true
    }

    /// E1002 for a top-level `main` that takes anything but nothing or one
    /// `Caps` (§10): the runtime builds only `Caps`, and a `main` taking a
    /// lone capability would ask for authority outside it.
    fn main_signature(&mut self, f: &SyntaxNode, params: &[Ty]) {
        if f.parent().is_none_or(|p| p.kind() != K::SOURCE_FILE)
            || first_token(f, K::IDENT).is_none_or(|t| t.text() != "main")
        {
            return;
        }
        if params.is_empty() || (params.len() == 1 && params[0] == Ty::Caps) {
            return;
        }
        let at = child(f, K::PARAM_LIST).map_or_else(|| span(f), |l| span(&l));
        let found: Vec<String> = params.iter().map(|&t| self.tn(t)).collect();
        self.diags.push(
            Diagnostic::error(
                "E1002",
                format!(
                    "`main` takes no parameters or one `Caps`, found ({})",
                    found.join(", ")
                ),
                at,
            )
            .with_note(
                "the runtime builds only `Caps`: write `fn main(caps: Caps)` and pass \
`caps.fs` and the others on (spec §10)",
            ),
        );
    }

    /// `v as T` (§4.2) converts a number to a number, or crosses the
    /// boundary of a distinct type (§4.7); anything else is E0401. A
    /// source of unknown type is accepted unless it is known to refer to
    /// another type, so the target must rule out every other type by
    /// itself. A capability or `Caps` never converts to or
    /// from anything: that would forge one from a number, or leak one as
    /// data.
    fn cast(&mut self, e: &SyntaxNode) -> Ty {
        let value = e.children().find(|c| is_expr(c.kind()));
        let before = self.diags.len();
        let mut from = value.as_ref().map_or(Ty::Unknown, |v| self.expr(v));
        let operand_reported = self.errors_since(before);
        let target = e.children().find(|c| c.kind().is_type());
        let lowering = self.diags.len();
        let to = match &target {
            Some(t) => {
                self.walk(t);
                self.lower(t)
            }
            None => Ty::Unknown,
        };
        let target_reported = self.errors_since(lowering);
        // What the written target stands for, which `lower` does not
        // always say.
        let named = target.as_ref().map(|t| self.named(t, false));
        let resolved = match named {
            Some(Named::Scalar(t)) if !matches!(to, Ty::Param(_)) => Some(t),
            _ => None,
        };
        if resolved.is_some() {
            self.scalar_casts.insert(span(e));
        }
        let kind = match to {
            Ty::Unknown => resolved.unwrap_or(Ty::Unknown),
            t => t,
        };
        let cap = |t: Ty| matches!(t, Ty::Cap(_) | Ty::Caps);
        if (cap(from) || cap(to)) && from != to && from != Ty::Never {
            let msg = format!("cannot cast {} to {}", self.tn(from), self.tn(to));
            self.diags
                .push(Diagnostic::error("E0401", msg, span(e)).with_note(
                    "a capability is not data: no cast makes one or turns one into \
another type (spec §10)",
                ));
            return if cap(to) { Ty::Unknown } else { to };
        }
        // `f32` is a number that is not typed yet.
        let convertible = match to {
            Ty::Int(_) | Ty::F64 | Ty::Bool | Ty::Char | Ty::Distinct(..) => true,
            Ty::Unknown => resolved.is_some() || target.is_none(),
            _ => false,
        };
        if !convertible {
            // A target that names nothing is reported as such.
            if !target_reported && !matches!(named, Some(Named::Unresolved)) {
                self.invalid_cast(e, None, from, to, target.as_ref());
            }
            return Ty::Unknown;
        }
        // Some values have no type of their own: find what is known of them.
        if let Some(v) = value.as_ref().filter(|_| from == Ty::Unknown) {
            let v = crate::moves::strip_parens(v);
            match self.untyped_source(&v) {
                Ok(known) => from = known,
                Err(what) => {
                    if !operand_reported {
                        self.invalid_cast(e, what, from, to, target.as_ref());
                    }
                    return Ty::Unknown;
                }
            }
        }
        // A reference to an integer is read as the integer.
        if let integer @ (Ty::Int(_) | Ty::Distinct(..)) = self.deref_ty(from) {
            from = integer;
        }
        if matches!(from, Ty::Distinct(..)) || matches!(kind, Ty::Distinct(..)) {
            let literal = value.as_ref().and_then(|v| {
                mobius_syntax::integer_literal(v).map(|(negative, token)| (v, negative, token))
            });
            match (from, kind, literal) {
                (Ty::IntLit, Ty::Distinct(_, i), Some((value, negative, token))) => {
                    if !int_value(token.text())
                        .is_some_and(|v| self.check_literal_range(i, value, negative, v))
                    {
                        return Ty::Unknown;
                    }
                }
                (Ty::Int(i), Ty::Distinct(_, j), _) | (Ty::Distinct(_, i), Ty::Int(j), _)
                    if i == j => {}
                (Ty::Never, _, _) => return Ty::Never,
                (_, Ty::Unknown | Ty::Ref(_), _) => return Ty::Unknown,
                (Ty::Unknown | Ty::Ref(_), _, _) if operand_reported || value.is_none() => {
                    return Ty::Unknown;
                }
                _ => {
                    self.diags.push(
                        Diagnostic::error(
                            "E0401",
                            format!("cannot cast {} to {}", self.tn(from), self.tn(kind)),
                            span(e),
                        )
                        .with_note(
                            "a distinct type converts only to or from its underlying integer type",
                        ),
                    );
                    return Ty::Unknown;
                }
            }
            return to;
        }
        // A reference to a number is read as the number.
        let mut source = from;
        while let Ty::Ref(_) = source {
            source = self.deref_ty(source);
        }
        // `bool` and `char` are not numbers: each converts only to itself.
        let valid = match source {
            Ty::Unknown | Ty::Never => true,
            Ty::Distinct(_, i) => kind == Ty::Int(i),
            Ty::Bool | Ty::Char => source == kind,
            Ty::Int(_) | Ty::IntLit | Ty::F64 => !matches!(kind, Ty::Bool | Ty::Char),
            _ => false,
        };
        if !valid {
            self.invalid_cast(e, None, from, to, target.as_ref());
            return Ty::Unknown;
        }
        to
    }

    /// What is known of the source `v` of a cast, which has no type: the
    /// type to judge it by, `Unknown` to accept it, or `Err` with what to
    /// call it when it is something other than a number.
    fn untyped_source(&mut self, v: &SyntaxNode) -> Result<Ty, Option<&'static str>> {
        if let Some(named) = self.self_value(v) {
            return match named {
                Named::Scalar(t) => Ok(t),
                Named::Other => Err(Some("Self")),
                Named::Unresolved => Ok(Ty::Unknown),
            };
        }
        let payload = single_ident(v)
            .filter(|_| v.kind() == K::PATH_EXPR)
            .and_then(|name| self.lookup(name.text()))
            .and_then(|local| {
                let borrowed = local.borrowed_option_payload.as_ref().map(|p| p.0);
                borrowed.or(local.option_payload_reference.as_ref().map(|p| p.0))
            })
            .map(Ty::Struct);
        if let Some(pointee) =
            payload.or_else(|| self.noncopy_reference_pointees.get(&span(v)).copied())
        {
            return Ok(pointee);
        }
        let written = self
            .written_pointee(v)
            .map(|(access, pointee, node)| (access, pointee, node.clone()));
        if let Some((access, pointee, node)) = written {
            match self.named(&node, true) {
                Named::Scalar(t) => return Ok(t),
                _ if pointee != Ty::Unknown => {
                    return Ok(self.ref_of(access == BorrowAccess::Exclusive, pointee));
                }
                Named::Other => return Err(Some("a reference")),
                Named::Unresolved => return Ok(Ty::Unknown),
            }
        }
        // A borrow of something that is not copied, such as a list.
        if let Some(pointee) = self.ownership_of(v).value.pointee() {
            return Ok(pointee);
        }
        let mut results = Vec::new();
        tails(v, &mut results);
        let tuple = results.iter().any(|r| {
            let r = Self::ungroup_expr(r);
            self.tuple_values.contains(&span(&r))
        });
        if tuple || self.returns_trait_self(v) {
            return Err(None);
        }
        Ok(Ty::Unknown)
    }

    /// Whether `call` is `self.m()` in a trait whose `m` returns `Self`,
    /// by value or by reference: the implementing type is not known there.
    fn returns_trait_self(&self, call: &SyntaxNode) -> bool {
        let Some(callee) = child(call, K::FIELD_EXPR).filter(|_| call.kind() == K::CALL_EXPR)
        else {
            return false;
        };
        let on_self = callee
            .children()
            .find(|c| is_expr(c.kind()))
            .is_some_and(|r| is_self(&crate::moves::strip_parens(&r)));
        let Some(method) = first_token(&callee, K::IDENT).filter(|_| on_self) else {
            return false;
        };
        call.ancestors()
            .find(|n| matches!(n.kind(), K::IMPL_DECL | K::TRAIT_DECL))
            .filter(|owner| owner.kind() == K::TRAIT_DECL)
            .and_then(|owner| child(&owner, K::ITEM_LIST))
            .and_then(|list| {
                list.children()
                    .find(|f| first_token(f, K::IDENT).is_some_and(|n| n.text() == method.text()))
            })
            .and_then(|f| ret_type(&f))
            .is_some_and(|t| {
                let t = t.text().to_string();
                let t = t.trim_start_matches('&').trim_start();
                t.strip_prefix("mut ").unwrap_or(t).trim() == "Self"
            })
    }

    /// The access, pointee and written type of the `&T` that `value`'s
    /// name was declared with, or that `name!` unwraps from an `Option`.
    fn written_pointee(&self, value: &SyntaxNode) -> Option<(BorrowAccess, Ty, &SyntaxNode)> {
        let unwrap = value.kind() == K::UNWRAP_EXPR;
        let name = if unwrap {
            crate::moves::strip_parens(&value.children().find(|c| is_expr(c.kind()))?)
        } else {
            value.clone()
        };
        if name.kind() != K::PATH_EXPR {
            return None;
        }
        let local = self.lookup(single_ident(&name)?.text())?;
        let expectation = match &local.reference_expectation {
            Some(ReferenceExpectation::Option(item)) if unwrap => item,
            Some(expectation) if !unwrap => expectation,
            _ => return None,
        };
        match expectation {
            ReferenceExpectation::Direct {
                node: Some(node),
                target: Some((access, pointee)),
                ..
            } => Some((*access, *pointee, node)),
            _ => None,
        }
    }

    /// For `self` in a trait or impl: what the implementing type is.
    fn self_value(&mut self, value: &SyntaxNode) -> Option<Named> {
        if !is_self(value) {
            return None;
        }
        let owner = value
            .ancestors()
            .find(|n| matches!(n.kind(), K::IMPL_DECL | K::TRAIT_DECL))?;
        Some(match implementing_type(&owner) {
            Some(t) => self.named(&t, true),
            None => Named::Other,
        })
    }

    fn invalid_cast(
        &mut self,
        e: &SyntaxNode,
        source: Option<&str>,
        from: Ty,
        to: Ty,
        target: Option<&SyntaxNode>,
    ) {
        let to = match target {
            Some(t) if to == Ty::Unknown => cut_type_name(t.text().to_string().trim().to_string()),
            _ => self.tn(to),
        };
        let from = match (source, from) {
            (Some(source), _) => source.to_string(),
            (None, Ty::Unknown) => "a value".to_string(),
            (None, from) => self.tn(from),
        };
        let msg = format!("cannot cast {from} to {to}");
        self.diags
            .push(Diagnostic::error("E0401", msg, span(e)).with_note(
                "`as` converts a number to a number, or between a distinct type and its \
underlying integer type (spec §4.2)",
            ));
    }

    /// What the written type `t` stands for, through parentheses, aliases
    /// (plain, generic or refined) and `Self`. For a cast source, also
    /// follows references. Reports nothing.
    fn named(&mut self, t: &SyntaxNode, source: bool) -> Named {
        let mut t = t.clone();
        let mut scope = self.scope_mod();
        // The parameters of each generic alias entered, with their
        // arguments and where those are written. An argument is followed
        // only when the alias stands for it.
        let mut frames: Vec<(HashMap<String, SyntaxNode>, usize, Option<usize>)> = Vec::new();
        let mut frame = None;
        for _ in 0..128 {
            match t.kind() {
                K::TUPLE_TYPE => {
                    let inner = Self::ungroup_union_payload(t.clone());
                    if inner == t {
                        return Named::Other;
                    }
                    t = inner;
                    continue;
                }
                K::REF_TYPE if source => {
                    match t.children().find(|c| c.kind().is_type()) {
                        Some(inner) if inner.text().to_string().trim() != "str" => t = inner,
                        _ => return Named::Other,
                    }
                    continue;
                }
                K::PATH_TYPE => {}
                _ => return Named::Other,
            }
            let Some(path) = child(&t, K::PATH) else {
                return Named::Other;
            };
            if first_token(&path, K::SELF_TYPE_KW).is_some() {
                if !source && !path_idents(&t).is_empty() {
                    return Named::Other;
                }
                let implementing = self
                    .pkg
                    .origin(&t)
                    .ancestors()
                    .find(|n| matches!(n.kind(), K::IMPL_DECL | K::TRAIT_DECL))
                    .and_then(|owner| implementing_type(&owner));
                let Some(implementing) = implementing else {
                    return Named::Other;
                };
                (t, frame) = (implementing, None);
                continue;
            }
            let parts: Vec<String> = path_idents(&t)
                .iter()
                .map(|i| i.text().to_string())
                .collect();
            let (module, name) = match parts.as_slice() {
                [name] => {
                    if let Some(i) = frame {
                        let (args, from, parent): &(HashMap<_, SyntaxNode>, _, _) = &frames[i];
                        if let Some(arg) = args.get(name) {
                            (t, scope, frame) = (arg.clone(), *from, *parent);
                            continue;
                        }
                    }
                    if let Some(bound) = self.bound_name(&t, name) {
                        return Named::of(bound);
                    }
                    (scope, name)
                }
                [head, name] => match self.pkg.mods[scope].aliases.get(head) {
                    Some(&module) => (module, name),
                    // A std module's types are not numbers.
                    None if self.std_alias_in(scope, head).is_some() => return Named::Other,
                    // The type name is known, but its member cannot be a cast target.
                    None if !source
                        && head != "prev"
                        && (self.known_type_name(&t, head) || declared_locally(&t, head)) =>
                    {
                        return Named::Other;
                    }
                    None => return Named::Unresolved,
                },
                _ => match self.pkg.member(scope, &parts.join(".")) {
                    Some((module, _)) => (module, &parts[parts.len() - 1]),
                    None => return Named::Other,
                },
            };
            if name == "f32" {
                return Named::Scalar(Ty::Unknown);
            }
            if let Some(ty) = prim(name) {
                return Named::of(ty);
            }
            if let Some((target, module)) = self.alias_named(&t, &parts.join("."), scope) {
                let params = target.parent().map_or_else(Vec::new, |p| own_generics(&p));
                if !params.is_empty() {
                    let args = child(&t, K::GENERIC_ARGS)
                        .into_iter()
                        .flat_map(|g| g.children())
                        .filter(|c| c.kind().is_type());
                    frames.push((params.into_iter().zip(args).collect(), scope, frame));
                    frame = Some(frames.len() - 1);
                } else {
                    frame = None;
                }
                (t, scope) = (target, module);
                continue;
            }
            if let Some(&ty) = self.distinct_types.get(&self.qualify(module, name)) {
                return Named::Scalar(ty);
            }
            let declared = self.pkg.item(module, name).is_some()
                || parts.len() == 1
                    && (from_alias(&t)
                        || self.known_type_name(&t, name)
                        || declared_locally(&t, name));
            return if declared {
                Named::Other
            } else {
                Named::Unresolved
            };
        }
        Named::Other
    }

    /// The number, `bool` or `char` that a type path names, directly or
    /// through aliases. `f32` is not typed yet, so it gives `Unknown`.
    fn scalar_named(&self, path: &[String]) -> Option<Ty> {
        let mut path = path.to_vec();
        let mut scope = self.scope_mod();
        for _ in 0..=33 {
            let (module, name) = match path.as_slice() {
                [name] => (scope, name),
                [alias, name] => (*self.pkg.mods[scope].aliases.get(alias)?, name),
                [.., name] => (self.pkg.member(scope, &path.join("."))?.0, name),
                [] => return None,
            };
            if name == "f32" {
                return Some(Ty::Unknown);
            }
            if let Some(ty @ (Ty::Int(_) | Ty::F64 | Ty::Bool | Ty::Char)) = prim(name) {
                return Some(ty);
            }
            let next = self.transparent_aliases.get(&self.qualify(module, name))?;
            if next.kind() != K::PATH_TYPE {
                return None;
            }
            path = path_idents(next)
                .iter()
                .map(|i| i.text().to_string())
                .collect();
            scope = module;
        }
        None
    }

    /// `alias.member` for an import of std module `m` used as a value. The
    /// std I/O modules (§18) export only types, so a member that is not one
    /// of them is E0308 and a capability type used as a value is E1001;
    /// other std modules are not typed yet.
    fn std_member(&mut self, m: &str, e: &SyntaxNode) {
        let Some(members) = std_io_members(m) else {
            return;
        };
        let Some(tok) = first_token(e, K::IDENT) else {
            return;
        };
        let name = tok.text();
        if AUTHORITY_TYPES.contains(&name) && members.contains(&name) {
            self.forged(name, &tok);
            return;
        }
        if members.contains(&name) {
            return;
        }
        let cap = Cap::ALL
            .into_iter()
            .find(|c| c.module() == m)
            .unwrap_or(Cap::Fs);
        let d = Diagnostic::error(
            "E0308",
            format!("cannot find `{name}` in `std.{m}`"),
            tspan(&tok),
        )
        .with_note(format!(
            "`std.{m}` has no free functions; its I/O is reached through a capability value, \
such as a parameter `{0}: {1}` called as `{0}.{name}(...)` (spec §10, §18)",
            cap.field(),
            cap.name()
        ));
        if self.reported.insert(("E0308", tspan(&tok))) {
            self.diags.push(d);
        }
    }

    fn method_visible(&mut self, owner: &str, tok: &SyntaxToken) -> bool {
        if let Some(&MethodDecl { module, vis, .. }) = self
            .method_vis
            .get(&(owner.to_string(), tok.text().to_string()))
        {
            if !self.pkg.visible(self.me, module, vis) {
                self.diags.push(
                    Diagnostic::error(
                        "E1505",
                        format!("method `{}` of `{owner}` is not visible here", tok.text()),
                        tspan(tok),
                    )
                    .with_note(self.pkg.hidden_note(module, vis)),
                );
                return false;
            }
        }
        true
    }

    /// E1505 for a field or method of struct `id` hidden from here.
    fn member_visible(&mut self, id: u32, tok: &SyntaxToken, callee: bool) -> bool {
        if callee && !self.method_visible(&self.structs[id as usize].name.clone(), tok) {
            return false;
        }
        let def = &self.structs[id as usize];
        if let Some(f) = def.fields.iter().find(|f| f.name == tok.text()) {
            if !self.pkg.visible(self.me, def.module, f.vis) {
                let d = Diagnostic::error(
                    "E1505",
                    format!("field `{}` of `{}` is not visible here", f.name, def.name),
                    tspan(tok),
                )
                .with_note(self.pkg.hidden_note(def.module, f.vis));
                self.diags.push(d);
                return false;
            }
        }
        true
    }

    /// With the receiver's type unknown: E1505 when `tok` names a field or
    /// method hidden from here on a struct of another module and visible on
    /// no struct this module can see.
    fn member_visible_by_name(&mut self, tok: &SyntaxToken) -> bool {
        let n = tok.text();
        let mut hidden: Option<(String, usize, Vis)> = None;
        let mut names: Vec<String> = Vec::new();
        for def in &self.structs {
            let mut found = def
                .fields
                .iter()
                .filter(|f| f.name == n)
                .map(|f| (def.module, f.vis))
                .collect::<Vec<_>>();
            if let Some(method) = self.method_vis.get(&(def.name.clone(), n.to_string())) {
                found.push((method.module, method.vis));
            }
            for (m, vis) in found {
                if !self.pkg.visible(self.me, m, vis) {
                    if hidden.is_none() {
                        hidden = Some((def.name.clone(), m, vis));
                    }
                    if !names.contains(&def.name) {
                        names.push(def.name.clone());
                    }
                }
            }
        }
        // Strict: one candidate that hides the member is enough. Another
        // struct with a visible member of the same name must not unlock it
        // (declaring `struct Dummy { secret: i64 }` would).
        if let Some((_, m, vis)) = hidden {
            let d = Diagnostic::error(
                "E1505",
                format!(
                    "`{n}` is not visible here: it is hidden on {}",
                    names
                        .iter()
                        .map(|x| format!("`{x}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                tspan(tok),
            )
            .with_note(self.pkg.hidden_note(m, vis))
            .with_note("the receiver's type is not known here, and a struct of another module hides this member; annotate the binding with its type (`let p: m.P = ...`) so the member is checked on that type");
            self.diags.push(d);
            return false;
        }
        true
    }

    /// The struct a receiver names through its written type: a parameter
    /// declared `p: &m.P`, `p: &mut m.P` or `p: m.P`.
    fn written_struct(&mut self, recv: &SyntaxNode) -> Option<u32> {
        let name = single_ident(recv)?;
        self.lookup(name.text())?;
        let f = recv
            .ancestors()
            .find(|a| matches!(a.kind(), K::FN_DECL | K::LAMBDA))?;
        if f.kind() != K::FN_DECL {
            return None;
        }
        // Rebound in the body: the parameter's type may not apply.
        let binds = f
            .descendants()
            .filter(|d| d.kind() == K::IDENT_PAT)
            .filter(|d| first_token(d, K::IDENT).is_some_and(|t| t.text() == name.text()))
            .count();
        if binds != 1 {
            return None;
        }
        let list = child(&f, K::PARAM_LIST)?;
        let p = list.children().filter(|p| p.kind() == K::PARAM).find(|p| {
            child(p, K::IDENT_PAT)
                .and_then(|i| first_token(&i, K::IDENT))
                .is_some_and(|t| t.text() == name.text())
        })?;
        let mut t = p.children().find(|c| c.kind().is_type())?;
        while t.kind() == K::REF_TYPE {
            t = t.children().find(|c| c.kind().is_type())?;
        }
        match self.lower(&t) {
            Ty::Struct(id) => Some(id),
            _ => None,
        }
    }

    fn hint_of_ty(&self, t: Ty) -> Hint {
        match t {
            Ty::Struct(id) => Hint::Struct(id),
            // A package enum may have methods of any name: not std.
            Ty::Unknown | Ty::Ref(_) | Ty::Never | Ty::Enum(_) | Ty::Param(_) => Hint::None,
            // `String` is std only while no package item takes the name.
            Ty::String | Ty::Str if self.items.contains_key("String") => Hint::None,
            Ty::String | Ty::Str => Hint::Str,
            _ => Hint::Std,
        }
    }

    fn coll(&mut self, elem: Hint) -> Hint {
        let i = match self.hint_elems.iter().position(|&h| h == elem) {
            Some(i) => i,
            None => {
                self.hint_elems.push(elem);
                self.hint_elems.len() - 1
            }
        };
        Hint::Coll(i as u32)
    }

    /// The hint of a written type, through `&`/`&mut`.
    fn type_hints(&mut self, t: &SyntaxNode) -> Hint {
        let mut t = t.clone();
        while t.kind() == K::REF_TYPE {
            match t.children().find(|c| c.kind().is_type()) {
                Some(i) => t = i,
                None => return Hint::None,
            }
        }
        // A std hint only for the real std types: a name that resolves to
        // a package item (a struct `Map`, an alias), an import or a generic
        // parameter never gets one.
        if t.kind() == K::PATH_TYPE {
            let base = child(&t, K::PATH).map_or_else(String::new, |p| p.text().to_string());
            let base = base.split('<').next().unwrap_or("").trim().to_string();
            let key = self.canon(&base);
            if key.contains('.') || self.items.contains_key(&key) || generic_in_scope(&t, &key) {
                return match self.lower(&t) {
                    Ty::Struct(id) => Hint::Struct(id),
                    _ => Hint::None,
                };
            }
        }
        let elem = match t.kind() {
            K::SLICE_TYPE | K::ARRAY_TYPE => t
                .children()
                .find(|c| c.kind().is_type())
                .map(|i| self.type_hints(&i)),
            K::PATH_TYPE => {
                let base = child(&t, K::PATH).map(|p| p.text().to_string());
                let args = t
                    .descendants()
                    .find(|d| d.kind() == K::GENERIC_ARGS)
                    .map(|g| {
                        g.children()
                            .filter(|c| c.kind().is_type())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                match base
                    .as_deref()
                    .map(|b| b.split('<').next().unwrap_or("").trim())
                {
                    Some("List" | "Set" | "Iter") if args.len() == 1 => {
                        Some(self.type_hints(&args[0]))
                    }
                    Some("Map") if args.len() == 2 => return Hint::Map,
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(e) = elem {
            return self.coll(e);
        }
        let ty = self.lower(&t);
        self.hint_of_ty(ty)
    }

    /// What an expression holds or borrows, for receivers of unknown type.
    fn expr_hint(&self, e: &SyntaxNode) -> Hint {
        let e = Self::ungroup_expr(e);
        if let Some(t) = single_ident(&e) {
            if let Some(l) = self.lookup(t.text()) {
                // Resolved locals carry receiver identity in their type.
                // Hints remain only for constructs outside the typed subset.
                if !l.ty.is_opaque() {
                    return self.hint_of_ty(l.ty);
                }
                return l.hint;
            }
        }
        if e.kind() == K::PREFIX_EXPR
            && (first_token(&e, K::AMP).is_some() || first_token(&e, K::AMP_MUT).is_some())
        {
            if let Some(i) = e.children().find(|c| is_expr(c.kind())) {
                return self.expr_hint(&i);
            }
        }
        if e.kind() == K::LITERAL && first_token(&e, K::STRING).is_some() {
            return Hint::Str;
        }
        // `w.names`: the field's written type on a known struct.
        if e.kind() == K::FIELD_EXPR {
            if let (Some(r), Some(tok)) = (
                e.children().find(|c| is_expr(c.kind())),
                first_token(&e, K::IDENT),
            ) {
                if let Hint::Struct(id) = self.expr_hint(&r) {
                    if let Some(f) = self.structs[id as usize]
                        .fields
                        .iter()
                        .find(|f| f.name == tok.text())
                    {
                        if f.hint != Hint::None {
                            return f.hint;
                        }
                    }
                }
            }
        }
        // `xs.iter()`, `text.lines()`, `s.toString()`: std method results.
        if e.kind() == K::CALL_EXPR {
            if let Some(&ty) = self.checked_method_results.get(&span(&e)) {
                return self.hint_of_ty(ty);
            }
            if let Some(h) = self.method_result_hint(&e) {
                return h;
            }
        }
        match self.expr_owner.get(&span(&e)) {
            Some(Owner::Named(n)) => self
                .struct_ids
                .get(n)
                .map_or(Hint::None, |&id| Hint::Struct(id)),
            Some(Owner::Std) if !self.items.contains_key("String") => Hint::Std,
            Some(Owner::Cap) => Hint::Std,
            _ => Hint::None,
        }
    }

    /// The hint of a std method call's result, from its receiver.
    fn method_result_hint(&self, e: &SyntaxNode) -> Option<Hint> {
        let callee = e.children().find(|c| is_expr(c.kind()))?;
        if callee.kind() != K::FIELD_EXPR {
            return None;
        }
        let recv = Self::ungroup_expr(&callee.children().find(|c| is_expr(c.kind()))?);
        if single_ident(&recv).is_some_and(|h| {
            self.module_alias(h.text()).is_some() || self.std_alias(h.text()).is_some()
        }) || self.param_values.contains_key(&span(&recv))
        {
            return None;
        }
        let m = first_token(&callee, K::IDENT)?;
        let m = m.text();
        let rh = self.expr_hint(&recv);
        if m == "clone" && rh != Hint::Map {
            if let Hint::Struct(id) = rh {
                if self.user_method(id, m).is_some() {
                    return None;
                }
            }
            return Some(rh);
        }
        // A package type may declare a method of any name: a std result
        // applies to a known std receiver, or to an unknown one only when
        // no package type declares a method of that name.
        let declared = self.method_vis.keys().any(|(_, x)| x == m);
        match rh {
            Hint::Struct(_) => None,
            Hint::None => (!declared && matches!(m, "toString" | "len" | "count" | "isEmpty"))
                .then_some(Hint::Std),
            Hint::Map => None,
            Hint::Coll(_) if stdlib::keeps_elements(m) => Some(rh),
            Hint::Str => match stdlib::string_items(m) {
                Some(depth) => Some(Hint::Coll(depth)),
                None if stdlib::gives_string(m) => Some(Hint::Str),
                None => stdlib::gives_std_value(m).then_some(Hint::Std),
            },
            Hint::Coll(_) | Hint::Std => stdlib::gives_std_value(m).then_some(Hint::Std),
        }
    }

    /// The hint of the elements an expression iterates over.
    fn expr_elem(&self, e: &SyntaxNode) -> Hint {
        match e.kind() {
            K::RANGE_EXPR => Hint::Std,
            K::PAREN_EXPR => e
                .children()
                .find(|c| is_expr(c.kind()))
                .map_or(Hint::None, |i| self.expr_elem(&i)),
            K::PREFIX_EXPR => e
                .children()
                .find(|c| is_expr(c.kind()))
                .map_or(Hint::None, |i| self.expr_elem(&i)),
            K::LIST_EXPR => e
                .children()
                .find(|c| is_expr(c.kind()))
                .map_or(Hint::None, |i| self.expr_hint(&i)),
            // A map iterates over pairs, which are not hinted.
            _ => match self.expr_hint(e) {
                Hint::Coll(i) => self.hint_elems[i as usize],
                _ => Hint::None,
            },
        }
    }

    /// `Set.Case` naming a unit case of error set `Set`: a value of the set.
    fn error_case_value(&mut self, recv: &SyntaxNode, e: &SyntaxNode) -> Option<Ty> {
        let set = single_ident(recv)?;
        if self.lookup(set.text()).is_some() {
            return None;
        }
        let id = self.enum_ids.get(set.text()).copied().or_else(|| {
            let name = self.alias_head(recv, set.text())?;
            self.enum_ids.get(&name).copied()
        })?;
        if !self.enums[id as usize].error_set {
            return None;
        }
        let tok = first_token(e, K::IDENT)?;
        let c = self.case_index(id, tok.text())?;
        self.enums[id as usize].cases[c]
            .payload
            .is_empty()
            .then_some(Ty::Enum(id))
    }

    fn suggest(&self, name: &str) -> Option<String> {
        let (builtin, ambient) = (stdlib::names("Builtin"), stdlib::names("Ambient"));
        let candidates = self
            .scopes
            .iter()
            .flat_map(|s| s.keys())
            .chain(self.items.keys().filter(|k| !k.contains('.')))
            .map(String::as_str)
            .chain(builtin.iter().chain(&ambient).map(String::as_str));
        closest(name, candidates)
    }

    fn prefix(&mut self, e: &SyntaxNode) -> Ty {
        let Some(inner) = e.children().find(|c| is_expr(c.kind())) else {
            return Ty::Unknown;
        };
        let t = self.expr(&inner);
        let tuple = match self.iterator_value(&inner) {
            Some(IteratorValue::Item(item @ IteratorItem::Tuple(..))) => Some(item),
            _ => self
                .indexed_tuple_items
                .get(&span(&Self::ungroup_expr(&inner)))
                .copied(),
        };
        if let (Some(access), Some(IteratorItem::Tuple(id, previous))) = (ref_access(e), tuple) {
            let access = if previous == Some(BorrowAccess::Shared) {
                BorrowAccess::Shared
            } else {
                access
            };
            self.iterator_values.insert(
                span(e),
                IteratorValue::Item(IteratorItem::Tuple(id, Some(access))),
            );
        }
        if first_token(e, K::TRY_KW).is_some() {
            self.try_expr(e, t)
        } else if first_token(e, K::BANG).is_some() {
            self.expect(Ty::Bool, t, &inner);
            Ty::Bool
        } else if first_token(e, K::MINUS).is_some() {
            match t {
                Ty::Int(i) if !i.signed() => {
                    self.diags.push(Diagnostic::error(
                        "E0401",
                        format!("mismatched types: cannot negate unsigned {}", i.name()),
                        span(e),
                    ));
                    t
                }
                Ty::Int(_) | Ty::IntLit | Ty::F64 | Ty::Unknown | Ty::Ref(_) => t,
                _ => {
                    self.expect(Ty::IntLit, t, &inner);
                    Ty::Unknown
                }
            }
        } else if first_token(e, K::TILDE).is_some() && matches!(t, Ty::Distinct(..)) {
            self.expect(Ty::IntLit, t, &inner);
            Ty::Unknown
        } else if first_token(e, K::AMP).is_some() {
            let pointee = self
                .scalar_referents
                .get(&span(&Self::ungroup_expr(&inner)))
                .copied()
                .unwrap_or(t);
            self.shared_pointees.insert(span(e), pointee.erased());
            self.borrow_ty(false, pointee, &inner)
        } else if first_token(e, K::AMP_MUT).is_some() {
            let pointee = self
                .scalar_referents
                .get(&span(&Self::ungroup_expr(&inner)))
                .copied()
                .unwrap_or(t);
            self.exclusive_pointees.insert(span(e), pointee.erased());
            self.borrow_ty(true, pointee, &inner)
        } else {
            Ty::Unknown
        }
    }

    fn binary(&mut self, e: &SyntaxNode) -> Ty {
        let ops: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
        let [l, r] = ops.as_slice() else {
            self.walk(e);
            return Ty::Unknown;
        };
        let Some(op) = e
            .children_with_tokens()
            .filter_map(|x| x.into_token())
            .find(|t| !t.kind().is_trivia())
        else {
            return Ty::Unknown;
        };
        if op.kind() == K::PIPE_GT {
            // `x |> f(a)` may name a method or std function of `x` (§2.1),
            // which method resolution (a later slice) looks up; only the
            // arguments are resolved here.
            if self.piped_case(l, r) {
                return Ty::Unknown;
            }
            self.pipe(e, l, r);
            return Ty::Unknown;
        }
        // `o == None`: a bare generic case takes the other operand's type.
        let (lt, rt) = if self.defers(l) && !self.defers(r) {
            let rt = self.expr(r);
            (self.deferred(l, rt), rt)
        } else if self.defers(r) {
            let lt = self.expr(l);
            let w = if self.defers(l) { Ty::Unknown } else { lt };
            (lt, self.deferred(r, w))
        } else if matches!(op.text(), "==" | "!=") && self.calls_case_name(l) {
            let rt = self.expr(r);
            (self.expr_for_case(l, rt), rt)
        } else if matches!(op.text(), "==" | "!=") {
            let lt = self.expr(l);
            (lt, self.expr_for_case(r, lt))
        } else {
            (self.expr(l), self.expr(r))
        };
        let optext = op.text().to_string();
        if let Some((ty, operand)) = [(lt, l), (rt, r)]
            .into_iter()
            .find(|(t, _)| matches!(t, Ty::Distinct(..)))
        {
            self.diags.push(Diagnostic::error(
                "E0401",
                format!("operator `{optext}` is not defined for {}", self.tn(ty)),
                span(operand),
            ));
            return Ty::Unknown;
        }
        match optext.as_str() {
            "&&" | "||" => {
                self.expect(Ty::Bool, lt, l);
                self.expect(Ty::Bool, rt, r);
                Ty::Bool
            }
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                if join(lt, rt).is_none() {
                    self.mismatch_operands(lt, rt, r);
                }
                Ty::Bool
            }
            "+" | "-" | "*" | "/" if matches!((lt, rt), (Ty::F64, Ty::List(_))) => {
                self.type_mismatch(Ty::F64, rt, r);
                Ty::Unknown
            }
            "+" | "-" | "*" | "/" if matches!((lt, rt), (Ty::List(_), Ty::F64)) => {
                self.type_mismatch(Ty::F64, lt, l);
                Ty::Unknown
            }
            "+" | "-" | "*" | "/" if matches!(lt, Ty::F64) || matches!(rt, Ty::F64) => {
                match join(lt, rt) {
                    Some(t) => t,
                    None => {
                        self.mismatch_operands(lt, rt, r);
                        Ty::Unknown
                    }
                }
            }
            "+" | "-" | "*" | "/" | "%" | "+%" | "-%" | "*%" | "&" | "|" | "^" | "<<" | ">>" => {
                for (t, n) in [(lt, l), (rt, r)] {
                    if !t.is_int() && !matches!(t, Ty::Unknown | Ty::Ref(_) | Ty::Never) {
                        let mut d = Diagnostic::error(
                            "E0401",
                            format!(
                                "mismatched types: `{optext}` needs integers, found {}",
                                self.tn(t)
                            ),
                            span(n),
                        );
                        if optext == "+" && matches!(t, Ty::Str | Ty::String) {
                            d = d.with_note(
                                "`+` is not defined on strings; use a template \"${a}${b}\" (spec §4.3)",
                            );
                        }
                        self.diags.push(d);
                        return Ty::Unknown;
                    }
                }
                match join(lt, rt) {
                    Some(t) => t,
                    None => {
                        self.mismatch_operands(lt, rt, r);
                        Ty::Unknown
                    }
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn mismatch_operands(&mut self, lt: Ty, rt: Ty, r: &SyntaxNode) {
        self.expect(lt, rt, r);
    }

    fn loop_expr(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        self.breaks.push(Vec::new());
        self.walk(e);
        let vals = self.breaks.pop().unwrap_or_default();
        self.check_loop_body(e);
        if matches!(want, Ty::Union(_)) {
            let mut result = Ty::Never;
            for (exit, site) in &vals {
                if *exit != Ty::Never {
                    self.expect(want, *exit, site);
                    result = want;
                }
            }
            return result;
        }
        self.declared_results.remove(&span(e));
        if vals.iter().all(|(t, _)| *t != Ty::Void) {
            let values: Vec<_> = vals.iter().map(|(_, v)| v.clone()).collect();
            let shared = self.shared_type(&values);
            self.declared_results.insert(span(e), shared);
        }
        self.note_branches(e, &vals);
        let mut ty = Ty::Never;
        let mut known = Ty::Never;
        for (t, v) in &vals {
            match self.join_branch_value(&mut known, ty, *t) {
                Ok(joined) => ty = joined,
                Err(earlier) => {
                    let msg = format!(
                        "mismatched types: `break` values are {} and {}",
                        self.tn(earlier),
                        self.tn(*t)
                    );
                    self.diags.push(Diagnostic::error("E0401", msg, span(v)));
                    return Ty::Unknown;
                }
            }
        }
        ty
    }

    fn if_expr(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        if let Some(cond) = child(e, K::LET_COND) {
            self.if_let(e, &cond);
            return Ty::Unknown;
        }
        let parts: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
        let Some(cond) = parts.first() else {
            return Ty::Unknown;
        };
        self.expr(cond);
        // With no expected type, a bare `None` branch takes the other's type.
        let (then, els) = match (parts.get(1), parts.get(2)) {
            (Some(t), Some(b)) if want.is_opaque() && self.defers(t) && !self.defers(b) => {
                let et = self.expr(b);
                (Some(self.deferred(t, et)), Some((et, b.clone())))
            }
            (Some(t), Some(b)) if want.is_opaque() && self.defers(b) => {
                let tt = self.expr_as(t, want);
                let w = if self.defers(t) { Ty::Unknown } else { tt };
                (Some(tt), Some((self.deferred(b, w), b.clone())))
            }
            (t, b) => (
                t.map(|t| self.expr_as(t, want)),
                b.map(|b| (self.expr_as(b, want), b.clone())),
            ),
        };
        if let (Some(t), Some((et, eb))) = (then, &els) {
            self.note_branches(e, &[(t, parts[1].clone()), (*et, eb.clone())]);
        }
        match (then, els) {
            (Some(t), Some((et, eb))) if matches!(want, Ty::Union(_)) => {
                self.expect_owned(want, t, &parts[1]);
                self.expect_owned(want, et, &eb);
                want
            }
            (Some(t), Some((et, eb))) => match self.join_branches(t, et, false) {
                Some(j) => j,
                None => {
                    self.type_mismatch(t, et, &eb);
                    Ty::Unknown
                }
            },
            _ => {
                if let Some(t) = parts.get(1) {
                    self.check_dropped(t);
                }
                Ty::Void
            }
        }
    }

    fn if_let(&mut self, e: &SyntaxNode, cond: &SyntaxNode) {
        self.loose += 1;
        let (ty, iterator, known) = self.pattern_scrutinee(cond);
        let payload = self
            .value_option_match_payload(cond)
            .or_else(|| self.borrowed_match_payload(cond));
        let held = self.scrutinee_payload(cond);
        let mut branches = e.children().filter(|c| is_expr(c.kind()));
        if let Some(success) = branches.next() {
            self.scopes.push(HashMap::new());
            if let Some(pat) = cond
                .children()
                .find(|c| !is_expr(c.kind()) && !c.kind().is_type())
            {
                self.declare_option_pattern(&pat, ty, payload, iterator);
                self.lower_pattern(&pat, known);
                self.declare_known(&pat, known);
                self.declare_payload(&pat, held);
            }
            self.expr(&success);
            self.scopes.pop();
            let failure = branches.next();
            match &failure {
                Some(failure) => {
                    self.expr(failure);
                }
                None => self.check_dropped(&success),
            }
        }
        self.loose -= 1;
    }

    /// `match`: bind each arm's pattern in its own scope and type its guard
    /// and body. On an enum scrutinee, also validate the patterns against the
    /// enum's cases (E0501), check exhaustiveness (E0501 with a fix inserting
    /// the missing arms) and flag arms that can never be reached (W0502).
    fn match_expr(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        let (scrut_ty, iterator, scrut_known) = self.pattern_scrutinee(e);
        let borrowed_payload = self
            .value_option_match_payload(e)
            .or_else(|| self.borrowed_match_payload(e));
        let held = self.scrutinee_payload(e);
        let enum_id = match scrut_ty {
            Ty::Enum(id) => Some(id),
            Ty::Union(u) => Some(self.union_enum(u)),
            _ => None,
        };
        let arms: Vec<SyntaxNode> = e.children().filter(|c| c.kind() == K::MATCH_ARM).collect();

        // With no expected type, arms that are a bare `None` are typed last,
        // expecting the first known type of the other arms.
        let late: Vec<bool> = arms
            .iter()
            .map(|a| {
                want.is_opaque()
                    && a.children()
                        .filter(|c| is_expr(c.kind()))
                        .last()
                        .is_some_and(|b| self.defers(&b))
            })
            .collect();
        let mut bodies: Vec<Option<(Ty, SyntaxNode)>> = vec![None; arms.len()];
        let mut first_known = Ty::Unknown;
        for pass in [false, true] {
            for (i, arm) in arms.iter().enumerate() {
                if late[i] != pass {
                    continue;
                }
                self.scopes.push(HashMap::new());
                if let Some(pat) = arm_pattern(arm) {
                    self.declare_option_pattern(&pat, scrut_ty, borrowed_payload, iterator);
                    self.declare_known(&pat, scrut_known);
                    self.declare_payload(&pat, held);
                }
                for c in arm.children() {
                    if c.kind() == K::MATCH_GUARD {
                        self.walk(&c);
                    } else if is_expr(c.kind()) {
                        let t = if pass {
                            self.deferred(&c, first_known)
                        } else {
                            self.expr_as(&c, want)
                        };
                        if first_known.is_opaque()
                            && !matches!(t, Ty::Unknown | Ty::Ref(_) | Ty::Never)
                        {
                            first_known = t;
                        }
                        bodies[i] = Some((t, c));
                    }
                }
                self.scopes.pop();
            }
        }
        let bodies: Vec<(Ty, SyntaxNode)> = bodies.into_iter().flatten().collect();
        let as_union = |this: &mut Self, bodies: &[(Ty, SyntaxNode)]| {
            for (t, b) in bodies {
                this.expect_owned(want, *t, b);
            }
            want
        };

        let Some(id) = enum_id else {
            if !self.covers_all(&arms, scrut_known) {
                self.open_matches.insert(span(e));
            }
            // Patterns must still fit a known scrutinee type: a case
            // pattern cannot match an integer.
            let mut patterns_valid = true;
            let mut rows = Vec::new();
            // A list, a slice and an array have one type here, so what slice
            // patterns leave out is not known. A struct or a tuple counts them.
            let ty = self.deref_ty(scrut_known);
            self.open_slices = !matches!(ty, Ty::Struct(_) | Ty::Tuple(_));
            for arm in &arms {
                let Some(p) = arm_pattern(arm) else { continue };
                let p = self.lower_pattern(&p, scrut_known);
                patterns_valid &= p.is_some();
                // A guarded arm may fail.
                rows.extend(
                    p.filter(|_| child(arm, K::MATCH_GUARD).is_none())
                        .map(|p| vec![p]),
                );
            }
            self.open_slices = false;
            if patterns_valid {
                self.note_branches(e, &bodies);
                if self.open_matches.contains(&span(e)) {
                    self.value_covered(e, &arms, &rows, scrut_known);
                }
            }
            if matches!(want, Ty::Union(_)) {
                let t = as_union(self, &bodies);
                let open = self.open_matches.contains(&span(e));
                return if open && self.never_unproven(want, Ty::Unknown) {
                    Ty::Unknown
                } else {
                    t
                };
            }
            let mut types: Vec<Ty> = bodies.iter().map(|b| b.0).collect();
            types.retain(|t| !matches!(t, Ty::Never | Ty::Unknown));
            types.dedup();
            // Values of two error sets are left to the place that takes them.
            let error_sets = types.len() > 1 && types.iter().all(|&t| self.is_error(t));
            if !patterns_valid || error_sets {
                return Ty::Unknown;
            }
            // When every arm diverges, the patterns may still leave a value out.
            return match self.join_match_bodies(&bodies) {
                Ty::Never => Ty::Unknown,
                t => t,
            };
        };
        if !self.match_cases(e, &arms, id) {
            // Don't report the arms' types on top of a broken pattern.
            return Ty::Unknown;
        }
        if matches!(want, Ty::Union(_)) {
            return as_union(self, &bodies);
        }
        self.note_branches(e, &bodies);
        self.join_match_bodies(&bodies)
    }

    /// Whether the arms of a match on a value that is not typed as an enum
    /// cover every value.
    fn covers_all(&mut self, arms: &[SyntaxNode], scrutinee: Ty) -> bool {
        let ty = match self.deref_ty(scrutinee) {
            Ty::Union(u) => Ty::Enum(self.union_enum(u)),
            ty => ty,
        };
        // The patterns are only read here, not reported on.
        let diags = std::mem::take(&mut self.diags);
        let mut rows = Vec::new();
        let mut cases = HashSet::new();
        // `ok(_)` and `error _`
        let mut union = [false; 2];
        for arm in arms {
            let Some(pat) = arm_pattern(arm).filter(|_| child(arm, K::MATCH_GUARD).is_none())
            else {
                continue;
            };
            let alts = if pat.kind() == K::OR_PAT {
                pat.children().collect()
            } else {
                vec![pat.clone()]
            };
            for alt in alts {
                let whole = case_fields(&alt).iter().all(|f| {
                    matches!(f.kind(), K::WILDCARD_PAT | K::REST_PAT)
                        || (f.kind() == K::IDENT_PAT && !names_capital(f))
                });
                if whole && matches!(alt.kind(), K::CASE_PAT | K::IDENT_PAT) {
                    cases.extend(case_name(&alt).map(|t| t.text().to_string()));
                }
            }
            if let (K::OK_PAT, [K::IDENT_PAT | K::WILDCARD_PAT]) = (
                pat.kind(),
                pat.children()
                    .map(|c| c.kind())
                    .collect::<Vec<_>>()
                    .as_slice(),
            ) {
                union[0] = true;
            }
            union[1] |= pat.kind() == K::ERROR_BIND_PAT;
            // Without the enum, a bare case name looks like a binding.
            let names_case = !matches!(ty, Ty::Enum(_))
                && pat
                    .descendants()
                    .any(|p| p.kind() == K::IDENT_PAT && names_capital(&p));
            if let Some(p) = self.lower_pattern(&pat, ty).filter(|_| !names_case) {
                rows.push(vec![p]);
            }
        }
        for d in std::mem::replace(&mut self.diags, diags) {
            self.reported.remove(&(d.code, d.span));
        }
        if ty.is_opaque() && (union == [true; 2] || self.covers_named_enums(&cases)) {
            return true;
        }
        let readings = self.readings(arms, ty, rows);
        let cover = Cover::new(self);
        readings.iter().all(|r| !cover.useful(r, &[Pat::Wild]))
    }

    /// Whether `cases` holds all cases of every enum that has one of them,
    /// so that a value of any of those enums is covered.
    fn covers_named_enums(&self, cases: &HashSet<String>) -> bool {
        let plain = self
            .enums
            .iter()
            .filter(|d| d.generic.is_none())
            .map(|d| d.cases.iter().map(|c| &c.name).collect::<Vec<_>>());
        let generic = self
            .generics
            .iter()
            .map(|d| d.cases.iter().map(|(n, _)| n).collect());
        let mut named = plain
            .chain(generic)
            .filter(|names| names.iter().any(|&n| cases.contains(n)))
            .peekable();
        named.peek().is_some() && named.all(|names| names.iter().all(|&n| cases.contains(n)))
    }

    fn declare_option_pattern(
        &mut self,
        pat: &SyntaxNode,
        ty: Ty,
        payload: Option<(u32, BorrowAccess, OptionBindingSource)>,
        iterator: Option<IteratorValue>,
    ) {
        let name = payload.and_then(|_| self.simple_some_binding(pat));
        let projection = match iterator {
            Some(IteratorValue::Item(item)) => Some((pat.clone(), item)),
            Some(IteratorValue::Payload(item))
                if self.is_prelude_option(ty)
                    || (ty.is_opaque() && self.prelude_option_id().is_some()) =>
            {
                self.some_payload_pattern(pat)
                    .map(|binding| (binding, item))
            }
            _ => None,
        };
        let pattern_ty = if matches!(iterator, Some(IteratorValue::Payload(_)))
            && self.is_prelude_option(ty)
            && child(pat, K::PATH)
                .and_then(|path| single_ident(&path))
                .is_some_and(|name| name.text() == "Some")
            && (self.lookup("Some").is_some() || !self.prelude_name_unshadowed("Some"))
        {
            Ty::Unknown
        } else {
            ty
        };
        self.declare_pattern(pat, pattern_ty);
        if let Some((pattern, item)) = projection {
            if let IteratorItem::Tuple(id, Some(access)) = item {
                if pattern.kind() == K::WILDCARD_PAT
                    || (pattern.kind() == K::TUPLE_PAT
                        && pattern.children().count() == self.composites.tuples[id].len())
                {
                    self.borrowed_match_tuples.insert(span(&pattern), access);
                    self.project_iterator_item(&pattern, item, IteratorProjection::Borrowed, None);
                    return;
                }
            }
            if matches!(iterator, Some(IteratorValue::Payload(_))) {
                if let IteratorItem::Value(item_ty, Some(access)) = item {
                    if self.prelude_option_payload(ty) == Some(item_ty)
                        && pattern.kind() == K::IDENT_PAT
                    {
                        if let Some(name) = single_ident(&pattern) {
                            let storage = if access == BorrowAccess::Shared
                                && self.copy_of(item_ty) == Some(true)
                            {
                                Storage::IteratorReference(access)
                            } else {
                                Storage::IteratorView(access)
                            };
                            self.borrowed_pattern_slots.insert(tspan(&name), storage);
                        }
                    }
                }
                self.project_iterator_item(&pattern, item, IteratorProjection::Payload, None);
            }
        }
        if let (Some(name), Some((id, access, source))) = (name, payload) {
            if let Some(local) = self.scopes.last_mut().and_then(|s| s.get_mut(name.text())) {
                let binding = tspan(&name);
                local.borrowed_option_payload = Some((id, binding.clone(), source));
                self.borrowed_option_bindings.insert(
                    binding,
                    BorrowedOptionBinding {
                        access,
                        source,
                        owner: self.structs[id as usize].name.clone(),
                    },
                );
            }
        }
    }

    fn scrutinee_payload(&self, holder: &SyntaxNode) -> Held {
        holder
            .children()
            .find(|c| is_expr(c.kind()))
            .map_or(Held::Unknown, |scrutinee| self.payload_of(&scrutinee))
    }

    fn declare_payload(&mut self, pat: &SyntaxNode, held: Held) {
        let Some(name) = self.simple_some_binding(pat) else {
            return;
        };
        if let Some(local) = self.scopes.last_mut().and_then(|s| s.get_mut(name.text())) {
            local.ownership = Ownership::of(held);
        }
    }

    fn written_option_payload(
        &self,
        ty: Ty,
        reference: Option<&ReferenceExpectation>,
    ) -> Option<(u32, BorrowAccess)> {
        if !self.is_prelude_option(ty) {
            return None;
        }
        let ReferenceExpectation::Option(payload) = reference? else {
            return None;
        };
        let ReferenceExpectation::Direct {
            target: Some((access, Ty::Struct(id))),
            ..
        } = payload.as_ref()
        else {
            return None;
        };
        Some((*id, *access))
    }

    /// Extract a prelude Option payload from a resolved type or a checked iterator producer.
    fn checked_option_unwrap(
        &mut self,
        unwrap: &SyntaxNode,
        receiver: &SyntaxNode,
        ty: Ty,
    ) -> Option<Ty> {
        let prelude = self.is_prelude_option(ty);
        let iterator_payload = match self.iterator_value(receiver) {
            Some(IteratorValue::Payload(item))
                if prelude || (ty.is_opaque() && self.prelude_option_id().is_some()) =>
            {
                Some(item)
            }
            _ => None,
        };
        if !prelude && iterator_payload.is_none() {
            return None;
        }
        let receiver = Self::ungroup_expr(receiver);
        let reference_payload = self
            .checked_option_value(&receiver)
            .map(|(id, access, _)| (id, access))
            .or_else(|| self.option_constructor_borrow(&receiver, None));
        let access = single_ident(&receiver)
            .and_then(|name| self.lookup(name.text()))
            .and_then(|local| match local.reference_expectation.as_ref() {
                Some(ReferenceExpectation::Option(payload)) => match payload.as_ref() {
                    ReferenceExpectation::Direct { target, .. } => target.map(|(access, _)| access),
                    _ => None,
                },
                _ => local.option_payload_reference.map(|(_, access, _)| access),
            })
            .or_else(|| {
                self.option_call_results
                    .get(&span(&receiver))
                    .map(OptionRefResult::access)
            })
            .or(reference_payload.map(|(_, access)| access))
            .or_else(|| match iterator_payload {
                Some(IteratorItem::Value(ty, access)) if !ty.is_opaque() => access,
                _ => None,
            });
        if let Some(access) = access {
            self.option_unwrap_access.insert(span(unwrap), access);
        }
        let item = iterator_payload.or_else(|| {
            let (id, _) = reference_payload?;
            let access = access?;
            self.option_unwrap_views.insert(span(unwrap), access);
            Some(IteratorItem::Value(Ty::Struct(id), Some(access)))
        });
        if let Some(item) = item {
            self.iterator_values
                .insert(span(unwrap), IteratorValue::Item(item));
            if let IteratorItem::Value(ty, None) = item {
                return Some(ty);
            }
        }
        Some(self.prelude_option_payload(ty).unwrap_or(Ty::Unknown))
    }

    /// A resolved Some constructor carrying an explicit borrow of a whole,
    /// owned struct binding.
    fn option_constructor_borrow(
        &self,
        init: &SyntaxNode,
        written_access: Option<BorrowAccess>,
    ) -> Option<(u32, BorrowAccess)> {
        let init = Self::ungroup_expr(init);
        let value = Self::ungroup_expr(self.option_payload_values.get(&span(&init))?);
        if value.kind() != K::PREFIX_EXPR {
            return None;
        }
        let actual = ref_access(&value)?;
        let operand = Self::ungroup_expr(&value.children().find(|c| is_expr(c.kind()))?);
        let owner = self.lookup(single_ident(&operand)?.text())?;
        let Ty::Struct(id) = owner.ty else {
            return None;
        };
        let access = written_access.unwrap_or(actual);
        (owner.assignment_ref.is_none()
            && (access == BorrowAccess::Shared
                || (actual == BorrowAccess::Exclusive && owner.mutable)))
            .then_some((id, access))
    }

    fn checked_option_value(
        &self,
        value: &SyntaxNode,
    ) -> Option<(u32, BorrowAccess, OptionBindingSource)> {
        let value = Self::ungroup_expr(value);
        if let Some(result) = self.option_call_results.get(&span(&value)) {
            let (id, access) = result.payload;
            return Some((id, access, OptionBindingSource::CallPayload));
        }
        self.lookup(single_ident(&value)?.text())?
            .option_payload_reference
    }

    fn value_option_match_payload(
        &self,
        holder: &SyntaxNode,
    ) -> Option<(u32, BorrowAccess, OptionBindingSource)> {
        let scrutinee = holder.children().find(|c| is_expr(c.kind()))?;
        self.checked_option_value(&scrutinee)
    }

    fn option_payload_view(&self, e: &SyntaxNode) -> Option<(u32, Span, OptionBindingSource)> {
        let name = single_ident(&Self::ungroup_expr(e))?;
        self.lookup(name.text())?.borrowed_option_payload.clone()
    }

    fn borrowed_match_payload(
        &self,
        e: &SyntaxNode,
    ) -> Option<(u32, BorrowAccess, OptionBindingSource)> {
        let scrutinee = Self::ungroup_expr(&e.children().find(|c| is_expr(c.kind()))?);
        let (ty, access, source) = if scrutinee.kind() == K::PREFIX_EXPR {
            let access = ref_access(&scrutinee)?;
            let operand = Self::ungroup_expr(&scrutinee.children().find(|c| is_expr(c.kind()))?);
            let local = self.lookup(single_ident(&operand)?.text())?;
            if let Some((ty, source_access, source)) = local.option_reference {
                if access == BorrowAccess::Exclusive && source_access == BorrowAccess::Shared {
                    return None;
                }
                (ty, access, source)
            } else {
                let (ty, access) = self.option_borrow(&scrutinee)?;
                (ty, access, OptionBindingSource::DirectBorrow)
            }
        } else {
            let (ty, access, source) = self
                .lookup(single_ident(&scrutinee)?.text())?
                .option_reference?;
            (ty, access, source)
        };
        let Ty::Struct(id) = self.prelude_option_payload(ty)? else {
            return None;
        };
        Some((id, access, source))
    }

    /// A direct borrow of a local with a checked, owned prelude Option type.
    fn option_borrow(&self, e: &SyntaxNode) -> Option<(Ty, BorrowAccess)> {
        let e = Self::ungroup_expr(e);
        if e.kind() != K::PREFIX_EXPR {
            return None;
        }
        let access = ref_access(&e)?;
        let operand = Self::ungroup_expr(&e.children().find(|c| is_expr(c.kind()))?);
        let local = self.lookup(single_ident(&operand)?.text())?;
        self.prelude_option_payload(local.ty)?;
        local.assignment_ref.is_none().then_some((local.ty, access))
    }

    fn simple_some_binding(&self, pat: &SyntaxNode) -> Option<SyntaxToken> {
        let binding = self.some_payload_pattern(pat)?;
        (binding.kind() == K::IDENT_PAT).then(|| single_ident(&binding))?
    }

    fn some_payload_pattern(&self, pat: &SyntaxNode) -> Option<SyntaxNode> {
        if pat.kind() != K::CASE_PAT
            || single_ident(&child(pat, K::PATH)?)
                .as_ref()
                .map(SyntaxToken::text)
                != Some("Some")
            || self.lookup("Some").is_some()
            || !self.prelude_name_unshadowed("Some")
        {
            return None;
        }
        let fields = case_fields(pat);
        let [binding] = fields.as_slice() else {
            return None;
        };
        Some(binding.clone())
    }

    fn join_match_bodies(&mut self, bodies: &[(Ty, SyntaxNode)]) -> Ty {
        // Keep compatibility evidence even when an unknown arm prevents us
        // from reporting a known result type.
        let mut known = Ty::Never;
        let mut ty = Ty::Never;
        for &(t, ref body) in bodies {
            match self.join_branch_value(&mut known, ty, t) {
                Ok(joined) => ty = joined,
                Err(earlier) => {
                    self.type_mismatch(earlier, t, body);
                    return Ty::Unknown;
                }
            }
        }
        ty
    }

    /// Capture the scrutinee's type and checked projection before pattern bindings enter scope.
    /// The last type is that of what the patterns look into, also behind a borrow.
    fn pattern_scrutinee(&mut self, holder: &SyntaxNode) -> (Ty, Option<IteratorValue>, Ty) {
        let Some(scrutinee) = holder.children().find(|c| is_expr(c.kind())) else {
            return (Ty::Unknown, None, Ty::Unknown);
        };
        let ty = self.expr(&scrutinee);
        let iterator = self.iterator_value(&scrutinee).or_else(|| {
            self.indexed_tuple_items
                .get(&span(&Self::ungroup_expr(&scrutinee)))
                .copied()
                .filter(|item| matches!(item, IteratorItem::Tuple(_, Some(_))))
                .map(IteratorValue::Item)
        });
        let known = match self.expression_item(&scrutinee, ty) {
            _ if !ty.is_opaque() => ty,
            Some(item @ IteratorItem::Tuple(..)) => self.item_type(item),
            // A value that the checker leaves opaque is a borrow.
            _ => match self.receiver_type(&scrutinee) {
                Ty::Unknown => Ty::Unknown,
                t => self.reference(false, t),
            },
        };
        (ty, iterator, known)
    }

    /// Declare the names of a parameter's pattern, whose argument is `item`.
    fn declare_parameter_pattern(&mut self, pat: &SyntaxNode, item: IteratorItem, mutable: bool) {
        match (pat.kind(), item) {
            (K::TUPLE_PAT, IteratorItem::Tuple(id, Some(access))) => {
                if pat.children().count() == self.composites.tuples[id].len() {
                    self.borrowed_pattern_slots
                        .insert(span(pat), Storage::IteratorReference(access));
                    self.declare_pattern(pat, Ty::Unknown);
                    self.project_iterator_item(pat, item, IteratorProjection::Borrowed, None);
                    return;
                }
                self.borrowed_parameter_patterns.insert(span(pat));
            }
            (K::STRUCT_PAT, IteratorItem::Value(_, Some(_))) => {
                self.borrowed_parameter_patterns.insert(span(pat));
            }
            _ => {}
        }
        self.declare_local_pattern(pat, item, mutable, None);
    }

    fn declare_local_pattern(
        &mut self,
        pat: &SyntaxNode,
        item: IteratorItem,
        mutable: bool,
        let_kw: Option<&Span>,
    ) {
        match (pat.kind(), item) {
            (K::STRUCT_PAT, IteratorItem::Value(Ty::Struct(id), _)) => {
                self.declare_struct_pattern(pat, id, mutable, let_kw);
            }
            (K::TUPLE_PAT, IteratorItem::Tuple(id, _))
                if pat.children().count() == self.composites.tuples[id].len() =>
            {
                let slots: Vec<_> = self.slots(id).collect();
                for (sub, slot) in pat.children().zip(slots) {
                    self.declare_local_pattern(&sub, slot, mutable, let_kw);
                }
            }
            (K::IDENT_PAT | K::FIELD_PAT, _) => {
                let Some(name) = first_token(pat, K::IDENT) else {
                    return;
                };
                if let Some(sub) = pat.children().next() {
                    self.declare_local_pattern(&sub, item, mutable, let_kw);
                    return;
                }
                self.bind(name.text(), Ty::Unknown);
                self.type_pattern_binding(&name, item, mutable, let_kw, false);
            }
            _ => {
                for sub in pat.children() {
                    self.declare_local_pattern(
                        &sub,
                        IteratorItem::Value(Ty::Unknown, None),
                        mutable,
                        let_kw,
                    );
                }
            }
        }
    }

    fn declare_struct_pattern(
        &mut self,
        pat: &SyntaxNode,
        id: u32,
        mutable: bool,
        let_kw: Option<&Span>,
    ) {
        for field in pat.children().filter(|f| f.kind() == K::FIELD_PAT) {
            let name = first_token(&field, K::IDENT);
            let def = &self.structs[id as usize];
            let item = (def.fields.iter())
                .filter(|f| self.pkg.visible(self.me, def.module, f.vis))
                .find(|f| name.as_ref().is_some_and(|t| t.text() == f.name))
                .map(|f| f.tuple.unwrap_or(IteratorItem::value(f.ty, None)));
            let item = item.unwrap_or(IteratorItem::Value(Ty::Unknown, None));
            self.declare_local_pattern(&field, item, mutable, let_kw);
        }
    }

    /// The types of the fields that a pattern for struct `id` names. None when it
    /// names one that is not there, or leaves one out (E0503).
    fn struct_pattern_fields(&mut self, pat: &SyntaxNode, id: u32) -> Option<Vec<Ty>> {
        let before = self.diags.len();
        let mut types = Vec::new();
        let mut named = HashMap::new();
        let mut has_rest = false;
        for field in pat.children() {
            let mut ty = Ty::Unknown;
            if field.kind() == K::REST_PAT {
                has_rest = true;
            } else if let Some(name) = first_token(&field, K::IDENT) {
                if let Some(first) = named.insert(name.text().to_owned(), tspan(&name)) {
                    let message = format!("field `{}` is named more than once", name.text());
                    let d = Diagnostic::error("E0310", message, tspan(&name));
                    self.diags.push(d.with_label(first, "first named here"));
                }
                match self.checked_field(id, &name) {
                    Some((t, tuple)) => ty = tuple.map_or(t, |item| self.item_type(item)),
                    None => {
                        self.hidden_exprs.insert(span(&field));
                    }
                }
            }
            types.push(ty);
        }
        if !has_rest {
            let def = &self.structs[id as usize];
            let missing = def.fields.iter().filter(|f| !named.contains_key(&f.name));
            let (visible, hidden): (Vec<_>, Vec<_>) =
                missing.partition(|f| self.pkg.visible(self.me, def.module, f.vis));
            if !visible.is_empty() || !hidden.is_empty() {
                let mut message = format!("pattern for `{}` is missing fields", def.name);
                if !visible.is_empty() {
                    let names: Vec<_> = visible.iter().map(|f| f.name.as_str()).collect();
                    message.push_str(&format!(": {}", names.join(", ")));
                }
                if !hidden.is_empty() {
                    message.push_str(" (including fields that are not visible here)");
                }
                self.diags.push(
                    Diagnostic::error("E0503", message, span(pat))
                        .with_note("add `..` to ignore the remaining fields"),
                );
            }
        }
        (!self.errors_since(before)).then_some(types)
    }

    fn checked_field(&mut self, id: u32, name: &SyntaxToken) -> Option<(Ty, Option<IteratorItem>)> {
        if !self.member_visible(id, name, false) {
            return None;
        }
        let def = &self.structs[id as usize];
        if let Some(field) = def.fields.iter().find(|f| f.name == name.text()) {
            return Some((field.ty, field.tuple));
        }
        let best = closest(
            name.text(),
            def.fields
                .iter()
                .filter(|f| self.pkg.visible(self.me, def.module, f.vis))
                .map(|f| f.name.as_str()),
        );
        let d = Diagnostic::error(
            "E0308",
            format!("no field `{}` on type `{}`", name.text(), def.name),
            tspan(name),
        );
        self.diags.push(with_suggestion(d, name, best));
        None
    }

    /// Declare the bindings of a pattern matched against a value of type
    /// `ty`. A bare identifier naming a case of `ty`'s enum is that case, not
    /// a binding; a case's payload bindings get the payload field types.
    fn declare_pattern(&mut self, pat: &SyntaxNode, ty: Ty) {
        if let Ty::Union(u) = ty {
            match pat.kind() {
                K::OK_PAT => {
                    let ok = self.unions[u as usize].ok;
                    for c in pat.children() {
                        self.declare_pattern(&c, ok);
                    }
                    return;
                }
                K::ERROR_CASE_PAT => {
                    let id = self.union_enum(u);
                    let case = case_name(pat)
                        .and_then(|t| self.case_index(id, &format!("error.{}", t.text())));
                    let fields = case_fields(pat);
                    let payload = case.map_or_else(Vec::new, |c| {
                        self.enums[id as usize].cases[c].payload.clone()
                    });
                    for (f, k) in field_slots(&fields, fields.len().max(payload.len())) {
                        let t = payload.get(k).copied().unwrap_or(Ty::Unknown);
                        self.declare_pattern(&f, t);
                    }
                    return;
                }
                K::ERROR_BIND_PAT => {
                    if let Some(tok) = first_token(pat, K::IDENT) {
                        let t = self.error_ty(u);
                        self.bind(tok.text(), t);
                    }
                    return;
                }
                _ => {}
            }
        }
        match pat.kind() {
            K::IDENT_PAT => {
                let Some(tok) = first_token(pat, K::IDENT) else {
                    return;
                };
                if tok.text() == "null" {
                    // Not a binding: `null =>` would silently match everything.
                    self.diags.push(
                        Diagnostic::error("E0308", "cannot find `null` in this scope", tspan(&tok))
                            .with_note(NO_NULL),
                    );
                    return;
                }
                if let Ty::Enum(id) = ty {
                    if let Some(case) = self.case_index(id, tok.text()) {
                        if self.enums[id as usize].cases[case].payload.is_empty()
                            && self.is_prelude_option(ty)
                        {
                            self.option_case_patterns.insert(tspan(&tok));
                        }
                        return;
                    }
                }
                let copy = self.copy_of(ty);
                self.bind_copy.insert(tspan(&tok), copy);
                self.record_type(tspan(&tok), ty);
                self.bind(tok.text(), ty);
            }
            K::CASE_PAT => {
                let case = match ty {
                    Ty::Enum(id) => case_name(pat)
                        .and_then(|t| self.case_index(id, t.text()))
                        .map(|c| (id, c)),
                    _ => None,
                };
                let fields = case_fields(pat);
                match case {
                    Some((id, c)) => {
                        let payload = self.enums[id as usize].cases[c].payload.clone();
                        for (f, k) in field_slots(&fields, payload.len()) {
                            let t = payload.get(k).copied().unwrap_or(Ty::Unknown);
                            self.declare_pattern(&f, t);
                        }
                    }
                    None => {
                        for f in fields {
                            self.declare_pattern(&f, Ty::Unknown);
                        }
                    }
                }
            }
            K::OR_PAT => {
                for alt in pat.children() {
                    self.declare_pattern(&alt, ty);
                }
            }
            K::ERROR_BIND_PAT => {
                if let Some(tok) = first_token(pat, K::IDENT) {
                    self.bind(tok.text(), Ty::Unknown);
                }
            }
            K::FIELD_PAT => match pat.children().next() {
                Some(sub) => self.declare_pattern(&sub, ty),
                None => {
                    if let Some(tok) = first_token(pat, K::IDENT) {
                        let copy = self.copy_of(ty);
                        self.bind_copy.insert(tspan(&tok), copy);
                        self.record_type(tspan(&tok), ty);
                        self.bind(tok.text(), ty);
                    }
                }
            },
            K::STRUCT_PAT => {
                for c in pat.children() {
                    let fty = match (ty, c.kind()) {
                        (Ty::Struct(id), K::FIELD_PAT) => first_token(&c, K::IDENT)
                            .and_then(|t| {
                                self.structs[id as usize]
                                    .fields
                                    .iter()
                                    .find(|f| f.name == t.text())
                                    .map(|f| f.ty)
                            })
                            .unwrap_or(Ty::Unknown),
                        _ => Ty::Unknown,
                    };
                    self.declare_pattern(&c, fty);
                }
            }
            _ => {
                for c in pat.children() {
                    self.declare_pattern(&c, Ty::Unknown);
                }
            }
        }
    }

    /// Give the bindings of `pat`, already declared, the types that a value
    /// of type `ty` has where the checker left them unknown. What is bound
    /// behind a reference is one.
    fn declare_known(&mut self, pat: &SyntaxNode, ty: Ty) {
        let value = self.matched(ty.into());
        let subs: Vec<SyntaxNode> = pat.children().collect();
        let parts = match (pat.kind(), value) {
            (K::IDENT_PAT | K::ERROR_BIND_PAT | K::FIELD_PAT, _) if subs.is_empty() => {
                let value = match pat.kind() {
                    K::ERROR_BIND_PAT => self.declared_error(value),
                    _ => self.compared(value.into()).0,
                };
                let bound = self.behind(ty, value);
                let name = first_token(pat, K::IDENT);
                let scope = self.scopes.last_mut().zip(name);
                if let Some(local) = scope.and_then(|(s, name)| s.get_mut(name.text())) {
                    local.declared = value;
                    if local.ty == Ty::Unknown {
                        local.ty = bound;
                    }
                }
                return;
            }
            (K::OK_PAT, Ty::Union(u)) => vec![self.unions[u as usize].ok; subs.len()],
            (K::CASE_PAT | K::ERROR_CASE_PAT, Ty::Enum(_) | Ty::Union(_)) => {
                let (id, set) = match value {
                    Ty::Union(u) => (self.union_enum(u), "error."),
                    Ty::Enum(id) => (id, ""),
                    _ => return,
                };
                let case = case_name(pat)
                    .and_then(|name| self.case_index(id, &format!("{set}{}", name.text())));
                let payload = case.map(|c| self.enums[id as usize].cases[c].payload.clone());
                let payload = payload.unwrap_or_default();
                for (sub, k) in field_slots(&case_fields(pat), payload.len()) {
                    let t = self.behind(ty, payload[k]);
                    self.declare_known(&sub, t);
                }
                return;
            }
            (K::OR_PAT | K::FIELD_PAT, _) => vec![value; subs.len()],
            (K::STRUCT_PAT | K::TUPLE_PAT | K::SLICE_PAT, _) => {
                let parts = self.with_discarded_diagnostics(|c| c.pattern_parts(pat, value));
                parts.0.unwrap_or_default()
            }
            _ => return,
        };
        for (sub, part) in subs.iter().zip(parts) {
            let t = self.behind(ty, part);
            self.declare_known(sub, t);
        }
    }

    fn bind(&mut self, name: &str, ty: Ty) {
        self.declare(
            name,
            Local {
                iterator_value: None,
                method_receiver: None,
                string_reference: None,
                projected_param: None,
                generic_self: None,
                reference_expectation: None,
                tuple_references: Box::default(),
                ownership: Ownership::default(),
                borrowed_option_payload: None,
                option_payload_reference: None,
                option_reference: None,
                mutable: false,
                ty,
                written: Whole::UNKNOWN,
                let_kw: None,
                declared: Ty::Unknown,
                let_aggregate: None,
                untyped_err: false,
                assignment_ref: None,
                assignment_sequence: AssignmentSequence::Unknown,
                pointee: SharedPointee::Unknown,
                call_sequence: Vec::new(),
                named_iter_value: false,
                string_item: None,
                std_iter: false,
                checked_callback_return: false,
                hint: Hint::None,
            },
        );
    }

    /// The type of a bare case name used as a value: the enum for a unit
    /// case declared by exactly one enum, otherwise unknown.
    fn case_value(&self, name: &str) -> Option<Ty> {
        let mut owners = self
            .enums
            .iter()
            .enumerate()
            .filter(|(_, d)| d.generic.is_none() && !d.foreign)
            .filter_map(|(i, d)| Some((i, d.cases.iter().find(|c| c.name == name)?)));
        let (i, case) = owners.next()?;
        if owners.next().is_some() || !case.payload.is_empty() {
            return Some(Ty::Unknown);
        }
        Some(Ty::Enum(i as u32))
    }

    /// The generic enum and case a bare case name refers to, when no local,
    /// function or non-generic enum case of that name is in scope.
    fn generic_case(&self, name: &str) -> Option<(u32, usize)> {
        if self.lookup(name).is_some()
            || self.fns.contains_key(name)
            || self.enums.iter().any(|d| {
                d.generic.is_none() && !d.foreign && d.cases.iter().any(|c| c.name == name)
            })
        {
            return None;
        }
        self.generics.iter().enumerate().find_map(|(g, d)| {
            if d.module.is_some() {
                return None;
            }
            let c = d.cases.iter().position(|(n, _)| n == name)?;
            Some((g as u32, c))
        })
    }

    /// The enum `recv` names in `recv.Case`: an enum, or an alias of one.
    fn case_head(&mut self, recv: &SyntaxNode) -> Option<CaseHead> {
        if !matches!(recv.kind(), K::PATH_EXPR | K::FIELD_EXPR) {
            return None;
        }
        let text: String = recv.text().to_string().split_whitespace().collect();
        let root = text.split('.').next().unwrap_or(&text);
        if self.lookup(root).is_some() {
            return None;
        }
        let name = self.canon(&text);
        if let Some(&id) = self.enum_ids.get(&name) {
            return Some(CaseHead::Enum(id));
        }
        if let Some(&g) = self.generic_ids.get(&name) {
            return Some(self.open_generic(g));
        }
        let (target, module) = self.alias_named(recv, &text, self.scope_mod())?;
        if target.parent().is_some_and(|p| own_generics(&p).is_empty()) {
            let expanded = self.pkg.expand_target(&target, module, self.me)?;
            // What is wrong with the alias is reported where it is written
            // as a type.
            let (ty, _) =
                self.with_discarded_diagnostics(|c| c.in_expansion(recv, |c| c.lower(&expanded)));
            let Ty::Enum(id) = ty else { return None };
            return Some(match &self.enums[id as usize].generic {
                Some((g, args)) => CaseHead::Generic(*g, args.iter().copied().map(Some).collect()),
                None => CaseHead::Enum(id),
            });
        }
        let name = self.alias_head(recv, &text)?;
        if let Some(&id) = self.enum_ids.get(&name) {
            return Some(CaseHead::Enum(id));
        }
        let &g = self.generic_ids.get(&name)?;
        // The arguments of the target that name no parameter of an alias.
        let params = target.parent().map_or_else(Vec::new, |p| own_generics(&p));
        let expanded = self.pkg.expand_target(&target, module, self.me)?;
        let written: Vec<SyntaxNode> = child(&expanded, K::GENERIC_ARGS)
            .into_iter()
            .flat_map(|a| a.children().filter(|c| c.kind().is_type()))
            .collect();
        let count = self.generics[g as usize].params.len();
        if written.len() != count {
            return Some(self.open_generic(g));
        }
        let known = written
            .iter()
            .map(|arg| {
                let open = arg
                    .descendants()
                    .filter(|d| d.kind() == K::PATH_TYPE)
                    .any(|d| {
                        child(&d, K::PATH)
                            .is_some_and(|p| params.iter().any(|n| p.text() == n.as_str()))
                    });
                if open {
                    return None;
                }
                let (ty, _) =
                    self.with_discarded_diagnostics(|c| c.in_expansion(recv, |c| c.lower(arg)));
                (ty != Ty::Unknown).then(|| ty.erased())
            })
            .collect();
        Some(CaseHead::Generic(g, known))
    }

    fn open_generic(&self, g: u32) -> CaseHead {
        CaseHead::Generic(g, vec![None; self.generics[g as usize].params.len()])
    }

    /// The generic enum case that `callee` names.
    fn generic_head(&mut self, callee: &SyntaxNode) -> Option<GenericHead> {
        if !matches!(callee.kind(), K::PATH_EXPR | K::FIELD_EXPR) {
            return None;
        }
        let toks: Vec<SyntaxToken> = callee
            .descendants_with_tokens()
            .filter_map(|x| x.into_token())
            .filter(|t| !t.kind().is_trivia())
            .collect();
        match toks.as_slice() {
            [t] if t.kind() == K::IDENT => {
                let (generic, case) = self.generic_case(t.text())?;
                Some(GenericHead {
                    tok: t.clone(),
                    generic,
                    case,
                    known: vec![None; self.generics[generic as usize].params.len()],
                    direct: true,
                })
            }
            // `Option.Some`: the enum named, directly or through an alias.
            [.., dot, t] if dot.kind() == K::DOT && t.kind() == K::IDENT => {
                let recv = callee.children().find(|c| is_expr(c.kind()))?;
                let CaseHead::Generic(generic, known) = self.case_head(&recv)? else {
                    return None;
                };
                let case = self.generics[generic as usize]
                    .cases
                    .iter()
                    .position(|(n, _)| n == t.text())?;
                let direct = toks.len() == 3 && self.generic_ids.contains_key(toks[0].text());
                Some(GenericHead {
                    tok: t.clone(),
                    generic,
                    case,
                    known,
                    direct,
                })
            }
            _ => None,
        }
    }

    /// E0308 when `recv.tok` names an enum that has no case `tok`, and no
    /// `impl` or trait declares a function of that name.
    fn missing_case(&mut self, recv: &SyntaxNode, tok: &SyntaxToken) -> bool {
        let name = tok.text();
        let (cases, enum_name): (Vec<String>, String) = match self.case_head(recv) {
            Some(CaseHead::Enum(id)) if !self.enums[id as usize].error_set => {
                let def = &self.enums[id as usize];
                (
                    def.cases.iter().map(|c| c.name.clone()).collect(),
                    def.name.clone(),
                )
            }
            Some(CaseHead::Generic(g, _)) => {
                let def = &self.generics[g as usize];
                (
                    def.cases.iter().map(|(n, _)| n.clone()).collect(),
                    def.name.clone(),
                )
            }
            _ => return false,
        };
        if cases.iter().any(|c| c == name) || self.is_assoc_fn_name(name) {
            return false;
        }
        let best = closest(name, cases.iter().map(String::as_str));
        let d = Diagnostic::error(
            "E0308",
            format!("`{enum_name}` has no case `{name}`"),
            tspan(tok),
        );
        self.diags.push(with_suggestion(d, tok, best));
        true
    }

    /// Whether an `impl` or trait may give a type a function called `name`.
    fn is_assoc_fn_name(&mut self, name: &str) -> bool {
        // Methods of the built-in traits need no written `impl` (§6.5).
        if matches!(name, "clone" | "eq" | "cmp" | "hash" | "fmt" | "drop") {
            return true;
        }
        let pkg = self.pkg;
        self.assoc_fn_names
            .get_or_insert_with(|| {
                pkg.mods
                    .iter()
                    .flat_map(|m| m.root.children())
                    .filter(|d| matches!(d.kind(), K::IMPL_DECL | K::TRAIT_DECL))
                    .flat_map(|d| d.descendants())
                    .filter(|f| f.kind() == K::FN_DECL)
                    .filter_map(|f| first_token(&f, K::IDENT).map(|t| t.text().to_string()))
                    .collect()
            })
            .contains(name)
    }

    /// The case of the non-generic enum `want` that the call `e` names
    /// without the enum (§4.6).
    fn bare_case(&self, e: &SyntaxNode, want: Ty) -> Option<(u32, usize)> {
        let want = match want {
            Ty::Union(u) => self.unions[u as usize].ok,
            t => t,
        };
        let Ty::Enum(id) = want else { return None };
        let def = &self.enums[id as usize];
        if def.generic.is_some() || def.error_set || def.foreign {
            return None;
        }
        if e.kind() != K::CALL_EXPR {
            return None;
        }
        let callee = e.children().find(|c| is_expr(c.kind()))?;
        let name = single_ident(&Self::ungroup_expr(&callee))?;
        let name = name.text();
        if self.lookup(name).is_some() || self.fns.contains_key(name) {
            return None;
        }
        Some((id, self.case_index(id, name)?))
    }

    /// The payload of the case of a non-generic enum that the call `e`
    /// constructs, and each argument's place in it, a `piped` value first.
    /// None, with E0309 when the arguments do not fit, leaves them
    /// unchecked.
    fn case_payload(
        &mut self,
        e: &SyntaxNode,
        want: Ty,
        piped: bool,
    ) -> Option<(Vec<Ty>, Vec<usize>)> {
        let callee = e.children().find(|c| is_expr(c.kind()))?;
        let callee = Self::ungroup_expr(&callee);
        let (id, c) = if callee.kind() == K::FIELD_EXPR {
            let recv = callee.children().find(|c| is_expr(c.kind()))?;
            let tok = first_token(&callee, K::IDENT)?;
            let CaseHead::Enum(id) = self.case_head(&recv)? else {
                return None;
            };
            if self.enums[id as usize].error_set {
                return None;
            }
            (id, self.case_index(id, tok.text())?)
        } else {
            self.bare_case(e, want)?
        };
        let list = child(e, K::ARG_LIST)?;
        if list.children().any(|c| c.kind() == K::SPREAD) {
            return None;
        }
        let labels: Vec<Option<SyntaxToken>> = piped
            .then_some(None)
            .into_iter()
            .chain(
                list.children()
                    .filter(|c| c.kind() == K::ARG)
                    .map(|a| arg_label(&a)),
            )
            .collect();
        let case = &self.enums[id as usize].cases[c];
        let (name, payload) = (case.name.clone(), case.payload.clone());
        let fields: Vec<&str> = case.fields.iter().map(String::as_str).collect();
        let slots = case_slots(&labels, &fields);
        if slots.is_none() {
            self.case_arity(e, &name, payload.len(), labels.len());
        }
        Some((payload, slots?))
    }

    /// `x |> E.Case(..)`: `x` is the first argument of the case.
    fn piped_case(&mut self, value: &SyntaxNode, call: &SyntaxNode) -> bool {
        if call.kind() != K::CALL_EXPR {
            return false;
        }
        let Some(callee) = call.children().find(|c| is_expr(c.kind())) else {
            return false;
        };
        let callee = Self::ungroup_expr(&callee);
        if callee.kind() != K::FIELD_EXPR {
            return false;
        }
        if let (Some(recv), Some(tok)) = (
            callee.children().find(|c| is_expr(c.kind())),
            first_token(&callee, K::IDENT),
        ) {
            self.missing_case(&recv, &tok);
        }
        let Some((payload, slots)) = self.case_payload(call, Ty::Unknown, true) else {
            return false;
        };
        let values = std::iter::once(Some(value.clone())).chain(
            child(call, K::ARG_LIST)
                .into_iter()
                .flat_map(|l| l.children().filter(|c| c.kind() == K::ARG))
                .map(|a| a.children().find(|c| is_expr(c.kind()))),
        );
        for (v, k) in values.zip(slots) {
            let Some(v) = v else { continue };
            let t = self.expr_as(&v, payload[k]);
            self.expect_owned(payload[k], t, &v);
        }
        true
    }

    /// `e`, typed with `want` expected when it is a bare case of that enum.
    fn expr_for_case(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        if self.bare_case(e, want).is_some() {
            self.expr_as(e, want)
        } else {
            self.expr(e)
        }
    }

    /// Whether `e` calls the bare name of a case.
    fn calls_case_name(&self, e: &SyntaxNode) -> bool {
        e.kind() == K::CALL_EXPR
            && e.children()
                .find(|c| is_expr(c.kind()))
                .and_then(|c| single_ident(&Self::ungroup_expr(&c)))
                .is_some_and(|t| self.is_case_name(t.text()))
    }

    /// E0309 for arguments that do not fill the payload of case `name`.
    fn case_arity(&mut self, e: &SyntaxNode, name: &str, takes: usize, found: usize) {
        let message = if takes == found {
            format!("the arguments of case `{name}` do not match its fields")
        } else {
            format!("case `{name}` takes {}, found {found}", plural(takes))
        };
        self.diags.push(Diagnostic::error(
            "E0309",
            message,
            child(e, K::ARG_LIST).map_or_else(|| span(e), |l| span(&l)),
        ));
    }

    /// The type of `e` when it constructs a case of a generic enum (`None`,
    /// `Some(1)`), or None when it does not. The type arguments come from
    /// `want` when it is an instance of that enum, otherwise from the
    /// payload; when neither fixes them the type is unknown.
    fn generic_ctor(&mut self, e: &SyntaxNode, want: Ty) -> Option<Ty> {
        let (callee, args) = match e.kind() {
            K::PATH_EXPR | K::FIELD_EXPR => (e.clone(), None),
            K::CALL_EXPR => {
                let list = child(e, K::ARG_LIST)?;
                let args: Vec<SyntaxNode> =
                    list.children().filter(|c| c.kind() == K::ARG).collect();
                if list.children().any(|c| c.kind() == K::SPREAD) {
                    return None;
                }
                (e.children().find(|c| is_expr(c.kind()))?, Some(args))
            }
            _ => return None,
        };
        // `None`, or `Option.None` (a path or a field access on the name).
        let callee = Self::ungroup_expr(&callee);
        let GenericHead {
            tok,
            generic: g,
            case: c,
            known,
            direct,
        } = self.generic_head(&callee)?;
        let fields = self.generics[g as usize].cases[c].1.clone();
        // The expected instance, unless an alias gives other arguments.
        let want = match want {
            Ty::Enum(id)
                if self.enums[id as usize].generic.as_ref().is_some_and(|x| {
                    x.0 == g
                        && x.1
                            .iter()
                            .zip(&known)
                            .all(|(&a, k)| k.is_none_or(|k| k == a))
                }) =>
            {
                Some(id)
            }
            _ => None,
        };
        let fixed = known
            .iter()
            .copied()
            .collect::<Option<Vec<Ty>>>()
            .and_then(|args| self.instantiate(g, args));
        let want = fixed.or(want);
        let Some(args) = args else {
            if !fields.is_empty() {
                // A payload case named without a call: not typed here.
                return Some(Ty::Unknown);
            }
            if self.lambdas > 0 && Some(g) == self.prelude_option_id() && tok.text() == "None" {
                self.prelude_none_values.insert(span(e));
            }
            // A sibling's type may have been passed down as `want`, so a
            // unit case is recorded either way.
            let case = InferredCase {
                generic: g,
                case: c,
                args: Vec::new(),
            };
            self.inferred_cases.insert(span(e), case);
            if want.is_none() && direct {
                self.cannot_infer(e, &tok, g);
            }
            return Some(want.map_or(Ty::Unknown, Ty::Enum));
        };
        let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
        let labels: Vec<_> = args.iter().map(arg_label).collect();
        let Some(slots) = case_slots(&labels, &names) else {
            for a in &args {
                self.walk(a);
            }
            self.case_arity(e, tok.text(), fields.len(), args.len());
            return Some(Ty::Unknown);
        };
        let values: Vec<Option<SyntaxNode>> = args
            .iter()
            .map(|a| a.children().find(|c| is_expr(c.kind())))
            .collect();
        if Some(g) == self.prelude_option_id() && tok.text() == "Some" {
            if let [Some(value)] = values.as_slice() {
                self.prelude_some_calls.insert(span(e));
                self.option_payload_values.insert(span(e), value.clone());
            }
        }
        if let Some(id) = want {
            let payload = self.enums[id as usize].cases[c].payload.clone();
            for (v, &k) in values.iter().zip(&slots) {
                let Some(v) = v else { continue };
                let t = self.expr_as(v, payload[k]);
                self.expect(payload[k], t, v);
            }
            return Some(Ty::Enum(id));
        }
        // Infer the arguments from the payload values.
        let mut inferred = known;
        // A parameter whose value is untyped: not inferable, but no error.
        let mut blocked = false;
        let mut typed = Vec::new();
        let mut built = Vec::new();
        for (v, &k) in values.iter().zip(&slots) {
            let Some(v) = v else { continue };
            let t = if self.lambdas > 0 && self.prelude_some_calls.contains(&span(e)) {
                self.expr_as(v, Ty::Unknown)
            } else {
                self.expr(v)
            };
            built.push((k, t, v.clone()));
            if let Some(p) = fields[k].1 {
                if t == Ty::IntLit && inferred[p].is_none() {
                    self.literal_range(Int::I64, v);
                }
                match inferred[p] {
                    None if !matches!(t, Ty::Unknown | Ty::Ref(_) | Ty::Never) => {
                        inferred[p] = Some(t.defaulted());
                    }
                    Some(prev) => self.expect(prev, t, v),
                    None => blocked = true,
                }
            } else {
                typed.push((k, t, v.clone()));
            }
        }
        let Some(args) = inferred.into_iter().collect::<Option<Vec<Ty>>>() else {
            if !blocked && direct {
                self.cannot_infer(e, &tok, g);
            }
            return Some(Ty::Unknown);
        };
        let Some(id) = self.instantiate(g, args) else {
            return Some(Ty::Unknown);
        };
        let number = built.iter().find(|(k, _, v)| {
            fields[*k].1.is_some() && mobius_syntax::integer_literal(v).is_some()
        });
        for (k, t, v) in typed {
            let p = self.enums[id as usize].cases[c].payload[k];
            let before = self.diags.len();
            self.expect_owned(p, t, &v);
            if let Some((_, _, n)) = number.filter(|_| self.holds_default(p).0) {
                for d in &mut self.diags[before..] {
                    d.notes.push(format!(
                        "`{}` is an `i64` here; write another number type, as in `1 as u8`",
                        n.text()
                    ));
                }
            }
        }
        let case = InferredCase {
            generic: g,
            case: c,
            args: built,
        };
        self.inferred_cases.insert(span(e), case);
        Some(Ty::Enum(id))
    }

    /// E0401 for a generic enum case whose type arguments nothing fixes:
    /// no expected type and no payload value that names them.
    fn cannot_infer(&mut self, e: &SyntaxNode, tok: &SyntaxToken, g: u32) {
        if self.loose > 0 {
            return;
        }
        let def = &self.generics[g as usize];
        let example = format!(
            "{}<{}>",
            def.name,
            def.params
                .iter()
                .map(|_| "i64")
                .collect::<Vec<_>>()
                .join(", ")
        );
        let name = tok.text();
        let d = Diagnostic::error(
            "E0401",
            format!(
                "cannot infer the type of `{name}`: nothing says what `{}` it is",
                def.name
            ),
            span(e),
        )
        .with_note(format!(
            "give it an expected type, as in `let x: {example} = ...` (spec §4.6, §9)"
        ));
        self.diags.push(d);
    }

    /// Whether `e` is a payload-less generic case (`None`, `(None)`,
    /// `{ None }`, `Option.None`) that needs an expected type: typed after
    /// its siblings so that they can supply one.
    fn defers(&mut self, e: &SyntaxNode) -> bool {
        let mut e = e.clone();
        loop {
            let inner = match e.kind() {
                K::PAREN_EXPR => e.children().find(|c| is_expr(c.kind())),
                K::BLOCK => {
                    let stmts: Vec<_> = e.children().collect();
                    match stmts.as_slice() {
                        [s] if s.kind() == K::EXPR_STMT => s.children().find(|c| is_expr(c.kind())),
                        [s] if is_expr(s.kind()) => Some(s.clone()),
                        _ => None,
                    }
                }
                _ => break,
            };
            match inner {
                Some(i) => e = i,
                None => return false,
            }
        }
        self.generic_head(&e).is_some_and(|h| {
            self.generics[h.generic as usize].cases[h.case].1.is_empty()
                && h.known.iter().any(Option::is_none)
        })
    }

    /// Type `e` where its siblings' first known type `want` is expected;
    /// with none known, it stays untyped without an error.
    fn deferred(&mut self, e: &SyntaxNode, want: Ty) -> Ty {
        if matches!(want, Ty::Unknown | Ty::Ref(_) | Ty::Never) {
            self.loose += 1;
            let t = self.expr(e);
            self.loose -= 1;
            return t;
        }
        self.expr_as(e, want)
    }

    /// Whether `name` is a case of any enum, generic or not. A lowercase case of
    /// another module's enum is not in the way of a name.
    fn is_case_name(&self, name: &str) -> bool {
        let near = |foreign: bool| !foreign || name.starts_with(char::is_uppercase);
        (self.enums.iter())
            .filter(|d| d.generic.is_none() && near(d.foreign))
            .any(|d| d.cases.iter().any(|c| c.name == name))
            || (self.generics.iter())
                .filter(|d| near(d.module.is_some()))
                .any(|d| d.cases.iter().any(|(n, _)| n == name))
    }

    /// E0501 for a case pattern matched against a value that is not an enum.
    fn case_on_non_enum(&mut self, pat: &SyntaxNode, name: &str, ty: Ty) {
        self.diags.push(Diagnostic::error(
            "E0501",
            format!(
                "case pattern `{name}` cannot match a value of type {}",
                self.tn(ty)
            ),
            span(pat),
        ));
    }

    fn case_index(&self, id: u32, name: &str) -> Option<usize> {
        self.enums[id as usize]
            .cases
            .iter()
            .position(|c| c.name == name)
    }

    fn bad_pattern(&mut self, pat: &SyntaxNode, what: &str, id: u32) {
        self.diags.push(Diagnostic::error(
            "E0501",
            format!(
                "{what} pattern cannot match a value of enum `{}`",
                self.enums[id as usize].name
            ),
            span(pat),
        ));
    }

    /// Lower a pattern matched against a value of type `ty` for the
    /// exhaustiveness check, reporting (E0501) a pattern that cannot match
    /// a value of an enum. `None` after an error.
    fn lower_pattern(&mut self, pat: &SyntaxNode, ty: Ty) -> Option<Pat> {
        let ty = match self.matched(ty.into()) {
            Ty::Union(u) => Ty::Enum(self.union_enum(u)),
            t => t,
        };
        let on_enum = match ty {
            Ty::Enum(id) => Some(id),
            _ => None,
        };
        if let Some(u) = on_enum.and_then(|id| self.union_of(id)) {
            if let Some(p) = self.union_pattern(pat, u) {
                return p;
            }
        }
        match pat.kind() {
            K::WILDCARD_PAT | K::REST_PAT => Some(Pat::Wild),
            K::IDENT_PAT => {
                let tok = first_token(pat, K::IDENT)?;
                if tok.text() == "null" {
                    // Reported when the arm's bindings are declared.
                    return None;
                }
                if self.new_names {
                    let case = on_enum.and_then(|id| Some((id, self.case_index(id, tok.text())?)));
                    return match case {
                        Some((id, c)) if self.enums[id as usize].cases[c].payload.is_empty() => {
                            self.case_for_every_value(pat, tok.text(), id);
                            None
                        }
                        _ => Some(Pat::Wild),
                    };
                }
                let Some(id) = on_enum else {
                    if !ty.is_opaque() && self.is_case_name(tok.text()) {
                        self.case_on_non_enum(pat, tok.text(), ty);
                        if let Some(d) = self.diags.last_mut() {
                            d.notes.push(format!(
                                "`{}` is the name of an enum case, so here it is not a new name; use another name to bind the value",
                                tok.text()
                            ));
                        }
                        return None;
                    }
                    // Here a case has the same look as a new name.
                    let case = names_capital(pat) || self.is_case_name(tok.text());
                    return Some(if case && !self.blunt_patterns {
                        Pat::Unseen
                    } else {
                        Pat::Wild
                    });
                };
                match self.case_index(id, tok.text()) {
                    Some(c) => {
                        self.check_arity(&tok, id, c, 0, false, false)?;
                        Some(Pat::Ctor(ty, c, Vec::new()))
                    }
                    // Case names are capitalised; a capitalised name that is
                    // not a case of this enum is a typo, not a binding.
                    None if tok.text().starts_with(|c: char| c.is_ascii_uppercase()) => {
                        self.no_such_case(&tok, id);
                        None
                    }
                    None => Some(Pat::Wild),
                }
            }
            K::CASE_PAT => {
                if let Some(p) = child(pat, K::PATH) {
                    if !self.check_qualified(&p) {
                        return None;
                    }
                }
                let fields = case_fields(pat);
                let Some(id) = on_enum else {
                    if !ty.is_opaque() {
                        let name =
                            case_name(pat).map_or_else(String::new, |t| t.text().to_string());
                        self.case_on_non_enum(pat, &name, ty);
                        return None;
                    }
                    // Outside the typed subset: refutable, contents unknown.
                    for f in &fields {
                        self.lower_pattern(f, Ty::Unknown)?;
                    }
                    return Some(Pat::Unseen);
                };
                let tok = case_name(pat)?;
                if let Some(q) = case_qualifier(pat) {
                    let name = self.enums[id as usize].name.clone();
                    let ids = path_idents(pat);
                    let written = ids[..ids.len() - 1]
                        .iter()
                        .map(|t| t.text())
                        .collect::<Vec<_>>()
                        .join(".");
                    let generic_name = self.enums[id as usize]
                        .generic
                        .as_ref()
                        .map(|(g, _)| self.generics[*g as usize].name.clone());
                    let resolved = self.canon(&written);
                    let names =
                        |head: &String| *head == name || Some(head) == generic_name.as_ref();
                    if !names(&resolved)
                        && !self.alias_head(pat, &written).is_some_and(|h| names(&h))
                    {
                        self.diags.push(Diagnostic::error(
                            "E0501",
                            format!(
                                "pattern names enum `{}`, but the value is of enum `{name}`",
                                q.text()
                            ),
                            tspan(&q),
                        ));
                        return None;
                    }
                }
                let Some(c) = self.case_index(id, tok.text()) else {
                    self.no_such_case(&tok, id);
                    return None;
                };
                let rest = fields.iter().any(|f| f.kind() == K::REST_PAT);
                let got = fields.iter().filter(|f| f.kind() != K::REST_PAT).count();
                let parens = first_token(pat, K::L_PAREN).is_some();
                self.check_arity(&tok, id, c, got, rest, parens)?;
                let payload = self.enums[id as usize].cases[c].payload.clone();
                let mut sub = vec![Pat::Wild; payload.len()];
                let mut ok = true;
                for (f, k) in field_slots(&fields, payload.len()) {
                    match self.lower_pattern(&f, payload[k]) {
                        Some(p) => sub[k] = p,
                        None => ok = false,
                    }
                }
                ok.then_some(Pat::Ctor(ty, c, sub))
            }
            K::OR_PAT => {
                let mut alts = Vec::new();
                let mut ok = true;
                for alt in pat.children() {
                    match self.lower_pattern(&alt, ty) {
                        Some(p) => alts.push(p),
                        None => ok = false,
                    }
                }
                ok.then_some(Pat::Or(alts))
            }
            K::LITERAL_PAT | K::RANGE_PAT => {
                if let Some(id) = on_enum {
                    let what = match pat.kind() {
                        K::LITERAL_PAT => "a literal",
                        _ => "a range",
                    };
                    self.bad_pattern(pat, what, id);
                    return None;
                }
                if !self.literal_pattern_fits(pat, ty) {
                    return None;
                }
                // `true` and `false` say what an unknown value is. No other
                // literal or range covers a type, known or not.
                let truth = first_token(pat, K::TRUE_KW).is_some();
                let boolean = truth || first_token(pat, K::FALSE_KW).is_some();
                Some(match ty {
                    Ty::Bool | Ty::Unknown if boolean && !self.blunt_patterns => {
                        Pat::Ctor(Ty::Bool, truth.into(), vec![])
                    }
                    _ => Pat::Lit,
                })
            }
            K::STRUCT_PAT | K::TUPLE_PAT | K::SLICE_PAT => {
                if let Some(id) = on_enum {
                    let what = match pat.kind() {
                        K::STRUCT_PAT => "a struct",
                        K::TUPLE_PAT => "a tuple",
                        _ => "a slice",
                    };
                    self.bad_pattern(pat, what, id);
                    return None;
                }
                let ty = if self.blunt_patterns { Ty::Unknown } else { ty };
                let parts = self.pattern_parts(pat, ty)?;
                let mut slots = match ty {
                    Ty::Struct(id) => vec![Pat::Wild; self.structs[id as usize].fields.len()],
                    _ => vec![Pat::Wild; parts.len()],
                };
                for (i, (c, part)) in pat.children().zip(parts).enumerate() {
                    let (sub, slot) = match (c.kind(), ty) {
                        (K::FIELD_PAT, Ty::Struct(id)) => {
                            let name = first_token(&c, K::IDENT)?;
                            let fields = &self.structs[id as usize].fields;
                            let slot = fields.iter().position(|f| f.name == name.text())?;
                            (c.children().next(), slot)
                        }
                        (K::FIELD_PAT, _) => (c.children().next(), i),
                        (K::REST_PAT, _) => continue,
                        _ => (Some(c), i),
                    };
                    if let Some(s) = sub {
                        slots[slot] = self.lower_pattern(&s, part)?;
                    }
                }
                Some(match pat.kind() {
                    K::SLICE_PAT if self.open_slices => Pat::Wild,
                    K::SLICE_PAT if slots.len() == 1 && child(pat, K::REST_PAT).is_some() => {
                        Pat::Wild
                    }
                    K::SLICE_PAT if ty == Ty::Unknown => Pat::Unseen,
                    K::SLICE_PAT => Pat::Lit,
                    _ => Pat::whole(ty, slots),
                })
            }
            K::OK_PAT | K::ERROR_CASE_PAT | K::ERROR_BIND_PAT => {
                if let Some(id) = on_enum {
                    self.bad_pattern(pat, "an error-union", id);
                    return None;
                }
                if !ty.is_opaque() {
                    self.diags.push(Diagnostic::error(
                        "E0501",
                        format!(
                            "error-union pattern cannot match a value of type {}",
                            self.tn(ty)
                        ),
                        span(pat),
                    ));
                    return None;
                }
                Some(Pat::Unseen)
            }
            _ => {
                self.diags.push(Diagnostic::error(
                    "E0501",
                    "unexpected pattern in a match arm",
                    span(pat),
                ));
                None
            }
        }
    }

    /// The union whose pattern enum is `id`, if any.
    fn union_of(&self, id: u32) -> Option<u32> {
        self.union_enums
            .iter()
            .find_map(|(&u, &e)| (e == id).then_some(u))
    }

    /// Lower an `ok(p)`, `error.Case(...)` or `error e` pattern against
    /// union `u` (§8.4). None for any other pattern, which is lowered as
    /// on an enum; Some(None) after an error.
    fn union_pattern(&mut self, pat: &SyntaxNode, u: u32) -> Option<Option<Pat>> {
        let id = self.union_enum(u);
        let shown = self.tn(Ty::Union(u));
        Some(match pat.kind() {
            K::OK_PAT => {
                let subs: Vec<SyntaxNode> = pat.children().collect();
                let [sub] = subs.as_slice() else {
                    self.diags.push(Diagnostic::error(
                        "E0501",
                        format!("`ok` takes one pattern, but the pattern has {}", subs.len()),
                        span(pat),
                    ));
                    return Some(None);
                };
                let ok = self.unions[u as usize].ok;
                self.lower_pattern(sub, ok)
                    .map(|p| Pat::Ctor(Ty::Enum(id), 0, vec![p]))
            }
            K::ERROR_CASE_PAT => {
                let tok = case_name(pat)?;
                let Some(c) = self.case_index(id, &format!("error.{}", tok.text())) else {
                    if self.unions[u as usize].set.is_none() {
                        // The set is not known: any case may be in it.
                        for f in case_fields(pat) {
                            self.lower_pattern(&f, Ty::Unknown)?;
                        }
                        return Some(Some(Pat::Lit));
                    }
                    let cases = self.enums[id as usize].cases[1..]
                        .iter()
                        .map(|c| format!("`{}`", c.name))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.diags.push(Diagnostic::error(
                        "E0501",
                        format!(
                            "error union `{shown}` has no error `{}`; its errors are {cases}",
                            tok.text()
                        ),
                        tspan(&tok),
                    ));
                    return Some(None);
                };
                let fields = case_fields(pat);
                let rest = fields.iter().any(|f| f.kind() == K::REST_PAT);
                let got = fields.iter().filter(|f| f.kind() != K::REST_PAT).count();
                let parens = first_token(pat, K::L_PAREN).is_some();
                if self.check_arity(&tok, id, c, got, rest, parens).is_none() {
                    return Some(None);
                }
                let payload = self.enums[id as usize].cases[c].payload.clone();
                let mut sub = vec![Pat::Wild; payload.len()];
                let mut ok = true;
                for (f, k) in field_slots(&fields, payload.len()) {
                    match self.lower_pattern(&f, payload[k]) {
                        Some(p) => sub[k] = p,
                        None => ok = false,
                    }
                }
                ok.then_some(Pat::Ctor(Ty::Enum(id), c, sub))
            }
            K::ERROR_BIND_PAT => {
                let cases = &self.enums[id as usize].cases;
                let alts: Vec<Pat> = (1..cases.len())
                    .map(|c| Pat::Ctor(Ty::Enum(id), c, vec![Pat::Wild; cases[c].payload.len()]))
                    .collect();
                Some(Pat::Or(alts))
            }
            _ => return None,
        })
    }

    /// E0501 unless a case pattern gives `got` payload patterns (`rest`:
    /// with `..`) for case `c`. `Empty()` on a unit case is as good as `Empty`.
    fn check_arity(
        &mut self,
        tok: &SyntaxToken,
        id: u32,
        c: usize,
        got: usize,
        rest: bool,
        parens: bool,
    ) -> Option<()> {
        let case = &self.enums[id as usize].cases[c];
        let want = case.payload.len();
        let fits = if rest { got <= want } else { got == want };
        if fits || (want == 0 && parens && got == 0) {
            return Some(());
        }
        let name = case.name.clone();
        self.diags.push(Diagnostic::error(
            "E0501",
            format!("case `{name}` has {want} payload field(s), but the pattern has {got}"),
            tspan(tok),
        ));
        None
    }

    fn no_such_case(&mut self, tok: &SyntaxToken, id: u32) {
        let def = &self.enums[id as usize];
        let cases = def
            .cases
            .iter()
            .map(|c| format!("`{}`", c.name))
            .collect::<Vec<_>>()
            .join(", ");
        let msg = format!(
            "enum `{}` has no case `{}`; its cases are {cases}",
            def.name,
            tok.text()
        );
        let mut d = Diagnostic::error("E0501", msg, tspan(tok));
        if let Some(at) = def.name_span.clone() {
            d = d.with_label(at, "enum declared here");
        }
        self.diags.push(d);
    }

    /// Exhaustiveness (E0501) of a match on a value of type `ty` that is not
    /// an enum, whose arms without a guard have the patterns `rows`.
    fn value_covered(&mut self, e: &SyntaxNode, arms: &[SyntaxNode], rows: &[Vec<Pat>], ty: Ty) {
        let ty = self.deref_ty(ty);
        // What is not known may match everything.
        let rows: Vec<_> = rows.iter().map(|r| vec![r[0].at_most()]).collect();
        let cover = Cover::new(self);
        if !cover.has_values(ty) {
            return;
        }
        let Some(missing) = cover.witness(&rows, 1) else {
            return;
        };
        let too_large = cover.too_large();
        // Reported here, so not again as a `never` that is not proven.
        self.open_matches.remove(&span(e));
        let missing = &missing[0];
        let at = first_token(e, K::MATCH_KW).map_or_else(|| span(e), |t| tspan(&t));
        if too_large {
            self.match_too_large(at);
            return;
        }
        let on = match ty {
            Ty::Struct(_) => format!(" on struct `{}`", self.tn(ty)),
            Ty::Tuple(_) => format!(" on tuple `{}`", self.tn(ty)),
            Ty::Enum(_) => format!(" on enum `{}`", self.tn(ty)),
            Ty::Union(_) => format!(" on error union `{}`", self.tn(ty)),
            Ty::Unknown => String::new(),
            _ => format!(" on `{}`", self.tn(ty)),
        };
        let message = format!("match{on} is not exhaustive: missing `{missing}`");
        let mut d = Diagnostic::error("E0501", message, at);
        if let Some(last) = arms.last() {
            let (at, text) = insert_arms(last, &[format!("{missing} => todo()")]);
            d = d.with_fix(
                "add an arm for the missing values",
                Applicability::MachineApplicable,
                vec![Edit {
                    span: at..at,
                    replacement: text,
                }],
            );
        }
        self.diags.push(d);
    }

    /// Exhaustiveness (E0501) and reachability (W0502) of a match on enum
    /// `id`. Skipped, returning false, when an arm's pattern is invalid.
    fn match_cases(&mut self, e: &SyntaxNode, arms: &[SyntaxNode], id: u32) -> bool {
        let ty = Ty::Enum(id);
        let mut pats = Vec::new();
        let mut valid = true;
        for arm in arms {
            let p = match arm_pattern(arm) {
                Some(p) => self.lower_pattern(&p, ty),
                None => Some(Pat::Lit),
            };
            valid &= p.is_some();
            pats.push(p);
        }
        if !valid {
            return false;
        }
        let mut rows: Vec<Vec<Pat>> = Vec::new();
        let mut unreachable = Vec::new();
        let cover = Cover::new(self);
        for (arm, p) in arms.iter().zip(pats.into_iter().flatten()) {
            if !cover.useful(&rows, std::slice::from_ref(&p)) {
                unreachable.push(arm);
                continue;
            }
            // A guarded arm may fail, so it covers nothing for exhaustiveness.
            if child(arm, K::MATCH_GUARD).is_none() {
                rows.push(vec![p]);
            }
        }
        for arm in unreachable {
            self.unreachable_arm(arm);
        }
        let readings = self.readings(arms, ty, rows);
        let at = first_token(e, K::MATCH_KW).map_or_else(|| span(e), |t| tspan(&t));
        let cover = Cover::new(self);
        let def = &self.enums[id as usize];
        let missing: Vec<(&EnumCase, String)> = def
            .cases
            .iter()
            .enumerate()
            .filter_map(|(c, case)| {
                let missing = readings.iter().find_map(|r| cover.missing_case(r, id, c));
                Some((case, missing?))
            })
            .collect();
        if missing.is_empty() {
            return true;
        }
        if cover.too_large() {
            self.match_too_large(at);
            return true;
        }
        let names = missing
            .iter()
            .map(|(_, w)| format!("`{w}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut d = Diagnostic::error(
            "E0501",
            format!(
                "match on {} `{}` is not exhaustive: missing {names}",
                if self.union_enums.values().any(|&x| x == id) {
                    "error union"
                } else {
                    "enum"
                },
                def.display
            ),
            at,
        );
        for (c, _) in &missing {
            if let Some(at) = c.name_span.clone() {
                d = d.with_label(at, format!("`{}` declared here", c.name));
            }
        }
        if let Some(last) = arms.last() {
            let arms_text: Vec<String> = missing
                .iter()
                .map(|(c, w)| {
                    let whole = *w == c.name && !c.payload.is_empty();
                    format!("{w}{} => todo()", if whole { "(..)" } else { "" })
                })
                .collect();
            let (at, text) = insert_arms(last, &arms_text);
            d = d.with_fix(
                "add arms for the missing cases",
                Applicability::MachineApplicable,
                vec![Edit {
                    span: at..at,
                    replacement: text,
                }],
            );
        }
        self.diags.push(d);
        true
    }

    fn unreachable_arm(&mut self, arm: &SyntaxNode) {
        // Remove the arm with the line break before it and a trailing comma.
        let mut start = span(arm).start;
        let mut prev = arm.prev_sibling_or_token();
        while let Some(t) = prev.as_ref().and_then(|p| p.as_token().cloned()) {
            if !t.kind().is_trivia() {
                break;
            }
            start = tspan(&t).start;
            prev = t.prev_sibling_or_token();
        }
        let mut end = span(arm).end;
        let mut next = arm.next_sibling_or_token();
        while let Some(t) = next.as_ref().and_then(|p| p.as_token().cloned()) {
            if t.kind() == K::COMMA {
                end = tspan(&t).end;
                break;
            }
            if !matches!(t.kind(), K::WHITESPACE | K::COMMENT) {
                break;
            }
            next = t.next_sibling_or_token();
        }
        self.diags.push(
            Diagnostic::warning(
                "W0502",
                "unreachable match arm: earlier arms already match every value it could",
                span(arm),
            )
            .with_fix(
                "remove the arm",
                Applicability::MachineApplicable,
                vec![Edit {
                    span: start..end,
                    replacement: String::new(),
                }],
            ),
        );
    }

    /// `assertEq(a, b)`: two values of one type (§17).
    fn assert_eq(&mut self, e: &SyntaxNode, args: &[Option<(Ty, SyntaxNode)>]) {
        match args {
            // A `String` compares with a `&str` (both are text).
            [Some((a, _)), Some((b, bn))] => {
                let text = |t: Ty| matches!(t, Ty::Str | Ty::String);
                if !(text(*a) && text(*b)) {
                    self.expect(*a, *b, bn);
                }
            }
            [_, _] => {}
            _ => self.diags.push(Diagnostic::error(
                "E0309",
                format!(
                    "wrong number of arguments: `assertEq` takes 2, found {}",
                    args.len()
                ),
                span(e),
            )),
        }
    }

    /// `skip("reason")`: only in a test body, with one string (§17).
    fn skip(&mut self, e: &SyntaxNode, args: &[Option<(Ty, SyntaxNode)>]) {
        if !self.in_test {
            let at = e.first_child().map_or_else(|| span(e), |c| span(&c));
            self.diags.push(
                Diagnostic::error("E0308", "cannot find `skip` in this scope", at).with_note(
                    "`skip` ends a test; it is in scope only in a `test` body (spec §17)",
                ),
            );
            return;
        }
        match args {
            [Some((t, n))] => self.expect(Ty::Str, *t, n),
            [_] => {}
            _ => self.diags.push(Diagnostic::error(
                "E0309",
                format!(
                    "wrong number of arguments: `skip` takes 1, found {}",
                    args.len()
                ),
                span(e),
            )),
        }
    }

    fn call(&mut self, e: &SyntaxNode, expected: Ty) -> Ty {
        let start_diags = self.diags.len();
        self.iterator_values.remove(&span(e));
        self.option_unwrap_access.remove(&span(e));
        self.option_unwrap_views.remove(&span(e));
        self.checked_collection_lookups.remove(&span(e));
        self.checked_collection_receiver_access.remove(&span(e));
        self.checked_map_views.remove(&span(e));
        self.option_fallback_callbacks.remove(&span(e));
        self.list_payload_views.remove(&span(e));
        self.checked_std_receiver_modes.remove(&span(e));
        self.option_predicate_calls.remove(&span(e));
        self.checked_iterator_next.remove(&span(e));
        self.checked_method_results.remove(&span(e));
        self.checked_string_results.remove(&span(e));
        self.declared_results.remove(&span(e));
        let t = self.call_inner(e, expected);
        let Some(c) = e.children().find(|c| is_expr(c.kind())) else {
            return t;
        };
        if t == Ty::Unknown {
            self.note_fallback(e, &c);
        }
        if t.is_opaque() && !self.declared_results.contains_key(&span(e)) {
            if let (Some((sig, skip)), Some(list)) =
                (self.declared_callee(&c), child(e, K::ARG_LIST))
            {
                if !list.children().any(|c| c.kind() == K::SPREAD) {
                    let clean = !self.errors_since(start_diags);
                    let args: Vec<_> = call_arguments(&list).collect();
                    self.declared_call(e, &sig, skip, &args, clean);
                }
            }
        }
        if c.kind() == K::FIELD_EXPR && !self.errors_since(start_diags) {
            if first_token(&c, K::IDENT).is_some_and(|m| m.text() == "unwrap")
                && has_positional_args(e, 0)
                && self.module_callee(&c).is_none()
            {
                if let Some(receiver) = c.children().find(|n| is_expr(n.kind())) {
                    let receiver_ty = self.std_callee(Some(&c)).map_or(Ty::Unknown, |(ty, _)| ty);
                    if let Some(ret) = self.checked_option_unwrap(e, &receiver, receiver_ty) {
                        self.checked_method_results.insert(span(e), ret);
                        return ret;
                    }
                }
            }
            if let Some(reference) = self.iterator_call_reference(e, &c) {
                if let Some(mode) = self.checked_iterator_receiver_mode(e, &c) {
                    self.checked_std_receiver_modes.insert(span(e), mode);
                }
                self.iterator_values.insert(span(e), reference);
                if let IteratorValue::Payload(IteratorItem::Value(ty, access)) = reference {
                    if !ty.is_opaque()
                        && self.prelude_option_id().is_some()
                        && first_token(&c, K::IDENT).is_some_and(|m| m.text() == "next")
                    {
                        let storage = match access {
                            Some(access) => Storage::CheckedIteratorReference(access),
                            None if self.copy_of(ty) == Some(true) => Storage::OwnedCopy,
                            None => Storage::Owned,
                        };
                        self.checked_iterator_next.insert(span(e), storage);
                    }
                }
                if matches!(reference, IteratorValue::Cursor(_)) {
                    self.expr_owner.insert(span(e), Owner::StdIter);
                }
                if let IteratorValue::Item(IteratorItem::Value(ty, None)) = reference {
                    return ty;
                }
            }
        }
        let item_access = match self.string_iterator_item(e) {
            Some(Ty::Str) => Some(Some(BorrowAccess::Shared)),
            Some(_) => Some(None),
            None if self.split_calls.contains(&span(e)) => Some(Some(BorrowAccess::Shared)),
            None => match self.std_callee(Some(&c)) {
                Some((Ty::List(_), method))
                    if matches!(method.as_str(), "windows" | "chunks")
                        && has_single_positional_arg(e) =>
                {
                    Some(Some(BorrowAccess::Shared))
                }
                _ => None,
            },
        };
        if let Some(access) = item_access {
            if self.split_calls.contains(&span(e)) || self.string_iterator_item(e).is_some() {
                self.checked_std_receiver_modes
                    .insert(span(e), SelfMode::Shared);
            }
            self.iterator_producers.insert(span(e), access);
            self.expr_owner.insert(span(e), Owner::StdIter);
        }
        if self.std_iter_adapter(e, &c) {
            self.expr_owner.insert(span(e), Owner::StdIter);
            if first_token(&c, K::IDENT).is_some_and(|m| m.text() == "filter")
                && c.children()
                    .find(|n| is_expr(n.kind()))
                    .is_some_and(|recv| self.string_view_receivers.contains(&span(&recv)))
            {
                self.string_view_filters.insert(span(e));
                return Ty::Iter(self.composites.elems.id(Ty::Str));
            }
        }
        let fixed = self.cap_rets.get(&span(&c)).copied();
        let checked_args = !self.errors_since(start_diags);
        if c.kind() == K::FIELD_EXPR
            && first_token(&c, K::IDENT).is_some_and(|m| matches!(m.text(), "first" | "last"))
        {
            if let Some(IteratorValue::Set(item, _)) = c
                .children()
                .find(|receiver| is_expr(receiver.kind()))
                .and_then(|receiver| self.iterator_value(&receiver))
            {
                let ret = if checked_args && has_positional_args(e, 0) {
                    self.option_of(item).map_or(Ty::Unknown, |ret| {
                        self.record_collection_lookup(e, item, BorrowAccess::Shared);
                        ret
                    })
                } else {
                    Ty::Unknown
                };
                self.checked_method_results.insert(span(e), ret);
                return ret;
            }
        }
        if let Some(element) = self.checked_list_map_element(&c) {
            let ret = checked_args
                .then(|| self.checked_list_map_result(e, element))
                .flatten()
                .unwrap_or(Ty::Unknown);
            self.checked_method_results.insert(span(e), ret);
            return ret;
        }
        if let Some((rt, method)) = self.std_callee(Some(&c)) {
            if matches!(rt, Ty::String | Ty::Str)
                && matches!(method.as_str(), "startsWith" | "endsWith")
            {
                let result = checked_args
                    .then(|| self.lambda_method_ret(e, &c))
                    .flatten();
                if let Some(ret) = result {
                    self.checked_string_results.insert(span(e), None);
                    self.checked_method_results.insert(span(e), ret);
                    return ret;
                }
                return t;
            }
            if checked_args && has_positional_args(e, 0) {
                if let Some(ret) = self.string_result(rt, &method) {
                    let access = (ret == Ty::Str).then_some(BorrowAccess::Shared);
                    self.checked_string_results.insert(span(e), access);
                    self.checked_method_results.insert(span(e), ret);
                    return ret;
                }
            }
            if checked_args {
                if let Some(ret) = self.std_index_result(e, rt, &method) {
                    // An optional position borrows nothing of the receiver.
                    if ret == Ty::Int(Int::I64) {
                        self.checked_collection_receiver_access
                            .insert(span(e), BorrowAccess::Shared);
                    }
                    self.checked_method_results.insert(span(e), ret);
                    return ret;
                }
            }
            if matches!(rt, Ty::Map(_) | Ty::List(_))
                && method == "isEmpty"
                && checked_args
                && has_positional_args(e, 0)
            {
                self.checked_collection_receiver_access
                    .insert(span(e), BorrowAccess::Shared);
                self.checked_method_results.insert(span(e), Ty::Bool);
                return Ty::Bool;
            }
            if let Ty::List(list) = rt {
                if matches!(method.as_str(), "iter" | "iterMut" | "intoIter")
                    && !has_positional_args(e, 0)
                {
                    self.checked_method_results.insert(span(e), Ty::Unknown);
                    return Ty::Unknown;
                }
                if matches!(method.as_str(), "first" | "last" | "get" | "getMut") {
                    let ret = checked_args
                        .then(|| self.checked_list_lookup(e, &c, list, &method))
                        .flatten()
                        .unwrap_or(Ty::Unknown);
                    if !ret.is_opaque() {
                        let access = if method == "getMut" {
                            BorrowAccess::Exclusive
                        } else {
                            BorrowAccess::Shared
                        };
                        self.checked_collection_receiver_access
                            .insert(span(e), access);
                    }
                    self.checked_method_results.insert(span(e), ret);
                    return ret;
                }
            }
            if matches!(rt, Ty::Map(_)) || self.is_prelude_option(rt) {
                let ret = if checked_args {
                    fixed
                        .or_else(|| self.map_option_result(e, rt, &method))
                        .unwrap_or(Ty::Unknown)
                } else {
                    Ty::Unknown
                };
                self.checked_method_results.insert(span(e), ret);
                return ret;
            }
        }
        let ret = fixed.or_else(|| self.lambda_method_ret(e, &c)).unwrap_or(t);
        if !checked_args {
            self.checked_collection_receiver_access.remove(&span(e));
        }
        ret
    }

    fn checked_option_callback_result(
        &self,
        operand: &SyntaxNode,
        parameter: &SyntaxNode,
    ) -> Option<(IteratorItem, Vec<Span>)> {
        let mut branches = Vec::new();
        if !option_callback_tails(operand, &mut branches) {
            return None;
        }
        let joined = branches.len() > 1;
        let mut item = None;
        let mut empty = Vec::new();
        for branch in branches {
            let at = span(&branch);
            if self.prelude_none_values.contains(&at) {
                empty.push(at);
                continue;
            }
            let payload = self.option_payload_values.get(&at)?;
            let &candidate @ IteratorItem::Value(ty, access) =
                self.checked_expression_items.get(&span(payload))?
            else {
                return None;
            };
            if matches!(ty, Ty::Unknown | Ty::Ref(_) | Ty::Never | Ty::Param(_))
                || item.is_some_and(|previous| previous != candidate)
            {
                return None;
            }
            // Joining exclusive results requires a fresh item on each
            // invocation. A checked callback parameter can prove that.
            if joined && access == Some(BorrowAccess::Exclusive) {
                let pat = child(parameter, K::IDENT_PAT)?;
                let param = single_ident(&pat)?;
                let name = single_ident(&Self::ungroup_expr(payload))?;
                if name.text() != param.text()
                    || first_token(parameter, K::VAR_KW).is_some()
                    || binders(operand)
                        .iter()
                        .any(|name| name.text() == param.text())
                {
                    return None;
                }
            }
            item = Some(candidate);
        }
        Some((item?, empty))
    }

    /// Receiver mode for a successful checked iterator call. Item storage
    /// alone cannot identify a method on an unresolved cursor alias.
    fn checked_iterator_receiver_mode(
        &self,
        call: &SyntaxNode,
        callee: &SyntaxNode,
    ) -> Option<SelfMode> {
        let receiver = callee.children().find(|n| is_expr(n.kind()))?;
        let token = first_token(callee, K::IDENT)?;
        let method = token.text();
        let integer_arg = matches!(
            self.call_args.get(&span(call)).map(Vec::as_slice),
            Some([index]) if index.is_int()
        );
        if self.iterable_item(&receiver).is_some() {
            if !self.has_std_iter_receiver(callee) {
                return None;
            }
            return match method {
                "next" => Some(SelfMode::Mut),
                "filter" | "map" | "last" => Some(SelfMode::Shared),
                "skip" | "take" | "stepBy" | "nth" if !integer_arg => None,
                "takeWhile" | "skipWhile" if !self.iterator_filter_callback(call) => None,
                "inspect" | "find" if !self.iterator_callback(call, false) => None,
                // zip can fall back to an unresolved second item.
                "zip"
                    if first_call_argument(call)
                        .is_none_or(|arg| self.iterable_item(&arg).is_none()) =>
                {
                    None
                }
                _ => Some(SelfMode::Value),
            };
        }
        match method {
            "iterMut" => Some(SelfMode::Mut),
            "intoIter" => Some(SelfMode::Value),
            "windows" | "chunks" if !integer_arg => None,
            "find" if !self.iterator_filter_callback(call) => None,
            _ => Some(SelfMode::Shared),
        }
    }

    fn iterator_call_reference(
        &mut self,
        call: &SyntaxNode,
        callee: &SyntaxNode,
    ) -> Option<IteratorValue> {
        use IteratorValue::{Cursor, Payload};
        let receiver = callee.children().find(|c| is_expr(c.kind()))?;
        let method = first_token(callee, K::IDENT)?;
        let method = method.text();
        let zero = has_positional_args(call, 0);
        let one = has_single_positional_arg(call);
        if let Some(item) = self.iterable_item(&receiver) {
            return match method {
                "next" | "last" | "min" | "max" if zero => Some(Payload(item)),
                "nth" | "find" if one => Some(Payload(item)),
                "rev" | "peekable" if zero => Some(Cursor(item)),
                "filter" if one && self.iterator_filter_callback(call) => Some(Cursor(item)),
                "map" if one && self.iterator_callback(call, false) => {
                    let lambda = ungrouped_lambda(first_call_argument(call)?)?;
                    self.callback_items.get(&span(&lambda)).copied().map(Cursor)
                }
                "filterMap" if one => {
                    let lambda = ungrouped_lambda(first_call_argument(call)?)?;
                    let (item, empty) = self.callback_option_items.get(&span(&lambda))?;
                    self.checked_filter_map_empty_tails
                        .extend(empty.iter().cloned());
                    Some(Cursor(*item))
                }
                "flatMap" if one => {
                    let lambda = ungrouped_lambda(first_call_argument(call)?)?;
                    self.callback_iterable_items
                        .get(&span(&lambda))
                        .copied()
                        .map(Cursor)
                }
                "skip" | "take" | "stepBy" | "takeWhile" | "skipWhile" | "inspect" if one => {
                    Some(Cursor(item))
                }
                "enumerate" if zero => Some(Cursor(self.enumerate_iterator_item(item))),
                "chain" | "zip" if one => {
                    let arg = first_call_argument(call)?;
                    let other = self.iterable_item(&arg).or_else(|| {
                        // Some iterator adapters still lower to List in
                        // ordinary type inference. That cannot prove that
                        // their items are owned.
                        if self.expr_owner.get(&span(&Self::ungroup_expr(&arg)))
                            == Some(&Owner::StdIter)
                        {
                            return None;
                        }
                        let [Ty::List(id)] = self.call_args.get(&span(call))?.as_slice() else {
                            return None;
                        };
                        Some(IteratorItem::value(self.element(*id), None))
                    });
                    if method == "zip" {
                        let other = other.unwrap_or(IteratorItem::Value(Ty::Unknown, None));
                        Some(Cursor(self.iterator_tuple(vec![item, other], None)))
                    } else {
                        (item == other?).then_some(Cursor(item))
                    }
                }
                "copied" | "cloned" if zero => match item {
                    IteratorItem::Value(ty, Some(_)) => Some(Cursor(IteratorItem::value(ty, None))),
                    _ => None,
                },
                _ => None,
            };
        }
        if let Some(IteratorValue::Set(ty, _)) = self.iterator_value(&receiver) {
            return match method {
                "iter" if zero => {
                    let access = Some(BorrowAccess::Shared);
                    self.iterator_producers.insert(span(call), access);
                    Some(Cursor(IteratorItem::Value(ty, access)))
                }
                _ => None,
            };
        }
        let (Ty::List(list), _) = self.std_callee(Some(callee))? else {
            return None;
        };
        let ty = self.element(list);
        if self.prelude_option_id().is_some()
            && method == "find"
            && one
            && (self.method_argument_receiver(&receiver).is_some()
                || !self.shared_pointee(&receiver).is_opaque())
        {
            return Some(Payload(IteratorItem::Value(ty, Some(BorrowAccess::Shared))));
        }
        let access = match method {
            "iter" if zero => Some(BorrowAccess::Shared),
            "iterMut" if zero => Some(BorrowAccess::Exclusive),
            "intoIter" if zero => None,
            "windows" | "chunks" if one => {
                return Some(Cursor(IteratorItem::Value(
                    Ty::List(list),
                    Some(BorrowAccess::Shared),
                )));
            }
            _ => return None,
        };
        Some(Cursor(self.list_iteration_item(list, access)))
    }

    fn enumerate_iterator_item(&mut self, item: IteratorItem) -> IteratorItem {
        self.iterator_tuple(
            vec![IteratorItem::Value(Ty::Int(Int::I64), None), item],
            None,
        )
    }

    /// A supported adapter keeps its receiver's iterator identity for
    /// ownership checks. Its callback and item types still use normal inference.
    fn std_iter_adapter(&self, call: &SyntaxNode, callee: &SyntaxNode) -> bool {
        self.has_std_iter_receiver(callee)
            && has_single_positional_arg(call)
            && first_token(callee, K::IDENT).is_some_and(|method| match method.text() {
                "filter" => self.iterator_filter_callback(call),
                "map" => self.iterator_callback(call, false),
                _ => false,
            })
    }

    fn iterator_filter_callback(&self, call: &SyntaxNode) -> bool {
        self.iterator_callback(call, true)
    }

    fn iterator_callback(&self, call: &SyntaxNode, predicate: bool) -> bool {
        let argument = child(call, K::ARG_LIST)
            .and_then(|args| child(&args, K::ARG))
            .and_then(|arg| arg.children().find(|c| is_expr(c.kind())));
        let (arity, result) = match self.call_args.get(&span(call)).map(Vec::as_slice) {
            Some([Ty::Func(f)]) => {
                if predicate
                    && !argument
                        .as_ref()
                        .is_some_and(|arg| self.has_checked_callback_return(arg))
                {
                    return false;
                }
                let callback = &self.fn_tys[*f as usize];
                (callback.params.len(), callback.ret)
            }
            _ => {
                // An inline lambda on an untyped method still has a known
                // arity and may have a known body type.
                let Some(lambda) = argument.and_then(ungrouped_lambda) else {
                    return false;
                };
                // An explicit return is unchecked here. Its expression is
                // Never even when the value returned by the callback is not bool.
                if predicate && lambda_has_explicit_return(&lambda) {
                    return false;
                }
                let result = self
                    .contextual_lambda_bodies
                    .get(&span(&lambda))
                    .copied()
                    .unwrap_or(Ty::Unknown);
                (lambda_arity(&lambda), result)
            }
        };
        arity == 1 && (!predicate || matches!(result, Ty::Bool | Ty::Never))
    }

    /// Keep return evidence on the callable because function types are interned.
    fn has_checked_callback_return(&self, e: &SyntaxNode) -> bool {
        match e.kind() {
            K::PAREN_EXPR => e
                .children()
                .find(|c| is_expr(c.kind()))
                .is_some_and(|inner| self.has_checked_callback_return(&inner)),
            K::LAMBDA => self.checked_return_lambdas.contains(&span(e)),
            K::PATH_EXPR => single_ident(e).is_some_and(|name| {
                self.lookup(name.text()).map_or_else(
                    || {
                        self.fns
                            .get(name.text())
                            .is_some_and(|sig| !sig.ret.is_opaque())
                    },
                    |local| local.checked_callback_return,
                )
            }),
            K::FIELD_EXPR => self
                .module_callee(e)
                .and_then(|key| self.fns.get(&key))
                .is_some_and(|sig| !sig.ret.is_opaque()),
            _ => false,
        }
    }

    fn has_std_iter_receiver(&self, callee: &SyntaxNode) -> bool {
        callee.kind() == K::FIELD_EXPR
            && callee
                .children()
                .find(|c| is_expr(c.kind()))
                .is_some_and(|receiver| {
                    self.expr_owner.get(&span(&receiver)) == Some(&Owner::StdIter)
                })
    }

    /// A contextual prelude option can fix a deferred fold initializer
    /// before the initializer type fixes the inline callback signature.
    fn fold_seed_want(
        &mut self,
        callee: Option<&SyntaxNode>,
        seed: &SyntaxNode,
        callback: &SyntaxNode,
        expected: Ty,
    ) -> Option<Ty> {
        self.prelude_option_payload(expected)?;
        let (Ty::List(_), _) = self.std_callee(callee)? else {
            return None;
        };
        let seed = seed.children().find(|c| is_expr(c.kind()))?;
        if !self.defers(&seed) {
            return None;
        }
        let callback = ungrouped_lambda(callback.children().find(|c| is_expr(c.kind()))?)?;
        (lambda_arity(&callback) == 2).then_some(expected)
    }

    fn method_argument_slots(sig: &FnSig, args: &[SyntaxNode]) -> Option<Vec<usize>> {
        let labels: Vec<_> = args.iter().map(arg_label).collect();
        let slots = argument_slots(sig, 1, labels.iter().map(Option::as_ref))?;
        Some(slots.into_iter().map(|slot| slot - 1).collect())
    }

    /// Prove argument types for reference-mode evidence.
    fn checked_method_reference(
        &self,
        method: &MethodSignature,
        slots: &[usize],
        values: &[Option<(Ty, SyntaxNode)>],
    ) -> Option<MethodRefResult> {
        let sig = &method.args;
        let mode = method.mode;
        let method = method.reference.as_ref()?;
        let mut ref_args = Vec::new();
        for (&slot, value) in slots.iter().zip(values) {
            let (found, expr) = value.as_ref()?;
            let expected = sig.params[slot + 1];
            if let Some((access, pointee)) = method.ref_params[slot] {
                let expr = Self::ungroup_expr(expr);
                let string_ref = access == BorrowAccess::Shared && *found == Ty::Str;
                let found = match access {
                    BorrowAccess::Shared if string_ref => Ty::Str,
                    BorrowAccess::Shared => self.shared_pointee(&expr),
                    BorrowAccess::Exclusive => self
                        .exclusive_pointees
                        .get(&span(&expr))
                        .copied()
                        .unwrap_or(Ty::Unknown),
                };
                let found = self
                    .method_ref_results
                    .get(&span(&expr))
                    .map_or(found, |result| {
                        if access == BorrowAccess::Shared
                            || result.access == BorrowAccess::Exclusive
                        {
                            result.pointee
                        } else {
                            Ty::Unknown
                        }
                    });
                if found.is_opaque() || pointee.is_opaque() || !self.fits(pointee, found) {
                    return None;
                }
                if !string_ref {
                    ref_args.push((span(&expr), access));
                }
            } else if !method.bare_generic_params[slot]
                && (expected.is_opaque()
                    || found.is_opaque()
                    || !self.fits(expected, *found)
                    || matches!((expected, *found), (Ty::Int(int), Ty::IntLit)
                    if !literal_fits(int, Some(expr.clone()))))
            {
                return None;
            }
        }
        Some(MethodRefResult {
            mode,
            access: method.access,
            generic: method.generic,
            pointee: method.pointee,
            ref_args,
        })
    }

    fn is_noncopy_value_type(&self, ty: Ty) -> bool {
        !matches!(ty, Ty::Param(_))
            && (matches!(ty, Ty::List(_)) || self.copy_of(ty) == Some(false))
    }

    /// How `e` holds its value. Called once its parts are checked and while
    /// its names are in scope; later readers use `ownership_of`.
    fn ownership(&self, e: &SyntaxNode, ty: Ty) -> Ownership {
        if matches!(
            e.kind(),
            K::PAREN_EXPR | K::BLOCK | K::IF_EXPR | K::MATCH_EXPR
        ) {
            return self.ownership_of(e);
        }
        let mut found = self.known_ownership(e, ty);
        if let Some(pointee) = self.borrowed_value(e, ty) {
            found.value = Held::Borrowed(Some(pointee));
        }
        // These hold no borrow (§7.2).
        let plain = match ty {
            Ty::Struct(_) | Ty::String => true,
            Ty::Enum(id) => self.enums[id as usize].generic.is_none(),
            _ => false,
        };
        if plain && found.value == Held::Owned {
            found.content = Held::Owned;
        }
        found
    }

    fn known_ownership(&self, e: &SyntaxNode, ty: Ty) -> Ownership {
        let operand = || {
            e.children()
                .find(|c| is_expr(c.kind()))
                .map(|inner| self.ownership_of(&inner))
                .unwrap_or_default()
        };
        let items = |e: &SyntaxNode| {
            e.children()
                .filter(|c| is_expr(c.kind()))
                .map(|item| self.ownership_of(&item).as_item())
                .collect::<Vec<_>>()
        };
        match e.kind() {
            K::PATH_EXPR => single_ident(e)
                .and_then(|name| self.lookup(name.text()))
                .map(|local| local.ownership)
                .unwrap_or_default(),
            K::LITERAL | K::TEMPLATE | K::STRUCT_LIT => Ownership::OWNED,
            K::LIST_EXPR => Ownership {
                value: Held::Owned,
                content: items(e).into_iter().fold(Held::Unknown, Held::join),
            },
            K::TUPLE_EXPR if items(e).iter().all(|&item| item == Held::Owned) => Ownership::OWNED,
            // A named field owns its value (§7.2); a tuple slot may not.
            K::FIELD_EXPR if first_token(e, K::IDENT).is_some() => Ownership::OWNED,
            K::PREFIX_EXPR if ref_access(e).is_some() => Ownership {
                value: Held::Borrowed(None),
                content: operand().content,
            },
            K::PREFIX_EXPR if first_token(e, K::TRY_KW).is_some() => {
                Ownership::of(operand().content)
            }
            K::CATCH_EXPR => Ownership::of(operand().content),
            K::UNWRAP_EXPR => Ownership::of(self.payload_held(operand())),
            K::CALL_EXPR => self.call_ownership(e, ty),
            _ => Ownership::default(),
        }
    }

    fn call_ownership(&self, call: &SyntaxNode, ty: Ty) -> Ownership {
        let at = span(call);
        if let Some(&result) = self.call_ownerships.get(&at) {
            return result;
        }
        if let Some(case) = self.case_calls.get(&at) {
            let mut items = case
                .args
                .iter()
                .map(|(_, value)| self.ownership_of(value).as_item());
            let content = match self.option_payload_values.get(&at) {
                Some(value) => self.ownership_of(value).as_item(),
                None if items.all(|item| item == Held::Owned) => Held::Owned,
                None => Held::Unknown,
            };
            return Ownership {
                value: Held::Owned,
                content,
            };
        }
        if let Some(IteratorValue::Payload(IteratorItem::Value(_, Some(_)))) =
            self.iterator_value(call)
        {
            return Ownership {
                value: Held::Owned,
                content: Held::Borrowed(None),
            };
        }
        let Some(callee) = child(call, K::FIELD_EXPR) else {
            return Ownership::default();
        };
        let (Some(receiver), Some(method)) = (
            callee.children().find(|c| is_expr(c.kind())),
            first_token(&callee, K::IDENT),
        ) else {
            return Ownership::default();
        };
        let held = self.ownership_of(&receiver);
        let collection = matches!(
            self.method_recv
                .get(&span(&callee))
                .copied()
                .or(held.value.pointee()),
            Some(Ty::List(_) | Ty::Map(_))
        );
        match method.text() {
            "clone" => Ownership {
                value: Held::Owned,
                content: held.content,
            },
            // A lookup borrows from its collection. The type of its result
            // drops that, and owning places do not report it yet.
            "first" | "last" | "get" | "getMut" if collection => Ownership {
                value: Held::Owned,
                content: Held::Borrowed(None),
            },
            "pop" | "remove" if collection && self.is_prelude_option(ty) => Ownership {
                value: Held::Owned,
                content: held.content,
            },
            "toList" | "collect" if matches!(ty, Ty::List(_)) => Ownership::OWNED,
            "unwrap" | "expect" => Ownership::of(self.payload_held(held)),
            "unwrapOr" => match self.payload_held(held) {
                Held::Unknown => first_call_argument(call)
                    .map(|value| self.ownership_of(&value))
                    .unwrap_or_default(),
                payload => Ownership::of(payload),
            },
            _ => Ownership::default(),
        }
    }

    /// The recorded ownership of a checked expression.
    fn ownership_of(&self, e: &SyntaxNode) -> Ownership {
        if let Some(&found) = self.ownerships.get(&span(e)) {
            return found;
        }
        let mut values = Vec::new();
        tails(e, &mut values);
        values
            .iter()
            .filter_map(|value| self.ownerships.get(&span(value)))
            .fold(Ownership::default(), |all, &one| all.join(one))
    }

    /// The non-copy type behind an expression that reads a borrow.
    fn pointee_of(&self, e: &SyntaxNode) -> Option<Ty> {
        self.ownership_of(e).value.pointee()
    }

    /// How the payload read from an Option expression is held.
    fn payload_of(&self, e: &SyntaxNode) -> Held {
        self.payload_held(self.ownership_of(e))
    }

    fn payload_held(&self, option: Ownership) -> Held {
        match (option.value, option.content) {
            (_, content @ Held::Borrowed(_)) => content,
            (Held::Borrowed(None), _) => Held::Borrowed(None),
            (Held::Borrowed(Some(ty)), _) => self
                .borrowed_option(ty)
                .map_or(Held::Unknown, |payload| Held::Borrowed(Some(payload))),
            (_, content) => content,
        }
    }

    /// How a binding, parameter or result of a written type holds its value.
    fn written_ownership(
        &self,
        written: &SyntaxNode,
        reference: Option<&ReferenceExpectation>,
        ty: Ty,
    ) -> Ownership {
        // A written array or slice lowers to a list.
        let sequence = written
            .descendants()
            .any(|t| matches!(t.kind(), K::ARRAY_TYPE | K::SLICE_TYPE));
        let owned = |ty: Ty| {
            if self.is_resolved(ty) && !sequence {
                Held::Owned
            } else {
                Held::Unknown
            }
        };
        match reference {
            Some(ReferenceExpectation::Direct { target, .. }) => Ownership {
                value: Held::Borrowed(self.expected_pointee(reference)),
                content: target.map_or(Held::Unknown, |(_, ty)| owned(ty)),
            },
            Some(ReferenceExpectation::Option(payload)) => Ownership {
                value: Held::Owned,
                content: match payload.as_ref() {
                    ReferenceExpectation::Direct { .. } => {
                        Held::Borrowed(self.expected_pointee(Some(payload)))
                    }
                    _ => Held::Unknown,
                },
            },
            Some(_) => Ownership::default(),
            None => match ty {
                Ty::Union(id) => Ownership {
                    value: Held::Unknown,
                    content: owned(self.unions[id as usize].ok),
                },
                _ => Ownership::of(owned(ty)),
            },
        }
    }

    fn holds_list(&self, ty: Ty) -> bool {
        match ty {
            Ty::List(_) => true,
            Ty::Enum(id) => self.enums[id as usize]
                .generic
                .as_ref()
                .is_some_and(|(_, args)| args.iter().any(|&arg| self.holds_list(arg))),
            Ty::Union(id) => self.holds_list(self.unions[id as usize].ok),
            _ => false,
        }
    }

    /// No part of the type was dropped when it was lowered.
    fn is_resolved(&self, ty: Ty) -> bool {
        match ty {
            Ty::Unknown | Ty::Ref(_) | Ty::Str => false,
            Ty::List(id) => self.is_resolved(self.element(id)),
            Ty::Map(id) => {
                let (key, value) = self.entry(id);
                self.is_resolved(key) && self.is_resolved(value)
            }
            Ty::Enum(id) => self.enums[id as usize]
                .generic
                .as_ref()
                .is_none_or(|(_, args)| args.iter().all(|&arg| self.is_resolved(arg))),
            Ty::Union(id) => self.is_resolved(self.unions[id as usize].ok),
            _ => true,
        }
    }

    /// The non-copy type behind `e` when `e` itself is a borrow.
    fn borrowed_value(&self, e: &SyntaxNode, ty: Ty) -> Option<Ty> {
        let moves = |ty: &Ty| matches!(ty, Ty::Param(_)) || self.is_noncopy_value_type(*ty);
        let local = (e.kind() == K::PATH_EXPR)
            .then(|| single_ident(e))
            .flatten()
            .and_then(|name| self.lookup(name.text()));
        if let Some(pointee) = local.and_then(|local| local.ownership.value.pointee()) {
            return Some(pointee);
        }
        if let Some((ty, SelfMode::Shared | SelfMode::Mut)) = self.self_receiver(e) {
            return Some(ty);
        }
        // An item's type does not tell a list from a fixed array.
        if let Some(IteratorItem::Value(pointee, Some(_))) = self.expression_item(e, ty) {
            if !pointee.is_opaque() {
                return Some(pointee).filter(|ty| moves(ty) && !matches!(ty, Ty::List(_)));
            }
        }
        if e.kind() != K::PREFIX_EXPR {
            return None;
        }
        ref_access(e)?;
        let place = e.children().find(|c| is_expr(c.kind()))?;
        self.place_type(&place)
            .filter(|ty| moves(ty) && !matches!(ty, Ty::List(_)))
    }

    /// The type stored in a place, also when a borrow on the way hides it.
    fn place_type(&self, place: &SyntaxNode) -> Option<Ty> {
        let place = Self::ungroup_expr(place);
        let inner = place.children().find(|c| is_expr(c.kind()));
        match place.kind() {
            K::PATH_EXPR => {
                if let Some((ty, _)) = self.self_receiver(&place) {
                    return Some(ty);
                }
                let local = self.lookup(single_ident(&place)?.text())?;
                match local.ownership.value {
                    Held::Borrowed(pointee) => pointee,
                    _ => Some(local.ty).filter(|&ty| !ty.is_opaque()),
                }
            }
            K::FIELD_EXPR => {
                let inner = inner?;
                let Some(name) = first_token(&place, K::IDENT) else {
                    return self.tuple_slot_type(&place, &inner);
                };
                let Ty::Struct(owner) = self.place_type(&inner)? else {
                    return None;
                };
                let def = &self.structs[owner as usize];
                let field = def.fields.iter().find(|f| f.name == name.text())?;
                (!field.ty.is_opaque() && self.pkg.visible(self.me, def.module, field.vis))
                    .then_some(field.ty)
            }
            _ => None,
        }
    }

    /// The type of an owned tuple slot.
    fn tuple_slot_type(&self, place: &SyntaxNode, tuple: &SyntaxNode) -> Option<Ty> {
        let Some(IteratorValue::Item(IteratorItem::Tuple(id, _))) = self.iterator_value(tuple)
        else {
            return None;
        };
        let index = first_token(place, K::INT)?.text().parse::<usize>().ok()?;
        match self.slot(id, index)? {
            IteratorItem::Value(ty, None) if !ty.is_opaque() => Some(ty),
            _ => None,
        }
    }

    /// The non-copy type a written reference type points to. A written
    /// array lowers to a list, so a list needs its own name.
    fn expected_pointee(&self, reference: Option<&ReferenceExpectation>) -> Option<Ty> {
        let ReferenceExpectation::Direct {
            written,
            target: Some((_, ty)),
            ..
        } = reference?
        else {
            return None;
        };
        let list = written
            .trim_start_matches('&')
            .trim_start()
            .trim_start_matches("mut ")
            .trim_start()
            .starts_with("List");
        (matches!(ty, Ty::Param(_))
            || (self.is_noncopy_value_type(*ty) && (list || !matches!(ty, Ty::List(_)))))
        .then_some(*ty)
    }

    fn borrowed_option(&self, ty: Ty) -> Option<Ty> {
        self.prelude_option_payload(ty).filter(|&ty| {
            matches!(ty, Ty::Param(_))
                || (self.is_noncopy_value_type(ty) && !matches!(ty, Ty::List(_)))
        })
    }

    /// Check `found` against a place that owns its value.
    fn expect_owned(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) {
        self.record_borrowed_use(expected, at);
        self.expect(expected, found, at);
    }

    /// Check the result of a lambda.
    fn expect_result(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) {
        // A function type does not tell a list from a slice.
        if !self.opaque_callback && !self.holds_list(expected) {
            self.record_borrowed_use(expected, at);
        }
        self.expect(expected, found, at);
    }

    /// The type an assignment target owns, also when it is reached through a borrow.
    /// Unknown when the target may hold a borrow.
    fn owned_place(&self, target: &SyntaxNode, ty: Ty) -> Ty {
        let place = Self::ungroup_expr(target);
        let known = |found: Option<Ty>| {
            if ty.is_opaque() {
                found.unwrap_or(Ty::Unknown)
            } else {
                ty
            }
        };
        let inner = place.children().find(|c| is_expr(c.kind()));
        match (place.kind(), inner) {
            (K::PATH_EXPR, _) if self.ownership_of(&place).as_item() == Held::Owned => ty,
            (K::FIELD_EXPR, Some(inner)) => {
                if first_token(&place, K::IDENT).is_some() {
                    known(self.method_field_place(&place).map(|(ty, _)| ty))
                } else if self.ownership_of(&inner).as_item() == Held::Owned {
                    ty
                } else {
                    Ty::Unknown
                }
            }
            (K::INDEX_EXPR, Some(list)) if self.ownership_of(&list).content == Held::Owned => {
                known(match self.pointee_of(&list) {
                    Some(Ty::List(id)) => Some(self.element(id)),
                    _ => None,
                })
            }
            _ => Ty::Unknown,
        }
    }

    /// Note each borrow that `value` gives to a place owning an `expected`.
    /// Every place that takes ownership comes through here.
    fn record_borrowed_use(&mut self, expected: Ty, value: &SyntaxNode) {
        let expected = match expected {
            Ty::Union(u) => self.unions[u as usize].ok,
            ty => ty,
        };
        if expected.is_opaque() {
            return;
        }
        let mut values = Vec::new();
        tails(value, &mut values);
        for value in values {
            let at = span(&value);
            if self.pointee_of(&value) == Some(expected) {
                self.note_owned_use(&value, expected);
                continue;
            }
            // The place owns the parts of a value built in it.
            match expected {
                Ty::List(id) if value.kind() == K::LIST_EXPR => {
                    let item = self.element(id);
                    for value in value.children().filter(|c| is_expr(c.kind())) {
                        self.record_borrowed_use(item, &value);
                    }
                }
                Ty::Enum(id) => {
                    if let Some(call) = self.case_calls.get(&at).cloned() {
                        self.record_case_use(id, &call);
                    }
                }
                _ => {}
            }
        }
    }

    fn note_owned_use(&mut self, value: &SyntaxNode, ty: Ty) {
        let clones = value.kind() != K::PREFIX_EXPR && self.has_clone(value, ty);
        self.borrowed_owned_uses.insert(span(value), clones);
    }

    /// Whether `value.clone()` gives an owned `ty`.
    fn has_clone(&self, value: &SyntaxNode, ty: Ty) -> bool {
        let owner = match ty {
            Ty::String | Ty::List(_) | Ty::Map(_) => return true,
            Ty::Param(param) => {
                return matches!(
                    self.bound_method(param, "clone", value),
                    Some((_, _, SelfMode::Shared))
                );
            }
            Ty::Struct(id) => &self.structs[id as usize].name,
            Ty::Enum(id) => &self.enums[id as usize].name,
            _ => return false,
        };
        self.method_vis
            .get(&(owner.clone(), "clone".to_string()))
            .is_none_or(|method| method.mode == Some(SelfMode::Shared))
    }

    /// Check the slots of tuple literals against a written tuple type.
    fn record_tuple_use(&mut self, item: IteratorItem, value: &SyntaxNode) {
        match item {
            IteratorItem::Value(ty, None) => self.record_borrowed_use(ty, value),
            IteratorItem::Tuple(id, None) => {
                let slots: Vec<_> = self.slots(id).collect();
                let mut values = Vec::new();
                tails(value, &mut values);
                for value in values {
                    let value = Self::ungroup_expr(&value);
                    let items: Vec<_> = value.children().filter(|c| is_expr(c.kind())).collect();
                    if value.kind() == K::TUPLE_EXPR && items.len() == slots.len() {
                        for (slot, item) in slots.iter().zip(&items) {
                            self.record_tuple_use(*slot, item);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Note a borrowed value of a caller's type parameter given to a place
    /// typed by the callee's own type parameter.
    fn record_generic_use(
        &mut self,
        expected: Ty,
        reference: Option<&ReferenceExpectation>,
        value: &SyntaxNode,
    ) {
        let mut values = Vec::new();
        tails(value, &mut values);
        for value in values {
            let value = Self::ungroup_expr(&value);
            let at = span(&value);
            match (expected, reference) {
                (Ty::Param(_), None) => {
                    if let Some(ty @ Ty::Param(_)) = self.pointee_of(&value) {
                        self.note_owned_use(&value, ty);
                    }
                }
                (Ty::List(list), None) if value.kind() == K::LIST_EXPR => {
                    let item = self.element(list);
                    for value in value.children().filter(|c| is_expr(c.kind())) {
                        self.record_generic_use(item, None, &value);
                    }
                }
                (_, Some(ReferenceExpectation::Tuple(IteratorItem::Tuple(id, None))))
                    if value.kind() == K::TUPLE_EXPR =>
                {
                    let slots: Vec<_> = self.slots(*id).collect();
                    let items = value.children().filter(|c| is_expr(c.kind()));
                    for (slot, value) in slots.iter().zip(items) {
                        if let IteratorItem::Value(ty, None) = slot {
                            self.record_generic_use(*ty, None, &value);
                        }
                    }
                }
                (_, None) => {
                    let payload = self.prelude_option_payload(expected);
                    let some = self.option_payload_values.get(&at).cloned();
                    if let (Some(payload), Some(value)) = (payload, some) {
                        self.record_generic_use(payload, None, &value);
                    }
                }
                _ => {}
            }
        }
    }

    /// Keep a call that may construct an enum case, while its names are in scope.
    fn record_case_call(&mut self, call: &SyntaxNode) {
        if call.kind() != K::CALL_EXPR {
            return;
        }
        let Some(callee) = call.children().find(|c| is_expr(c.kind())) else {
            return;
        };
        let text = callee.text().to_string();
        let text = text.trim();
        let root = text.split('.').next().unwrap_or(text);
        if self.lookup(root).is_some() {
            return;
        }
        let (owner, name) = match text.rsplit_once('.') {
            Some((owner, name)) => (Some(owner), name),
            None if self.fns.contains_key(text) => return,
            None => (None, text),
        };
        // A bare name belongs to an enum only where that enum is expected (§4.6).
        let id = owner.and_then(|owner| self.enum_ids.get(&self.canon(owner)).copied());
        let generic = owner.is_some_and(|owner| self.generic_ids.contains_key(owner));
        let bare = owner.is_none() && self.is_case_name(name);
        if id.is_none() && !generic && !bare {
            return;
        }
        let args = child(call, K::ARG_LIST)
            .iter()
            .flat_map(|list| list.children())
            .filter(|arg| arg.kind() == K::ARG)
            .filter_map(|arg| {
                let label = first_token(&arg, K::COLON)
                    .and_then(|_| first_token(&arg, K::IDENT))
                    .map(|label| label.text().to_string());
                Some((label, arg.children().find(|c| is_expr(c.kind()))?))
            })
            .collect();
        let case = CaseCall {
            name: name.to_string(),
            args,
        };
        if let Some(id) = id.filter(|&id| self.enums[id as usize].generic.is_none()) {
            self.record_case_use(id, &case);
        }
        self.case_calls.insert(span(call), case);
    }

    /// Note borrowed payloads of a case of the enum `id`.
    fn record_case_use(&mut self, id: u32, call: &CaseCall) {
        let Some(case) = self.case_index(id, &call.name) else {
            return;
        };
        let case = &self.enums[id as usize].cases[case];
        let (payload, fields) = (case.payload.clone(), case.fields.clone());
        for (index, (label, value)) in call.args.iter().enumerate() {
            let slot = match label {
                Some(label) => fields.iter().position(|field| field == label),
                None => Some(index),
            };
            if let Some(&expected) = slot.and_then(|slot| payload.get(slot)) {
                self.record_borrowed_use(expected, value);
            }
        }
    }

    /// Note borrowed values that a standard method stores or returns.
    fn record_std_use(&mut self, callee: &SyntaxNode, args: &[Option<(Ty, SyntaxNode)>]) {
        let borrowed = || {
            let list = callee.children().find(|c| is_expr(c.kind()))?;
            let ty = self.pointee_of(&list)?;
            let method = first_token(callee, K::IDENT)?.text().to_string();
            matches!(ty, Ty::List(_) | Ty::Map(_)).then_some((ty, method))
        };
        let Some((receiver, method)) = self.std_callee(Some(callee)).or_else(borrowed) else {
            return;
        };
        let Some(holder) = callee.children().find(|c| is_expr(c.kind())) else {
            return;
        };
        // A payload or item that may be a borrow can be replaced by another one.
        let content = if method == "unwrapOr" {
            self.payload_of(&holder)
        } else {
            self.ownership_of(&holder).content
        };
        if content != Held::Owned {
            return;
        }
        let owned = match (receiver, method.as_str()) {
            (Ty::List(list), "push") => vec![self.element(list)],
            (Ty::List(list), "insert") => vec![Ty::Unknown, self.element(list)],
            (Ty::Map(map), "insert") => {
                let (key, value) = self.entry(map);
                // A lookup takes `&str` for a `String` key; `insert` stores
                // the key, so it needs the owned one.
                if let Some(Some((Ty::Str, arg))) = args.first() {
                    if key == Ty::String {
                        self.type_mismatch(key, Ty::Str, arg);
                    }
                }
                vec![key, value]
            }
            (option, "unwrapOr") => match self.prelude_option_payload(option) {
                Some(payload) => vec![payload],
                None => return,
            },
            _ => return,
        };
        for (expected, arg) in owned.into_iter().zip(args) {
            if let Some((_, value)) = arg {
                self.record_borrowed_use(expected, value);
            }
        }
    }

    /// Note a borrowed receiver of a method that takes `self` by value.
    fn record_receiver_use(&mut self, callee: &SyntaxNode) {
        if callee.kind() != K::FIELD_EXPR {
            return;
        }
        let (Some(receiver), Some(method)) = (
            callee.children().find(|c| is_expr(c.kind())),
            first_token(callee, K::IDENT),
        ) else {
            return;
        };
        let Some(ty) = self.pointee_of(&receiver) else {
            return;
        };
        let receiver = Self::ungroup_expr(&receiver);
        let owner = match ty {
            Ty::Param(param) => {
                let method = self.bound_method(param, method.text(), callee);
                if matches!(method, Some((_, _, SelfMode::Value))) {
                    self.note_owned_use(&receiver, ty);
                }
                return;
            }
            Ty::Struct(id) => self.structs[id as usize].name.clone(),
            Ty::Enum(id) if self.enums[id as usize].generic.is_none() => {
                self.enums[id as usize].name.clone()
            }
            _ => return,
        };
        let takes_self = self
            .method_vis
            .get(&(owner, method.text().to_string()))
            .is_some_and(|method| method.mode == Some(SelfMode::Value));
        if takes_self {
            self.note_owned_use(&receiver, ty);
        }
    }

    /// Record how a call to a named function holds its result.
    fn record_call_result(
        &mut self,
        call: &SyntaxNode,
        params: &[Option<ReferenceExpectation>],
        mut result: Ownership,
        args: &[Option<(Ty, SyntaxNode)>],
    ) {
        for held in [&mut result.value, &mut result.content] {
            if let Held::Borrowed(Some(pointee @ Ty::Param(_))) = *held {
                // The callee's own parameter: take the type from the argument.
                *held = params
                    .iter()
                    .zip(args)
                    .find_map(|(param, arg)| {
                        let (_, value) = arg.as_ref()?;
                        match param.as_ref()? {
                            ReferenceExpectation::Option(payload)
                                if self.expected_pointee(Some(payload)) == Some(pointee) =>
                            {
                                Some(self.payload_of(value))
                            }
                            reference
                                if self.expected_pointee(Some(reference)) == Some(pointee) =>
                            {
                                Some(self.ownership_of(value).value)
                            }
                            _ => None,
                        }
                    })
                    .unwrap_or_default();
            }
        }
        self.call_ownerships.insert(span(call), result);
    }

    fn record_owned_use(
        &mut self,
        reference: Option<&ReferenceExpectation>,
        expected: Ty,
        found: Ty,
        value: &SyntaxNode,
    ) {
        match reference {
            None => self.record_borrowed_use(expected, value),
            Some(ReferenceExpectation::Tuple(item)) => self.record_tuple_use(*item, value),
            _ => {}
        }
        self.record_moved_reference(reference, expected, found, value);
    }

    fn record_moved_reference(
        &mut self,
        reference: Option<&ReferenceExpectation>,
        expected: Ty,
        found: Ty,
        value: &SyntaxNode,
    ) {
        if reference.is_some() || !self.is_noncopy_value_type(expected) {
            return;
        }
        let mut values = Vec::new();
        tails(value, &mut values);
        for value in values {
            let value = Self::ungroup_expr(&value);
            if expected == found
                || (found.is_opaque()
                    && self.noncopy_reference_pointees.get(&span(&value)) == Some(&expected))
            {
                self.owned_value_uses.insert(span(&value));
            }
        }
    }

    fn call_inner(&mut self, e: &SyntaxNode, expected: Ty) -> Ty {
        let start_diags = self.diags.len();
        let callee = e.children().find(|c| is_expr(c.kind()));
        let args: Vec<SyntaxNode> = child(e, K::ARG_LIST)
            .map(|l| l.children().filter(|c| c.kind() == K::ARG).collect())
            .unwrap_or_default();
        let module_fn = callee.as_ref().and_then(|c| self.module_callee(c));
        let name = callee
            .as_ref()
            .and_then(single_ident)
            .map(|t| t.text().to_string())
            .or(module_fn);
        let callee_ty = callee.as_ref().map_or(Ty::Unknown, |c| self.expr(c));
        if let Some(callee) = &callee {
            self.record_receiver_use(callee);
            let clone = callee.kind() == K::FIELD_EXPR
                && first_token(callee, K::IDENT).is_some_and(|name| name.text() == "clone")
                && callee
                    .children()
                    .find(|c| is_expr(c.kind()))
                    .is_some_and(|receiver| {
                        let field = || {
                            (receiver.kind() == K::FIELD_EXPR)
                                .then(|| self.place_type(&receiver))
                                .flatten()
                                .filter(|ty| !matches!(ty, Ty::Param(_)))
                        };
                        self.pointee_of(&receiver).or_else(field).is_some_and(|ty| {
                            matches!(ty, Ty::Param(_)) || self.has_clone(&receiver, ty)
                        })
                    });
            // A clone only reads the borrowed value.
            if clone && args.is_empty() {
                self.shared_clone_calls.insert(span(e));
            }
        }
        let method = self.method_callees.remove(&span(e));
        self.method_ref_results.remove(&span(e));
        self.call_ref_access.remove(&span(e));
        self.option_call_results.remove(&span(e));
        let local_shadows = name.as_deref().is_some_and(|n| self.lookup(n).is_some());
        let named_sig = name
            .as_deref()
            .filter(|_| !local_shadows)
            .and_then(|n| self.fns.get(n));
        let direct_call = named_sig.is_some();
        let option_ref_result = named_sig.and_then(|s| s.option_ref_result);
        let ret_access = named_sig.and_then(|s| s.result.access(self));
        let ret_pointee = named_sig.map_or(Ty::Unknown, |s| s.ret_pointee);
        let param_references = named_sig.map(|s| s.param_references.clone());
        let written = named_sig.map(|s| s.written.clone());
        let bare_generic_params = named_sig.map(|s| {
            s.params
                .iter()
                .map(|ty| matches!(ty, Ty::Param(_)))
                .collect::<Vec<_>>()
        });
        let ret_ownership = named_sig
            .filter(|s| s.ret.is_opaque() || self.foreign_params(&[s.ret]).is_empty())
            .map(|s| s.ret_ownership);
        // A call that returns its bare type parameter keeps its argument's loans.
        let raw_params = named_sig
            .filter(|s| !matches!(s.ret, Ty::Param(_)))
            .map(|s| s.params.clone());
        let exclusive_source = named_sig.and_then(|s| s.exclusive_source);
        let shared_params = named_sig
            .filter(|_| args.iter().any(|a| first_token(a, K::COLON).is_some()))
            .map(|s| s.shared_params.clone());
        let mut named_iter = named_sig.is_some_and(|s| {
            matches!(s.iterator_result, Some(IteratorValue::Cursor(_)))
                && (s.named_iter_list_unshadowed
                    || s.shared_params.iter().all(|(_, shape)| shape.is_empty()))
        }) && shared_params
            .as_ref()
            .is_some_and(|params| params.iter().filter(|(ty, _)| !ty.is_opaque()).count() == 1);
        let iterator_result = named_sig.and_then(|s| s.iterator_result);
        let mut sig = named_sig.map(|s| {
            (
                s.params.clone(),
                s.names.clone(),
                s.defaults.clone(),
                s.required,
                s.ret,
            )
        });
        if let Some(result) = iterator_result
            .filter(|_| named_sig.is_some_and(|s| has_positional_args(e, s.params.len())))
        {
            if matches!(result, IteratorValue::Cursor(_)) {
                self.expr_owner.insert(span(e), Owner::StdIter);
            }
            self.iterator_values.insert(span(e), result);
        }
        // A function value (§3): its type has no parameter names or
        // defaults, so every argument is positional and required.
        let is_value = sig.is_none() && matches!(callee_ty, Ty::Func(_));
        if sig.is_none() {
            match callee_ty {
                Ty::Func(f) => {
                    let def = &self.fn_tys[f as usize];
                    let n = def.params.len();
                    sig = Some((
                        def.params.clone(),
                        vec![None; n],
                        vec![false; n],
                        n,
                        def.ret,
                    ));
                }
                Ty::Unknown | Ty::Ref(_) | Ty::Never | Ty::Enum(_) => {}
                other => {
                    if let Some(c) = &callee {
                        self.diags.push(Diagnostic::error(
                            "E0401",
                            format!(
                                "mismatched types: expected a function, found {}",
                                self.tn(other)
                            ),
                            span(c),
                        ));
                    }
                }
            }
        }
        let spread =
            child(e, K::ARG_LIST).is_some_and(|l| l.children().any(|c| c.kind() == K::SPREAD));
        let method = method
            .filter(|_| !spread)
            .and_then(|(index, infer_result)| {
                Self::method_argument_slots(&self.method_signatures[index].args, &args)
                    .map(|slots| (index, slots, infer_result))
            });
        // A generic callee's type parameters (§13): open while the
        // arguments are checked, then fixed from the arguments passed for
        // a bare `T`. All of them must have one known type, or `T` stays
        // unknown; `T` never comes from the expected type.
        let foreign = sig.as_ref().map_or_else(Vec::new, |(params, .., ret)| {
            let mut all = params.clone();
            all.push(*ret);
            self.foreign_params(&all)
        });
        let case = sig
            .is_none()
            .then(|| self.case_payload(e, expected, false))
            .flatten();
        let mut arg_tys: Vec<Option<(Ty, SyntaxNode)>> = vec![None; args.len()];
        let mut slots = Vec::new();
        let mut filled = Vec::new();
        let mut nth = 0;
        let fold_callee = callee.as_ref().filter(|c| {
            sig.is_none()
                && c.kind() == K::FIELD_EXPR
                && first_token(c, K::IDENT).is_some_and(|name| name.text() == "fold")
        });
        if fold_callee.is_some() {
            self.pass_through_calls.remove(&span(e));
        }
        let labels: Vec<_> = args.iter().map(arg_label).collect();
        let wanted = match callee.as_ref().filter(|_| sig.is_none() && !spread) {
            Some(callee) => self.wanted_arguments(None, callee, &labels),
            None => Vec::new(),
        };
        let fold_element = fold_callee.and_then(|c| self.collection_callback_item(c));
        let list_fold_element = match self.std_callee(fold_callee) {
            Some((Ty::List(list), _)) => Some(self.element(list)),
            _ => None,
        };
        let fold_slots = fold_callee
            .filter(|_| fold_element.is_some() || list_fold_element.is_some())
            .and_then(|_| {
                let [seed, callback] = standard_callback_args(e, ["init", "callback"])?;
                Some([
                    args.iter().position(|a| *a == seed)?,
                    args.iter().position(|a| *a == callback)?,
                ])
            });
        let seed_want =
            fold_slots
                .filter(|_| fold_element.is_some())
                .and_then(|[seed, callback]| {
                    self.fold_seed_want(callee.as_ref(), &args[seed], &args[callback], expected)
                });
        // Check a named seed before its callback, retaining source order
        // in the recorded arguments. A matched fold has two explicit slots.
        let reordered = fold_slots.filter(|[seed, callback]| seed > callback);
        for position in 0..args.len() {
            let index = reordered.map_or(position, |slots| slots[position]);
            let a = &args[index];
            let v = a.children().find(|c| is_expr(c.kind()));
            // The parameter this argument fills, for its expected type.
            let label = first_token(a, K::COLON).and_then(|_| first_token(a, K::IDENT));
            let slot = sig.as_ref().and_then(|(_, names, ..)| match &label {
                Some(l) => names.iter().position(|n| n.as_deref() == Some(l.text())),
                None => {
                    nth += 1;
                    Some(nth - 1)
                }
            });
            let raw = slot
                .and_then(|i| sig.as_ref().and_then(|(params, ..)| params.get(i).copied()))
                .unwrap_or(Ty::Unknown);
            let mut want = if foreign.is_empty() {
                raw
            } else {
                self.subst(raw, &foreign, &HashMap::new())
            };
            if let (Ty::Func(f), Some(v)) = (raw, &v) {
                if matches!(self.fn_tys[f as usize].ret, Ty::Param(p) if foreign.contains(&p)) {
                    let mut lambdas = Vec::new();
                    tails(v, &mut lambdas);
                    self.result_param_lambdas.extend(lambdas.iter().map(span));
                }
            }
            let mut fold_callback = None;
            let payload = case.as_ref().map(|(payload, at)| payload[at[index]]);
            if let Some(payload) = payload {
                want = payload;
            } else if sig.is_none() {
                if let Some((method, slots, _)) = &method {
                    let sig = &self.method_signatures[*method].args;
                    let slot = slots[index] + 1;
                    if matches!(sig.params[slot], Ty::Func(_))
                        || v.as_ref()
                            .is_some_and(|v| self.bare_case(v, sig.params[slot]).is_some())
                        || matches!(
                            sig.param_references[slot],
                            Some(ReferenceExpectation::Option(_))
                        )
                    {
                        want = sig.params[slot];
                    }
                }
                if let Some((ty, ..)) = wanted.get(index).filter(|w| w.0 != Ty::Unknown) {
                    want = *ty;
                }
                if let Some([seed, callback]) = fold_slots {
                    if index == seed {
                        if let Some(seed) = seed_want {
                            want = seed;
                        }
                    } else if index == callback {
                        fold_callback = fold_element.and_then(|(element, storage)| {
                            let acc = arg_tys[seed].as_ref()?.0.defaulted();
                            (!acc.is_opaque()).then(|| {
                                self.intern_fn(FnTy {
                                    params: vec![acc, element],
                                    items: vec![None, storage],
                                    ret: acc,
                                    ret_access: None,
                                    escaping: false,
                                })
                            })
                        });
                        if let Some(callback) = fold_callback {
                            want = callback;
                        }
                    }
                } else if index == 1
                    && list_fold_element.is_some_and(|ty| !ty.is_opaque())
                    && v.clone()
                        .and_then(ungrouped_lambda)
                        .is_some_and(|l| lambda_arity(&l) == 2)
                {
                    // The legacy List check compares the second explicit
                    // lambda's result with the first explicit argument.
                    // Neither callback parameter has a resolved slot here.
                    if let Some((seed, _)) = &arg_tys[0] {
                        if !seed.is_opaque() {
                            want = self.fn_ty(vec![Ty::Unknown; 2], seed.defaulted(), false);
                        }
                    }
                } else if let Some(w) = self.lambda_want(e, callee.as_ref(), v.as_ref()) {
                    want = w;
                }
            }
            let t = v.as_ref().map(|v| {
                let mut found = self.expr_as(v, want);
                if matches!(raw, Ty::Param(_)) {
                    let at = span(&Self::ungroup_expr(v));
                    if let Some(&pointee) = self.scalar_referents.get(&at) {
                        self.scalar_reference_reads.insert(at);
                        found = pointee;
                    }
                }
                (found, v.clone())
            });
            if let (Some(payload), Some((found, at))) = (payload, &t) {
                self.expect_owned(payload, *found, at);
            }
            if let (Some(callback), Some((found, at))) = (fold_callback, &t) {
                if !found.is_opaque() {
                    self.expect(callback, *found, at);
                }
            }
            if let (Some((ty, _)), Ty::Param(p)) = (&t, raw) {
                slots.push((p, *ty));
            }
            if let (Some(slot), Some((ty, _))) = (slot, &t) {
                filled.push((slot, *ty));
            }
            arg_tys[index] = t;
        }
        if let Some((params, .., Ty::Param(p))) = &sig {
            if !spread && foreign.contains(p) && self.generic_never(*p, params, &filled) {
                self.declared_results.insert(span(e), Ty::Never);
            }
        }
        self.call_args.insert(
            span(e),
            arg_tys
                .iter()
                .map(|t| t.as_ref().map_or(Ty::Unknown, |x| x.0))
                .collect(),
        );
        // Parameters built from a type parameter, such as `&T` or `[]T`,
        // are not compared with a reference.
        let mut generic_slots = Vec::new();
        if !foreign.is_empty() {
            if let Some((params, _, _, _, ret)) = sig.as_mut() {
                generic_slots = params
                    .iter()
                    .map(|&p| self.mentions_params(p, &foreign))
                    .collect();
                if matches!(ret, Ty::Ref(_)) && self.mentions_params(*ret, &foreign) {
                    *ret = Ty::Unknown;
                }
            }
            let mut map: HashMap<u32, Ty> = HashMap::new();
            let mut poisoned = Vec::new();
            for &(p, t) in &slots {
                if !foreign.contains(&p) {
                    continue;
                }
                match t {
                    Ty::Unknown | Ty::Ref(_) => poisoned.push(p),
                    Ty::Never => {}
                    t => {
                        map.entry(p).or_insert(t.defaulted());
                    }
                }
            }
            for p in poisoned {
                map.remove(&p);
            }
            // Spread arguments are not matched to parameters: `T` stays
            // unknown rather than taken from the others.
            if spread {
                map.clear();
            }
            if let Some((params, _, _, _, ret)) = sig.as_mut() {
                for x in params.iter_mut() {
                    *x = self.subst(*x, &foreign, &map);
                }
                *ret = self.subst(*ret, &foreign, &map);
            }
        }
        if spread {
            for s in child(e, K::ARG_LIST).iter().flat_map(|l| l.children()) {
                if s.kind() == K::SPREAD {
                    self.walk(&s);
                }
            }
        }
        if let Some(callee) = &callee {
            self.record_std_use(callee, &arg_tys);
            self.check_lent_item(callee, &arg_tys);
        }
        self.call_ownerships.remove(&span(e));
        if let (Some(result), Some(params)) = (ret_ownership, &param_references) {
            if !spread {
                let named = args.iter().any(|a| first_token(a, K::COLON).is_some());
                let params = if named { &[][..] } else { params };
                self.record_call_result(e, params, result, &arg_tys);
            }
        }
        if let Some([seed, _]) = fold_slots {
            let acc = arg_tys[seed]
                .as_ref()
                .map_or(Ty::Unknown, |(ty, _)| ty.defaulted());
            if self.carries_string_view(acc) {
                self.pass_through_calls.insert(span(e));
            }
            return acc;
        }
        if list_fold_element.is_some() {
            // Keep the legacy result check without treating the first
            // explicit argument as a proven accumulator or loan source.
            return arg_tys
                .first()
                .and_then(Option::as_ref)
                .map_or(Ty::Unknown, |(ty, _)| ty.defaulted());
        }
        if let Some(n) = name.as_deref() {
            if stdlib::declares("Ambient", n) && !local_shadows && !self.items.contains_key(n) {
                for (_, arg) in arg_tys.iter().flatten() {
                    let at = span(&Self::ungroup_expr(arg));
                    if self.scalar_referents.contains_key(&at) {
                        self.scalar_reference_reads.insert(at);
                    }
                }
            }
            if stdlib::declares("Builtin", n) && !local_shadows && !self.items.contains_key(n) {
                match n {
                    "assert" => {}
                    "assertEq" => {
                        self.assert_eq(e, &arg_tys);
                        return Ty::Void;
                    }
                    _ => {
                        if n == "skip" {
                            self.skip(e, &arg_tys);
                        }
                        return Ty::Never;
                    }
                }
            }
        }
        if let Some((index, slots, infer_result)) = method {
            let signature = &self.method_signatures[index];
            let references = signature.args.param_references.clone();
            let params = signature.args.params.clone();
            let written = signature.args.written.clone();
            for (&slot, value) in slots.iter().zip(&arg_tys) {
                if let Some((found, value)) = value {
                    let reference = references[slot + 1].as_ref();
                    if let Some(ReferenceExpectation::Direct {
                        target: Some((access, _)),
                        ..
                    }) = reference
                    {
                        self.reference_method_args
                            .insert(span(&Self::ungroup_expr(value)), *access);
                    }
                    if self.holds_slice(written[slot + 1]) {
                        self.record_moved_reference(reference, params[slot + 1], *found, value);
                    } else {
                        self.record_owned_use(reference, params[slot + 1], *found, value);
                    }
                    self.check_reference(reference, *found, value, false);
                }
            }
            if infer_result && !self.errors_since(start_diags) {
                let signature = &self.method_signatures[index];
                if let Some(result) = self.checked_method_reference(signature, &slots, &arg_tys) {
                    self.method_ref_results.insert(span(e), result);
                }
            }
        }
        let Some((params, names, defaults, required, ret)) = sig else {
            for (wanted, arg) in wanted.iter().zip(&arg_tys) {
                if let Some((found, at)) = arg {
                    self.expect_argument(wanted, *found, at);
                }
            }
            return Ty::Unknown;
        };
        if spread {
            return ret;
        }
        let fname = name.unwrap_or_else(|| {
            callee
                .as_ref()
                .filter(|c| matches!(c.kind(), K::PATH_EXPR | K::FIELD_EXPR))
                .and_then(|c| {
                    c.descendants_with_tokens()
                        .filter_map(|x| x.into_token())
                        .filter(|t| t.kind() == K::IDENT)
                        .last()
                })
                .map_or_else(
                    || "the function value".to_string(),
                    |t| t.text().to_string(),
                )
        });
        // Match arguments to parameters (§3): positional ones in order, then
        // named ones by parameter name.
        let mut filled: Vec<Option<Span>> = vec![None; params.len()];
        let mut first_named: Option<Span> = None;
        let mut positional = 0;
        // An unmatched argument makes a missing-argument error noise.
        let mut bad_name = false;
        let complete_args = arg_tys.iter().all(Option::is_some);
        for (a, ty) in args.iter().zip(arg_tys) {
            let label = first_token(a, K::COLON).and_then(|_| first_token(a, K::IDENT));
            let slot = match &label {
                None => {
                    if let Some(named) = &first_named {
                        bad_name = true;
                        self.diags.push(
                            Diagnostic::error(
                                "E0303",
                                "positional argument after a named argument",
                                span(a),
                            )
                            .with_label(named.clone(), "named argument here")
                            .with_note("positional arguments must precede named ones (spec §3)"),
                        );
                        continue;
                    }
                    positional += 1;
                    if positional > params.len() {
                        continue;
                    }
                    positional - 1
                }
                Some(tok) => {
                    first_named.get_or_insert_with(|| span(a));
                    let Some(i) = names.iter().position(|n| n.as_deref() == Some(tok.text()))
                    else {
                        bad_name = true;
                        let best = closest(tok.text(), names.iter().flatten().map(String::as_str));
                        let d = Diagnostic::error(
                            "E0308",
                            format!("`{fname}` has no parameter named `{}`", tok.text()),
                            tspan(tok),
                        );
                        let d = with_suggestion(d, tok, best);
                        self.diags.push(d);
                        continue;
                    };
                    i
                }
            };
            if let Some(prev) = &filled[slot] {
                let pname = names[slot].clone().unwrap_or_default();
                self.diags.push(
                    Diagnostic::error(
                        "E0310",
                        format!("parameter `{pname}` is given more than once"),
                        span(a),
                    )
                    .with_label(prev.clone(), "first given here"),
                );
                continue;
            }
            filled[slot] = Some(span(a));
            if let Some((t, v)) = ty {
                let reference = param_references
                    .as_ref()
                    .and_then(|refs| refs[slot].as_ref());
                // A lowered List can also be an array inferred for a type parameter
                // or a slice in a function value's signature.
                let erased_sequence = matches!(params[slot], Ty::List(_))
                    && (is_value || bare_generic_params.as_ref().is_some_and(|p| p[slot]));
                let may_hold_slice = match &written {
                    Some(written) => self.holds_slice(written[slot]),
                    None => self.holds_list(params[slot]),
                };
                if may_hold_slice && !erased_sequence {
                    self.record_moved_reference(reference, params[slot], t, &v);
                } else if !erased_sequence {
                    self.record_owned_use(reference, params[slot], t, &v);
                }
                if let Some(raw) = raw_params.as_ref().map(|p| p[slot]) {
                    self.record_generic_use(raw, reference, &v);
                }
                let (mut want, mut found) = (params[slot], t);
                if generic_slots.get(slot) == Some(&true) {
                    if matches!(want, Ty::Ref(_)) {
                        want = Ty::Unknown;
                    } else if matches!(found, Ty::Ref(_)) {
                        found = Ty::Unknown;
                    }
                }
                self.expect_reference(want, reference, found, &v, true);
                if let Some(shared_params) = &shared_params {
                    self.check_shared_argument(&shared_params[slot], &v);
                    if named_iter {
                        named_iter = self.named_iter_arg_is_proven(
                            params[slot],
                            &shared_params[slot],
                            t,
                            &v,
                        );
                    }
                }
            }
        }
        let list_span = child(e, K::ARG_LIST).map_or_else(|| span(e), |l| span(&l));
        let n = if required == params.len() {
            plural(required)
        } else {
            format!("{required} to {}", plural(params.len()))
        };
        let value_note = "a function used as a value drops its parameter names and defaults: pass every argument, in order (spec §3)";
        if positional > params.len() {
            let mut d = Diagnostic::error(
                "E0309",
                format!("`{fname}` takes {n}, found {}", args.len()),
                list_span,
            );
            if is_value {
                d = d.with_note(value_note);
            }
            self.diags.push(d);
        } else if !bad_name {
            let missing: Vec<String> = (0..params.len())
                .filter(|&i| filled[i].is_none() && !defaults[i])
                .map(|i| format!("`{}`", names[i].as_deref().unwrap_or("_")))
                .collect();
            if !missing.is_empty() {
                let msg = if first_named.is_none() {
                    format!("`{fname}` takes {n}, found {}", args.len())
                } else {
                    format!(
                        "`{fname}` is missing {} for {}",
                        if missing.len() == 1 {
                            "an argument"
                        } else {
                            "arguments"
                        },
                        missing.join(", ")
                    )
                };
                let mut d = Diagnostic::error("E0309", msg, list_span);
                if is_value {
                    d = d.with_note(value_note);
                }
                self.diags.push(d);
            }
        }
        if direct_call
            && complete_args
            && (ret_access.is_some() || option_ref_result.is_some() || first_named.is_some())
            && !self.errors_since(start_diags)
        {
            if let Some(access) = ret_access {
                let exclusive_source = exclusive_source.and_then(|slot| filled[slot].clone());
                self.call_ref_access.insert(
                    span(e),
                    CallRefResult {
                        access,
                        pointee: ret_pointee,
                        exclusive_source,
                    },
                );
            }
            if let Some((payload, slot, source_mutable)) = option_ref_result.filter(|_| !spread) {
                if let Some(source) = filled[slot].clone() {
                    self.option_call_results.insert(
                        span(e),
                        OptionRefResult {
                            payload,
                            source,
                            source_mutable,
                        },
                    );
                }
            }
            if first_named.is_some() {
                if let Some(reference) =
                    iterator_result.filter(|_| named_iter && filled.iter().all(Option::is_some))
                {
                    self.expr_owner.insert(span(e), Owner::StdIter);
                    self.iterator_values.insert(span(e), reference);
                }
                self.named_call_arg_slots.extend(
                    filled
                        .into_iter()
                        .enumerate()
                        .filter_map(|(slot, arg)| arg.map(|at| (at, slot))),
                );
            }
        }
        ret
    }
}

/// Whether `body` uses the binding `name` other than as a bare statement
/// or in `let _ = name` (§8.4).
fn uses_meaningfully(body: &SyntaxNode, name: &str) -> bool {
    std::iter::once(body.clone())
        .chain(body.descendants())
        .filter(|d| d.kind() == K::PATH_EXPR)
        .filter(|d| single_ident(d).is_some_and(|t| t.text() == name))
        .any(|d| {
            let Some(p) = d.parent() else { return false };
            if &d == body || p.kind() == K::EXPR_STMT || p.kind() == K::BLOCK {
                return false;
            }
            !(p.kind() == K::LET_STMT && p.children().any(|c| c.kind() == K::WILDCARD_PAT))
        })
}

/// The parameter of `sig` that each argument fills, by its label or its
/// place, when the first `skip` are filled already. None unless each is
/// filled once or has a default.
fn argument_slots<'a>(
    sig: &FnSig,
    skip: usize,
    labels: impl Iterator<Item = Option<&'a SyntaxToken>>,
) -> Option<Vec<usize>> {
    let mut filled = vec![false; sig.params.len()];
    filled.get_mut(..skip)?.fill(true);
    let mut named = false;
    let mut slots = Vec::new();
    for (i, label) in labels.enumerate() {
        let slot = match label {
            Some(label) => {
                named = true;
                sig.names[skip..]
                    .iter()
                    .position(|n| n.as_deref() == Some(label.text()))?
                    + skip
            }
            None if named => return None,
            None => i + skip,
        };
        if std::mem::replace(filled.get_mut(slot)?, true) {
            return None;
        }
        slots.push(slot);
    }
    filled
        .iter()
        .zip(&sig.defaults)
        .all(|(filled, default)| *filled || *default)
        .then_some(slots)
}

/// The label and value of each argument.
fn call_arguments(
    list: &SyntaxNode,
) -> impl Iterator<Item = (Option<SyntaxToken>, Option<SyntaxNode>)> + use<> {
    list.children()
        .filter(|a| a.kind() == K::ARG)
        .map(|a| (arg_label(&a), a.children().find(|c| is_expr(c.kind()))))
}

/// The name of a named argument.
fn arg_label(a: &SyntaxNode) -> Option<SyntaxToken> {
    first_token(a, K::COLON).and_then(|_| first_token(a, K::IDENT))
}

/// Each argument's place in a case's payload, positional or named (§4.6).
/// None unless the arguments fill every field once.
fn case_slots(args: &[Option<SyntaxToken>], fields: &[&str]) -> Option<Vec<usize>> {
    if args.len() != fields.len() {
        return None;
    }
    let mut filled = vec![false; fields.len()];
    let mut positional = 0;
    let mut slots = Vec::with_capacity(args.len());
    for label in args {
        let slot = match label {
            Some(l) => fields.iter().position(|n| *n == l.text())?,
            None => {
                positional += 1;
                positional - 1
            }
        };
        if std::mem::replace(filled.get_mut(slot)?, true) {
            return None;
        }
        slots.push(slot);
    }
    Some(slots)
}

/// The candidate closest to `name` by edit distance, if close enough.
fn closest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<String> {
    let len = name.chars().count();
    let limit = if len < 4 { 1 } else { (len / 3).max(2) };
    candidates
        .map(|c| (edit_distance(name, c), c))
        .filter(|&(d, _)| d <= limit)
        .min()
        .map(|(_, c)| c.to_string())
}

fn with_suggestion(d: Diagnostic, tok: &SyntaxToken, best: Option<String>) -> Diagnostic {
    match best {
        Some(best) => d.with_fix(
            format!("did you mean `{best}`?"),
            Applicability::MaybeIncorrect,
            vec![Edit {
                span: tspan(tok),
                replacement: best,
            }],
        ),
        None => d,
    }
}

fn plural(n: usize) -> String {
    if n == 1 {
        "1 argument".into()
    } else {
        format!("{n} arguments")
    }
}

/// Collect every value-producing tail of a complete inline if expression.
/// Unsupported joins keep the callback result fallback.
fn option_callback_tails(expr: &SyntaxNode, out: &mut Vec<SyntaxNode>) -> bool {
    let expr = Checker::ungroup_expr(expr);
    match expr.kind() {
        K::BLOCK => expr.last_child().is_some_and(|tail| {
            if tail.kind() == K::EXPR_STMT {
                tail.children()
                    .find(|node| is_expr(node.kind()))
                    .is_some_and(|value| option_callback_tails(&value, out))
            } else {
                is_expr(tail.kind()) && option_callback_tails(&tail, out)
            }
        }),
        K::IF_EXPR if child(&expr, K::LET_COND).is_none() => {
            let parts: Vec<_> = expr
                .children()
                .filter(|node| is_expr(node.kind()))
                .collect();
            let [_, yes, no] = parts.as_slice() else {
                return false;
            };
            option_callback_tails(yes, out) && option_callback_tails(no, out)
        }
        K::IF_EXPR | K::MATCH_EXPR => false,
        _ => {
            out.push(expr);
            true
        }
    }
}

fn lambda_arity(lambda: &SyntaxNode) -> usize {
    child(lambda, K::PARAM_LIST)
        .unwrap_or_else(|| lambda.clone())
        .children()
        .filter(|p| p.kind() == K::LAMBDA_PARAM)
        .count()
}

fn lambda_has_explicit_return(lambda: &SyntaxNode) -> bool {
    lambda.descendants().any(|node| {
        node.kind() == K::RETURN_EXPR
            && node
                .ancestors()
                .skip(1)
                .find(|scope| matches!(scope.kind(), K::LAMBDA | K::FN_DECL))
                .as_ref()
                == Some(lambda)
    })
}

fn ungrouped_lambda(mut e: SyntaxNode) -> Option<SyntaxNode> {
    while e.kind() == K::PAREN_EXPR {
        e = e.children().find(|c| is_expr(c.kind()))?;
    }
    (e.kind() == K::LAMBDA).then_some(e)
}

/// The direct call argument containing a lambda, through grouping parentheses.
fn lambda_argument(lambda: &SyntaxNode) -> Option<SyntaxNode> {
    lambda
        .ancestors()
        .skip(1)
        .find(|p| p.kind() != K::PAREN_EXPR)
        .filter(|p| p.kind() == K::ARG)
}

fn has_single_positional_arg(call: &SyntaxNode) -> bool {
    has_positional_args(call, 1)
}

fn first_call_argument(call: &SyntaxNode) -> Option<SyntaxNode> {
    child(call, K::ARG_LIST)
        .and_then(|args| child(&args, K::ARG))
        .and_then(|arg| arg.children().find(|c| is_expr(c.kind())))
}

fn has_positional_args(call: &SyntaxNode, count: usize) -> bool {
    child(call, K::ARG_LIST).is_some_and(|args| {
        let mut slots = args.children();
        (0..count).all(|_| {
            slots
                .next()
                .is_some_and(|arg| arg.kind() == K::ARG && first_token(&arg, K::COLON).is_none())
        }) && slots.next().is_none()
    })
}

/// Match explicit standard callback slots. Only a literal empty list spread
/// has known arity here. It contributes no arguments.
fn standard_callback_args<const N: usize>(
    call: &SyntaxNode,
    names: [&str; N],
) -> Option<[SyntaxNode; N]> {
    let mut slots: [Option<SyntaxNode>; N] = std::array::from_fn(|_| None);
    let mut positional = 0;
    let mut named = false;
    for arg in child(call, K::ARG_LIST)?.children() {
        if arg.kind() == K::SPREAD {
            let value = arg.children().find(|c| is_expr(c.kind()))?;
            let value = Checker::ungroup_expr(&value);
            if value.kind() != K::LIST_EXPR || value.children().next().is_some() {
                return None;
            }
            continue;
        }
        if arg.kind() != K::ARG {
            return None;
        }
        let index = if first_token(&arg, K::COLON).is_some() {
            named = true;
            let label = first_token(&arg, K::IDENT)?;
            names.iter().position(|&name| name == label.text())?
        } else {
            if named {
                return None;
            }
            positional += 1;
            positional - 1
        };
        if slots.get_mut(index)?.replace(arg).is_some() {
            return None;
        }
    }
    slots
        .into_iter()
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

fn has_matching_positional_arg(call: &SyntaxNode, args: &[Ty], want: Ty) -> bool {
    // These collection queries rely on equality support. Floats do not
    // implement Eq, so leave their existing method fallback in place.
    if want == Ty::F64 {
        return false;
    }
    !want.is_opaque()
        && matches!(args, [arg] if arg.defaulted() == want)
        && has_single_positional_arg(call)
        && (args[0] != Ty::IntLit || literal_fits(Int::I64, first_call_argument(call)))
}

fn literal_fits(ty: Int, operand: Option<SyntaxNode>) -> bool {
    operand
        .and_then(|e| mobius_syntax::integer_literal(&e))
        .is_some_and(|(negative, token)| {
            int_value(token.text()).is_some_and(|value| ty.holds_literal(negative, value))
        })
}

fn single_ident(e: &SyntaxNode) -> Option<SyntaxToken> {
    let toks: Vec<_> = e
        .descendants_with_tokens()
        .filter_map(|x| x.into_token())
        .filter(|t| !t.kind().is_trivia())
        .collect();
    match toks.as_slice() {
        [t] if t.kind() == K::IDENT => Some(t.clone()),
        _ => None,
    }
}

/// Every name an irrefutable pattern binds.
fn idents_of_pat(p: &SyntaxNode) -> Vec<SyntaxToken> {
    p.descendants()
        .filter(|d| d.kind() == K::IDENT_PAT)
        .filter_map(|d| first_token(&d, K::IDENT))
        .collect()
}

fn int_value(text: &str) -> Option<u128> {
    let t: String = text.chars().filter(|&c| c != '_').collect();
    let (digits, radix) = if let Some(h) = t.strip_prefix("0x") {
        (h, 16)
    } else if let Some(o) = t.strip_prefix("0o") {
        (o, 8)
    } else if let Some(b) = t.strip_prefix("0b") {
        (b, 2)
    } else {
        (t.as_str(), 10)
    };
    u128::from_str_radix(digits, radix).ok()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, &cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur.push(sub.min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}
