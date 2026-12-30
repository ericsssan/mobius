//! Modules and packages (spec §15): one file is one module, one directory
//! is one package. This pass resolves each module's imports, reports the
//! import errors (E1501, E1504, E1506, E1507), and gives the type and move
//! checkers what they need to resolve `alias.Name` across modules and to
//! check visibility (E1505).

use std::collections::HashMap;

use crate::aliases::Aliases;
use mobius_diagnostics::{Diagnostic, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken};

/// One source file of a package, before parsing.
pub struct ModuleSource {
    /// The file's path, for messages.
    pub path: String,
    /// The package (directory) the module is in: the manifest name for
    /// `src/`, then one segment per subdirectory (`app.net`).
    pub package: String,
    /// The module name: the file name without `.mob`.
    pub name: String,
    pub src: String,
}

/// Std modules (spec §18) that an `import std.x` may name.
pub(crate) const STD_MODULES: &[&str] = &[
    "arena", "core", "crypto", "env", "fs", "http", "io", "json", "os", "process", "random",
    "secret", "sql", "time",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Vis {
    Private,
    Pkg,
    Pub,
}

/// The visibility written before an item, field or method.
pub(crate) fn vis_of(n: &SyntaxNode) -> Vis {
    let Some(v) = n.children().find(|c| c.kind() == K::VISIBILITY) else {
        return Vis::Private;
    };
    let pkg = v
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .any(|t| t.kind() == K::IDENT && t.text() == "pkg");
    if pkg { Vis::Pkg } else { Vis::Pub }
}

pub(crate) struct ModInfo {
    /// `package.name`, the prefix of every item's resolved name.
    pub id: String,
    pub package: String,
    pub root: SyntaxNode,
    /// Import alias -> module index, for imports of package modules.
    pub aliases: HashMap<String, usize>,
    /// Aliases of std imports, with the std module each names (`fs` for
    /// `import std.fs`); their items are not typed yet.
    pub std_aliases: Vec<(String, String)>,
}

/// Every module of the package being checked, parsed.
pub(crate) struct Pkg {
    pub mods: Vec<ModInfo>,
    /// Built from `mods` the first time a written type is expanded.
    types: std::cell::OnceCell<Aliases>,
    layouts: std::cell::OnceCell<Vec<Vec<Diagnostic>>>,
}

impl Pkg {
    pub fn layout_diagnostics(&self, module: usize) -> &[Diagnostic] {
        &self.layouts.get_or_init(|| crate::layouts::check(self))[module]
    }

    /// The written type `t` with its aliases expanded (see
    /// [`Aliases::expand`]).
    pub fn expand(&self, t: &SyntaxNode) -> SyntaxNode {
        self.types
            .get_or_init(|| Aliases::new(self))
            .expand(self, t)
    }

    /// The module and name a dotted path written in module `scope` refers
    /// to: `alias.Name` through its imports, or `package.module.Name`,
    /// which an alias expansion writes for an item of another module.
    pub fn member<'a>(&self, scope: usize, written: &'a str) -> Option<(usize, &'a str)> {
        let (prefix, name) = written.rsplit_once('.')?;
        let module = if prefix.contains('.') {
            self.mods.iter().position(|m| m.id == prefix)?
        } else {
            *self.mods[scope].aliases.get(prefix)?
        };
        Some((module, name))
    }

    /// The written target of the alias that `written`, used at `at` in
    /// module `scope`, names, and the module the alias is in.
    pub fn alias_target(
        &self,
        at: &SyntaxNode,
        written: &str,
        scope: usize,
    ) -> Option<(SyntaxNode, usize)> {
        self.types
            .get_or_init(|| Aliases::new(self))
            .named(self, at, written, scope)
    }

    /// The expansion of the alias target `target` of module `module`, as
    /// module `home` reads it.
    pub fn expand_target(
        &self,
        target: &SyntaxNode,
        module: usize,
        home: usize,
    ) -> Option<SyntaxNode> {
        self.types
            .get_or_init(|| Aliases::new(self))
            .expand_target(self, target, module, home)
    }

    /// See [`Aliases::origin`].
    pub fn origin(&self, n: &SyntaxNode) -> SyntaxNode {
        self.types
            .get()
            .map_or_else(|| n.clone(), |types| types.origin(n))
    }

    /// See [`Aliases::diagnostics`].
    pub fn expansion_diagnostics(&self, module: usize) -> Vec<Diagnostic> {
        self.types
            .get_or_init(|| Aliases::new(self))
            .diagnostics(module)
    }

    /// The top-level item named `name` in module `m`.
    pub fn item(&self, m: usize, name: &str) -> Option<SyntaxNode> {
        self.mods[m]
            .root
            .children()
            .find(|i| item_name(i).is_some_and(|t| t.text() == name))
    }

    /// Whether code in module `from` may name something of module `to`
    /// with visibility `vis`.
    pub fn visible(&self, from: usize, to: usize, vis: Vis) -> bool {
        from == to
            || vis == Vis::Pub
            || (vis == Vis::Pkg && self.mods[from].package == self.mods[to].package)
    }

    /// Why `vis` hides an item of module `to` from module `from`.
    pub fn hidden_note(&self, to: usize, vis: Vis) -> String {
        match vis {
            Vis::Pkg => format!(
                "it is `pub(pkg)`, visible only within package `{}` (spec §15)",
                self.mods[to].package
            ),
            _ => format!(
                "it is private to module `{}`; mark it `pub` or `pub(pkg)` to use it from another module (spec §15)",
                self.mods[to].id
            ),
        }
    }
}

