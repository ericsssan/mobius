//! Find cycles in the types stored by value in aggregates (spec §4.5).

use std::collections::{HashMap, HashSet};

use mobius_diagnostics::Diagnostic;
use mobius_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken};

use crate::modules::{Pkg, item_name, vis_of};
use crate::typeck::{child, is_type, own_generics, path_idents, tspan};

struct Declaration {
    module: usize,
    name: SyntaxToken,
    node: SyntaxNode,
    params: Vec<String>,
    stored: Vec<SyntaxNode>,
}

fn fields(decl: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> + use<> {
    child(decl, K::FIELD_LIST)
        .into_iter()
        .flat_map(|list| list.children())
        .filter_map(|field| field.children().find(|ty| is_type(ty.kind())))
}

pub(super) fn check(pkg: &Pkg) -> Vec<Vec<Diagnostic>> {
    let mut names = vec![HashMap::new(); pkg.mods.len()];
    let mut declarations = Vec::new();
    for (module, info) in pkg.mods.iter().enumerate() {
        for node in info.root.children() {
            let Some(name) = item_name(&node) else {
                continue;
            };
            if names[module].contains_key(name.text()) {
                continue;
            }
            let stored = match node.kind() {
                K::STRUCT_DECL => fields(&node).collect(),
                K::ENUM_DECL | K::ERROR_DECL => child(&node, K::CASE_LIST)
                    .into_iter()
                    .flat_map(|list| list.children())
                    .flat_map(|case| fields(&case))
                    .collect(),
                K::TYPE_ALIAS => node.children().filter(|ty| is_type(ty.kind())).collect(),
                _ => Vec::new(),
            };
            names[module].insert(name.text().to_owned(), declarations.len());
            declarations.push(Declaration {
                module,
                name,
                params: own_generics(&node),
                node,
                stored,
            });
        }
    }

    // A generic argument is embedded only if the declaration stores its
    // parameter by value. Solve that property before looking for cycles, without
    // creating instances (whose arguments may grow indefinitely).
    let count = declarations.len();
    let mut embedded = vec![HashSet::new(); count];
    let mut deps = vec![HashSet::new(); count];
    let mut users = vec![HashSet::new(); count];
    let mut pending: Vec<_> = (0..count).collect();
    let mut queued = vec![true; count];
    while let Some(i) = pending.pop() {
        queued[i] = false;
        let decl = &declarations[i];
        let mut params = HashSet::new();
        let mut types = decl.stored.clone();
        while let Some(ty) = types.pop() {
            match ty.kind() {
                K::ARRAY_TYPE | K::TUPLE_TYPE | K::ERROR_UNION_TYPE => {
                    types.extend(ty.children().filter(|t| is_type(t.kind())));
                }
                K::PATH_TYPE => {
                    let parts = path_idents(&ty);
                    let (module, name) = match parts.as_slice() {
                        [name] => {
                            if let Some(p) = decl.params.iter().position(|p| p == name.text()) {
                                params.insert(p);
                                continue;
                            }
                            (decl.module, name.text())
                        }
                        [alias, member] => {
                            let Some(&module) = pkg.mods[decl.module].aliases.get(alias.text())
                            else {
                                continue;
                            };
                            (module, member.text())
                        }
                        _ => continue,
                    };
                    let args: Vec<_> = child(&ty, K::GENERIC_ARGS)
                        .into_iter()
                        .flat_map(|list| list.children())
                        .filter(|t| is_type(t.kind()))
                        .collect();
                    if let Some(&target) = names[module].get(name) {
                        let target_decl = &declarations[target];
                        if args.len() != target_decl.params.len()
                            || !pkg.visible(decl.module, module, vis_of(&target_decl.node))
                        {
                            continue;
                        }
                        deps[i].insert(target);
                        users[target].insert(i);
                        types.extend(
                            args.into_iter().enumerate().filter_map(|(p, arg)| {
                                embedded[target].contains(&p).then_some(arg)
                            }),
                        );
                    } else if matches!(parts.as_slice(), [_]) && name == "Option" && args.len() == 1
                    {
                        // The prelude tagged union stores its payload inline.
                        types.extend(args);
                    }
                }
                // Collections, borrows, dynamic objects and function types do
                // not embed a type named in their arguments or signatures.
                _ => {}
            }
        }
        if embedded[i] != params {
            embedded[i] = params;
            for &user in &users[i] {
                if !std::mem::replace(&mut queued[user], true) {
                    pending.push(user);
                }
            }
        }
    }

    let mut diagnostics = vec![Vec::new(); pkg.mods.len()];
    for i in cyclic_declarations(&deps, &users) {
        let decl = &declarations[i];
        let kind = match decl.node.kind() {
            K::STRUCT_DECL => "struct",
            K::ENUM_DECL => "enum",
            K::ERROR_DECL => "error set",
            _ => continue,
        };
        diagnostics[decl.module].push(
            Diagnostic::error(
                "E0313",
                format!("{kind} `{}` contains itself by value", decl.name.text()),
                tspan(&decl.name),
            )
            .with_note(
                "use an owned collection such as `List` to store recursive values (spec §4.5)",
            ),
        );
    }
    diagnostics
}

/// Visit strongly connected components with two iterative DFS passes, so
/// even long chains of types need no recursion on the compiler's stack.
fn cyclic_declarations(deps: &[HashSet<usize>], users: &[HashSet<usize>]) -> Vec<usize> {
    let mut finished = Vec::new();
    let mut seen = vec![false; deps.len()];
    for root in 0..deps.len() {
        let mut stack = vec![(root, false)];
        while let Some((i, leaving)) = stack.pop() {
            if leaving {
                finished.push(i);
            } else if !std::mem::replace(&mut seen[i], true) {
                stack.push((i, true));
                stack.extend(deps[i].iter().map(|&next| (next, false)));
            }
        }
    }

    let mut cycles = Vec::new();
    seen.fill(false);
    for root in finished.into_iter().rev() {
        let mut stack = vec![root];
        let mut component = Vec::new();
        while let Some(i) = stack.pop() {
            if !std::mem::replace(&mut seen[i], true) {
                component.push(i);
                stack.extend(users[i].iter().copied());
            }
        }
        if component.len() > 1 || deps[root].contains(&root) {
            cycles.extend(component);
        }
    }
    cycles
}
