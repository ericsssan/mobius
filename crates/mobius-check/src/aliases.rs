//! Written types with their `type` aliases expanded: the type, move and
//! borrow checks ask what an alias stands for, not what it is called.
//!
//! An expansion is a new syntax tree, built from the nodes of the written
//! type and of the alias targets. A type that names no alias is returned as
//! written.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use mobius_diagnostics::{Diagnostic, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode};
use rowan::{GreenNode, GreenToken, NodeOrToken};

use crate::modules::{Pkg, item_name};

/// Most nodes in one expansion (E0312).
const MAX_NODES: usize = 1 << 13;
/// Most types nested in one expansion: the parser's own limit on written
/// types, so the checks can walk it (E0312).
const MAX_HEIGHT: usize = 128;
/// Deepest nesting of aliases inside aliases (E0312); chains of plain
/// names are followed without nesting.
const MAX_DEPTH: usize = 128;
/// Most work to expand one written type: a small result can take
/// exponentially many expansions to reach (E0312).
const MAX_STEPS: usize = 1 << 16;

/// What the target of an alias mentions.
#[derive(Default, PartialEq)]
struct Holds {
    /// Parameters whose argument the type mentions.
    params: BTreeSet<usize>,
}

struct Alias {
    module: usize,
    params: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Aliases {
    /// Per module, top-level alias name -> written target.
    items: Vec<HashMap<String, SyntaxNode>>,
    /// Every alias by its target, local ones too.
    decls: HashMap<SyntaxNode, Alias>,
    holds: HashMap<SyntaxNode, Holds>,
    /// Names of the aliases declared inside blocks.
    local_names: HashSet<String>,
    /// Where each chain of plain names ends.
    ends: RefCell<HashMap<SyntaxNode, SyntaxNode>>,
    /// Each written type's expansion: the passes ask more than once.
    expanded: RefCell<HashMap<SyntaxNode, SyntaxNode>>,
    /// Each expansion's written type.
    origins: RefCell<HashMap<SyntaxNode, SyntaxNode>>,
    /// Expansions of aliases without parameters, by target and the module
    /// that reads them.
    built: RefCell<HashMap<(SyntaxNode, usize), Cached>>,
    /// One alias of each cycle: its module, name and where it is declared.
    cycles: Vec<(usize, String, Span)>,
    /// Written types too large to expand, by module.
    too_large: RefCell<Vec<(usize, Span)>>,
}

fn child(n: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    n.children().find(|c| c.kind() == kind)
}

fn target_of(alias: &SyntaxNode) -> Option<SyntaxNode> {
    alias.children().find(|c| c.kind().is_type())
}

/// The kinds of declaration that may have type parameters.
#[derive(Clone, Copy)]
pub(crate) enum GenericDecl {
    Fn,
    Struct,
    Enum,
    ErrorSet,
    Trait,
    Impl,
    Alias,
    Distinct,
}

/// What `n` declares, when that may have type parameters. Asked before
/// looking for them, as a type may have very many children.
pub(crate) fn generic_decl(n: &SyntaxNode) -> Option<GenericDecl> {
    Some(match n.kind() {
        K::FN_DECL => GenericDecl::Fn,
        K::STRUCT_DECL => GenericDecl::Struct,
        K::ENUM_DECL => GenericDecl::Enum,
        K::ERROR_DECL => GenericDecl::ErrorSet,
        K::TRAIT_DECL => GenericDecl::Trait,
        K::IMPL_DECL => GenericDecl::Impl,
        K::TYPE_ALIAS => GenericDecl::Alias,
        K::DISTINCT_DECL => GenericDecl::Distinct,
        _ => return None,
    })
}

fn generics(n: &SyntaxNode) -> Vec<String> {
    generic_decl(n)
        .and_then(|_| child(n, K::GENERIC_PARAMS))
        .into_iter()
        .flat_map(|g| g.children())
        .filter_map(|p| {
            p.children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| t.kind() == K::IDENT)
        })
        .map(|t| t.text().to_string())
        .collect()
}

fn path_text(t: &SyntaxNode) -> String {
    child(t, K::PATH).map_or_else(String::new, |p| {
        p.text().to_string().split_whitespace().collect::<String>()
    })
}

/// Whether the path type `n` was written in an alias target: no type
/// parameter in scope where the alias is used binds its name.
pub(crate) fn from_alias(n: &SyntaxNode) -> bool {
    marker(n).is_some()
}

