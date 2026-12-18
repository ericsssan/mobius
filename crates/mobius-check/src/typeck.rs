//! Name resolution and type checking for the M1 core: functions (with named
//! and default arguments), `let`/`var`, ints, bools and strings, and
//! non-generic structs (spec §3, §4.1–§4.5, §4.8).
//!
//! Only this subset is typed. Every other expression has the unknown type,
//! which unifies with anything, so constructs that later slices type (generic structs,
//! enums, optionals, error unions, methods, std) never produce false errors
//! here. Names, though, are resolved everywhere.

use std::collections::HashMap;

use mobius_diagnostics::{Applicability, Diagnostic, Edit, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Int(Int),
    /// An integer literal whose type is not fixed yet (defaults to `int`).
    IntLit,
    Bool,
    /// `&str`
    Str,
    String,
    Void,
    Never,
    /// A named function used as a value. Opaque in this slice: it matches
    /// only another function value.
    Fn,
    /// A non-generic struct declared in this file, by index into the
    /// checker's struct table.
    Struct(u32),
    /// An enum declared in this file, by index into the checker's enum table.
    Enum(u32),
    /// The type of the `null` literal: fits every optional.
    Null,
    /// `T?`, by index into the checker's table of optional inner types. The
    /// inner type is never itself optional (`T??` does not exist, §9).
    Optional(u32),
    /// Outside the typed subset; compatible with everything.
    Unknown,
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Ty::Int(i) => i.name(),
            Ty::IntLit => "integer",
            Ty::Bool => "bool",
            Ty::Str => "&str",
            Ty::String => "String",
            Ty::Void => "void",
            Ty::Never => "never",
            Ty::Fn => "a function",
            Ty::Struct(_) => "a struct",
            Ty::Enum(_) => "an enum",
            Ty::Null => "null",
            Ty::Optional(_) => "an optional",
            Ty::Unknown => "_",
        }
    }

    fn is_int(self) -> bool {
        matches!(self, Ty::Int(_) | Ty::IntLit)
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
/// A `T` or `null` fits `T?` (§4.5); a `T?` never fits `T`.
fn fits(opts: &[Ty], expected: Ty, found: Ty) -> bool {
    match (expected, found) {
        (Ty::Unknown, _) | (_, Ty::Unknown) | (_, Ty::Never) => true,
        (Ty::Int(_), Ty::IntLit) | (Ty::IntLit, Ty::Int(_)) => true,
        (Ty::Optional(_), Ty::Null) => true,
        (Ty::Optional(a), Ty::Optional(b)) => {
            a == b || fits(opts, opts[a as usize], opts[b as usize])
        }
        (Ty::Optional(i), f) => fits(opts, opts[i as usize], f),
        (a, b) => a == b,
    }
}

/// `T?` for `t`, interned in `opts`. Optionals do not nest.
fn intern_optional(opts: &mut Vec<Ty>, t: Ty) -> Ty {
    match t {
        Ty::Optional(_) | Ty::Null | Ty::Unknown | Ty::Never => t,
        t => {
            let i = opts.iter().position(|&o| o == t).unwrap_or_else(|| {
                opts.push(t);
                opts.len() - 1
            });
            Ty::Optional(i as u32)
        }
    }
}

/// The common type of two operands that must be identical (§4.2). `null`
/// and a `T` join to `T?`, as do `T?` and `T`.
fn join(opts: &mut Vec<Ty>, a: Ty, b: Ty) -> Option<Ty> {
    match (a, b) {
        (Ty::Unknown, _) | (_, Ty::Unknown) => Some(Ty::Unknown),
        (Ty::Never, t) | (t, Ty::Never) => Some(t),
        (Ty::IntLit, t) | (t, Ty::IntLit) if t.is_int() => Some(t),
        (a, b) if a == b => Some(a),
        (Ty::Null, t) | (t, Ty::Null) => Some(intern_optional(opts, t)),
        (Ty::Optional(i), t) | (t, Ty::Optional(i)) => {
            join(opts, opts[i as usize], t).map(|j| intern_optional(opts, j))
        }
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
        "bool" => Ty::Bool,
        "String" => Ty::String,
        "str" => Ty::Str,
        "void" => Ty::Void,
        "never" => Ty::Never,
        _ => return None,
    })
}

const PRIM_NAMES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "int", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
    "f32", "f64", "bool", "char", "void", "never", "String", "str",
];

/// Std types usable without an import (spec §4.9, §10, §18). Typed by later
/// slices; until then they are opaque.
const STD_TYPES: &[&str] = &[
    "f32", "f64", "char", "Fs", "Env", "Clock", "Stdio", "Spawn", "Exec", "Random", "Net",
    "Duration", "Instant", "Pid", "Inbox", "Id", "Arena", "Secret", "List", "Map", "Set",
];

fn generic_in_scope(n: &SyntaxNode, name: &str) -> bool {
    n.ancestors().any(|a| {
        child(&a, K::GENERIC_PARAMS).is_some_and(|g| {
            g.descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|t| t.kind() == K::IDENT && t.text() == name)
        })
    })
}

/// Functions in scope everywhere: the panicking built-ins of §11 and §21.
const BUILTIN_FNS: &[&str] = &["panic", "todo", "unimplemented", "assert"];

/// Output functions every program may call without a capability (spec §10).
const AMBIENT_FNS: &[&str] = &["print", "eprint"];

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
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

