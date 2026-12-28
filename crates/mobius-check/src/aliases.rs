//! Written types with their `type` aliases expanded, for the move and
//! borrow checks: whether a type carries a reference, and which kind, is
//! asked of what an alias stands for, not of its name.
//!
//! An expansion is a new syntax tree, built from the nodes of the written
//! type and of the alias targets. Only types that mention a borrow are
//! rewritten. A type that mentions none is returned as written, so names
//! keep their meaning everywhere else.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use mobius_diagnostics::{Diagnostic, Span};
use mobius_syntax::{SyntaxKind as K, SyntaxNode};
use rowan::{GreenNode, GreenToken, NodeOrToken};

use crate::modules::{Pkg, item_name};
use crate::moves::carrying;

/// Most nodes in one expansion (E0312).
const MAX_NODES: usize = 1 << 15;
/// Deepest tree an expansion may make: the parser's own limit on written
/// types, so the checks can walk it (E0312).
const MAX_HEIGHT: usize = 128;
/// Deepest nesting of aliases inside aliases (E0312); chains of plain
/// names are followed without nesting.
const MAX_DEPTH: usize = 128;

/// What the target of an alias mentions.
#[derive(Default, PartialEq)]
struct Holds {
    borrow: bool,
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
    built: RefCell<HashMap<(SyntaxNode, usize), Built>>,
    /// Written types too large to expand, by module.
    too_large: RefCell<Vec<(usize, Span)>>,
}

fn is_type(k: K) -> bool {
    matches!(
        k,
        K::PATH_TYPE
            | K::REF_TYPE
            | K::SLICE_TYPE
            | K::ARRAY_TYPE
            | K::TUPLE_TYPE
            | K::FN_TYPE
            | K::ERROR_UNION_TYPE
    )
}

fn child(n: &SyntaxNode, kind: K) -> Option<SyntaxNode> {
    n.children().find(|c| c.kind() == kind)
}

fn target_of(alias: &SyntaxNode) -> Option<SyntaxNode> {
    alias.children().find(|c| is_type(c.kind()))
}