/// Whether the path type `n` was written in an alias of another module that
/// declares no item of its name.
pub(crate) fn builtin_from_alias(n: &SyntaxNode) -> bool {
    marker(n) == Some(K::COMMENT)
}

/// The empty token [`Builder::mark`] leaves in a path type, which reads the
/// same as before.
fn marker(n: &SyntaxNode) -> Option<K> {
    n.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.text().is_empty())
        .map(|t| t.kind())
}

fn type_args(t: &SyntaxNode) -> Vec<SyntaxNode> {
    child(t, K::GENERIC_ARGS)
        .into_iter()
        .flat_map(|g| g.children())
        .filter(|c| c.kind().is_type())
        .collect()
}

impl Aliases {
    pub(crate) fn new(pkg: &Pkg) -> Self {
        let mut out = Aliases::default();
        for (module, info) in pkg.mods.iter().enumerate() {
            let mut items = HashMap::new();
            for d in info
                .root
                .descendants()
                .filter(|d| d.kind() == K::TYPE_ALIAS)
            {
                let Some(target) = target_of(&d) else {
                    continue;
                };
                if let Some(name) = item_name(&d) {
                    let name = name.text().to_string();
                    if d.parent().is_some_and(|p| p.kind() == K::SOURCE_FILE) {
                        items.entry(name).or_insert_with(|| target.clone());
                    } else {
                        out.local_names.insert(name);
                    }
                }
                let params = generics(&d);
                out.decls.insert(target, Alias { module, params });
            }
            out.items.push(items);
        }
        out.solve(pkg);
        out.find_cycles(pkg);
        out
    }

    /// The target of the alias the path type `t`, in module `scope`, names.
    fn target(&self, pkg: &Pkg, t: &SyntaxNode, scope: usize) -> Option<SyntaxNode> {
        // A built-in name copied from another module is no alias here.
        if builtin_from_alias(t) {
            return None;
        }
        self.target_named(pkg, t, &path_text(t), scope)
    }

    /// The target of the alias that `written`, used at `t`, names.
    fn target_named(
        &self,
        pkg: &Pkg,
        t: &SyntaxNode,
        written: &str,
        scope: usize,
    ) -> Option<SyntaxNode> {
        if written.contains('.') {
            let (module, name) = pkg.member(scope, written)?;
            return self.items[module].get(name).cloned();
        }
        // Most names are no alias at all: say so before looking around.
        if !self.items[scope].contains_key(written) && !self.local_names.contains(written) {
            return None;
        }
        // A type parameter or a local declaration hides the module's. The
        // root has no type parameters, and scanning it at every step of an
        // alias chain is quadratic.
        for a in t.ancestors().take_while(|a| a.kind() != K::SOURCE_FILE) {
            if generics(&a).iter().any(|g| g == written) {
                return None;
            }
            if a.kind() == K::BLOCK {
                let local = a.children().find(|c| {
                    matches!(
                        c.kind(),
                        K::STRUCT_DECL
                            | K::ENUM_DECL
                            | K::ERROR_DECL
                            | K::TRAIT_DECL
                            | K::TYPE_ALIAS
                    ) && item_name(&c.clone()).is_some_and(|n| n.text() == written)
                });
                if let Some(local) = local {
                    return (local.kind() == K::TYPE_ALIAS)
                        .then(|| target_of(&local))
                        .flatten();
                }
            }
        }
        self.items[scope].get(written).cloned()
    }

    /// See [`Pkg::alias_target`].
    pub(crate) fn named(
        &self,
        pkg: &Pkg,
        at: &SyntaxNode,
        written: &str,
        scope: usize,
    ) -> Option<(SyntaxNode, usize)> {
        let target = self.target_named(pkg, at, written, scope)?;
        let module = self.decls.get(&target)?.module;
        Some((target, module))
    }

    /// See [`Pkg::expand_target`].
    pub(crate) fn expand_target(
        &self,
        pkg: &Pkg,
        target: &SyntaxNode,
        module: usize,
        home: usize,
    ) -> Option<SyntaxNode> {
        let mut builder = Builder::new(self, pkg, home);
        builder.active.insert(target.clone());
        let built = builder.build(target, module, &[], 0)?;
        Some(detach(&built))
    }

