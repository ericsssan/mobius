//! An `impl Trait for Type` of a trait declared in the program has the
//! trait's methods and signatures (spec §6.2).
//!
//! Each written type is turned into a canonical string, read in the scope of
//! the module that writes it, with `Self` and the type parameters replaced.
//! Two types are the same when their strings are equal, so nothing of a type
//! is left out of the comparison.

use super::*;
use crate::aliases::{builtin_from_alias, from_alias};

/// A canonical type, or the written name that does not resolve.
type Canon = Result<String, String>;

/// Where a written type is read.
struct Cx {
    module: usize,
    /// What each type parameter in scope stands for.
    names: HashMap<String, Canon>,
    /// What `Self` stands for.
    self_ty: Canon,
}

/// What a name in a type refers to.
enum Target {
    /// A declaration of a module or of a body, with its canonical name.
    Decl(SyntaxNode, String),
    /// A built-in type or trait.
    Builtin(String),
    Unknown,
}

fn name_of(n: &SyntaxNode) -> Option<SyntaxToken> {
    first_token(n, K::IDENT)
}

fn path_name(n: &SyntaxNode) -> String {
    child(n, K::PATH).map_or_else(String::new, |p| {
        p.text().to_string().split_whitespace().collect()
    })
}

fn types(n: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> {
    n.children().filter(|c| c.kind().is_type())
}

fn methods(owner: &SyntaxNode) -> impl Iterator<Item = (SyntaxToken, SyntaxNode)> {
    (owner.children().filter(|c| c.kind() == K::ITEM_LIST))
        .flat_map(|l| l.children())
        .filter(|f| f.kind() == K::FN_DECL)
        .filter_map(|f| Some((name_of(&f)?, f)))
}

fn params(f: &SyntaxNode) -> Vec<SyntaxNode> {
    child(f, K::PARAM_LIST)
        .into_iter()
        .flat_map(|l| l.children())
        .filter(|p| matches!(p.kind(), K::PARAM | K::SELF_PARAM))
        .collect()
}

fn generic_list(n: &SyntaxNode) -> Vec<SyntaxNode> {
    child(n, K::GENERIC_PARAMS)
        .into_iter()
        .flat_map(|g| g.children())
        .filter(|p| p.kind() == K::GENERIC_PARAM)
        .collect()
}

fn effects(f: &SyntaxNode) -> BTreeSet<String> {
    child(f, K::EFFECTS)
        .into_iter()
        .flat_map(|e| e.children_with_tokens())
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == K::IDENT)
        .map(|t| t.text().to_string())
        .collect()
}

