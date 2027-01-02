//! Lowering a checked package to the IR.

use std::collections::{HashMap, HashSet};

use mobius_diagnostics::Diagnostic;
use mobius_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken, jump_target, test_name, unescape};

use crate::*;

mod body;

/// What `mobius build` asks of lowering.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildOptions {
    pub release: bool,
    /// Build the test at this index of [`discover_tests`] as the entry
    /// point instead of `main` (`mobius test`, spec §17).
    pub test: Option<usize>,
}

/// A `test` block of the package (spec §17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestDecl {
    /// Index of its module in the slice given to [`discover_tests`].
    pub module: usize,
    pub name: String,
    pub span: Span,
}

fn test_nodes(roots: &[SyntaxNode]) -> Vec<(usize, SyntaxNode)> {
    roots
        .iter()
        .enumerate()
        .flat_map(|(m, r)| {
            r.children()
                .filter(|c| c.kind() == K::TEST_DECL)
                .map(move |c| (m, c))
        })
        .collect()
}

/// The package's tests, in module order and then source order. `modules`
/// is as for [`lower_package`].
pub fn discover_tests(modules: &[(String, String, String, String)]) -> Vec<TestDecl> {
    let roots: Vec<SyntaxNode> = modules
        .iter()
        .map(|(_, _, _, src)| mobius_syntax::parse(src).syntax())
        .collect();
    test_nodes(&roots)
        .into_iter()
        .map(|(module, n)| TestDecl {
            module,
            name: test_name(&n),
            span: span(&n),
        })
        .collect()
}

/// One module of the package: its import path pieces and its parsed root.
struct Module {
    package: String,
    name: String,
    root: SyntaxNode,
    /// Import alias -> module index (package modules only).
    aliases: HashMap<String, usize>,
    /// Aliases of std imports.
    std_aliases: HashSet<String>,
}

/// A type name resolved in some module.
#[derive(Clone, Debug)]
enum TypeRef {
    Ty(Ty),
    ErrSet(u32),
}

#[derive(Clone)]
struct Param {
    name: String,
    ty: Ty,
    default: Option<SyntaxNode>,
}

#[derive(Clone)]
struct Sig {
    module: usize,
    params: Vec<Param>,
    /// `None` while an `= expr` body without a written type is pending.
    ret: Option<Ty>,
    has_self: bool,
    node: SyntaxNode,
    self_ty: Option<Ty>,
}

/// The lowering result: a program, or diagnostics by module index.
pub type Lowered = Result<Program, Vec<(usize, Diagnostic)>>;

/// Lower a package whose modules all pass `mobius check` with no errors.
/// `modules` is `(path, package, module name, source)` per module, in the
/// order the diagnostics refer to.
pub fn lower_package(modules: &[(String, String, String, String)], opts: BuildOptions) -> Lowered {
    package_lowerer(modules, opts.release).run(opts.test)
}

fn package_lowerer(modules: &[(String, String, String, String)], release: bool) -> Lower {
    let parsed: Vec<SyntaxNode> = modules
        .iter()
        .map(|(_, _, _, src)| mobius_syntax::parse(src).syntax())
        .collect();
    let files = modules
        .iter()
        .map(|(path, _, _, src)| {
            let mut starts = vec![0];
            starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
            (path.clone(), starts)
        })
        .collect();
    let mut mods: Vec<Module> = modules
        .iter()
        .zip(&parsed)
        .map(|((_, package, name, _), root)| Module {
            package: package.clone(),
            name: name.clone(),
            root: root.clone(),
            aliases: HashMap::new(),
            std_aliases: HashSet::new(),
        })
        .collect();
    let ids: Vec<String> = mods
        .iter()
        .map(|m| format!("{}.{}", m.package, m.name))
        .collect();
    for m in &mut mods {
        for imp in m.root.children().filter(|c| c.kind() == K::IMPORT) {
            let Some(path) = child(&imp, K::PATH) else {
                continue;
            };
            let parts: Vec<String> = idents(&path).iter().map(|t| t.text().to_string()).collect();
            let alias = imp
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| t.kind() == K::IDENT)
                .last()
                .map(|t| t.text().to_string())
                .or_else(|| parts.last().cloned())
                .unwrap_or_default();
            if parts.first().map(String::as_str) == Some("std") {
                m.std_aliases.insert(alias);
            } else if let Some(i) = ids.iter().position(|id| *id == parts.join(".")) {
                m.aliases.insert(alias, i);
            }
        }
    }
    Lower {
        files,
        mods,
        structs: Vec::new(),
        enums: Vec::new(),
        error_cases: Vec::new(),
        error_sets: Vec::new(),
        type_names: HashMap::new(),
        struct_nodes: Vec::new(),
        enum_nodes: Vec::new(),
        set_nodes: Vec::new(),
        options: HashMap::new(),
        fns: Vec::new(),
        fn_names: HashMap::new(),
        methods: HashMap::new(),
        sigs: Vec::new(),
        bodies: Vec::new(),
        lowering: HashSet::new(),
        diags: Vec::new(),
        module: 0,
        alias_depth: 0,
        release,
        self_ty_hint: None,
    }
}