    /// What every alias holds. A worklist rather than recursion: chains are
    /// long and may be cyclic.
    fn solve(&mut self, pkg: &Pkg) {
        // Each user once, however often it names the alias.
        let mut users: HashMap<SyntaxNode, HashSet<SyntaxNode>> = HashMap::new();
        for (target, alias) in &self.decls {
            for t in target.descendants().filter(|d| d.kind() == K::PATH_TYPE) {
                if let Some(next) = self.target(pkg, &t, alias.module) {
                    users.entry(next).or_default().insert(target.clone());
                }
            }
        }
        let mut todo: Vec<SyntaxNode> = self.decls.keys().cloned().collect();
        let mut queued: HashSet<SyntaxNode> = todo.iter().cloned().collect();
        while let Some(target) = todo.pop() {
            queued.remove(&target);
            let alias = &self.decls[&target];
            let holds = self.held(pkg, &target, alias.module, &alias.params);
            if self
                .holds
                .get(&target)
                .map_or(holds != Holds::default(), |h| *h != holds)
            {
                for user in users.get(&target).into_iter().flatten() {
                    if queued.insert(user.clone()) {
                        todo.push(user.clone());
                    }
                }
                self.holds.insert(target, holds);
            }
        }
    }

    /// The aliases that reach themselves, one per cycle: Tarjan's strongly
    /// connected components, without recursion as chains are long.
    fn find_cycles(&mut self, pkg: &Pkg) {
        let mut order: Vec<&SyntaxNode> = self.decls.keys().collect();
        order.sort_by_key(|t| (self.decls[*t].module, t.text_range().start()));
        let index: HashMap<&SyntaxNode, usize> =
            order.iter().enumerate().map(|(i, t)| (*t, i)).collect();
        // Every alias named counts, in a dropped argument too.
        let edges: Vec<Vec<usize>> = order
            .iter()
            .map(|t| {
                t.descendants()
                    .filter(|d| d.kind() == K::PATH_TYPE)
                    .filter_map(|d| self.target(pkg, &d, self.decls[*t].module))
                    .filter_map(|next| index.get(&next).copied())
                    .collect()
            })
            .collect();
        // When each alias was met, and the earliest one it leads back to.
        let mut met = vec![usize::MAX; order.len()];
        let mut low = vec![0; order.len()];
        let mut open = vec![false; order.len()];
        let mut stack = Vec::new();
        let mut time = 0;
        let mut cycles = Vec::new();
        for root in 0..order.len() {
            let mut path = vec![(root, 0)];
            while let Some((v, next)) = path.pop() {
                if next == 0 {
                    if met[v] != usize::MAX {
                        continue;
                    }
                    (met[v], low[v], open[v]) = (time, time, true);
                    time += 1;
                    stack.push(v);
                }
                if let Some(&w) = edges[v].get(next) {
                    path.push((v, next + 1));
                    if met[w] == usize::MAX {
                        path.push((w, 0));
                    } else if open[w] {
                        low[v] = low[v].min(met[w]);
                    }
                    continue;
                }
                if let Some(&(parent, _)) = path.last() {
                    low[parent] = low[parent].min(low[v]);
                }
                if low[v] == met[v] {
                    let at = stack.iter().rposition(|&x| x == v).expect("on the stack");
                    let component = stack.split_off(at);
                    for &x in &component {
                        open[x] = false;
                    }
                    if component.len() > 1 || edges[v].contains(&v) {
                        cycles.extend(component.into_iter().min());
                    }
                }
            }
        }
        self.cycles = cycles
            .into_iter()
            .filter_map(|i| {
                let name = item_name(&order[i].parent()?)?;
                let r = name.text_range();
                let span = u32::from(r.start()) as usize..u32::from(r.end()) as usize;
                Some((self.decls[order[i]].module, name.text().to_string(), span))
            })
            .collect();
    }