/// The name a top-level item declares (not imports or impls).
pub(crate) fn item_name(i: &SyntaxNode) -> Option<SyntaxToken> {
    match i.kind() {
        K::FN_DECL
        | K::STRUCT_DECL
        | K::ENUM_DECL
        | K::ERROR_DECL
        | K::TRAIT_DECL
        | K::CONST_DECL
        | K::TYPE_ALIAS
        | K::DISTINCT_DECL => i
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == K::IDENT),
        _ => None,
    }
}

/// An import's path segments and the name it binds (`as` name, else the
/// last segment).
pub(crate) fn import_parts(i: &SyntaxNode) -> Option<(Vec<SyntaxToken>, SyntaxToken)> {
    let path = i.children().find(|c| c.kind() == K::PATH)?;
    let segs: Vec<SyntaxToken> = path
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == K::IDENT)
        .collect();
    let alias = i
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == K::IDENT)
        .last()
        .or_else(|| segs.last().cloned())?;
    Some((segs, alias))
}

fn tspan(t: &SyntaxToken) -> Span {
    let r = t.text_range();
    r.start().into()..r.end().into()
}

const KEYWORDS: &[&str] = &[
    "and", "as", "break", "catch", "comptime", "const", "continue", "defer", "else", "enum",
    "errdefer", "error", "escaping", "false", "fn", "for", "if", "impl", "import", "in", "let",
    "loop", "match", "ok", "pub", "pure", "requires", "return", "self", "struct", "test", "trait",
    "true", "try", "type", "var", "while",
];

/// Whether a file name can be a module name: an identifier that is not a
/// keyword.
fn valid_module_name(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&s)
}

