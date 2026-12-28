//! Written types with their `type` aliases expanded, for the move and
//! borrow checks: whether a type carries a reference, and which kind, is
//! asked of what an alias stands for, not of its name.
//!
//! Only types that hold a borrow are rewritten. A type that holds none is
//! returned as written, so names keep their meaning everywhere else.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use mobius_syntax::{SyntaxKind as K, SyntaxNode};

use crate::modules::{Pkg, item_name};
use crate::moves::carrying;

/// Longest expansion written out. Only types that hold a borrow are
/// expanded, so a longer one is replaced by a plain reference.
const MAX_LEN: usize = 4096;
/// Deepest nesting of aliases written out; chains of plain names are
/// followed without nesting.
const MAX_DEPTH: usize = 32;
/// Most nodes visited for one expansion. An argument an alias drops leaves
/// no text behind, so the length alone does not bound the work.
const MAX_STEPS: usize = 4096;

/// What the target of an alias holds.
#[derive(Default, PartialEq)]
struct Holds {
    borrow: bool,
    /// Parameters whose argument the type holds.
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
        let mut users: HashMap<SyntaxNode, Vec<SyntaxNode>> = HashMap::new();
        for (target, alias) in &self.decls {
            for t in target.descendants().filter(|d| d.kind() == K::PATH_TYPE) {
                if let Some(next) = self.target(pkg, &t, alias.module) {
                    users.entry(next).or_default().push(target.clone());
                }
            }
        }
        let mut todo: Vec<SyntaxNode> = self.decls.keys().cloned().collect();
        while let Some(target) = todo.pop() {
            let alias = &self.decls[&target];
            let holds = self.held(pkg, &target, alias.module, &alias.params);
            if self
                .holds
                .get(&target)
                .map_or(holds != Holds::default(), |h| *h != holds)
            {
                todo.extend(users.get(&target).into_iter().flatten().cloned());
                self.holds.insert(target, holds);
            }
        }
    }

    /// The borrows `t` holds, taking `params` as open. Agrees with
    /// [`carrying`] on a type that names no alias.
    fn held(&self, pkg: &Pkg, t: &SyntaxNode, scope: usize, params: &[String]) -> Holds {
        let mut out = Holds::default();
        let mut todo = vec![t.clone()];
        while let Some(t) = todo.pop() {
            match t.kind() {
                K::REF_TYPE | K::SLICE_TYPE => out.borrow = true,
                K::FN_TYPE => {
                    out.borrow |= carrying(&t);
                    continue;
                }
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

    /// `t` with its aliases expanded when it holds a borrow; else `t`. The
    /// result of an expansion is detached from the source: its spans are not
    /// positions in any file.
    pub(crate) fn expand(&self, pkg: &Pkg, t: &SyntaxNode) -> SyntaxNode {
        if let Some(done) = self.expanded.borrow().get(t) {
            return done.clone();
        }
        let done = self.expand_new(pkg, t);
        self.expanded.borrow_mut().insert(t.clone(), done.clone());
        done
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
        // what its aliases hold.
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
        let mut writer = Writer {
            aliases: self,
            pkg,
            home: scope,
            active: HashSet::new(),
            out: String::new(),
            steps: 0,
        };
        let written = writer.write(t, scope, &HashMap::new(), 0);
        // No alias stood for anything else: keep the node in the source.
        if written.is_some() && writer.out.trim() == t.text().to_string().trim() {
            return t.clone();
        }
        written
            .and_then(|()| parse_type(&writer.out))
            .or_else(|| parse_type("&()"))
            .expect("a reference type parses")
    }
}

fn parse_type(text: &str) -> Option<SyntaxNode> {
    let parse = mobius_syntax::parse(&format!("type Expanded = {text}\n"));
    if !parse.diagnostics.is_empty() {
        return None;
    }
    let alias = child(&parse.syntax(), K::TYPE_ALIAS)?;
    // Detach, so nothing of the wrapping alias is an ancestor.
    Some(target_of(&alias)?.clone_subtree())
}

struct Writer<'a> {
    aliases: &'a Aliases,
    pkg: &'a Pkg,
    /// The module the expansion is read in.
    home: usize,
    /// Aliases being written, to stop at a cycle.
    active: HashSet<SyntaxNode>,
    out: String,
    /// Nodes visited so far.
    steps: usize,
}

impl Writer<'_> {
    fn push(&mut self, text: &str) -> Option<()> {
        self.out.push_str(text);
        (self.out.len() <= MAX_LEN).then_some(())
    }

    /// Write `t`, a node of module `scope`, with `args` for the type
    /// parameters in scope. `None` when the result would be too large.
    fn write(
        &mut self,
        t: &SyntaxNode,
        scope: usize,
        args: &HashMap<String, String>,
        depth: usize,
    ) -> Option<()> {
        self.steps += 1;
        if depth > MAX_DEPTH || self.steps > MAX_STEPS {
            return None;
        }
        if t.kind() == K::PATH_TYPE {
            return self.write_path(t, scope, args, depth);
        }
        for c in t.children_with_tokens() {
            if let Some(n) = c.as_node() {
                self.write(n, scope, args, depth)?;
            } else if let Some(t) = c.as_token() {
                self.push(t.text())?;
            }
        }
        Some(())
    }

    fn write_path(
        &mut self,
        t: &SyntaxNode,
        scope: usize,
        args: &HashMap<String, String>,
        depth: usize,
    ) -> Option<()> {
        let name = path_text(t);
        if let Some(arg) = args.get(&name) {
            return self.push(arg);
        }
        let given = type_args(t);
        let Some(target) = self.aliases.target(self.pkg, t, scope) else {
            let name = self.qualified(&name, scope);
            self.push(&name)?;
            return self.write_args(&given, scope, args, depth);
        };
        // Plain names are followed without nesting.
        let target = self.aliases.chain_end(self.pkg, target);
        let alias = &self.aliases.decls[&target];
        let holds = self.aliases.holds.get(&target);
        if holds.is_none() || self.active.contains(&target) {
            // The alias holds no borrow, or names itself: keep its name.
            let name = self.qualified(&name, scope);
            return self.push(&name);
        }
        let mut bound = HashMap::new();
        for (param, a) in alias.params.iter().zip(&given) {
            let start = self.out.len();
            self.write(a, scope, args, depth + 1)?;
            bound.insert(param.clone(), self.out.split_off(start));
        }
        let module = alias.module;
        self.active.insert(target.clone());
        self.write(&target, module, &bound, depth + 1)?;
        self.active.remove(&target);
        Some(())
    }

    fn write_args(
        &mut self,
        given: &[SyntaxNode],
        scope: usize,
        args: &HashMap<String, String>,
        depth: usize,
    ) -> Option<()> {
        if given.is_empty() {
            return Some(());
        }
        self.push("<")?;
        for (i, a) in given.iter().enumerate() {
            if i > 0 {
                self.push(", ")?;
            }
            self.write(a, scope, args, depth + 1)?;
        }
        self.push(">")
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