fn generics(n: &SyntaxNode) -> Vec<String> {
    child(n, K::GENERIC_PARAMS)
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

fn type_args(t: &SyntaxNode) -> Vec<SyntaxNode> {
    child(t, K::GENERIC_ARGS)
        .into_iter()
        .flat_map(|g| g.children())
        .filter(|c| is_type(c.kind()))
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
        out
    }

    /// The target of the alias the path type `t`, in module `scope`, names.
    fn target(&self, pkg: &Pkg, t: &SyntaxNode, scope: usize) -> Option<SyntaxNode> {
        let written = path_text(t);
        if let Some((head, name)) = written.split_once('.') {
            let &module = pkg.mods[scope].aliases.get(head)?;
            return self.items[module].get(name).cloned();
        }
        // Most names are no alias at all: say so before looking around.
        if !self.items[scope].contains_key(&written) && !self.local_names.contains(&written) {
            return None;
        }
        // A type parameter or a local declaration hides the module's. The
        // root has no type parameters, and scanning it at every step of an
        // alias chain is quadratic.
        for a in t.ancestors().take_while(|a| a.kind() != K::SOURCE_FILE) {
            if generics(&a).contains(&written) {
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
        self.items[scope].get(&written).cloned()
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

    /// The borrows `t` mentions, taking `params` as open: also those in the
    /// signature of an `escaping fn`, which holds none itself.
    fn held(&self, pkg: &Pkg, t: &SyntaxNode, scope: usize, params: &[String]) -> Holds {
        let mut out = Holds::default();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match t.kind() {
                K::REF_TYPE | K::SLICE_TYPE => out.borrow = true,
                K::FN_TYPE => out.borrow |= carrying(&t),
                K::PATH_TYPE => {
                    let head = path_text(&t);
                    out.borrow |= head == "str" || head == "Iter";
                    if let Some(i) = params.iter().position(|p| *p == head) {
                        out.params.insert(i);
                    } else if let Some(target) = self.target(pkg, &t, scope) {
                        // Only the arguments the alias holds count.
                        let Some(held) = self.holds.get(&target) else {
                            continue;
                        };
                        out.borrow |= held.borrow;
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
                _ => {}
            }
            todo.extend(t.children());
        }
        out
    }

    /// `t` with its aliases expanded when it mentions a borrow; else `t`.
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
        spans
            .into_iter()
            .map(|span| {
                Diagnostic::error("E0312", "type alias expands to too large a type", span)
                    .with_note(format!(
                        "written out, a type may have at most {MAX_NODES} parts, {MAX_HEIGHT} levels and {MAX_DEPTH} nested aliases; name a struct instead (spec §4.7)"
                    ))
            })
            .collect()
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
        // Written as it is, `t` may already say it holds a borrow; else ask
        // what its aliases mention.
        if !carrying(t) && !self.held(pkg, t, scope, &[]).borrow {
            return t.clone();
        }
        let named = t
            .descendants()
            .filter(|d| d.kind() == K::PATH_TYPE)
            .any(|d| self.target(pkg, &d, scope).is_some());
        if !named {
            return t.clone();
        }
        let mut builder = Builder {
            aliases: self,
            pkg,
            home: scope,
            active: HashSet::new(),
            cycles: 0,
        };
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
        // A root of its own: expansions share subtrees, and each must still
        // lead back to its own written type.
        let root = GreenNode::new(
            built.green.kind(),
            built.green.children().map(|c| c.to_owned()),
        );
        SyntaxNode::new_root(root)
    }
}

/// An expanded subtree, with its size in nodes and its height.
#[derive(Clone)]
struct Built {
    green: GreenNode,
    size: usize,
    height: usize,
}

/// A type parameter of the alias being expanded, and its argument.
struct Bound {
    name: String,
    built: Built,
    borrow: bool,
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

    fn finish(self, kind: rowan::SyntaxKind) -> Built {
        Built {
            green: GreenNode::new(kind, self.children),
            size: self.size + 1,
            height: self.height + 1,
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
}

impl Builder<'_> {
    /// Expand `t`, a node of module `scope`, with `bound` for the type
    /// parameters in scope. `None` when the result would be too large.
    fn build(
        &mut self,
        t: &SyntaxNode,
        scope: usize,
        bound: &[Bound],
        depth: usize,
    ) -> Option<Built> {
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
            return Some(self.path_type(&self.qualified(&name, scope)));
        }
        let holds = self.aliases.holds.get(&target);
        let given = type_args(t);
        let mentions = |a: &SyntaxNode| self.mentions(a, scope, bound);
        if !holds.is_some_and(|h| h.borrow) && !given.iter().any(mentions) {
            // Nothing to read through: keep the name and its arguments.
            return self.copy(t, scope, bound, depth, Some(&name));
        }
        if depth >= MAX_DEPTH {
            return None;
        }
        let alias = &self.aliases.decls[&target];
        let key = (target.clone(), self.home);
        if alias.params.is_empty() {
            if let Some(done) = self.aliases.built.borrow().get(&key) {
                return Some(done.clone());
            }
        }
        let mut args = Vec::new();
        for (i, (param, a)) in alias.params.iter().zip(&given).enumerate() {
            // An argument the alias drops is in no expansion of it.
            if holds.is_some_and(|h| h.params.contains(&i)) {
                args.push(Bound {
                    name: param.clone(),
                    built: self.build(a, scope, bound, depth + 1)?,
                    borrow: self.mentions(a, scope, bound),
                });
            }
        }
        let cycles = self.cycles;
        self.active.insert(target.clone());
        let done = self.build(&target, alias.module, &args, depth + 1);
        self.active.remove(&target);
        let done = done?;
        if alias.params.is_empty() && cycles == self.cycles {
            self.aliases.built.borrow_mut().insert(key, done.clone());
        }
        Some(done)
    }

    /// Whether the argument `a`, written where `bound` is, mentions a borrow.
    fn mentions(&self, a: &SyntaxNode, scope: usize, bound: &[Bound]) -> bool {
        let names: Vec<String> = bound.iter().map(|b| b.name.clone()).collect();
        let held = self.aliases.held(self.pkg, a, scope, &names);
        carrying(a) || held.borrow || held.params.iter().any(|&i| bound[i].borrow)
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
        Some(node.finish(t.green().kind()))
    }

    fn path_type(&self, name: &str) -> Built {
        let child = path(name);
        Built {
            green: GreenNode::new(K::PATH_TYPE.into(), [NodeOrToken::Node(child.green)]),
            size: child.size + 1,
            height: child.height + 1,
        }
    }

    /// `name`, written in module `scope`, as the home module reads it.
    fn qualified(&self, name: &str, scope: usize) -> String {
        if scope == self.home {
            return name.to_string();
        }
        if let Some((head, rest)) = name.split_once('.') {
            if let Some(&m) = self.pkg.mods[scope].aliases.get(head) {
                return format!("{}.{rest}", self.pkg.mods[m].id);
            }
        } else if self.pkg.item(scope, name).is_some() {
            return format!("{}.{name}", self.pkg.mods[scope].id);
        }
        name.to_string()
    }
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
    node.finish(K::PATH.into())
}