/// Resolve every module's imports. Returns the package model and, per
/// module, the import diagnostics.
pub(crate) fn resolve(
    sources: &[ModuleSource],
    roots: &[SyntaxNode],
) -> (Pkg, Vec<Vec<Diagnostic>>) {
    let mut diags: Vec<Vec<Diagnostic>> = vec![Vec::new(); sources.len()];
    let mut mods: Vec<ModInfo> = sources
        .iter()
        .zip(roots)
        .map(|(s, r)| ModInfo {
            id: format!("{}.{}", s.package, s.name),
            package: s.package.clone(),
            root: r.clone(),
            aliases: HashMap::new(),
            std_aliases: Vec::new(),
        })
        .collect();
    // E1506: a file whose name is not a module name, or two module names
    // that differ only in case (they collide on case-insensitive file
    // systems).
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    for (i, s) in sources.iter().enumerate() {
        // Directory names under `src/` name packages; they follow the same rule.
        if let Some(dir) = s.package.split('.').skip(1).find(|d| !valid_module_name(d)) {
            diags[i].push(
                Diagnostic::error(
                    "E1506",
                    format!("directory `{dir}` is not a valid package name"),
                    0..0,
                )
                .with_note("a directory under `src/` is a package named by its path; its name must be an identifier that is not a keyword (spec §15)"),
            );
            continue;
        }
        if !valid_module_name(&s.name) {
            diags[i].push(
                Diagnostic::error(
                    "E1506",
                    format!("`{}` is not a valid module name", s.name),
                    0..0,
                )
                .with_note("a module's name is its file name without `.mob`; it must be an identifier that is not a keyword, so that it can be imported (spec §15)"),
            );
            continue;
        }
        let key = (s.package.clone(), s.name.to_ascii_lowercase());
        if let Some(&j) = seen.get(&key) {
            diags[i].push(
                Diagnostic::error(
                    "E1506",
                    format!(
                        "module `{}` differs only in case from module `{}`",
                        s.name, sources[j].name
                    ),
                    0..0,
                )
                .with_note("module names in one package must differ by more than case (spec §15)"),
            );
        } else {
            seen.insert(key, i);
        }
    }
    let by_id: HashMap<String, usize> = mods
        .iter()
        .enumerate()
        .map(|(i, m)| (m.id.clone(), i))
        .collect();
    let packages: std::collections::HashSet<&str> =
        sources.iter().map(|s| s.package.as_str()).collect();
    // Package edges for E1501: (from, to) -> the first import making it.
    let mut edges: Vec<(usize, Span, String, String)> = Vec::new();
    for (i, m) in mods.iter_mut().enumerate() {
        let mut targets: HashMap<String, Span> = HashMap::new();
        for imp in roots[i].children().filter(|c| c.kind() == K::IMPORT) {
            let Some((segs, alias)) = import_parts(&imp) else {
                continue;
            };
            let at = segs.first().map_or(0..0, |f| {
                tspan(f).start..segs.last().map_or(tspan(f).end, |l| tspan(l).end)
            });
            let path: Vec<&str> = segs.iter().map(|t| t.text()).collect();
            let full = path.join(".");
            if let Some(prev) = targets.get(&full) {
                diags[i].push(
                    Diagnostic::error("E1507", format!("module `{full}` is imported twice"), at)
                        .with_label(prev.clone(), "first imported here")
                        .with_note("import a module once and use one name for it (spec §15)"),
                );
                continue;
            }
            targets.insert(full.clone(), at.clone());
            if path.first() == Some(&"std") {
                if path.len() == 2 && STD_MODULES.contains(&path[1]) {
                    m.std_aliases
                        .push((alias.text().to_string(), path[1].to_string()));
                    continue;
                }
                let d = Diagnostic::error("E1504", format!("there is no std module `{full}`"), at)
                    .with_note(format!(
                        "std modules: {} (spec §18)",
                        STD_MODULES
                            .iter()
                            .map(|s| format!("`std.{s}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                diags[i].push(d);
                continue;
            }
            match by_id.get(&full) {
                Some(&t) if t == i => {
                    diags[i].push(
                        Diagnostic::error("E1507", format!("module `{full}` imports itself"), at)
                            .with_note(
                                "a module's own items are in scope without an import (spec §15)",
                            ),
                    );
                }
                Some(&t) => {
                    m.aliases.insert(alias.text().to_string(), t);
                    if sources[t].package != sources[i].package {
                        edges.push((
                            i,
                            at,
                            sources[i].package.clone(),
                            sources[t].package.clone(),
                        ));
                    }
                }
                None => {
                    let mut d =
                        Diagnostic::error("E1504", format!("cannot find module `{full}`"), at);
                    d = if packages.contains(full.as_str()) {
                        d.with_note(format!("`{full}` is a package; import one of its modules (`import {full}.name`)"))
                    } else if sources.len() == 1 && sources[0].package.is_empty() {
                        d.with_note("a single file has no other modules; check the package directory to resolve imports of its modules (spec §15)")
                    } else {
                        d.with_note("an import names `std.module` or `package.module`, where a package is a directory under `src/` and a module is a `.mob` file in it; dependencies from `mobius.toml` are not fetched yet (spec §15)")
                    };
                    diags[i].push(d);
                }
            }
        }
    }
    // E1501: an import cycle between packages. Report each import whose
    // target package reaches back to the importing package.
    let mut graph: HashMap<&str, Vec<&str>> = HashMap::new();
    for (_, _, a, b) in &edges {
        graph.entry(a.as_str()).or_default().push(b.as_str());
    }
    let reaches = |from: &str, to: &str| -> bool {
        let mut stack = vec![from];
        let mut seen = std::collections::HashSet::new();
        while let Some(p) = stack.pop() {
            if p == to {
                return true;
            }
            if seen.insert(p) {
                stack.extend(graph.get(p).into_iter().flatten().copied());
            }
        }
        false
    };
    for (i, at, a, b) in &edges {
        if reaches(b, a) {
            diags[*i].push(
                Diagnostic::error(
                    "E1501",
                    format!("import cycle between packages `{a}` and `{b}`"),
                    at.clone(),
                )
                .with_note("modules of one package may import each other, but packages must form a hierarchy without cycles (spec §15); move the shared items into one package"),
            );
        }
    }
    (
        Pkg {
            mods,
            types: Default::default(),
            layouts: Default::default(),
        },
        diags,
    )
}