struct Lower {
    files: Vec<(String, Vec<usize>)>,
    mods: Vec<Module>,
    structs: Vec<StructDef>,
    enums: Vec<EnumDef>,
    error_cases: Vec<CaseDef>,
    error_sets: Vec<ErrorSet>,
    /// (module, name) -> declared type.
    type_names: HashMap<(usize, String), TypeRef>,
    struct_nodes: Vec<(usize, SyntaxNode)>,
    enum_nodes: Vec<(usize, SyntaxNode)>,
    set_nodes: Vec<(usize, SyntaxNode)>,
    /// `Option<T>` instances.
    options: HashMap<Ty, u32>,
    fns: Vec<String>,
    fn_names: HashMap<(usize, String), FnId>,
    methods: HashMap<(Ty, String), FnId>,
    sigs: Vec<Sig>,
    bodies: Vec<Option<Func>>,
    lowering: HashSet<FnId>,
    diags: Vec<(usize, Diagnostic)>,
    /// The module whose names are in scope.
    module: usize,
    alias_depth: u32,
    release: bool,
    self_ty_hint: Option<Ty>,
}

/// Lowering stops at the first unsupported construct of a function.
type R<T> = Result<T, ()>;

const FS_ERROR: &[&str] = &["NotFound", "PermissionDenied", "Other"];

/// Per-function state.
struct Fx {
    locals: Vec<Ty>,
    scopes: Vec<Vec<(String, LocalId)>>,
    ret: Ty,
    loops: Vec<LoopResult>,
    /// The number of loops so far.
    loop_ids: LoopId,
}

struct LoopResult {
    id: LoopId,
    node: SyntaxNode,
    context: Option<Ty>,
    sibling: bool,
    /// Joined type of reachable breaks. Earlier breaks share its layout.
    result: Option<Ty>,
}

impl Fx {
    fn local(&mut self, name: &str, ty: Ty) -> LocalId {
        let id = self.locals.len() as LocalId;
        self.locals.push(ty);
        self.scopes
            .last_mut()
            .expect("scope")
            .push((name.to_string(), id));
        id
    }

    /// Open the loop `node`. `while` and `for` drop the value of a `break`.
    fn open_loop(&mut self, node: &SyntaxNode, context: Option<&Ty>, sibling: bool) -> LoopId {
        let id = self.loop_ids;
        self.loop_ids += 1;
        self.loops.push(LoopResult {
            id,
            node: node.clone(),
            context: context.cloned(),
            sibling,
            result: None,
        });
        id
    }

    /// The open loop that `jump` acts on.
    fn target(&self, jump: &SyntaxNode) -> Option<usize> {
        let node = jump_target(jump)?;
        self.loops.iter().rposition(|l| l.node == node)
    }

    fn temp(&mut self, ty: Ty) -> LocalId {
        let id = self.locals.len() as LocalId;
        self.locals.push(ty);
        id
    }

    fn lookup(&self, name: &str) -> Option<LocalId> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev())
            .find(|(n, _)| n == name)
            .map(|(_, id)| *id)
    }
}

fn span(n: &SyntaxNode) -> Span {
    let r = n.text_range();
    r.start().into()..r.end().into()
}

fn child(n: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    n.children().find(|c| c.kind() == kind)
}