    /// What `t` mentions, taking `params` as open.
    fn held(&self, pkg: &Pkg, t: &SyntaxNode, scope: usize, params: &[String]) -> Holds {
        let mut out = Holds::default();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            if t.kind() == K::PATH_TYPE {
                let head = path_text(&t);
                if let Some(i) = params.iter().position(|p| *p == head) {
                    out.params.insert(i);
                } else if let Some(target) = self.target(pkg, &t, scope) {
                    // Only the arguments the alias holds count.
                    let Some(held) = self.holds.get(&target) else {
                        continue;
                    };
                    todo.extend(
                        type_args(&t)
                            .into_iter()
                            .enumerate()
                            .filter(|(i, _)| held.params.contains(i))
                            .map(|(_, a)| a),
                    );
                    continue;
                }
            }
            todo.extend(t.children());
        }
        out
    }

    /// `t` with its aliases expanded.
    /// The result of an expansion is detached from the source: its spans are
    /// not positions in any file. A type too large to expand is returned as
    /// written, and reported by [`Aliases::diagnostics`].
    pub(crate) fn expand(&self, pkg: &Pkg, t: &SyntaxNode) -> SyntaxNode {
        if let Some(done) = self.expanded.borrow().get(t) {
            return done.clone();
        }
        let done = self.expand_new(pkg, t);
        if done != *t {
            self.origins.borrow_mut().insert(done.clone(), t.clone());
        }
        self.expanded.borrow_mut().insert(t.clone(), done.clone());
        done
    }

    /// The written type an expanded node comes from; a node of the source
    /// is its own.
    pub(crate) fn origin(&self, n: &SyntaxNode) -> SyntaxNode {
        n.ancestors()
            .last()
            .and_then(|root| self.origins.borrow().get(&root).cloned())
            .unwrap_or_else(|| n.clone())
    }

    /// E0312 for the written types of `module` too large to expand: the
    /// outermost of nested ones.
    pub(crate) fn diagnostics(&self, module: usize) -> Vec<Diagnostic> {
        let cycles = self.cycles.iter().filter(|c| c.0 == module);
        let cycles = cycles.map(|(_, name, span)| {
            Diagnostic::error(
                "E0314",
                format!("type alias `{name}` refers to itself"),
                span.clone(),
            )
            .with_note(
                "an alias stands for its target, so a cycle names no type; declare a struct or enum for a recursive type (spec §4.7)",
            )
        });
        let mut spans: Vec<Span> = self
            .too_large
            .borrow()
            .iter()
            .filter(|(m, _)| *m == module)
            .map(|(_, s)| s.clone())
            .collect();
        spans.sort_by_key(|s| (s.start, usize::MAX - s.end));
        let mut end = 0;
        spans.retain(|s| {
            let outer = s.end > end;
            end = end.max(s.end);
            outer
        });
        let too_large = spans
            .into_iter()
            .map(|span| {
                Diagnostic::error("E0312", "type alias expands to too large a type", span)
                    .with_note(format!(
                        "written out, a type may have at most {MAX_NODES} parts, {MAX_HEIGHT} levels and {MAX_DEPTH} nested aliases, and take at most {MAX_STEPS} steps to expand; name a struct instead (spec §4.7)"
                    ))
            });
        cycles.chain(too_large).collect()
    }

    /// The end of the chain of plain names starting at the target `from`:
    /// the first target that is more than another alias's name.
    fn chain_end(&self, pkg: &Pkg, from: SyntaxNode) -> SyntaxNode {
        let mut target = from;
        let mut passed = HashSet::new();
        loop {
            if let Some(end) = self.ends.borrow().get(&target) {
                target = end.clone();
                break;
            }
            let alias = &self.decls[&target];
            if target.kind() != K::PATH_TYPE
                || !type_args(&target).is_empty()
                || !alias.params.is_empty()
                || !passed.insert(target.clone())
            {
                break;
            }
            match self.target(pkg, &target, alias.module) {
                Some(next) => target = next,
                None => break,
            }
        }
        let mut ends = self.ends.borrow_mut();
        for t in passed {
            ends.insert(t, target.clone());
        }
        target
    }

    fn expand_new(&self, pkg: &Pkg, t: &SyntaxNode) -> SyntaxNode {
        if self.decls.is_empty() {
            return t.clone();
        }
        let root = t.ancestors().last();
        let Some(scope) = pkg.mods.iter().position(|m| Some(&m.root) == root.as_ref()) else {
            return t.clone();
        };
        let named = t
            .descendants()
            .filter(|d| d.kind() == K::PATH_TYPE)
            .any(|d| self.target(pkg, &d, scope).is_some());
        if !named {
            return t.clone();
        }
        let mut builder = Builder::new(self, pkg, scope);
        let Some(built) = builder.build(t, scope, &[], 0) else {
            let r = t.text_range();
            self.too_large.borrow_mut().push((
                scope,
                u32::from(r.start()) as usize..u32::from(r.end()) as usize,
            ));
            return t.clone();
        };
        // No alias stood for anything else: keep the node in the source.
        if *t.green() == *built.green {
            return t.clone();
        }
        detach(&built)
    }
}