fn child(n: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    n.children().find(|c| c.kind() == kind)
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

fn path_idents(pat: &SyntaxNode) -> Vec<SyntaxToken> {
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

/// A case a match does not cover, for E0501.
struct Missing {
    /// How the message names it.
    name: String,
    /// The pattern of the arm the fix inserts.
    arm: String,
    /// Where an enum case is declared, and its name.
    declared: Option<(Span, String)>,
}

/// A match pattern lowered for the exhaustiveness check.
#[derive(Clone)]
enum Pat {
    /// Matches every value.
    Wild,
    /// Matches some values of a type with no finite set of cases.
    Lit,
    /// Case `.0` of the column's type, with one pattern per payload field.
    /// An enum's cases are its declared ones; `T?` has `null` (case 0) and
    /// a present value (case 1, one field of type `T`).
    Ctor(usize, Vec<Pat>),
    Or(Vec<Pat>),
}

/// Rows with or-patterns in the first column split into one row per
/// alternative.
fn expand_or(row: &[Pat], out: &mut Vec<Vec<Pat>>) {
    match row.first() {
        Some(Pat::Or(alts)) => {
            for a in alts {
                let r: Vec<Pat> = std::iter::once(a.clone())
                    .chain(row[1..].iter().cloned())
                    .collect();
                expand_or(&r, out);
            }
        }
        _ => out.push(row.to_vec()),
    }
}

/// The rows that match case `c` (with `n` fields) in the first column, with
/// that column replaced by the case's payload patterns.
fn specialize(rows: &[Vec<Pat>], c: usize, n: usize) -> Vec<Vec<Pat>> {
    rows.iter()
        .filter_map(|r| {
            let head: Vec<Pat> = match &r[0] {
                Pat::Ctor(c2, fs) if *c2 == c => fs.clone(),
                Pat::Wild => vec![Pat::Wild; n],
                _ => return None,
            };
            Some(head.into_iter().chain(r[1..].iter().cloned()).collect())
        })
        .collect()
}

/// The rows whose first column matches everything, without that column.
fn default_rows(rows: &[Vec<Pat>]) -> Vec<Vec<Pat>> {
    rows.iter()
        .filter(|r| matches!(r[0], Pat::Wild))
        .map(|r| r[1..].to_vec())
        .collect()
}

fn is_type(k: K) -> bool {
    matches!(
        k,
        K::PATH_TYPE
            | K::REF_TYPE
            | K::OPTIONAL_TYPE
            | K::SLICE_TYPE
            | K::ARRAY_TYPE
            | K::TUPLE_TYPE
            | K::FN_TYPE
            | K::DYN_TYPE
            | K::ERROR_UNION_TYPE
    )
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
            | K::OPT_FIELD_EXPR
            | K::CALL_EXPR
            | K::INDEX_EXPR
            | K::UNWRAP_EXPR
            | K::CATCH_EXPR
            | K::BLOCK
    )
}

/// Resolve a type written in the source. Only the M1 core types and the
/// file's own non-generic structs and enums are known.
fn lower_type(
    n: &SyntaxNode,
    structs: &HashMap<String, u32>,
    enums: &HashMap<String, u32>,
    opts: &mut Vec<Ty>,
) -> Ty {
    match n.kind() {
        K::OPTIONAL_TYPE => match n.children().find(|c| is_type(c.kind())) {
            Some(i) => {
                let t = lower_type(&i, structs, enums, opts);
                intern_optional(opts, t)
            }
            None => Ty::Unknown,
        },
        K::PATH_TYPE => {
            let text = n.text().to_string();
            let text = text.trim();
            prim(text)
                .or_else(|| structs.get(text).map(|&i| Ty::Struct(i)))
                .or_else(|| enums.get(text).map(|&i| Ty::Enum(i)))
                .unwrap_or(Ty::Unknown)
        }
        K::REF_TYPE => {
            let inner = n.children().find(|c| is_type(c.kind()));
            let mutable = n
                .children_with_tokens()
                .any(|e| matches!(e.kind(), K::AMP_MUT));
            match inner {
                Some(i) if !mutable && i.text().to_string().trim() == "str" => Ty::Str,
                _ => Ty::Unknown,
            }
        }
        _ => Ty::Unknown,
    }
}

struct FnSig {
    params: Vec<Ty>,
    /// Parameter names, for named arguments (§3).
    names: Vec<Option<String>>,
    /// Whether each parameter has a default value.
    defaults: Vec<bool>,
    /// Parameters without a default value.
    required: usize,
    ret: Ty,
}

struct Field {
    name: String,
    ty: Ty,
    has_default: bool,
}

struct StructDef {
    name: String,
    fields: Vec<Field>,
}

/// A single case (variant) of an enum.
struct EnumCase {
    name: String,
    /// Span of the case name token (for error reporting).
    name_span: Span,
    /// Payload field types (empty for unit cases like `Empty`).
    payload: Vec<Ty>,
}

/// An enum declaration, stored by index (parallel to structs).
struct EnumDef {
    name: String,
    name_span: Span,
    cases: Vec<EnumCase>,
}

struct Local {
    mutable: bool,
    ty: Ty,
    /// The `let` keyword, for the E0301 fix.
    let_kw: Option<Span>,
}

impl Local {
    fn clone_with(&self, ty: Ty) -> Local {
        Local {
            mutable: self.mutable,
            ty,
            let_kw: self.let_kw.clone(),
        }
    }
}

struct Checker {
    diags: Vec<Diagnostic>,
    /// Top-level names of every kind.
    items: HashMap<String, Span>,
    fns: HashMap<String, FnSig>,
    structs: Vec<StructDef>,
    struct_ids: HashMap<String, u32>,
    enums: Vec<EnumDef>,
    enum_ids: HashMap<String, u32>,
    /// Inner types of the optionals in use, indexed by `Ty::Optional`.
    opts: Vec<Ty>,
    scopes: Vec<HashMap<String, Local>>,
    ret: Ty,
}

/// Check one parsed file. Run only on files without syntax errors.
pub fn check(root: &SyntaxNode) -> Vec<Diagnostic> {
    let mut c = Checker {
        diags: Vec::new(),
        items: HashMap::new(),
        fns: HashMap::new(),
        structs: Vec::new(),
        struct_ids: HashMap::new(),
        enums: Vec::new(),
        enum_ids: HashMap::new(),
        opts: Vec::new(),
        scopes: Vec::new(),
        ret: Ty::Unknown,
    };
    c.collect(root);
    c.type_names(root);
    for item in root.children() {
        c.item(&item);
    }
    c.diags
}

impl Checker {
    fn collect(&mut self, root: &SyntaxNode) {
        for item in root.children() {
            let name = match item.kind() {
                K::FN_DECL
                | K::STRUCT_DECL
                | K::ENUM_DECL
                | K::ERROR_DECL
                | K::TRAIT_DECL
                | K::CONST_DECL
                | K::TYPE_ALIAS => first_token(&item, K::IDENT),
                K::IMPORT => child(&item, K::PATH).and_then(|p| {
                    p.descendants_with_tokens()
                        .filter_map(|e| e.into_token())
                        .filter(|t| t.kind() == K::IDENT)
                        .last()
                }),
                _ => None,
            };
            let Some(name) = name else { continue };
            let text = name.text().to_string();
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
            if item.kind() == K::STRUCT_DECL && child(&item, K::GENERIC_PARAMS).is_none() {
                self.struct_ids
                    .insert(text.clone(), self.structs.len() as u32);
                self.structs.push(StructDef {
                    name: text.clone(),
                    fields: Vec::new(),
                });
            }
            if matches!(item.kind(), K::ENUM_DECL | K::ERROR_DECL)
                && child(&item, K::GENERIC_PARAMS).is_none()
            {
                self.enum_ids.insert(text.clone(), self.enums.len() as u32);
                self.enums.push(EnumDef {
                    name: text,
                    name_span: tspan(&name),
                    cases: Vec::new(),
                });
            }
        }
        // Signatures and field types may name any struct of the file.
        for item in root.children() {
            let Some(name) = first_token(&item, K::IDENT) else {
                continue;
            };
            match item.kind() {
                K::FN_DECL if !self.fns.contains_key(name.text()) => {
                    let sig = self.signature(&item);
                    self.fns.insert(name.text().to_string(), sig);
                }
                K::STRUCT_DECL => {
                    if let Some(&id) = self.struct_ids.get(name.text()) {
                        if self.items.get(name.text()) == Some(&tspan(&name)) {
                            self.struct_fields(&item, id);
                        }
                    }
                }
                K::ENUM_DECL | K::ERROR_DECL => {
                    if let Some(&id) = self.enum_ids.get(name.text()) {
                        if self.items.get(name.text()) == Some(&tspan(&name)) {
                            self.enum_cases(&item, id);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Record a struct's fields: E0302 for a repeated field name, E0703 for
    /// a borrow-carrying field type (§7.2).
    fn struct_fields(&mut self, decl: &SyntaxNode, id: u32) {
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut fields = Vec::new();
        let Some(list) = child(decl, K::FIELD_LIST) else {
            return;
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
            let tnode = f.children().find(|c| is_type(c.kind()));
            if let Some(t) = &tnode {
                let borrow = std::iter::once(t.clone()).chain(t.descendants()).find(|d| {
                    matches!(d.kind(), K::REF_TYPE | K::SLICE_TYPE)
                        || (d.kind() == K::PATH_TYPE && d.text().to_string().trim() == "str")
                });
                if let Some(b) = borrow {
                    self.diags.push(
                        Diagnostic::error(
                            "E0703",
                            format!("field `{text}` has a borrow type"),
                            span(&b),
                        )
                        .with_note(
                            "struct fields own their values; store an owned type such as `String` instead of `&str` (spec §7.2)",
                        ),
                    );
                }
            }
            let ty = tnode.map_or(Ty::Unknown, |t| {
                lower_type(&t, &self.struct_ids, &self.enum_ids, &mut self.opts)
            });
            fields.push(Field {
                name: text,
                ty,
                has_default: first_token(&f, K::EQ).is_some(),
            });
        }
        self.structs[id as usize].fields = fields;
    }

    /// Record an enum's cases: E0302 for a repeated case name.
    fn enum_cases(&mut self, decl: &SyntaxNode, id: u32) {
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut cases = Vec::new();
        // Both enum and error declarations use CASE_LIST + CASE.
        let Some(list) = child(decl, K::CASE_LIST) else {
            return;
        };
        for case_node in list.children().filter(|c| c.kind() == K::CASE) {
            let Some(name_tok) = first_token(&case_node, K::IDENT) else {
                continue;
            };
            let text = name_tok.text().to_string();
            if let Some(prev) = seen.get(&text) {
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
            let payload: Vec<Ty> = case_node
                .children()
                .find(|c| c.kind() == K::FIELD_LIST)
                .map_or(Vec::new(), |fl| {
                    fl.children()
                        .filter(|f| f.kind() == K::FIELD)
                        .map(|f| {
                            f.children()
                                .find(|c| is_type(c.kind()))
                                .map_or(Ty::Unknown, |t| {
                                    lower_type(&t, &self.struct_ids, &self.enum_ids, &mut self.opts)
                                })
                        })
                        .collect()
                });

            cases.push(EnumCase {
                name: text,
                name_span: tspan(&name_tok),
                payload,
            });
        }
        self.enums[id as usize].cases = cases;
    }

    /// A type's name for messages.
    fn tn(&self, t: Ty) -> String {
        match t {
            Ty::Struct(i) => self.structs[i as usize].name.clone(),
            Ty::Enum(i) => self.enums[i as usize].name.clone(),
            Ty::Optional(i) => format!("{}?", self.tn(self.opts[i as usize])),
            t => t.name().to_string(),
        }
    }

    /// E0308 for a single-segment type name that is not a primitive, an item,
    /// an import, a generic parameter in scope or a std prelude type. Paths
    /// with generic arguments or several segments, and types inside generic
    /// arguments, are left to the generics and modules slices.
    fn type_names(&mut self, root: &SyntaxNode) {
        for t in root.descendants().filter(|n| n.kind() == K::PATH_TYPE) {
            let owner = t.ancestors().skip(1).find(|a| !is_type(a.kind()));
            if !owner.is_some_and(|o| {
                matches!(
                    o.kind(),
                    K::PARAM | K::RET_TYPE | K::LET_STMT | K::VAR_STMT | K::CAST_EXPR | K::FIELD
                )
            }) {
                continue;
            }
            let Some(path) = child(&t, K::PATH) else {
                continue;
            };
            if child(&t, K::GENERIC_ARGS).is_some() || child(&path, K::GENERIC_ARGS).is_some() {
                continue;
            }
            let Some(tok) = single_ident(&path) else {
                continue;
            };
            let name = tok.text();
            if prim(name).is_some()
                || self.items.contains_key(name)
                || STD_TYPES.contains(&name)
                || generic_in_scope(&t, name)
            {
                continue;
            }
            let mut d = Diagnostic::error(
                "E0308",
                format!("cannot find type `{name}` in this scope"),
                tspan(&tok),
            );
            let len = name.chars().count();
            let limit = if len < 4 { 1 } else { (len / 3).max(2) };
            let best = PRIM_NAMES
                .iter()
                .copied()
                .chain(STD_TYPES.iter().copied())
                .chain(self.items.keys().map(String::as_str))
                .map(|c| (edit_distance(name, c), c))
                .filter(|&(d, _)| d <= limit)
                .min()
                .map(|(_, c)| c.to_string());
            if let Some(best) = best {
                d = d.with_fix(
                    format!("did you mean `{best}`?"),
                    Applicability::MaybeIncorrect,
                    vec![Edit {
                        span: tspan(&tok),
                        replacement: best,
                    }],
                );
            }
            self.diags.push(d);
        }
    }

    fn signature(&mut self, f: &SyntaxNode) -> FnSig {
        let mut params = Vec::new();
        let mut names = Vec::new();
        let mut defaults = Vec::new();
        let mut required = 0;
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
                        .find(|c| !is_type(c.kind()) && !is_expr(c.kind()))
                    {
                        Some(pat) if pat.kind() == K::IDENT_PAT => {
                            first_token(&pat, K::IDENT).map(|t| t.text().to_string())
                        }
                        _ => None,
                    }
                });
                match p.kind() {
                    K::PARAM => params.push(
                        p.children()
                            .find(|c| is_type(c.kind()))
                            .map_or(Ty::Unknown, |t| {
                                lower_type(&t, &self.struct_ids, &self.enum_ids, &mut self.opts)
                            }),
                    ),
                    _ => params.push(Ty::Unknown),
                }
            }
        }
        let ret = match child(f, K::RET_TYPE) {
            Some(r) => r
                .children()
                .find(|c| is_type(c.kind()))
                .map_or(Ty::Unknown, |t| {
                    lower_type(&t, &self.struct_ids, &self.enum_ids, &mut self.opts)
                }),
            // A block body without a return type returns void (§3); an
            // `= expr` body may omit it and infer it (§4.8).
            None if child(f, K::BLOCK).is_some() => Ty::Void,
            None => Ty::Unknown,
        };
        FnSig {
            params,
            names,
            defaults,
            required,
            ret,
        }
    }

    fn item(&mut self, item: &SyntaxNode) {
        match item.kind() {
            K::FN_DECL => self.function(item),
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
                    let found = self.expr(&v);
                    let name = first_token(&f, K::IDENT).map(|t| t.text().to_string());
                    let want = id.and_then(|i| {
                        self.structs[i as usize]
                            .fields
                            .iter()
                            .find(|x| Some(&x.name) == name.as_ref())
                            .map(|x| x.ty)
                    });
                    self.expect(want.unwrap_or(Ty::Unknown), found, &v);
                }
                self.scopes.pop();
            }
            K::CONST_DECL | K::TEST_DECL => {
                self.scopes.push(HashMap::new());
                self.ret = Ty::Unknown;
                for c in item.children().filter(|c| is_expr(c.kind())) {
                    self.expr(&c);
                }
                self.scopes.pop();
            }
            _ => {}
        }
    }

    fn function(&mut self, f: &SyntaxNode) {
        let sig = self.signature(f);
        self.ret = sig.ret;
        let mut scope = HashMap::new();
        if let Some(list) = child(f, K::PARAM_LIST) {
            for (p, ty) in list.children().zip(sig.params.iter()) {
                let mutable = first_token(&p, K::VAR_KW).is_some();
                for t in idents_of_pat(&p) {
                    scope.insert(
                        t.text().to_string(),
                        Local {
                            mutable,
                            ty: *ty,
                            let_kw: None,
                        },
                    );
                }
            }
        }
        self.scopes.push(scope);
        if let Some(body) = child(f, K::BLOCK) {
            let (ty, tail) = self.block(&body);
            match tail {
                Some(tail) => self.expect(sig.ret, ty, &tail),
                None if ty != Ty::Never && !fits(&self.opts, sig.ret, Ty::Void) => {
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
                let ty = self.expr(&e);
                self.expect(sig.ret, ty, &e);
            }
        }
        self.scopes.pop();
    }

    /// Returns the block's type and its tail expression, if any.
    fn block(&mut self, b: &SyntaxNode) -> (Ty, Option<SyntaxNode>) {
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
                    let t = e.as_ref().map_or(Ty::Void, |e| self.expr(e));
                    ty = if last { t } else { Ty::Void };
                    if t == Ty::Never {
                        ty = Ty::Never;
                    }
                    if last {
                        tail = e.filter(|_| t != Ty::Never);
                    }
                }
                K::DEFER_STMT => {
                    self.walk(s);
                    ty = Ty::Void;
                }
                _ => {
                    if is_expr(s.kind()) {
                        let t = self.expr(s);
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

    fn binding(&mut self, s: &SyntaxNode) {
        let declared = s
            .children()
            .find(|c| is_type(c.kind()))
            .map(|t| lower_type(&t, &self.struct_ids, &self.enum_ids, &mut self.opts));
        let init = s.children().find(|c| is_expr(c.kind()));
        let found = init.as_ref().map_or(Ty::Unknown, |e| self.expr(e));
        let ty = match (declared, &init) {
            (Some(d), Some(e)) => {
                self.expect(d, found, e);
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
        // `integer?` from `if c { 1 } else { null }` defaults to `int?`.
        let ty = match ty {
            Ty::Optional(i) if self.opts[i as usize] == Ty::IntLit => {
                intern_optional(&mut self.opts, Ty::Int(Int::I64))
            }
            t => t,
        };
        let mutable = s.kind() == K::VAR_STMT;
        let let_kw = first_token(s, K::LET_KW).map(|t| tspan(&t));
        let pats: Vec<_> = s
            .children()
            .filter(|c| !is_type(c.kind()) && !is_expr(c.kind()))
            .collect();
        let single = pats.len() == 1 && pats[0].kind() == K::IDENT_PAT;
        for p in &pats {
            for t in idents_of_pat(p) {
                self.declare(
                    t.text(),
                    Local {
                        mutable,
                        ty: if single { ty } else { Ty::Unknown },
                        let_kw: let_kw.clone(),
                    },
                );
            }
        }
    }

    fn assign(&mut self, s: &SyntaxNode) {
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
        let value_ty = value.as_ref().map_or(Ty::Unknown, |v| self.expr(v));
        // `u.a.b = v` writes into the binding `u`, which must be `var` when
        // it owns the struct (§3, §4.5). Through a borrow the binding's type
        // is not a struct here, and borrows are a later slice.
        let mut root = target.clone();
        let mut through_field = false;
        while matches!(root.kind(), K::FIELD_EXPR | K::PAREN_EXPR) {
            through_field |= root.kind() == K::FIELD_EXPR;
            match root.children().find(|c| is_expr(c.kind())) {
                Some(r) => root = r,
                None => break,
            }
        }
        if root.kind() == K::PATH_EXPR {
            if let Some(name) = single_ident(&root) {
                if let Some(local) = self.lookup(name.text()) {
                    let owned_struct = matches!(local.ty, Ty::Struct(_));
                    if !local.mutable && (!through_field || owned_struct) {
                        let msg = if through_field {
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
        if let Some(v) = value {
            let compound = op.is_some_and(|t| t.kind() != K::EQ);
            if compound && !target_ty.is_int() && target_ty != Ty::Unknown {
                self.diags.push(Diagnostic::error(
                    "E0401",
                    format!(
                        "mismatched types: expected an integer, found {}",
                        self.tn(target_ty)
                    ),
                    span(&target),
                ));
            } else {
                self.expect(target_ty, value_ty, &v);
            }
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
        if fits(&self.opts, expected, found) {
            if let (Ty::Int(i), Ty::IntLit) = (expected, found) {
                self.literal_range(i, at);
            }
            return;
        }
        let mut d = Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected {}, found {}",
                self.tn(expected),
                self.tn(found)
            ),
            span(at),
        );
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
        let ok = if neg {
            ty.signed() && v <= ty.max() + 1 || v == 0
        } else {
            v <= ty.max()
        };
        if !ok {
            self.diags.push(Diagnostic::error(
                "E0101",
                format!("literal out of range for {}", ty.name()),
                span(at),
            ));
        }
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

    fn expr(&mut self, e: &SyntaxNode) -> Ty {
        match e.kind() {
            K::LITERAL => {
                let Some(t) = e.first_token() else {
                    return Ty::Unknown;
                };
                match t.kind() {
                    K::INT => Ty::IntLit,
                    K::STRING | K::RAW_STRING => Ty::Str,
                    K::TRUE_KW | K::FALSE_KW => Ty::Bool,
                    K::NULL_KW => Ty::Null,
                    _ => Ty::Unknown,
                }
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
            K::CAST_EXPR => {
                self.walk(e);
                e.children()
                    .find(|c| is_type(c.kind()))
                    .map_or(Ty::Unknown, |t| {
                        lower_type(&t, &self.struct_ids, &self.enum_ids, &mut self.opts)
                    })
            }
            K::CALL_EXPR => self.call(e),
            K::STRUCT_LIT => self.struct_lit(e),
            K::FIELD_EXPR | K::OPT_FIELD_EXPR => self.field(e),
            K::UNWRAP_EXPR => {
                let t = match e.children().find(|c| is_expr(c.kind())) {
                    Some(v) => self.expr(&v),
                    None => Ty::Unknown,
                };
                match t {
                    Ty::Optional(i) => self.opts[i as usize],
                    // Error unions are typed by a later slice.
                    Ty::Unknown | Ty::Never => t,
                    t => {
                        self.diags.push(Diagnostic::error(
                            "E0401",
                            format!(
                                "mismatched types: `!` needs an optional, found {}",
                                self.tn(t)
                            ),
                            span(e),
                        ));
                        Ty::Unknown
                    }
                }
            }
            K::RETURN_EXPR => {
                match e.children().find(|c| is_expr(c.kind())) {
                    Some(v) => {
                        let t = self.expr(&v);
                        self.expect(self.ret, t, &v);
                    }
                    None => {
                        if !fits(&self.opts, self.ret, Ty::Void) {
                            self.diags.push(Diagnostic::error(
                                "E0401",
                                format!(
                                    "mismatched types: expected {}, found void",
                                    self.tn(self.ret)
                                ),
                                span(e),
                            ));
                        }
                    }
                }
                Ty::Never
            }
            K::BREAK_EXPR | K::CONTINUE_EXPR => {
                self.walk(e);
                Ty::Never
            }
            K::IF_EXPR => self.if_expr(e),
            K::WHILE_EXPR => {
                self.scoped_with_patterns(e);
                Ty::Void
            }
            K::LAMBDA | K::FOR_EXPR | K::CATCH_EXPR => {
                self.scoped_with_patterns(e);
                Ty::Unknown
            }
            K::MATCH_EXPR => self.match_expr(e),
            _ => {
                self.walk(e);
                Ty::Unknown
            }
        }
    }

    /// Constructs outside the typed subset that bind names in patterns:
    /// their names are declared before their bodies are walked.
    fn scoped_with_patterns(&mut self, e: &SyntaxNode) {
        self.scopes.push(HashMap::new());
        for d in e.descendants() {
            if d.kind() == K::IDENT_PAT || d.kind() == K::LAMBDA_PARAM {
                if let Some(t) = first_token(&d, K::IDENT) {
                    self.declare(
                        t.text(),
                        Local {
                            mutable: true,
                            ty: Ty::Unknown,
                            let_kw: None,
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
                                mutable: false,
                                ty: Ty::Unknown,
                                let_kw: None,
                            },
                        );
                    }
                }
            }
        }
        self.walk(e);
        self.scopes.pop();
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
        if let Some(l) = self.lookup(name) {
            return if simple { l.ty } else { Ty::Unknown };
        }
        if simple && self.fns.contains_key(name) {
            return Ty::Fn;
        }
        if let Some(t) = self.case_value(name) {
            return if simple { t } else { Ty::Unknown };
        }
        if self.items.contains_key(name)
            || BUILTIN_FNS.contains(&name)
            || AMBIENT_FNS.contains(&name)
            || prim(name).is_some()
            || name == "std"
        {
            return Ty::Unknown;
        }
        self.unknown_name(&first);
        Ty::Unknown
    }

    fn unknown_name(&mut self, tok: &SyntaxToken) {
        let name = tok.text();
        let d = Diagnostic::error(
            "E0308",
            format!("cannot find `{name}` in this scope"),
            tspan(tok),
        );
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
            return Ty::Fn;
        }
        if !self.items.contains_key(name) {
            self.unknown_name(tok);
        }
        Ty::Unknown
    }

    /// `S { f: v, g, ...old }` (§4.5): every field named once, each value of
    /// its field's type, and every field without a default given unless a
    /// spread fills the rest.
    fn struct_lit(&mut self, e: &SyntaxNode) -> Ty {
        let path = e.children().find(|c| is_expr(c.kind()));
        if let Some(p) = &path {
            self.expr(p);
        }
        let id = path
            .as_ref()
            .and_then(single_ident)
            .filter(|t| self.lookup(t.text()).is_none())
            .and_then(|t| self.struct_ids.get(t.text()).copied());
        let mut seen: HashMap<String, Span> = HashMap::new();
        let mut spread = false;
        for c in e.children() {
            match c.kind() {
                K::FIELD_INIT => {
                    let Some(tok) = first_token(&c, K::IDENT) else {
                        continue;
                    };
                    let value = c.children().find(|x| is_expr(x.kind()));
                    let found = match &value {
                        Some(v) => self.expr(v),
                        None => self.shorthand(&tok),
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
                    self.expect(want, found, value.as_ref().unwrap_or(&c));
                }
                K::SPREAD => {
                    spread = true;
                    if let Some(v) = c.children().find(|x| is_expr(x.kind())) {
                        let t = self.expr(&v);
                        if let Some(id) = id {
                            self.expect(Ty::Struct(id), t, &v);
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
        Ty::Struct(id)
    }

    /// `x.f`: a field of a struct value, and `x?.f` on an optional `x`, whose
    /// type is the field's made optional (§9). Method calls (`x.f()`) are
    /// left to method resolution, a later slice.
    fn field(&mut self, e: &SyntaxNode) -> Ty {
        let recv = e.children().find(|c| is_expr(c.kind()));
        let rt = recv.as_ref().map_or(Ty::Unknown, |r| self.expr(r));
        match (e.kind(), rt) {
            (K::OPT_FIELD_EXPR, Ty::Optional(i)) => {
                let t = self.struct_field(e, self.opts[i as usize]);
                intern_optional(&mut self.opts, t)
            }
            _ => self.struct_field(e, rt),
        }
    }

    fn struct_field(&mut self, e: &SyntaxNode, rt: Ty) -> Ty {
        let callee = e.parent().is_some_and(|p| {
            p.kind() == K::CALL_EXPR && p.children().find(|c| is_expr(c.kind())).as_ref() == Some(e)
        });
        let Ty::Struct(id) = rt else {
            return Ty::Unknown;
        };
        let Some(tok) = first_token(e, K::IDENT) else {
            return Ty::Unknown;
        };
        if callee {
            return Ty::Unknown;
        }
        let def = &self.structs[id as usize];
        if let Some(f) = def.fields.iter().find(|f| f.name == tok.text()) {
            return f.ty;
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

    fn suggest(&self, name: &str) -> Option<String> {
        let candidates = self
            .scopes
            .iter()
            .flat_map(|s| s.keys())
            .chain(self.items.keys())
            .map(String::as_str)
            .chain(BUILTIN_FNS.iter().copied())
            .chain(AMBIENT_FNS.iter().copied());
        closest(name, candidates)
    }

    fn prefix(&mut self, e: &SyntaxNode) -> Ty {
        let Some(inner) = e.children().find(|c| is_expr(c.kind())) else {
            return Ty::Unknown;
        };
        let t = self.expr(&inner);
        if first_token(e, K::BANG).is_some() {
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
                Ty::Int(_) | Ty::IntLit | Ty::Unknown => t,
                _ => {
                    self.expect(Ty::IntLit, t, &inner);
                    Ty::Unknown
                }
            }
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
            self.expr(l);
            match child(r, K::ARG_LIST) {
                Some(args) if r.kind() == K::CALL_EXPR => self.walk(&args),
                _ => self.walk(r),
            }
            return Ty::Unknown;
        }
        let lt = self.expr(l);
        let rt = self.expr(r);
        let optext = op.text().to_string();
        match optext.as_str() {
            "??" => self.coalesce(lt, rt, l, r),
            "&&" | "||" => {
                self.expect(Ty::Bool, lt, l);
                self.expect(Ty::Bool, rt, r);
                Ty::Bool
            }
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                if join(&mut self.opts, lt, rt).is_none() {
                    self.mismatch_operands(lt, rt, r);
                }
                Ty::Bool
            }
            "+" | "-" | "*" | "/" | "%" | "+%" | "-%" | "*%" | "&" | "|" | "^" | "<<" | ">>" => {
                for (t, n) in [(lt, l), (rt, r)] {
                    if !t.is_int() && !matches!(t, Ty::Unknown | Ty::Never) {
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
                match join(&mut self.opts, lt, rt) {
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

    /// `x ?? d`: `x` is `T?` and `d` is a `T` (or diverges); the result is
    /// `T`. A `T?` default keeps the result optional (`a ?? b ?? c`).
    fn coalesce(&mut self, lt: Ty, rt: Ty, l: &SyntaxNode, r: &SyntaxNode) -> Ty {
        let inner = match lt {
            Ty::Optional(i) => self.opts[i as usize],
            Ty::Null => return rt,
            Ty::Unknown => return Ty::Unknown,
            Ty::Never => return Ty::Never,
            t => {
                self.diags.push(Diagnostic::error(
                    "E0401",
                    format!(
                        "mismatched types: `??` needs an optional on the left, found {}",
                        self.tn(t)
                    ),
                    span(l),
                ));
                return Ty::Unknown;
            }
        };
        if rt == lt || rt == Ty::Null {
            return lt;
        }
        self.expect(inner, rt, r);
        inner
    }

    /// `x == null` or `x != null` (either order) on a local `x: T?`: the
    /// name, whether it is `==`, and the local as it is inside the region
    /// where `x` is known present. Smart casts (§9) are limited to `let`
    /// bindings and parameters here; a `var` becomes untyped instead, since
    /// reassignments are not tracked yet.
    fn null_test(&self, cond: &SyntaxNode) -> Option<(String, bool, Local)> {
        if cond.kind() != K::BIN_EXPR {
            return None;
        }
        let eq = match cond
            .children_with_tokens()
            .filter_map(|x| x.into_token())
            .find(|t| !t.kind().is_trivia())?
            .kind()
        {
            K::EQ2 => true,
            K::NEQ => false,
            _ => return None,
        };
        let ops: Vec<_> = cond.children().filter(|c| is_expr(c.kind())).collect();
        let [l, r] = ops.as_slice() else {
            return None;
        };
        let is_null = |n: &SyntaxNode| {
            n.kind() == K::LITERAL && n.first_token().is_some_and(|t| t.kind() == K::NULL_KW)
        };
        let x = if is_null(r) {
            l
        } else if is_null(l) {
            r
        } else {
            return None;
        };
        let tok = single_ident(x)?;
        let local = self.lookup(tok.text())?;
        let Ty::Optional(i) = local.ty else {
            return None;
        };
        let ty = if local.mutable {
            Ty::Unknown
        } else {
            self.opts[i as usize]
        };
        Some((tok.text().to_string(), eq, local.clone_with(ty)))
    }

    /// Run `f` with the narrowed local, if any, in scope.
    fn narrowed<T>(
        &mut self,
        test: Option<&(String, bool, Local)>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let Some((name, _, local)) = test else {
            return f(self);
        };
        self.scopes.push(HashMap::new());
        self.declare(name, local.clone_with(local.ty));
        let out = f(self);
        self.scopes.pop();
        out
    }

    fn mismatch_operands(&mut self, lt: Ty, rt: Ty, r: &SyntaxNode) {
        self.expect(lt, rt, r);
    }

    fn if_expr(&mut self, e: &SyntaxNode) -> Ty {
        if e.children().any(|c| c.kind() == K::LET_COND) {
            self.scoped_with_patterns(e);
            return Ty::Unknown;
        }
        let parts: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
        let Some(cond) = parts.first() else {
            return Ty::Unknown;
        };
        let ct = self.expr(cond);
        self.expect(Ty::Bool, ct, cond);
        let test = self.null_test(cond);
        let narrowed = |eq: bool, now: bool| test.as_ref().filter(|t| t.1 == eq && now);
        let then = parts
            .get(1)
            .map(|b| self.narrowed(narrowed(false, true), |c| c.expr(b)));
        let els = parts.get(2).map(|b| {
            (
                self.narrowed(narrowed(true, true), |c| c.expr(b)),
                b.clone(),
            )
        });
        // `if x == null { return }`: `x` is present after the `if`.
        if let (Some((name, true, local)), Some(Ty::Never), None) = (&test, then, &els) {
            self.declare(name, local.clone_with(local.ty));
        }
        match (then, els) {
            (Some(t), Some((et, eb))) => match join(&mut self.opts, t, et) {
                Some(j) => j,
                None => {
                    self.expect(t, et, &eb);
                    Ty::Unknown
                }
            },
            _ => Ty::Void,
        }
    }

    /// `match`: bind each arm's pattern in its own scope and type its guard
    /// and body. On an enum or optional scrutinee, also validate the patterns
    /// against its cases (E0501), check exhaustiveness (E0501 with a fix inserting
    /// the missing arms) and flag arms that can never be reached (W0502).
    fn match_expr(&mut self, e: &SyntaxNode) -> Ty {
        let scrut_ty = e
            .children()
            .find(|c| is_expr(c.kind()))
            .map_or(Ty::Unknown, |s| self.expr(&s));
        let arms: Vec<SyntaxNode> = e.children().filter(|c| c.kind() == K::MATCH_ARM).collect();

        let mut bodies = Vec::new();
        for arm in &arms {
            self.scopes.push(HashMap::new());
            if let Some(pat) = arm_pattern(arm) {
                self.declare_pattern(&pat, scrut_ty);
            }
            for c in arm.children() {
                if c.kind() == K::MATCH_GUARD {
                    self.walk(&c);
                } else if is_expr(c.kind()) {
                    bodies.push((self.expr(&c), c));
                }
            }
            self.scopes.pop();
        }

        if !matches!(scrut_ty, Ty::Enum(_) | Ty::Optional(_)) {
            return Ty::Unknown;
        }
        if !self.match_cases(e, &arms, scrut_ty) {
            // Don't report the arms' types on top of a broken pattern.
            return Ty::Unknown;
        }
        // Every arm must have the type of the first one that is not `never`.
        let mut ty = Ty::Never;
        for (t, body) in bodies {
            match join(&mut self.opts, ty, t) {
                Some(j) => ty = j,
                None => {
                    self.expect(ty, t, &body);
                    return Ty::Unknown;
                }
            }
        }
        ty
    }

    /// Declare the bindings of a pattern matched against a value of type
    /// `ty`. A bare identifier naming a case of `ty`'s enum is that case, not
    /// a binding; a case's payload bindings get the payload field types.
    fn declare_pattern(&mut self, pat: &SyntaxNode, ty: Ty) {
        // On `T?`, every pattern but `null` matches a present value of
        // type `T`; a plain binding binds that value (§5.4).
        if let Ty::Optional(i) = ty {
            return self.declare_pattern(pat, self.opts[i as usize]);
        }
        match pat.kind() {
            K::IDENT_PAT => {
                let Some(tok) = first_token(pat, K::IDENT) else {
                    return;
                };
                if let Ty::Enum(id) = ty {
                    if self.case_index(id, tok.text()).is_some() {
                        return;
                    }
                }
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
                Some(sub) => self.declare_pattern(&sub, Ty::Unknown),
                None => {
                    if let Some(tok) = first_token(pat, K::IDENT) {
                        self.bind(tok.text(), Ty::Unknown);
                    }
                }
            },
            _ => {
                for c in pat.children() {
                    self.declare_pattern(&c, Ty::Unknown);
                }
            }
        }
    }

    fn bind(&mut self, name: &str, ty: Ty) {
        self.declare(
            name,
            Local {
                mutable: false,
                ty,
                let_kw: None,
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
            .filter_map(|(i, d)| Some((i, d.cases.iter().find(|c| c.name == name)?)));
        let (i, case) = owners.next()?;
        if owners.next().is_some() || !case.payload.is_empty() {
            return Some(Ty::Unknown);
        }
        Some(Ty::Enum(i as u32))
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
        if let Ty::Optional(i) = ty {
            // `null` is the absent case; `_` matches both; any other pattern,
            // a plain binding included, matches a present value against `T`
            // (§5.4).
            let inner = self.opts[i as usize];
            return match pat.kind() {
                K::NULL_PAT => Some(Pat::Ctor(0, Vec::new())),
                K::WILDCARD_PAT | K::REST_PAT => Some(Pat::Wild),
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
                _ => Some(Pat::Ctor(1, vec![self.lower_pattern(pat, inner)?])),
            };
        }
        let on_enum = match ty {
            Ty::Enum(id) => Some(id),
            _ => None,
        };
        match pat.kind() {
            K::WILDCARD_PAT | K::REST_PAT => Some(Pat::Wild),
            K::IDENT_PAT => {
                let tok = first_token(pat, K::IDENT)?;
                let Some(id) = on_enum else {
                    return Some(Pat::Wild);
                };
                match self.case_index(id, tok.text()) {
                    Some(c) => {
                        self.check_arity(&tok, id, c, 0, false, false)?;
                        Some(Pat::Ctor(c, Vec::new()))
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
                let fields = case_fields(pat);
                let Some(id) = on_enum else {
                    // Outside the typed subset: refutable, contents unknown.
                    for f in &fields {
                        self.lower_pattern(f, Ty::Unknown)?;
                    }
                    return Some(Pat::Lit);
                };
                let tok = case_name(pat)?;
                if let Some(q) = case_qualifier(pat) {
                    let name = self.enums[id as usize].name.clone();
                    if q.text() != name {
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
                ok.then_some(Pat::Ctor(c, sub))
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
            K::LITERAL_PAT if ty == Ty::Bool => match pat.first_token().map(|t| t.kind()) {
                Some(K::FALSE_KW) => Some(Pat::Ctor(0, Vec::new())),
                Some(K::TRUE_KW) => Some(Pat::Ctor(1, Vec::new())),
                _ => Some(Pat::Lit),
            },
            K::LITERAL_PAT | K::RANGE_PAT | K::NULL_PAT => {
                if let Some(id) = on_enum {
                    let what = match pat.kind() {
                        K::LITERAL_PAT => "a literal",
                        K::RANGE_PAT => "a range",
                        _ => "a `null`",
                    };
                    self.bad_pattern(pat, what, id);
                    return None;
                }
                Some(Pat::Lit)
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
                if pat.kind() == K::SLICE_PAT {
                    return Some(Pat::Lit);
                }
                // A struct or tuple pattern is irrefutable when its parts are.
                let mut all_wild = true;
                for c in pat.children() {
                    let sub = if c.kind() == K::FIELD_PAT {
                        c.children().next()
                    } else {
                        Some(c)
                    };
                    if let Some(s) = sub {
                        all_wild &= matches!(self.lower_pattern(&s, Ty::Unknown)?, Pat::Wild);
                    }
                }
                Some(if all_wild { Pat::Wild } else { Pat::Lit })
            }
            K::OK_PAT | K::ERROR_CASE_PAT | K::ERROR_BIND_PAT => {
                if let Some(id) = on_enum {
                    self.bad_pattern(pat, "an error-union", id);
                    return None;
                }
                Some(Pat::Lit)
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
        self.diags.push(
            Diagnostic::error("E0501", msg, tspan(tok))
                .with_label(def.name_span.clone(), "enum declared here"),
        );
    }

    /// The payload types of each case of `t`, for the types whose values
    /// fall into a known, finite set of cases: enums and optionals.
    fn ctors(&self, t: Ty) -> Option<Vec<Vec<Ty>>> {
        match t {
            Ty::Enum(e) => Some(
                self.enums[e as usize]
                    .cases
                    .iter()
                    .map(|c| c.payload.clone())
                    .collect(),
            ),
            Ty::Optional(i) => Some(vec![Vec::new(), vec![self.opts[i as usize]]]),
            // `false` and `true`.
            Ty::Bool => Some(vec![Vec::new(), Vec::new()]),
            _ => None,
        }
    }

    /// Whether pattern row `q` (columns typed `tys`) matches a value that no
    /// row of `rows` matches: the usefulness check behind exhaustiveness and
    /// reachability. Only enum and optional columns have a known, finite set of values.
    fn useful(&self, rows: &[Vec<Pat>], q: &[Pat], tys: &[Ty]) -> bool {
        let Some((head, rest)) = q.split_first() else {
            return rows.is_empty();
        };
        let mut flat = Vec::new();
        for r in rows {
            expand_or(r, &mut flat);
        }
        let concat = |a: &[Pat], b: &[Pat]| -> Vec<Pat> { a.iter().chain(b).cloned().collect() };
        let concat_ty = |a: &[Ty], b: &[Ty]| -> Vec<Ty> { a.iter().chain(b).copied().collect() };
        match head {
            Pat::Or(alts) => alts
                .iter()
                .any(|a| self.useful(&flat, &concat(std::slice::from_ref(a), rest), tys)),
            Pat::Ctor(c, fs) => {
                let payload = self
                    .ctors(tys[0])
                    .map_or_else(Vec::new, |mut cs| cs.swap_remove(*c));
                self.useful(
                    &specialize(&flat, *c, fs.len()),
                    &concat(fs, rest),
                    &concat_ty(&payload, &tys[1..]),
                )
            }
            Pat::Lit => self.useful(&default_rows(&flat), rest, &tys[1..]),
            Pat::Wild => {
                if let Some(cases) = self.ctors(tys[0]) {
                    let mut seen = vec![false; cases.len()];
                    for r in &flat {
                        if let Pat::Ctor(c, _) = &r[0] {
                            seen[*c] = true;
                        }
                    }
                    if !cases.is_empty() && seen.iter().all(|&s| s) {
                        return cases.iter().enumerate().any(|(c, payload)| {
                            let n = payload.len();
                            self.useful(
                                &specialize(&flat, c, n),
                                &concat(&vec![Pat::Wild; n], rest),
                                &concat_ty(payload, &tys[1..]),
                            )
                        });
                    }
                }
                self.useful(&default_rows(&flat), rest, &tys[1..])
            }
        }
    }

    /// Exhaustiveness (E0501) and reachability (W0502) of a match on an enum
    /// or optional `ty`. Skipped, returning false, when an arm's pattern is
    /// invalid.
    fn match_cases(&mut self, e: &SyntaxNode, arms: &[SyntaxNode], ty: Ty) -> bool {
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
        for (arm, p) in arms.iter().zip(pats.into_iter().flatten()) {
            if !self.useful(&rows, std::slice::from_ref(&p), &[ty]) {
                self.unreachable_arm(arm);
                continue;
            }
            // A guarded arm may fail, so it covers nothing for exhaustiveness.
            if child(arm, K::MATCH_GUARD).is_none() {
                rows.push(vec![p]);
            }
        }
        let missing = self.missing(&rows, ty);
        if missing.is_empty() {
            return true;
        }
        let names = missing
            .iter()
            .map(|m| m.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let at = first_token(e, K::MATCH_KW).map_or_else(|| span(e), |t| tspan(&t));
        let subject = match ty {
            Ty::Enum(_) => format!("enum `{}`", self.tn(ty)),
            _ => format!("`{}`", self.tn(ty)),
        };
        let mut d = Diagnostic::error(
            "E0501",
            format!("match on {subject} is not exhaustive: missing {names}"),
            at,
        );
        for m in &missing {
            if let Some((s, case)) = &m.declared {
                d = d.with_label(s.clone(), format!("`{case}` declared here"));
            }
        }
        if let Some(last) = arms.last() {
            let arms_text: Vec<String> = missing
                .iter()
                .map(|m| format!("{} => todo()", m.arm))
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

    /// A value no row of `rows` matches, as one pattern per column of
    /// types `tys` (`_` where any value will do), or None if every value is
    /// matched.
    fn witness(&self, rows: &[Vec<Pat>], tys: &[Ty]) -> Option<Vec<String>> {
        let Some((&t, rest)) = tys.split_first() else {
            return rows.is_empty().then(Vec::new);
        };
        let mut flat = Vec::new();
        for r in rows {
            expand_or(r, &mut flat);
        }
        let default = |this: &Self| -> Option<Vec<String>> {
            let w = this.witness(&default_rows(&flat), rest)?;
            Some(std::iter::once("_".to_string()).chain(w).collect())
        };
        let Some(cases) = self.ctors(t) else {
            return default(self);
        };
        let mut seen = vec![false; cases.len()];
        for r in &flat {
            if let Pat::Ctor(c, _) = &r[0] {
                seen[*c] = true;
            }
        }
        if cases.is_empty() || !seen.iter().all(|&s| s) {
            let mut w = default(self)?;
            if let Some(c) = seen
                .iter()
                .position(|&s| !s)
                .filter(|_| seen.contains(&true))
            {
                let n = cases[c].len();
                w[0] = self.render(t, c, &vec!["_".to_string(); n]);
            }
            return Some(w);
        }
        cases.iter().enumerate().find_map(|(c, payload)| {
            let n = payload.len();
            let tys: Vec<Ty> = payload.iter().chain(rest).copied().collect();
            let w = self.witness(&specialize(&flat, c, n), &tys)?;
            let head = self.render(t, c, &w[..n]);
            Some(
                std::iter::once(head)
                    .chain(w[n..].iter().cloned())
                    .collect(),
            )
        })
    }

    /// Case `c` of `t` as a pattern with payload patterns `fields`.
    fn render(&self, t: Ty, c: usize, fields: &[String]) -> String {
        match t {
            Ty::Enum(e) => {
                let name = &self.enums[e as usize].cases[c].name;
                if fields.is_empty() {
                    name.clone()
                } else if fields.iter().all(|f| f == "_") {
                    format!("{name}(..)")
                } else {
                    format!("{name}({})", fields.join(", "))
                }
            }
            Ty::Optional(_) if c == 0 => "null".to_string(),
            Ty::Optional(_) => fields.first().cloned().unwrap_or_else(|| "_".to_string()),
            Ty::Bool => (if c == 0 { "false" } else { "true" }).to_string(),
            _ => "_".to_string(),
        }
    }

    /// The cases of `ty` that no row of `rows` covers. For `T?` these are
    /// `null` and, when the present value is not fully covered, the missing
    /// cases of an enum `T` or else any present value (`_`).
    fn missing(&self, rows: &[Vec<Pat>], ty: Ty) -> Vec<Missing> {
        let enum_cases = |id: u32, wrap: bool| -> Vec<Missing> {
            let def = &self.enums[id as usize];
            def.cases
                .iter()
                .enumerate()
                .filter(|(c, case)| {
                    let p = Pat::Ctor(*c, vec![Pat::Wild; case.payload.len()]);
                    let p = if wrap { Pat::Ctor(1, vec![p]) } else { p };
                    self.useful(rows, &[p], &[ty])
                })
                .map(|(c, case)| {
                    // Name the uncovered payload, e.g. `A(null)` when only
                    // `A(v)` is written, so the fix does not repeat `A(..)`.
                    let mut flat = Vec::new();
                    for r in rows {
                        expand_or(r, &mut flat);
                    }
                    if wrap {
                        let inner = specialize(&flat, 1, 1);
                        flat.clear();
                        for r in &inner {
                            expand_or(r, &mut flat);
                        }
                    }
                    let n = case.payload.len();
                    let fields = self
                        .witness(&specialize(&flat, c, n), &case.payload)
                        .unwrap_or_else(|| vec!["_".to_string(); n]);
                    let arm = self.render(Ty::Enum(id), c, &fields);
                    let name = if fields.iter().all(|f| f == "_") {
                        case.name.clone()
                    } else {
                        arm.clone()
                    };
                    Missing {
                        name: format!("`{name}`"),
                        arm,
                        declared: Some((case.name_span.clone(), case.name.clone())),
                    }
                })
                .collect()
        };
        match ty {
            Ty::Enum(id) => enum_cases(id, false),
            Ty::Optional(i) => {
                let mut out = Vec::new();
                if self.useful(rows, &[Pat::Ctor(0, Vec::new())], &[ty]) {
                    out.push(Missing {
                        name: "`null`".to_string(),
                        arm: "null".to_string(),
                        declared: None,
                    });
                }
                if self.useful(rows, &[Pat::Ctor(1, vec![Pat::Wild])], &[ty]) {
                    match self.opts[i as usize] {
                        Ty::Enum(id) => out.extend(enum_cases(id, true)),
                        _ => out.push(Missing {
                            name: "a present value".to_string(),
                            arm: "_".to_string(),
                            declared: None,
                        }),
                    }
                }
                out
            }
            _ => Vec::new(),
        }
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

    fn call(&mut self, e: &SyntaxNode) -> Ty {
        let callee = e.children().find(|c| is_expr(c.kind()));
        let args: Vec<SyntaxNode> = child(e, K::ARG_LIST)
            .map(|l| l.children().filter(|c| c.kind() == K::ARG).collect())
            .unwrap_or_default();
        let name = callee
            .as_ref()
            .and_then(single_ident)
            .map(|t| t.text().to_string());
        if let Some(c) = &callee {
            self.expr(c);
        }
        let local_shadows = name.as_deref().is_some_and(|n| self.lookup(n).is_some());
        let sig = name
            .as_deref()
            .filter(|_| !local_shadows)
            .and_then(|n| self.fns.get(n))
            .map(|s| {
                (
                    s.params.clone(),
                    s.names.clone(),
                    s.defaults.clone(),
                    s.required,
                    s.ret,
                )
            });
        let spread =
            child(e, K::ARG_LIST).is_some_and(|l| l.children().any(|c| c.kind() == K::SPREAD));
        let mut arg_tys = Vec::new();
        for a in &args {
            let v = a.children().find(|c| is_expr(c.kind()));
            arg_tys.push(v.as_ref().map(|v| (self.expr(v), v.clone())));
        }
        if spread {
            for s in child(e, K::ARG_LIST).iter().flat_map(|l| l.children()) {
                if s.kind() == K::SPREAD {
                    self.walk(&s);
                }
            }
        }
        if let Some(n) = name.as_deref() {
            if BUILTIN_FNS.contains(&n)
                && n != "assert"
                && !local_shadows
                && !self.items.contains_key(n)
            {
                return Ty::Never;
            }
        }
        let Some((params, names, defaults, required, ret)) = sig else {
            return Ty::Unknown;
        };
        if spread {
            return ret;
        }
        let fname = name.unwrap_or_default();
        // Match arguments to parameters (§3): positional ones in order, then
        // named ones by parameter name.
        let mut filled: Vec<Option<Span>> = vec![None; params.len()];
        let mut first_named: Option<Span> = None;
        let mut positional = 0;
        // An unmatched argument makes a missing-argument error noise.
        let mut bad_name = false;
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
                self.expect(params[slot], t, &v);
            }
        }
        let list_span = child(e, K::ARG_LIST).map_or_else(|| span(e), |l| span(&l));
        let n = if required == params.len() {
            plural(required)
        } else {
            format!("{required} to {}", plural(params.len()))
        };
        if positional > params.len() {
            self.diags.push(Diagnostic::error(
                "E0309",
                format!("`{fname}` takes {n}, found {}", args.len()),
                list_span,
            ));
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
                self.diags.push(Diagnostic::error("E0309", msg, list_span));
            }
        }
        ret
    }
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