fn token(n: &SyntaxNode, kind: K) -> Option<SyntaxToken> {
    n.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

fn idents(n: &SyntaxNode) -> Vec<SyntaxToken> {
    n.children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == K::IDENT)
        .collect()
}

fn name_of(n: &SyntaxNode) -> String {
    token(n, K::IDENT)
        .map(|t| t.text().to_string())
        .unwrap_or_default()
}

fn is_pat(k: K) -> bool {
    matches!(
        k,
        K::WILDCARD_PAT
            | K::LITERAL_PAT
            | K::RANGE_PAT
            | K::IDENT_PAT
            | K::CASE_PAT
            | K::STRUCT_PAT
            | K::OK_PAT
            | K::ERROR_CASE_PAT
            | K::ERROR_BIND_PAT
            | K::TUPLE_PAT
            | K::SLICE_PAT
            | K::OR_PAT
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
            | K::CALL_EXPR
            | K::INDEX_EXPR
            | K::UNWRAP_EXPR
            | K::CATCH_EXPR
            | K::BLOCK
    )
}

fn exprs(n: &SyntaxNode) -> Vec<SyntaxNode> {
    n.children().filter(|c| is_expr(c.kind())).collect()
}

/// Parse an integer literal's text.
fn parse_int(text: &str) -> Option<i128> {
    let t: String = text.chars().filter(|c| *c != '_').collect();
    let (digits, radix) = if let Some(h) = t.strip_prefix("0x") {
        (h.to_string(), 16)
    } else if let Some(o) = t.strip_prefix("0o") {
        (o.to_string(), 8)
    } else if let Some(b) = t.strip_prefix("0b") {
        (b.to_string(), 2)
    } else {
        (t, 10)
    };
    u128::from_str_radix(&digits, radix)
        .ok()
        .and_then(|v| i128::try_from(v).ok())
}

/// A literal whose integer type comes from context.
fn untyped_int(n: &SyntaxNode) -> bool {
    match n.kind() {
        K::LITERAL => token(n, K::INT).is_some(),
        K::PAREN_EXPR => exprs(n).first().is_some_and(untyped_int),
        K::PREFIX_EXPR => token(n, K::MINUS).is_some() && exprs(n).first().is_some_and(untyped_int),
        K::BIN_EXPR => {
            let e = exprs(n);
            e.len() == 2 && untyped_int(&e[0]) && untyped_int(&e[1])
        }
        _ => false,
    }
}

fn mk(kind: ExprKind, ty: Ty, span: Span) -> Expr {
    Expr { kind, ty, span }
}

fn unit(span: Span) -> Expr {
    mk(ExprKind::Unit, Ty::Void, span)
}

fn int_ty(name: &str) -> Option<IntTy> {
    let (signed, bits) = match name {
        "int" => return Some(IntTy::I64),
        "isize" => return Some(IntTy::I64),
        "usize" => {
            return Some(IntTy {
                bits: 64,
                signed: false,
            });
        }
        _ if name.starts_with('i') => (true, &name[1..]),
        _ if name.starts_with('u') => (false, &name[1..]),
        _ => return None,
    };
    let bits = match bits {
        "8" => 8,
        "16" => 16,
        "32" => 32,
        "64" => 64,
        _ => return None,
    };
    Some(IntTy { bits, signed })
}

impl Lower {
    fn unsupported(&mut self, at: &SyntaxNode, what: &str) {
        self.unsupported_span(span(at), what);
    }

    /// E0309 for arguments that do not fill what `at` calls.
    fn bad_arguments(&mut self, at: &SyntaxNode) {
        let d = Diagnostic::error(
            "E0309",
            "the arguments do not match the parameters of the call",
            span(at),
        );
        self.diags.push((self.module, d));
    }

    fn unsupported_span(&mut self, at: Span, what: &str) {
        let d = Diagnostic::error(
            "E1805",
            format!("{what} is not supported by the code generator yet"),
            at,
        )
        .with_note("this is a known gap of the M1 code generator (spec §19); `mobius check` accepts it, but `mobius build` cannot compile it yet");
        self.diags.push((self.module, d));
    }

