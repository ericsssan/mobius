//! Name resolution and type checking for the M1 core: functions, `let`/`var`,
//! and ints, bools and strings (spec §3, §4.1–§4.3, §4.8).
//!
//! Only this subset is typed. Every other expression has the unknown type,
//! which unifies with anything, so constructs that later slices type (structs,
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
fn fits(expected: Ty, found: Ty) -> bool {
    match (expected, found) {
        (Ty::Unknown, _) | (_, Ty::Unknown) | (_, Ty::Never) => true,
        (Ty::Int(_), Ty::IntLit) | (Ty::IntLit, Ty::Int(_)) => true,
        (a, b) => a == b,
    }
}

/// The common type of two operands that must be identical (§4.2).
fn join(a: Ty, b: Ty) -> Option<Ty> {
    match (a, b) {
        (Ty::Unknown, _) | (_, Ty::Unknown) => Some(Ty::Unknown),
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

/// Resolve a type written in the source. Only the M1 core types are known.
fn lower_type(n: &SyntaxNode) -> Ty {
    match n.kind() {
        K::PATH_TYPE => {
            let text = n.text().to_string();
            prim(text.trim()).unwrap_or(Ty::Unknown)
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
    /// Parameters without a default value.
    required: usize,
    ret: Ty,
}

struct Local {
    mutable: bool,
    ty: Ty,
    /// The `let` keyword, for the E0301 fix.
    let_kw: Option<Span>,
}

struct Checker {
    diags: Vec<Diagnostic>,
    /// Top-level names of every kind.
    items: HashMap<String, Span>,
    fns: HashMap<String, FnSig>,
    scopes: Vec<HashMap<String, Local>>,
    ret: Ty,
}

/// Check one parsed file. Run only on files without syntax errors.
pub fn check(root: &SyntaxNode) -> Vec<Diagnostic> {
    let mut c = Checker {
        diags: Vec::new(),
        items: HashMap::new(),
        fns: HashMap::new(),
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
            if item.kind() == K::FN_DECL {
                let sig = self.signature(&item);
                self.fns.insert(text, sig);
            }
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

    fn signature(&self, f: &SyntaxNode) -> FnSig {
        let mut params = Vec::new();
        let mut required = 0;
        if let Some(list) = child(f, K::PARAM_LIST) {
            for p in list.children() {
                if first_token(&p, K::EQ).is_none() {
                    required += 1;
                }
                match p.kind() {
                    K::PARAM => params.push(
                        p.children()
                            .find(|c| is_type(c.kind()))
                            .map_or(Ty::Unknown, |t| lower_type(&t)),
                    ),
                    _ => params.push(Ty::Unknown),
                }
            }
        }
        let ret = match child(f, K::RET_TYPE) {
            Some(r) => r
                .children()
                .find(|c| is_type(c.kind()))
                .map_or(Ty::Unknown, |t| lower_type(&t)),
            // A block body without a return type returns void (§3); an
            // `= expr` body may omit it and infer it (§4.8).
            None if child(f, K::BLOCK).is_some() => Ty::Void,
            None => Ty::Unknown,
        };
        FnSig {
            params,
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
                None if ty != Ty::Never && !fits(sig.ret, Ty::Void) => {
                    let at = body
                        .last_token()
                        .filter(|t| t.kind() == K::R_BRACE)
                        .map_or_else(|| span(&body), |t| tspan(&t));
                    self.diags.push(
                        Diagnostic::error(
                            "E0401",
                            format!("mismatched types: expected {}, found void", sig.ret.name()),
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
            .map(|t| lower_type(&t));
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
        if target.kind() == K::PATH_EXPR {
            if let Some(name) = single_ident(&target) {
                if let Some(local) = self.lookup(name.text()) {
                    if !local.mutable {
                        let mut d = Diagnostic::error(
                            "E0301",
                            format!("cannot assign twice to immutable binding `{}`", name.text()),
                            span(&target),
                        )
                        .with_note(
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
                        target_ty.name()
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
        if fits(expected, found) {
            if let (Ty::Int(i), Ty::IntLit) = (expected, found) {
                self.literal_range(i, at);
            }
            return;
        }
        let mut d = Diagnostic::error(
            "E0401",
            format!(
                "mismatched types: expected {}, found {}",
                expected.name(),
                found.name()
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
                    .map_or(Ty::Unknown, |t| lower_type(&t))
            }
            K::CALL_EXPR => self.call(e),
            K::RETURN_EXPR => {
                match e.children().find(|c| is_expr(c.kind())) {
                    Some(v) => {
                        let t = self.expr(&v);
                        self.expect(self.ret, t, &v);
                    }
                    None => {
                        if !fits(self.ret, Ty::Void) {
                            self.diags.push(Diagnostic::error(
                                "E0401",
                                format!(
                                    "mismatched types: expected {}, found void",
                                    self.ret.name()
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
            K::LAMBDA | K::MATCH_EXPR | K::FOR_EXPR | K::CATCH_EXPR => {
                self.scoped_with_patterns(e);
                Ty::Unknown
            }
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
        if self.items.contains_key(name)
            || BUILTIN_FNS.contains(&name)
            || prim(name).is_some()
            || name == "std"
        {
            return Ty::Unknown;
        }
        let mut d = Diagnostic::error(
            "E0308",
            format!("cannot find `{name}` in this scope"),
            tspan(&first),
        );
        if let Some(best) = self.suggest(name) {
            d = d.with_fix(
                format!("did you mean `{best}`?"),
                Applicability::MaybeIncorrect,
                vec![Edit {
                    span: tspan(&first),
                    replacement: best,
                }],
            );
        }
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
            .chain(BUILTIN_FNS.iter().copied());
        let len = name.chars().count();
        let limit = if len < 4 { 1 } else { (len / 3).max(2) };
        candidates
            .map(|c| (edit_distance(name, c), c))
            .filter(|&(d, _)| d <= limit)
            .min()
            .map(|(_, c)| c.to_string())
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
            "+" | "-" | "*" | "/" | "%" | "+%" | "-%" | "*%" | "&" | "|" | "^" | "<<" | ">>" => {
                for (t, n) in [(lt, l), (rt, r)] {
                    if !t.is_int() && !matches!(t, Ty::Unknown | Ty::Never) {
                        let mut d = Diagnostic::error(
                            "E0401",
                            format!(
                                "mismatched types: `{optext}` needs integers, found {}",
                                t.name()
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
        let then = parts.get(1).map(|b| self.expr(b));
        let els = parts.get(2).map(|b| (self.expr(b), b.clone()));
        match (then, els) {
            (Some(t), Some((et, eb))) => match join(t, et) {
                Some(j) => j,
                None => {
                    self.expect(t, et, &eb);
                    Ty::Unknown
                }
            },
            _ => Ty::Void,
        }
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
            .map(|s| (s.params.clone(), s.required, s.ret));
        let named = args.iter().any(|a| first_token(a, K::COLON).is_some());
        let mut arg_tys = Vec::new();
        for a in &args {
            let v = a.children().find(|c| is_expr(c.kind()));
            arg_tys.push(v.as_ref().map(|v| (self.expr(v), v.clone())));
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
        let Some((params, required, ret)) = sig else {
            return Ty::Unknown;
        };
        let found = arg_tys.len();
        // Named arguments (slice 8) may fill parameters in any order, so the
        // count is checked only for plain positional calls.
        if !named && (found < required || found > params.len()) {
            let n = if required == params.len() {
                plural(required)
            } else {
                format!("{required} to {}", plural(params.len()))
            };
            let name = name.unwrap_or_default();
            self.diags.push(Diagnostic::error(
                "E0309",
                format!("`{name}` takes {n}, found {found}"),
                child(e, K::ARG_LIST).map_or_else(|| span(e), |l| span(&l)),
            ));
        }
        // Positional arguments precede named ones (§3), so the leading
        // positional arguments line up with the leading parameters.
        for (p, a) in params.iter().zip(arg_tys) {
            match a {
                Some((t, v)) if !named_arg(&v) => self.expect(*p, t, &v),
                _ => break,
            }
        }
        ret
    }
}

fn plural(n: usize) -> String {
    if n == 1 {
        "1 argument".into()
    } else {
        format!("{n} arguments")
    }
}

/// Whether an argument expression belongs to a named argument `name: value`.
fn named_arg(v: &SyntaxNode) -> bool {
    v.parent()
        .is_some_and(|a| first_token(&a, K::COLON).is_some())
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
