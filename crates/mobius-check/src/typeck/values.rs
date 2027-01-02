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

    /// The type of a literal of the generic struct that `open` is an instance
    /// of. The values of its fields, `given`, say what its type arguments are.
    pub(super) fn solve_literal(&mut self, open: u32, given: &[(String, Ty, SyntaxNode)]) -> Ty {
        let name = self.structs[open as usize].name.clone();
        let GenericStruct { decl, params, .. } = &self.generic_structs[&name];
        let (decl, params) = (decl.clone(), params.clone());
        let param = |p: &String| self.param_id(decl.clone(), p);
        let ids: Vec<u32> = params.iter().map(param).collect();
        let args = ids.iter().map(|&p| Ty::Param(p)).collect();
        let Some(template) = self.struct_instance(&name, args) else {
            return Ty::Unknown;
        };
        let field = |c: &Self, id: u32, name: &str| {
            let mut fields = c.structs[id as usize].fields.iter();
            fields
                .find(|f| f.name == name)
                .map_or(Ty::Unknown, |f| f.ty)
        };
        let mut solved = HashMap::new();
        for (name, found, _) in given {
            self.solve(field(self, template, name), *found, &ids, &mut solved);
        }
        let args = ids
            .iter()
            .map(|p| solved.get(p).map_or(Ty::Unknown, |t| t.defaulted()));
        let Some(id) = self.struct_instance(&name, args.collect()) else {
            return Ty::Unknown;
        };
        for (name, found, value) in given {
            if self.mentions_params(field(self, template, name), &ids) {
                let want = field(self, id, name);
                self.expect_argument(&(want, None, false), *found, value);
            }
        }
        match Ty::Struct(id) {
            t if self.is_known(t) => t,
            _ => Ty::Unknown,
        }
    }

    /// Note what the parameters `ids` in `want` stand for when `found` has
    /// that type. A type goes before the default of a literal.
    fn solve(&self, want: Ty, found: Ty, ids: &[u32], solved: &mut HashMap<u32, Ty>) {
        let parts = |t: Ty| -> Option<Vec<Ty>> {
            Some(match t {
                Ty::List(l) => vec![self.element(l)],
                Ty::Map(m) => <[Ty; 2]>::from(self.entry(m)).to_vec(),
                Ty::Struct(s) => self.structs[s as usize].args.clone(),
                Ty::Enum(e) => self.enums[e as usize].generic.clone()?.1,
                _ => return None,
            })
        };
        match want {
            Ty::Param(p) if ids.contains(&p) => {
                let known = |t: &Ty| *t != Ty::IntLit && self.is_known(*t);
                let open = !solved.get(&p).is_some_and(known);
                if open && !matches!(found, Ty::Unknown | Ty::Ref(_) | Ty::Never) {
                    solved.insert(p, found);
                }
            }
            _ if std::mem::discriminant(&want) == std::mem::discriminant(&found) => {
                let both = parts(want).zip(parts(found)).into_iter();
                for (want, found) in both.flat_map(|(a, b)| a.into_iter().zip(b)) {
                    self.solve(want, found, ids, solved);
                }
            }
            _ => {}
        }
    }

    /// Whether the literal `value` of a generic struct, checked without the
    /// expected type, fits its instance `id` with the literals in it.
    pub(super) fn struct_literal_fits(&self, id: u32, value: &SyntaxNode) -> bool {
        let Ty::Struct(built) = self.value_type(value) else {
            return false;
        };
        let generic = self.instance_of.get(&id);
        let fields = &self.structs[id as usize].fields;
        generic.is_some()
            && generic == self.instance_of.get(&built)
            && value
                .children()
                .filter(|c| c.kind() != K::PATH_EXPR)
                .all(|c| {
                    let name = first_token(&c, K::IDENT).filter(|_| c.kind() == K::FIELD_INIT);
                    let field = name.and_then(|n| fields.iter().find(|f| f.name == n.text()));
                    let given = c.children().find(|x| is_expr(x.kind()));
                    field
                        .zip(given)
                        .is_some_and(|(f, v)| self.literal_branch_fits(f.ty, &v))
                })
    }
}