    /// E1805 for a capability, or another value, where `want` is needed. The
    /// checker gave the value no type, or it would have reported it.
    fn wrong_capability(&mut self, at: Span, want: &str, found: &str) {
        let msg = format!("wrong capability: expected {want}, found {found}");
        let d = Diagnostic::error("E1805", msg, at.clone())
            .with_label(at, format!("this is {found}"))
            .with_note("a capability fits only where the same capability is wanted (spec §10)");
        self.diags.push((self.module, d));
    }

    fn run(mut self, test: Option<usize>) -> Lowered {
        let mut cases = Vec::new();
        for c in FS_ERROR {
            self.error_cases.push(CaseDef {
                name: c.to_string(),
                fields: Vec::new(),
            });
            cases.push(self.error_cases.len() as u32);
        }
        self.error_sets.push(ErrorSet {
            name: "FsError".into(),
            cases,
        });
        self.collect();
        if self.release {
            self.release_check();
        }
        if !self.diags.is_empty() {
            return Err(self.diags);
        }
        let entry = match test {
            Some(i) => self.test_entry(i),
            None => self.find_main(),
        };
        let Some(main) = entry else {
            return Err(self.diags);
        };
        let main_takes_caps = !self.sigs[main as usize].params.is_empty();
        for f in 0..self.sigs.len() as FnId {
            self.ensure_body(f);
        }
        if !self.diags.is_empty() {
            return Err(self.diags);
        }
        let funcs = self
            .bodies
            .into_iter()
            .map(|b| b.expect("lowered"))
            .collect();
        Ok(Program {
            structs: self.structs,
            enums: self.enums,
            error_cases: self.error_cases,
            error_sets: self.error_sets,
            funcs,
            main,
            main_takes_caps,
            release: self.release,
            files: self.files,
        })
    }

    /// `todo()` and `unimplemented()` fail a release build (E1703, §21).
    fn release_check(&mut self) {
        for (i, m) in self.mods.iter().enumerate() {
            for n in m.root.descendants().filter(|n| n.kind() == K::CALL_EXPR) {
                let Some(c) = n.first_child().filter(|c| c.kind() == K::PATH_EXPR) else {
                    continue;
                };
                let name = c.text().to_string();
                if matches!(name.trim(), "todo" | "unimplemented") {
                    let d = Diagnostic::error(
                        "E1703",
                        format!("`{}()` in a release build", name.trim()),
                        span(&n),
                    )
                    .with_note(
                        "release builds may not contain `todo()` or `unimplemented()` (spec §21)",
                    );
                    self.diags.push((i, d));
                }
            }
        }
    }

    /// A test body as the entry point: a function `(caps: Caps) !void`
    /// (spec §17).
    fn test_entry(&mut self, i: usize) -> Option<FnId> {
        let roots: Vec<SyntaxNode> = self.mods.iter().map(|m| m.root.clone()).collect();
        let (m, node) = test_nodes(&roots).into_iter().nth(i)?;
        self.module = m;
        if token(&node, K::FOR_KW).is_some() {
            self.unsupported(
                &node,
                "a property test (`test \"..\" for (..)`, spec §17, M3)",
            );
            return None;
        }
        if idents(&node).iter().any(|t| t.text() == "deterministic") {
            self.unsupported(&node, "a deterministic simulation test (spec §17, M2)");
            return None;
        }
        let id = self.sigs.len() as FnId;
        self.sigs.push(Sig {
            module: m,
            params: vec![Param {
                name: "caps".into(),
                ty: Ty::Cap("Caps"),
                default: None,
            }],
            ret: Some(Ty::Union(Box::new(Ty::Void), None)),
            has_self: false,
            node,
            self_ty: None,
        });
        self.bodies.push(None);
        self.fns.push(format!(
            "{}.{}.test${i}",
            self.mods[m].package, self.mods[m].name
        ));
        Some(id)
    }

    fn find_main(&mut self) -> Option<FnId> {
        let entry = self
            .mods
            .iter()
            .position(|m| m.name == "main" && !m.package.contains('.'))
            .or_else(|| {
                (0..self.mods.len()).find(|i| self.fn_names.contains_key(&(*i, "main".into())))
            });
        let found = entry.and_then(|m| self.fn_names.get(&(m, "main".to_string())).copied());
        if found.is_none() {
            let m = entry.unwrap_or(0);
            let d = Diagnostic::error("E1806", "the package has no `main` function to build", 0..0)
                .with_note("`mobius build` and `mobius run` need `pub fn main()` or `pub fn main(caps: Caps)` in `src/main.mob` (spec §10, §19)");
            self.diags.push((m, d));
        }
        found
    }

