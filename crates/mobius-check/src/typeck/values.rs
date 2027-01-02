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

    /// The instance of the generic struct `id` with its own parameters as
    /// arguments, and these.
    pub(super) fn struct_template(&mut self, id: u32) -> Option<(u32, Vec<u32>)> {
        let name = self.structs[id as usize].name.clone();
        let GenericStruct { decl, params, .. } = &self.generic_structs[&name];
        let (decl, params) = (decl.clone(), params.clone());
        let param = |p: &String| self.param_id(decl.clone(), p);
        let ids: Vec<u32> = params.iter().map(param).collect();
        let args = ids.iter().map(|&p| Ty::Param(p)).collect();
        Some((self.struct_instance(&name, args)?, ids))
    }

    /// The type of a literal of the generic struct `id`. The values of its
    /// fields, `given` with the type of the field, say what the parameters
    /// `ids` are. It has none when a number in them, or a function that never
    /// returns, could still take another type from a value beside it.
    pub(super) fn solve_literal(
        &mut self,
        id: u32,
        ids: &[u32],
        given: &[(Ty, Ty, SyntaxNode)],
    ) -> Ty {
        if given.iter().any(|(_, t, v)| self.may_change(*t, v)) {
            return Ty::Unknown;
        }
        let mut solved = HashMap::new();
        // References, for a parameter that no other value gives.
        let mut references = HashMap::new();
        for (i, (field, found, value)) in given.iter().enumerate() {
            self.solve(*field, *found, ids, &mut solved, &mut references);
            // The others may fit this one only as written, as `Some(1 as u8)`
            // fits an `Option<E!u8>`.
            let Ty::Param(p) = field else { continue };
            if matches!(found, Ty::Ref(_)) {
                continue;
            }
            let Some(known) = solved.get_mut(p).filter(|t| **t != *found) else {
                continue;
            };
            let mut earlier = given[..i].iter().filter(|(f, ..)| f == field);
            if !self.argument_fits(*known, *found, value)
                && earlier.all(|(_, t, v)| self.argument_fits(*found, *t, v))
            {
                *known = *found;
            }
        }
        // The instance keeps no reference, so a literal with only references
        // for a parameter has no type, but they are still compared.
        for (p, t) in references {
            solved.entry(p).or_insert(t);
        }
        let blank = ids
            .iter()
            .map(|&p| (p, solved.get(&p).copied().unwrap_or(Ty::Unknown)));
        let types: HashMap<u32, Ty> = blank.collect();
        for (field, found, value) in given {
            let want = self.subst(*field, ids, &types);
            self.expect_argument(&(want, None, false), *found, value);
        }
        let name = self.structs[id as usize].name.clone();
        let args = ids.iter().map(|p| types[p]).collect();
        match self.struct_instance(&name, args).map(Ty::Struct) {
            Some(t) if self.is_known(t) => t,
            _ => Ty::Unknown,
        }
    }

    /// Whether the type `t` of `value` is only the default of a number in it,
    /// or that of a function that never returns.
    pub(super) fn may_change(&self, t: Ty, value: &SyntaxNode) -> bool {
        let number =
            |t: NodeOrToken<_, mobius_syntax::SyntaxToken>| matches!(t.kind(), K::INT | K::FLOAT);
        let (holds_number, never) = self.holds_default(t);
        never || holds_number && value.descendants_with_tokens().any(number)
    }

    /// Compare the slots of the tuple `want` that hold a capability with those
    /// of `value`, as far as it is known to be a tuple (§10).
    pub(super) fn expect_capabilities(&mut self, want: IteratorItem, value: &SyntaxNode) {
        let mut values = Vec::new();
        tails(value, &mut values);
        for value in values {
            let value = Self::ungroup_expr(&value);
            let found = self.value_type(&value);
            match want {
                IteratorItem::Value(ty, None) if self.holds_authority(ty) => {
                    self.expect(ty, found, &value);
                }
                IteratorItem::Tuple(id, None) if value.kind() == K::TUPLE_EXPR => {
                    let slots: Vec<_> = self.slots(id).collect();
                    let items = value.children().filter(|c| is_expr(c.kind()));
                    for (slot, item) in slots.into_iter().zip(items) {
                        self.expect_capabilities(slot, &item);
                    }
                }
                _ => {
                    let found = self.expression_item(&value, found);
                    if let Some(found) = found.filter(|&f| !self.gives_capabilities(want, f)) {
                        let (want, found) = (self.item_type(want), self.item_type(found));
                        self.type_mismatch(want, found, &value);
                    }
                }
            }
        }
    }

    /// Whether the slots of `want` that hold a capability fit those of `found`.
    fn gives_capabilities(&self, want: IteratorItem, found: IteratorItem) -> bool {
        match (want, found) {
            (IteratorItem::Tuple(want, None), IteratorItem::Tuple(found, _)) => (self.slots(want))
                .zip(self.slots(found))
                .all(|(want, found)| self.gives_capabilities(want, found)),
            (IteratorItem::Value(want, None), IteratorItem::Value(found, _)) => {
                !self.holds_authority(want) || found != Ty::Unknown && self.fits(want, found)
            }
            _ => true,
        }
    }

    /// Note what the parameters `ids` in `want` stand for where a value of
    /// type `found` is. A value without a type says nothing, and references
    /// are noted apart.
    fn solve(
        &self,
        want: Ty,
        found: Ty,
        ids: &[u32],
        solved: &mut HashMap<u32, Ty>,
        references: &mut HashMap<u32, Ty>,
    ) {
        let parts = |t: Ty| -> Option<Vec<Ty>> {
            Some(match t {
                Ty::List(l) => vec![self.element(l)],
                Ty::Map(m) => <[Ty; 2]>::from(self.entry(m)).to_vec(),
                Ty::Struct(s) => self.structs[s as usize].args.clone(),
                Ty::Enum(e) => self.enums[e as usize].generic.clone()?.1,
                Ty::Func(f) => {
                    let f = &self.fn_tys[f as usize];
                    f.params.iter().copied().chain([f.ret]).collect()
                }
                _ => return None,
            })
        };
        match want {
            Ty::Param(p) if ids.contains(&p) => {
                if self.fully_known(found) {
                    let map = match found {
                        Ty::Ref(_) => references,
                        _ => solved,
                    };
                    let known = map.entry(p).or_insert(found);
                    // The others fit the widest, as `u8` fits `E!u8`.
                    if self.fits(found, *known) {
                        *known = found;
                    }
                }
            }
            _ if std::mem::discriminant(&want) == std::mem::discriminant(&found) => {
                let both = parts(want).zip(parts(found)).into_iter();
                for (want, found) in both.flat_map(|(a, b)| a.into_iter().zip(b)) {
                    self.solve(want, found, ids, solved, references);
                }
            }
            _ => {}
        }
    }
}