impl Checker<'_> {
    /// E0603, E0604 and E0605 for the impls of traits the program declares.
    pub(super) fn trait_impls(&mut self, root: &SyntaxNode) {
        for item in root.descendants().filter(|n| n.kind() == K::IMPL_DECL) {
            if first_token(&item, K::FOR_KW).is_some() {
                self.trait_impl(&item);
            }
        }
    }

    fn trait_impl(&mut self, item: &SyntaxNode) {
        let mut written = types(item);
        let (Some(named), Some(target)) = (written.next(), written.next()) else {
            return;
        };
        let mut cx = Cx {
            module: self.me,
            names: HashMap::new(),
            self_ty: Err("Self".into()),
        };
        for (i, p) in generic_list(item).iter().enumerate() {
            if let Some(name) = name_of(p) {
                let name = name.text().to_string();
                cx.names.insert(name, Ok(format!("%{i}")));
            }
        }
        cx.self_ty = self.canon_type(&target, &cx);
        let expanded = self.pkg.expand(&named);
        let path = path_name(&expanded);
        let found = match expanded.kind() {
            K::PATH_TYPE if !cx.names.contains_key(&path) => {
                self.target_of_name(&expanded, &named, self.me)
            }
            _ => Target::Unknown,
        };
        let (decl, module) = match found {
            Target::Builtin(name) if BUILTIN_TRAITS.contains(&&*name) || name == "Sendable" => {
                return;
            }
            Target::Decl(decl, _) if decl.kind() == K::TRAIT_DECL => {
                let root = decl.ancestors().last();
                match self
                    .pkg
                    .mods
                    .iter()
                    .position(|m| Some(&m.root) == root.as_ref())
                {
                    Some(module) => (decl, module),
                    None => return,
                }
            }
            _ => {
                let at = span(&named);
                // An unknown name is reported where it is written.
                let said = |d: &Diagnostic| d.code == "E0308" && d.span.start >= at.start;
                if !self.diags.iter().any(|d| said(d) && d.span.end <= at.end) {
                    let text = named.text().to_string();
                    self.diags.push(Diagnostic::error(
                        "E0308",
                        format!("`{}` is not a known trait", text.trim()),
                        at,
                    ));
                }
                return;
            }
        };
        let trait_name = name_of(&decl).map_or_else(String::new, |t| t.text().to_string());
        let args: Vec<SyntaxNode> = child(&expanded, K::GENERIC_ARGS)
            .map(|a| types(&a).collect())
            .unwrap_or_default();
        let declared = generic_list(&decl);
        if args.len() != declared.len() {
            self.diags.push(Diagnostic::error(
                "E0309",
                format!(
                    "trait `{trait_name}` takes {} type argument{}, not {}",
                    declared.len(),
                    if declared.len() == 1 { "" } else { "s" },
                    args.len()
                ),
                span(&named),
            ));
            return;
        }
        let mut outer = Cx {
            module,
            names: HashMap::new(),
            self_ty: cx.self_ty.clone(),
        };
        // The arguments are read where the impl writes them: an expansion is
        // not in the source, so its parts are read as they are.
        for (p, arg) in declared.iter().zip(&args) {
            if let Some(name) = name_of(p) {
                let arg = self.canon_expanded(arg, &named, &cx);
                outer.names.insert(name.text().to_string(), arg);
            }
        }
        let wanted: Vec<_> = methods(&decl).collect();
        let given: Vec<_> = methods(item).collect();
        let given_names: HashSet<&str> = given.iter().map(|(n, _)| n.text()).collect();
        // The first of a name, as a trait declares each once.
        let mut by_name = HashMap::new();
        for (name, f) in &wanted {
            by_name.entry(name.text()).or_insert(f);
        }
        for (name, f) in &wanted {
            let has_body = child(f, K::BLOCK).is_some() || child(f, K::FN_BODY).is_some();
            if !has_body && !given_names.contains(name.text()) {
                self.diags.push(
                    Diagnostic::error(
                        "E0603",
                        format!(
                            "missing method `{}` of trait `{trait_name}`",
                            name.text()
                        ),
                        span(&named),
                    )
                    .with_note("an impl has every method of its trait that has no default body (spec §6.2)"),
                );
            }
        }
        for (name, f) in &given {
            let Some(&want) = by_name.get(name.text()) else {
                self.diags.push(
                    Diagnostic::error(
                        "E0604",
                        format!("trait `{trait_name}` has no method `{}`", name.text()),
                        tspan(name),
                    )
                    .with_note("declare the method in the trait, or in an `impl` of the type alone (spec §6.2)"),
                );
                continue;
            };
            if let Some((at, what)) = self.signature_difference(want, f, &outer, &cx) {
                self.diags.push(
                    Diagnostic::error(
                        "E0605",
                        format!(
                            "method `{}` does not match trait `{trait_name}`: {what}",
                            name.text()
                        ),
                        at,
                    )
                    .with_note("an impl's method has the trait's signature, with `Self` and the trait's type parameters replaced (spec §6.2)"),
                );
            }
            if first_token(want, K::PURE_KW).is_some()
                && (first_token(f, K::PURE_KW).is_none() || !effects(f).is_subset(&effects(want)))
            {
                self.diags.push(
                    Diagnostic::error(
                        "E0307",
                        format!(
                            "method `{}` has effects that `pure` method of trait `{trait_name}` does not",
                            name.text()
                        ),
                        tspan(name),
                    )
                    .with_note("declare it `pure`, with no more effects than the trait's (spec §3.1)"),
                );
            }
        }
    }

    /// Where and how the signature of `got` differs from that of `want`.
    fn signature_difference(
        &mut self,
        want: &SyntaxNode,
        got: &SyntaxNode,
        outer: &Cx,
        inner: &Cx,
    ) -> Option<(Span, String)> {
        let name = name_of(got).map(|t| tspan(&t))?;
        let (want_generics, got_generics) = (generic_list(want), generic_list(got));
        if want_generics.len() != got_generics.len() {
            let what = format!(
                "it has {} type parameters, the trait's has {}",
                got_generics.len(),
                want_generics.len()
            );
            return Some((name, what));
        }
        // The method's type parameters are matched by position.
        let within = |cx: &Cx, list: &[SyntaxNode]| {
            let mut names = cx.names.clone();
            for (i, p) in list.iter().enumerate() {
                if let Some(t) = name_of(p) {
                    names.insert(t.text().to_string(), Ok(format!("#{i}")));
                }
            }
            Cx {
                module: cx.module,
                names,
                self_ty: cx.self_ty.clone(),
            }
        };
        let (outer, inner) = (within(outer, &want_generics), within(inner, &got_generics));
        for (w, g) in want_generics.iter().zip(&got_generics) {
            let (a, b) = (self.canon_generic(w, &outer), self.canon_generic(g, &inner));
            if let Some(what) = difference(a, b, w, g, "type parameter") {
                return Some((span(g), what));
            }
        }
        let (want_params, got_params) = (params(want), params(got));
        // A length may name a `comptime` parameter, matched by position.
        let values = |mut cx: Cx, list: &[SyntaxNode]| {
            for (i, p) in list.iter().enumerate() {
                if first_token(p, K::COMPTIME_KW).is_some() {
                    let pattern = p.children().find(|c| c.kind() == K::IDENT_PAT);
                    if let Some(t) = pattern.and_then(|n| name_of(&n)) {
                        cx.names.insert(t.text().to_string(), Ok(format!("${i}")));
                    }
                }
            }
            cx
        };
        let (outer, inner) = (values(outer, &want_params), values(inner, &got_params));
        if want_params.len() != got_params.len() {
            let what = format!(
                "it has {} parameters, the trait's has {}",
                got_params.len(),
                want_params.len()
            );
            return Some((name, what));
        }
        for (i, (w, g)) in want_params.iter().zip(&got_params).enumerate() {
            let which = format!("parameter {}", i + 1);
            let comptime = |p: &SyntaxNode| first_token(p, K::COMPTIME_KW).is_some();
            if w.kind() != g.kind() || comptime(w) != comptime(g) {
                let what = format!("{which} is `{}`, the trait's is `{}`", g.text(), w.text());
                return Some((span(g), what));
            }
            // A bare `self` is `self: Self`.
            let read = |c: &mut Self, p: &SyntaxNode, cx: &Cx| match types(p).next() {
                Some(t) => c.canon_type(&t, cx),
                None if p.kind() == K::SELF_PARAM => cx.self_ty.clone(),
                None => Err(p.text().to_string()),
            };
            let (a, b) = (read(self, w, &outer), read(self, g, &inner));
            if let Some(what) = difference(a, b, w, g, &which) {
                return Some((span(g), what));
            }
        }
        let result = |c: &mut Self, f: &SyntaxNode, cx: &Cx| {
            match child(f, K::RET_TYPE).and_then(|r| types(&r).next()) {
                Some(t) => (c.canon_type(&t, cx), Some(t)),
                // The result of an `= expr` body is inferred.
                None if child(f, K::FN_BODY).is_some() => {
                    let whose = match f == want {
                        true => "the trait's method",
                        false => "the method",
                    };
                    (Err(format!("{whose} has to write its result type")), None)
                }
                None => (Ok("void".into()), None),
            }
        };
        let (a, want_ret) = result(self, want, &outer);
        let (b, got_ret) = result(self, got, &inner);
        let shown = |t: &Option<SyntaxNode>| {
            t.as_ref()
                .map_or_else(|| "void".into(), |t| t.text().to_string())
        };
        let at = got_ret.as_ref().map_or(name, span);
        match (a, b) {
            (Err(unknown), _) | (_, Err(unknown)) => {
                Some((at, format!("cannot compare the result: {unknown}")))
            }
            (Ok(a), Ok(b)) if a != b => Some((
                at,
                format!(
                    "the result is `{}`, the trait's is `{}`",
                    shown(&got_ret),
                    shown(&want_ret)
                ),
            )),
            _ => None,
        }
    }

    /// A method's type parameter without its name: its bounds, or the type
    /// of a `comptime` value.
    fn canon_generic(&mut self, p: &SyntaxNode, cx: &Cx) -> Canon {
        if first_token(p, K::COMPTIME_KW).is_some() {
            let ty = types(p).next().ok_or_else(|| p.text().to_string())?;
            return Ok(format!("comptime {}", self.canon_type(&ty, cx)?));
        }
        let mut bounds = BTreeSet::new();
        for t in child(p, K::BOUND).iter().flat_map(types) {
            bounds.insert(self.canon_type(&t, cx)?);
        }
        Ok(bounds.into_iter().collect::<Vec<_>>().join("+"))
    }

    /// The canonical form of the type written at `n`.
    fn canon_type(&mut self, n: &SyntaxNode, cx: &Cx) -> Canon {
        let expanded = self.pkg.expand(n);
        self.canon_expanded(&expanded, n, cx)
    }

    /// `canon_type` of `t`, a part of the expansion of the written `at`.
    fn canon_expanded(&mut self, t: &SyntaxNode, at: &SyntaxNode, cx: &Cx) -> Canon {
        let unknown = || format!("`{}` is not resolved", t.text().to_string().trim());
        let mut parts = Vec::new();
        for c in types(t) {
            parts.push(self.canon_expanded(&c, at, cx)?);
        }
        let has = |kind| first_token(t, kind).is_some();
        let of_self = types(t).any(|c| path_name(&c) == "Self");
        Ok(match t.kind() {
            K::PATH_TYPE => {
                let path = path_name(t);
                let mut args = Vec::new();
                for a in child(t, K::GENERIC_ARGS).iter().flat_map(types) {
                    args.push(self.canon_expanded(&a, at, cx)?);
                }
                let head = if path == "Self" && !from_alias(t) {
                    cx.self_ty.clone()?
                } else if let Some(bound) = cx.names.get(&path).filter(|_| !from_alias(t)) {
                    bound.clone()?
                } else {
                    match self.target_of_name(t, at, cx.module) {
                        Target::Decl(d, name)
                            if !matches!(d.kind(), K::TYPE_ALIAS | K::FN_DECL) =>
                        {
                            name
                        }
                        Target::Builtin(name) => name,
                        _ => return Err(unknown()),
                    }
                };
                if args.is_empty() {
                    head
                } else {
                    format!("{head}<{}>", args.join(","))
                }
            }
            K::REF_TYPE => match parts.as_slice() {
                // `str` is another name for `&str`, so `&` adds nothing. The
                // receiver `&Self` is still another mode than `Self`.
                [p] if p == "&str" && !has(K::AMP_MUT) && !of_self => p.clone(),
                [p] if has(K::AMP_MUT) => format!("&mut {p}"),
                [p] => format!("&{p}"),
                _ => return Err(unknown()),
            },
            K::SLICE_TYPE => format!("[]{}", parts.join(",")),
            K::ARRAY_TYPE => {
                let len = t.children().find(|c| is_expr(c.kind()));
                let len = len.and_then(|e| self.canon_length(&e, at, cx));
                format!("[{}]{}", len.ok_or_else(unknown)?, parts.join(","))
            }
            K::TUPLE_TYPE => match parts.as_slice() {
                [] => "void".into(),
                [one] if !has(K::COMMA) => one.clone(),
                _ => format!("({})", parts.join(",")),
            },
            K::FN_TYPE => {
                let ret = match child(t, K::RET_TYPE).and_then(|r| types(&r).next()) {
                    Some(r) => self.canon_expanded(&r, at, cx)?,
                    None => "void".into(),
                };
                format!(
                    "{}{}fn({}){ret}",
                    if has(K::ESCAPING_KW) { "escaping " } else { "" },
                    if has(K::PURE_KW) { "pure " } else { "" },
                    parts.join(",")
                )
            }
            K::ERROR_UNION_TYPE => {
                let bang = first_token(t, K::BANG).map(|b| b.text_range().start());
                let sets = types(t)
                    .filter(|c| bang.is_some_and(|b| c.text_range().start() < b))
                    .count();
                let mut set = parts.clone();
                let ok = set.split_off(sets.min(set.len()));
                set.sort();
                set.dedup();
                format!("{}!{}", set.join("|"), ok.join(","))
            }
            K::DYN_TYPE => {
                parts.sort();
                format!("dyn {}", parts.join("+"))
            }
            _ => return Err(unknown()),
        })
    }

    /// An array length: a literal, a `comptime` parameter or a constant.
    fn canon_length(&mut self, e: &SyntaxNode, at: &SyntaxNode, cx: &Cx) -> Option<String> {
        let text: String = e.text().to_string().trim().replace('_', "");
        if e.kind() == K::LITERAL {
            let (digits, radix) = match text.get(..2) {
                Some("0x") => (&text[2..], 16),
                Some("0o") => (&text[2..], 8),
                Some("0b") => (&text[2..], 2),
                _ => (&text[..], 10),
            };
            return Some(u128::from_str_radix(digits, radix).ok()?.to_string());
        }
        if let Some(bound) = cx.names.get(&text) {
            return bound.clone().ok();
        }
        // A constant. One that an alias brings in may be written in another
        // module, so then only one module may declare the name.
        let origin = self.pkg.origin(at);
        let detached = e.ancestors().last() != origin.ancestors().last();
        let named = |c: &SyntaxNode| {
            c.kind() == K::CONST_DECL && name_of(c).is_some_and(|n| n.text() == text)
        };
        let mut blocks = origin.ancestors().filter(|a| a.kind() == K::BLOCK);
        if let Some(local) = blocks.find_map(|a| a.children().find(named)) {
            let start = local.text_range().start();
            return (!detached).then(|| format!("{text}@{start:?}"));
        }
        let mut found = (0..self.pkg.mods.len())
            .filter(|&m| detached || m == cx.module)
            .filter(|&m| self.pkg.item(m, &text).is_some_and(|d| named(&d)));
        let (Some(m), None) = (found.next(), found.next()) else {
            return None;
        };
        Some(format!("{}.{text}", self.pkg.mods[m].id))
    }

    /// What the name of the path type `t` refers to, where `t` is a part of
    /// the expansion of `at`, a node of `module`.
    fn target_of_name(&self, t: &SyntaxNode, at: &SyntaxNode, module: usize) -> Target {
        let path = path_name(t);
        let builtin = |name: &str| {
            let prelude_enum = (self.prelude_root.children())
                .any(|c| c.kind() == K::ENUM_DECL && name_of(&c).is_some_and(|n| n.text() == name));
            let known = prim(name).is_some()
                || name == "Sendable"
                || STD_TYPES.contains(&name)
                || AUTHORITY_TYPES.contains(&name)
                || BUILTIN_TRAITS.contains(&name)
                || prelude_enum;
            match prim(name) {
                _ if !known => Target::Unknown,
                // `int` is `i64` and `str` is `&str`.
                Some(ty) => Target::Builtin(ty.name().into()),
                None => Target::Builtin(name.into()),
            }
        };
        let item = |m: usize, name: &str| match self.pkg.item(m, name) {
            Some(d) => Target::Decl(d, format!("{}.{name}", self.pkg.mods[m].id)),
            None => Target::Unknown,
        };
        if builtin_from_alias(t) {
            return builtin(&path);
        }
        if let Some((head, rest)) = path.rsplit_once('.') {
            if let Some((m, name)) = self.pkg.member(module, &path) {
                return item(m, name);
            }
            let std = (self.pkg.mods[module].std_aliases.iter()).find(|(a, _)| a == head);
            return match std {
                Some((_, m)) if std_io_members(m).is_none_or(|all| all.contains(&rest)) => {
                    match AUTHORITY_TYPES.contains(&rest) || STD_TYPES.contains(&rest) {
                        true => Target::Builtin(rest.into()),
                        false => Target::Builtin(format!("std.{m}.{rest}")),
                    }
                }
                _ => Target::Unknown,
            };
        }
        // A declaration or a type parameter of a body around it comes first,
        // but not for a name an alias of the module writes.
        let of_module = from_alias(t) && self.pkg.item(module, &path).is_some();
        for a in self.pkg.origin(at).ancestors() {
            if of_module || a.kind() == K::SOURCE_FILE {
                break;
            }
            let local = (a.kind() == K::BLOCK).then(|| {
                a.children().find(|c| {
                    generic_decl(c).is_some() && name_of(c).is_some_and(|n| n.text() == path)
                })
            });
            let decl = local.flatten();
            let parameter = generic_decl(&a).is_some() && own_generics(&a).contains(&path);
            if let Some(d) = decl.or_else(|| parameter.then(|| a.clone())) {
                let start = d.text_range().start();
                return Target::Decl(d, format!("{path}@{start:?}"));
            }
        }
        match item(module, &path) {
            Target::Unknown => builtin(&path),
            found => found,
        }
    }
}

/// How two canonical types of one place differ.
fn difference(
    want: Canon,
    got: Canon,
    want_at: &SyntaxNode,
    got_at: &SyntaxNode,
    which: &str,
) -> Option<String> {
    match (want, got) {
        (Err(unknown), _) | (_, Err(unknown)) => Some(format!("cannot compare {which}: {unknown}")),
        (Ok(a), Ok(b)) if a != b => {
            let (mut got, mut want) = (got_at.text().to_string(), want_at.text().to_string());
            // One spelling may name two types.
            if got == want {
                (got, want) = (b, a);
            }
            Some(format!("{which} is `{got}`, the trait's is `{want}`"))
        }
        _ => None,
    }
}