    // ---- declarations ----------------------------------------------------

    fn collect(&mut self) {
        for m in 0..self.mods.len() {
            let root = self.mods[m].root.clone();
            for item in root.children() {
                let name = name_of(&item);
                match item.kind() {
                    K::DISTINCT_DECL => {
                        let base = item.children().find(|c| c.kind().is_type());
                        if let Some(i) = base.and_then(|t| int_ty(t.text().to_string().trim())) {
                            let ty = Ty::Distinct(m, name.clone(), i);
                            self.type_names.insert((m, name), TypeRef::Ty(ty));
                        }
                    }
                    K::STRUCT_DECL => {
                        if child(&item, K::GENERIC_PARAMS).is_some() {
                            continue;
                        }
                        let id = self.structs.len() as u32;
                        self.structs.push(StructDef {
                            name: name.clone(),
                            fields: Vec::new(),
                        });
                        self.struct_nodes.push((m, item.clone()));
                        self.type_names
                            .insert((m, name), TypeRef::Ty(Ty::Struct(id)));
                    }
                    K::ENUM_DECL => {
                        if child(&item, K::GENERIC_PARAMS).is_some() {
                            continue;
                        }
                        let id = self.enums.len() as u32;
                        self.enums.push(EnumDef {
                            name: name.clone(),
                            cases: Vec::new(),
                        });
                        self.enum_nodes.push((m, item.clone()));
                        self.type_names.insert((m, name), TypeRef::Ty(Ty::Enum(id)));
                    }
                    K::ERROR_DECL => {
                        let id = self.error_sets.len() as u32;
                        self.error_sets.push(ErrorSet {
                            name: name.clone(),
                            cases: Vec::new(),
                        });
                        self.set_nodes.push((m, item.clone()));
                        self.type_names.insert((m, name), TypeRef::ErrSet(id));
                    }
                    _ => {}
                }
            }
        }
        // Field and case types, now that every name is known.
        for i in 0..self.struct_nodes.len() {
            let (m, node) = self.struct_nodes[i].clone();
            self.module = m;
            let mut fields = Vec::new();
            if let Some(list) = child(&node, K::FIELD_LIST) {
                for f in list.children().filter(|c| c.kind() == K::FIELD) {
                    let ty = f
                        .children()
                        .find(|c| c.kind().is_type())
                        .map(|t| self.ty(&t))
                        .unwrap_or(Err(()));
                    fields.push((name_of(&f), ty.unwrap_or(Ty::Void)));
                }
            }
            self.structs[i].fields = fields;
        }
        for i in 0..self.enum_nodes.len() {
            let (m, node) = self.enum_nodes[i].clone();
            self.module = m;
            let cases = self.cases(&node);
            self.enums[i].cases = cases;
        }
        for i in 0..self.set_nodes.len() {
            let (m, node) = self.set_nodes[i].clone();
            self.module = m;
            let mut ids = Vec::new();
            for c in self.cases(&node) {
                self.error_cases.push(c);
                ids.push(self.error_cases.len() as u32);
            }
            self.error_sets[i + 1].cases = ids;
        }
        self.recursive_types();
        // Functions and methods.
        for m in 0..self.mods.len() {
            self.module = m;
            let root = self.mods[m].root.clone();
            for item in root.children() {
                match item.kind() {
                    K::FN_DECL => {
                        let name = name_of(&item);
                        self.declare_fn(m, &item, None, &name);
                    }
                    K::IMPL_DECL => {
                        let Some(t) = item.children().find(|c| c.kind().is_type()) else {
                            continue;
                        };
                        if item.children().filter(|c| c.kind().is_type()).count() > 1
                            || child(&item, K::GENERIC_PARAMS).is_some()
                        {
                            self.unsupported(&item, "a trait or generic `impl`");
                            continue;
                        }
                        let Ok(self_ty) = self.ty(&t) else { continue };
                        let list = child(&item, K::ITEM_LIST).unwrap_or(item.clone());
                        for f in list.children().filter(|c| c.kind() == K::FN_DECL) {
                            let name = name_of(&f);
                            self.declare_fn(m, &f, Some(self_ty.clone()), &name);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn cases(&mut self, node: &SyntaxNode) -> Vec<CaseDef> {
        let mut out = Vec::new();
        let Some(list) = child(node, K::CASE_LIST) else {
            return out;
        };
        for c in list.children().filter(|c| c.kind() == K::CASE) {
            let mut fields = Vec::new();
            if let Some(fl) = child(&c, K::FIELD_LIST) {
                for f in fl.children().filter(|c| c.kind() == K::FIELD) {
                    let ty = f
                        .children()
                        .find(|c| c.kind().is_type())
                        .map(|t| self.ty(&t))
                        .unwrap_or(Err(()));
                    fields.push((name_of(&f), ty.unwrap_or(Ty::Void)));
                }
            }
            out.push(CaseDef {
                name: name_of(&c),
                fields,
            });
        }
        out
    }

    /// A struct or enum that contains itself by value has no finite size.
    fn recursive_types(&mut self) {
        fn visit(l: &Lower, t: &Ty, path: &mut Vec<Ty>) -> bool {
            if path.contains(t) {
                return true;
            }
            path.push(t.clone());
            let inner: Vec<Ty> = match t {
                Ty::Struct(i) => l.structs[*i as usize]
                    .fields
                    .iter()
                    .map(|f| f.1.clone())
                    .collect(),
                Ty::Enum(i) => l.enums[*i as usize]
                    .cases
                    .iter()
                    .flat_map(|c| c.fields.iter().map(|f| f.1.clone()))
                    .collect(),
                Ty::Union(t, _) => vec![(**t).clone()],
                _ => Vec::new(),
            };
            let r = inner.iter().any(|t| visit(l, t, path));
            path.pop();
            r
        }
        let mut bad = Vec::new();
        for i in 0..self.structs.len() {
            if visit(self, &Ty::Struct(i as u32), &mut Vec::new()) {
                bad.push(self.struct_nodes[i].clone());
            }
        }
        for i in 0..self.enums.len() {
            if visit(self, &Ty::Enum(i as u32), &mut Vec::new()) {
                bad.push(self.enum_nodes[i].clone());
            }
        }
        for (m, n) in bad {
            self.module = m;
            self.unsupported(&n, "a type that contains itself");
        }
    }

    fn declare_fn(&mut self, m: usize, f: &SyntaxNode, self_ty: Option<Ty>, name: &str) {
        let id = self.sigs.len() as FnId;
        let sym = match &self_ty {
            Some(t) => format!(
                "{}.{}.{}.{}",
                self.mods[m].package,
                self.mods[m].name,
                self.ty_name(t),
                name
            ),
            None => format!("{}.{}.{}", self.mods[m].package, self.mods[m].name, name),
        };
        let st = self_ty.clone();
        let sig = self.with_self(st.clone(), |l| l.signature(m, f, st));
        self.sigs.push(sig);
        self.bodies.push(None);
        self.fns.push(sym);
        match self_ty {
            Some(t) => {
                self.methods.insert((t, name.to_string()), id);
            }
            None => {
                self.fn_names.insert((m, name.to_string()), id);
            }
        }
    }

    fn signature(&mut self, m: usize, f: &SyntaxNode, self_ty: Option<Ty>) -> Sig {
        self.module = m;
        let mut params = Vec::new();
        let mut has_self = false;
        if child(f, K::GENERIC_PARAMS).is_some() {
            self.unsupported(f, "a generic function");
        }
        if let Some(pl) = child(f, K::PARAM_LIST) {
            for p in pl.children() {
                match p.kind() {
                    K::SELF_PARAM => {
                        has_self = true;
                        if token(&p, K::VAR_KW).is_some()
                            || p.descendants_with_tokens().any(|e| e.kind() == K::AMP_MUT)
                        {
                            self.unsupported(&p, "a `var self` or `&mut Self` receiver");
                        }
                        params.push(Param {
                            name: "self".into(),
                            ty: self_ty.clone().unwrap_or(Ty::Void),
                            default: None,
                        });
                    }
                    K::PARAM => {
                        let pat = p.children().find(|c| is_pat(c.kind()));
                        let name = match &pat {
                            Some(pt) if pt.kind() == K::IDENT_PAT => name_of(pt),
                            Some(pt) if pt.kind() == K::WILDCARD_PAT => "_".into(),
                            _ => {
                                self.unsupported(&p, "a destructuring parameter");
                                String::new()
                            }
                        };
                        if pat
                            .as_ref()
                            .is_some_and(|pt| token(pt, K::VAR_KW).is_some())
                        {
                            self.unsupported(&p, "a `var` parameter");
                        }
                        let ty = p
                            .children()
                            .find(|c| c.kind().is_type())
                            .map(|t| self.ty(&t))
                            .unwrap_or(Err(()))
                            .unwrap_or(Ty::Void);
                        let default = p.children().filter(|c| is_expr(c.kind())).last();
                        params.push(Param { name, ty, default });
                    }
                    _ => {}
                }
            }
        }
        let ret = match child(f, K::RET_TYPE) {
            Some(r) => r
                .children()
                .find(|c| c.kind().is_type())
                .map(|t| self.ty(&t))
                .unwrap_or(Err(()))
                .ok()
                .or(Some(Ty::Void)),
            None if child(f, K::FN_BODY).is_some() => None,
            None => Some(Ty::Void),
        };
        Sig {
            module: m,
            params,
            ret,
            has_self,
            node: f.clone(),
            self_ty,
        }
    }

    fn ty_name(&self, t: &Ty) -> String {
        match t {
            Ty::Struct(i) => self.structs[*i as usize].name.clone(),
            Ty::Distinct(m, name, _) => {
                let module = &self.mods[*m];
                format!("{}.{}.{name}", module.package, module.name)
            }
            Ty::Enum(i) => self.enums[*i as usize].name.clone(),
            Ty::Int(i) => format!("{}{}", if i.signed { "i" } else { "u" }, i.bits),
            Ty::Bool => "bool".into(),
            Ty::Str => "string".into(),
            Ty::Void => "void".into(),
            Ty::Never => "never".into(),
            Ty::Err(_) => "an error value".into(),
            Ty::Union(ok, _) => format!("an error union with success type {}", self.ty_name(ok)),
            Ty::Cap(c) => (*c).into(),
            Ty::Writer => "Writer".into(),
        }
    }

    // ---- types -----------------------------------------------------------

    fn ty(&mut self, n: &SyntaxNode) -> R<Ty> {
        match n.kind() {
            K::PATH_TYPE => self.path_ty(n),
            K::REF_TYPE => {
                if token(n, K::AMP_MUT).is_some() {
                    self.unsupported(n, "a `&mut` type");
                    return Err(());
                }
                let inner = n.children().find(|c| c.kind().is_type()).ok_or(())?;
                self.ty(&inner)
            }
            K::TUPLE_TYPE if n.children().next().is_none() => Ok(Ty::Void),
            K::ERROR_UNION_TYPE => {
                let mut sets = Vec::new();
                let mut seen_bang = false;
                let mut ok = None;
                for e in n.children_with_tokens() {
                    match e {
                        rowan::NodeOrToken::Token(t) if t.kind() == K::BANG => seen_bang = true,
                        rowan::NodeOrToken::Node(c) if c.kind().is_type() => {
                            if seen_bang {
                                ok = Some(self.ty(&c)?);
                            } else {
                                match self.type_ref(&c)? {
                                    TypeRef::ErrSet(s) => sets.push(s),
                                    TypeRef::Ty(_) => {
                                        self.unsupported(&c, "this error set");
                                        return Err(());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let sets = if sets.is_empty() { None } else { Some(sets) };
                Ok(Ty::Union(Box::new(ok.ok_or(())?), sets))
            }
            _ => {
                self.unsupported(n, "this type");
                Err(())
            }
        }
    }

    fn type_ref(&mut self, n: &SyntaxNode) -> R<TypeRef> {
        if n.kind() != K::PATH_TYPE {
            return Ok(TypeRef::Ty(self.ty(n)?));
        }
        let path = child(n, K::PATH).ok_or(())?;
        let parts = idents(&path);
        let gen_args: Vec<SyntaxNode> = child(n, K::GENERIC_ARGS)
            .map(|g| g.children().filter(|c| c.kind().is_type()).collect())
            .unwrap_or_default();
        let (module, name) = match parts.as_slice() {
            [one] => (self.module, one.text().to_string()),
            [a, b] => {
                if let Some(&m) = self.mods[self.module].aliases.get(a.text()) {
                    (m, b.text().to_string())
                } else if self.mods[self.module].std_aliases.contains(a.text()) {
                    return self.builtin_type(n, b.text(), &gen_args);
                } else {
                    self.unsupported(n, "this type path");
                    return Err(());
                }
            }
            _ => {
                if token(&path, K::SELF_TYPE_KW).is_some() {
                    return Ok(TypeRef::Ty(self.self_ty_hint.clone().ok_or(())?));
                }
                self.unsupported(n, "this type path");
                return Err(());
            }
        };
        if let Some(t) = self.type_names.get(&(module, name.clone())) {
            if !gen_args.is_empty() {
                self.unsupported(n, "a generic type");
                return Err(());
            }
            return Ok(t.clone());
        }
        // A type alias of that module.
        let alias = self.mods[module]
            .root
            .children()
            .find(|i| i.kind() == K::TYPE_ALIAS && name_of(i) == name);
        if let Some(a) = alias {
            if token(&a, K::IN_KW).is_some() || self.alias_depth > 32 {
                self.unsupported(n, "a refined type alias");
                return Err(());
            }
            let t = a.children().find(|c| c.kind().is_type()).ok_or(())?;
            let saved = self.module;
            self.module = module;
            self.alias_depth += 1;
            let r = self.type_ref(&t);
            self.alias_depth -= 1;
            self.module = saved;
            return r;
        }
        if module != self.module {
            self.unsupported(n, "this type");
            return Err(());
        }
        self.builtin_type(n, &name, &gen_args)
    }

    fn builtin_type(&mut self, n: &SyntaxNode, name: &str, gen_args: &[SyntaxNode]) -> R<TypeRef> {
        if let Some(i) = int_ty(name) {
            return Ok(TypeRef::Ty(Ty::Int(i)));
        }
        let t = match name {
            "bool" => Ty::Bool,
            "String" | "str" => Ty::Str,
            "void" => Ty::Void,
            "never" => Ty::Never,
            "Caps" => Ty::Cap("Caps"),
            "Fs" => Ty::Cap("Fs"),
            "Env" => Ty::Cap("Env"),
            "Clock" => Ty::Cap("Clock"),
            "Stdio" => Ty::Cap("Stdio"),
            "Writer" => Ty::Writer,
            "FsError" => return Ok(TypeRef::ErrSet(0)),
            "Self" => return self.self_ty_hint.clone().map(TypeRef::Ty).ok_or(()),
            "Option" if gen_args.len() == 1 => {
                let inner = self.ty(&gen_args[0])?;
                Ty::Enum(self.option(inner))
            }
            _ => {
                self.unsupported(n, &format!("the type `{name}`"));
                return Err(());
            }
        };
        Ok(TypeRef::Ty(t))
    }

    fn path_ty(&mut self, n: &SyntaxNode) -> R<Ty> {
        match self.type_ref(n)? {
            TypeRef::Ty(t) => Ok(t),
            TypeRef::ErrSet(s) => Ok(Ty::Err(Some(vec![s]))),
        }
    }

    fn option(&mut self, t: Ty) -> u32 {
        if let Some(&i) = self.options.get(&t) {
            return i;
        }
        let i = self.enums.len() as u32;
        self.enums.push(EnumDef {
            name: "Option".into(),
            cases: vec![
                CaseDef {
                    name: "Some".into(),
                    fields: vec![("value".into(), t.clone())],
                },
                CaseDef {
                    name: "None".into(),
                    fields: Vec::new(),
                },
            ],
        });
        self.options.insert(t, i);
        i
    }

    fn option_payload(&self, t: &Ty) -> Option<Ty> {
        match t {
            Ty::Enum(i) => self
                .options
                .iter()
                .find(|(_, v)| *v == i)
                .map(|(k, _)| k.clone()),
            _ => None,
        }
    }
}

// `Self` inside an impl: kept on the lowering state while a signature or
// body of that impl is lowered.
impl Lower {
    fn with_self<T>(&mut self, t: Option<Ty>, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.self_ty_hint, t);
        let r = f(self);
        self.self_ty_hint = saved;
        r
    }
}