/// The expansion as a tree. A root of its own: expansions share subtrees,
/// and each must still lead back to its own written type.
fn detach(built: &Built) -> SyntaxNode {
    let root = GreenNode::new(
        built.green.kind(),
        built.green.children().map(|c| c.to_owned()),
    );
    SyntaxNode::new_root(root)
}

/// An expanded subtree, with its size in nodes and the most types nested
/// in it.
#[derive(Clone)]
struct Built {
    green: GreenNode,
    size: usize,
    height: usize,
}

/// A kept expansion, with the nested aliases and the steps it took: using
/// it again counts them, so the limits do not depend on what was checked
/// first.
struct Cached {
    built: Built,
    depth: usize,
    steps: usize,
}

/// A type parameter of the alias being expanded, and its argument.
struct Bound {
    name: String,
    built: Built,
}

/// The children of a node being built, with their size and height.
#[derive(Default)]
struct Node {
    children: Vec<NodeOrToken<GreenNode, GreenToken>>,
    size: usize,
    height: usize,
}

impl Node {
    fn token(&mut self, token: GreenToken) {
        self.children.push(NodeOrToken::Token(token));
    }

    fn child(&mut self, child: Built) -> Option<()> {
        self.size += child.size;
        self.height = self.height.max(child.height);
        self.children.push(NodeOrToken::Node(child.green));
        (self.size < MAX_NODES && self.height < MAX_HEIGHT).then_some(())
    }

    fn finish(self, kind: K) -> Built {
        Built {
            green: GreenNode::new(kind.into(), self.children),
            size: self.size + 1,
            height: self.height + usize::from(kind.is_type()),
        }
    }
}

struct Builder<'a> {
    aliases: &'a Aliases,
    pkg: &'a Pkg,
    /// The module the expansion is read in.
    home: usize,
    /// Aliases being expanded, to stop at a cycle.
    active: HashSet<SyntaxNode>,
    /// Cycles met so far: an expansion cut at one is not reused.
    cycles: usize,
    /// Types around the node being copied.
    level: usize,
    /// Most aliases nested so far.
    deepest: usize,
    /// Work done so far.
    steps: usize,
}

impl<'a> Builder<'a> {
    fn new(aliases: &'a Aliases, pkg: &'a Pkg, home: usize) -> Self {
        Builder {
            aliases,
            pkg,
            home,
            active: HashSet::new(),
            cycles: 0,
            level: 0,
            deepest: 0,
            steps: 0,
        }
    }

    /// Expand `t`, a node of module `scope`, with `bound` for the type
    /// parameters in scope. `None` when the result would be too large, or
    /// take too much work.
    fn build(
        &mut self,
        t: &SyntaxNode,
        scope: usize,
        bound: &[Bound],
        depth: usize,
    ) -> Option<Built> {
        self.charge(1)?;
        if t.kind() != K::PATH_TYPE {
            return self.copy(t, scope, bound, depth, None);
        }
        let name = path_text(t);
        if let Some(b) = bound.iter().find(|b| b.name == name) {
            return Some(b.built.clone());
        }
        let Some(target) = self.aliases.target(self.pkg, t, scope) else {
            return self.copy(t, scope, bound, depth, Some(&name));
        };
        // Plain names are followed without nesting.
        let target = self.aliases.chain_end(self.pkg, target);
        if self.active.contains(&target) {
            // The alias names itself: keep its name alone.
            self.cycles += 1;
            let marker = self.mark(t, &name, scope);
            return Some(path_type(&self.qualified(&name, scope), marker));
        }
        let aliases = self.aliases;
        let holds = aliases.holds.get(&target);
        let given = type_args(t);
        if depth >= MAX_DEPTH {
            return None;
        }
        let alias = &aliases.decls[&target];
        let key = (target.clone(), self.home);
        if alias.params.is_empty() {
            if let Some(done) = aliases.built.borrow().get(&key) {
                if depth + done.depth > MAX_DEPTH {
                    return None;
                }
                self.deepest = self.deepest.max(depth + done.depth);
                self.charge(done.steps)?;
                return Some(done.built.clone());
            }
        }
        let (before, outer) = (self.steps, self.deepest);
        self.deepest = depth + 1;
        let mut args = Vec::new();
        for (i, (param, a)) in alias.params.iter().zip(&given).enumerate() {
            // An argument the alias drops is in no expansion of it.
            if holds.is_some_and(|h| h.params.contains(&i)) {
                args.push(Bound {
                    name: param.clone(),
                    built: self.build(a, scope, bound, depth + 1)?,
                });
            }
        }
        let cycles = self.cycles;
        self.active.insert(target.clone());
        let done = self.build(&target, alias.module, &args, depth + 1);
        self.active.remove(&target);
        let done = done?;
        if alias.params.is_empty() && cycles == self.cycles {
            let cached = Cached {
                built: done.clone(),
                depth: self.deepest - depth,
                steps: self.steps - before,
            };
            aliases.built.borrow_mut().insert(key, cached);
        }
        self.deepest = self.deepest.max(outer);
        Some(done)
    }

