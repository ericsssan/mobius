//! The types of values that declarations give: cases, calls of methods and
//! literals of generic structs.

use super::*;

impl Checker<'_> {
    /// A call, with the type of the case it makes or of the method it names
    /// where `call` gives it none.
    pub(super) fn typed_call(&mut self, e: &SyntaxNode, expected: Ty) -> Ty {
        let before = self.diags.len();
        let t = self.call(e, expected);
        if t != Ty::Unknown || self.errors_since(before) {
            return t;
        }
        let callee = e.children().find(|c| is_expr(c.kind()));
        let case = callee.map(|c| Self::ungroup_expr(&c)).and_then(|c| {
            let recv = c.children().find(|c| is_expr(c.kind()))?;
            let name = first_token(&c, K::IDENT).filter(|_| c.kind() == K::FIELD_EXPR)?;
            self.named_case(&recv, name.text())
        });
        if let Some((id, _)) = case {
            return Ty::Enum(id);
        }
        let result = self.declared_results.get(&span(e)).copied();
        // The error set of `!T` need not be known.
        let value = |t: Ty| match t {
            Ty::Union(u) => self.unions[u as usize].ok,
            t => t,
        };
        (result.filter(|&t| self.is_known(value(t)))).unwrap_or(Ty::Unknown)
    }

    /// The instance of a generic struct that a literal headed by `path` makes:
    /// with the arguments written there, else those of `want`, else open ones.
    pub(super) fn generic_literal(&mut self, path: &SyntaxNode, want: Ty) -> Option<u32> {
        let written = self.applied_name(path)?;
        let root = written.split('.').next().unwrap_or(&written);
        if self.lookup(root).is_some() {
            return None;
        }
        let args = child(path, K::GENERIC_ARGS);
        let named = self.canon(&written);
        let name = match self.generic_structs.contains_key(&named) {
            true => named,
            // The arguments written for an alias need not be those of its target.
            false if args.is_some() => return None,
            false => self.alias_head(path, &written)?,
        };
        let count = self.generic_structs.get(&name)?.params.len();
        let given = match (args, want) {
            (Some(args), _) => {
                let args: Vec<_> = args.children().filter(|c| c.kind().is_type()).collect();
                let lower = |c: &mut Self| args.iter().map(|a| c.lower(a)).collect();
                self.with_discarded_diagnostics(lower).0
            }
            (None, Ty::Struct(id)) if self.instance_of.get(&id) == Some(&name) => return Some(id),
            _ => vec![Ty::Unknown; count],
        };
        self.struct_instance(&name, given)
    }

    /// The instance of the generic struct that `id` is one of, and of the
    /// generic enum `g`, with their own parameters as arguments.
    pub(super) fn struct_template(&mut self, id: u32) -> Option<(u32, Vec<u32>)> {
        let name = self.structs[id as usize].name.clone();
        let GenericStruct { decl, params, .. } = self.generic_structs.get(&name)?;
        let (decl, params) = (decl.clone(), params.clone());
        let ids = self.own_params(&decl, &params);
        let args = ids.iter().map(|&p| Ty::Param(p)).collect();
        Some((self.struct_instance(&name, args)?, ids))
    }

    pub(super) fn enum_template(&mut self, g: u32) -> Option<(u32, Vec<u32>)> {
        let def = &self.generics[g as usize];
        let (decl, params) = (def.decl.clone(), def.params.clone());
        let ids = self.own_params(&decl, &params);
        let args = ids.iter().map(|&p| Ty::Param(p)).collect();
        Some((self.instantiate(g, args)?, ids))
    }

    fn own_params(&mut self, decl: &SyntaxNode, names: &[String]) -> Vec<u32> {
        let id = |name: &String| self.param_id(decl.clone(), name);
        names.iter().map(id).collect()
    }
}