    /// `t` with its subtrees expanded. `name` is the name of a path type to
    /// be kept, rewritten as the home module reads it.
    fn copy(
        &mut self,
        t: &SyntaxNode,
        scope: usize,
        bound: &[Bound],
        depth: usize,
        name: Option<&str>,
    ) -> Option<Built> {
        let renamed = name.and_then(|n| {
            let q = self.qualified(n, scope);
            (q != n).then_some(q)
        });
        let nests = usize::from(t.kind().is_type());
        self.level += nests;
        if self.level > MAX_HEIGHT {
            return None;
        }
        let mut node = Node::default();
        for c in t.children_with_tokens() {
            match c {
                NodeOrToken::Node(n) => match &renamed {
                    Some(q) if n.kind() == K::PATH => node.child(path(q))?,
                    _ => node.child(self.build(&n, scope, bound, depth)?)?,
                },
                NodeOrToken::Token(t) => node.token(t.green().to_owned()),
            }
        }
        if let Some(marker) = name.and_then(|n| self.mark(t, n, scope)) {
            node.token(marker);
        }
        self.level -= nests;
        Some(node.finish(t.kind()))
    }

    fn charge(&mut self, steps: usize) -> Option<()> {
        self.steps += steps;
        (self.steps <= MAX_STEPS).then_some(())
    }

    /// What tells the checks that the name of the path type `t` was written
    /// in an alias target, if it was: see [`from_alias`].
    fn mark(&self, t: &SyntaxNode, name: &str, scope: usize) -> Option<GreenToken> {
        // A local alias may name a type parameter around it.
        let parameter = || {
            t.ancestors()
                .take_while(|a| a.kind() != K::SOURCE_FILE)
                .any(|a| generics(&a).iter().any(|g| g == name))
        };
        if self.active.is_empty() || name.contains('.') || parameter() {
            return None;
        }
        let kind = if scope != self.home && self.pkg.item(scope, name).is_none() {
            K::COMMENT
        } else {
            K::WHITESPACE
        };
        Some(GreenToken::new(kind.into(), ""))
    }

    /// `name`, written in module `scope`, as the home module reads it.
    fn qualified(&self, name: &str, scope: usize) -> String {
        if scope == self.home {
            return name.to_string();
        }
        if name.contains('.') {
            if let Some((m, rest)) = self.pkg.member(scope, name) {
                return format!("{}.{rest}", self.pkg.mods[m].id);
            }
        } else if self.pkg.item(scope, name).is_some() {
            return format!("{}.{name}", self.pkg.mods[scope].id);
        }
        name.to_string()
    }
}

/// A path type naming `name`, without type arguments.
fn path_type(name: &str, marker: Option<GreenToken>) -> Built {
    let mut node = Node::default();
    let child = path(name);
    node.size = child.size;
    node.children.push(NodeOrToken::Node(child.green));
    if let Some(marker) = marker {
        node.token(marker);
    }
    node.finish(K::PATH_TYPE)
}

/// The path node of the dotted `name`.
fn path(name: &str) -> Built {
    let mut node = Node::default();
    for (i, part) in name.split('.').enumerate() {
        if i > 0 {
            node.token(GreenToken::new(K::DOT.into(), "."));
        }
        node.token(GreenToken::new(K::IDENT.into(), part));
    }
    node.finish(K::PATH)
}
