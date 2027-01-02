//! Values whose numbers nothing has given a type yet, and the types that such
//! values and generic literals take from what is beside and inside them.

use super::*;

#[cfg(test)]
thread_local! {
    /// A table of `recorded` that `retype` leaves out.
    pub(crate) static FORGOTTEN: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}

/// A value with open numbers: it is an `i64` value until `settle` says
/// otherwise. Kept under its span, which no other value of a function has.
pub(super) struct Open {
    /// Its type, with `IntLit` for each open number.
    ty: Ty,
    node: SyntaxNode,
    parts: Vec<(Part, SyntaxNode)>,
}

/// Where a value is in the one that holds it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    /// A branch: it is the whole value.
    Same,
    Item,
    /// What a lambda returns.
    Result,
    /// Field `.1` of a struct, or of case `.0` of an enum.
    Field(usize, usize),
}

/// A value given to a generic literal or case, with its type if it is known
/// before the value is looked at.
pub(super) type Given = (Part, Option<Ty>, SyntaxNode);

/// What the values of a generic literal say about its parameters.
#[derive(Default)]
struct Solved {
    types: HashMap<u32, Ty>,
    /// The value that gave the type first.
    from: HashMap<u32, SyntaxNode>,
    /// The parameters that a value of unknown type stands for.
    unknown: HashSet<u32>,
}

impl Checker<'_> {
    /// The types that `t` is written with, if it is a type that can hold an
    /// open number or a parameter in them.
    fn arguments(&self, t: Ty) -> Option<Vec<Ty>> {
        Some(match t {
            Ty::List(l) => vec![self.composites.elems[l]],
            Ty::Map(m) => <[Ty; 2]>::from(self.composites.maps[m]).to_vec(),
            Ty::Tuple(id) => self.composites.tuples[id].to_vec(),
            Ty::Struct(s) => self.structs[s as usize].args.clone(),
            Ty::Enum(e) => self.enums[e as usize].generic.clone()?.1,
            Ty::Func(f) => {
                let f = &self.fn_tys[f as usize];
                f.params.iter().copied().chain([f.ret]).collect()
            }
            _ => return None,
        })
    }

    /// `t` with other types in the places of `arguments`.
    fn with_arguments(&mut self, t: Ty, mut args: Vec<Ty>) -> Option<Ty> {
        Some(match t {
            Ty::List(_) => Ty::List(self.composites.elems.id(args[0])),
            Ty::Map(_) => Ty::Map(self.composites.maps.id((args[0], args[1]))),
            Ty::Tuple(_) => Ty::Tuple(self.tuple_type(args)),
            Ty::Struct(s) => {
                let name = self.structs[s as usize].name.clone();
                Ty::Struct(self.struct_instance(&name, args)?)
            }
            Ty::Enum(e) => {
                let generic = self.enums[e as usize].generic.as_ref()?.0;
                Ty::Enum(self.instantiate(generic, args)?)
            }
            Ty::Func(f) => {
                let mut def = self.fn_tys[f as usize].clone();
                let changed = def.params.iter().zip(&args).map(|(was, now)| was != now);
                let changed: Vec<_> = changed.collect();
                for ((item, &now), changed) in def.items.iter_mut().zip(&args).zip(changed) {
                    if let (Some(IteratorItem::Value(ty, _)), true) = (item, changed) {
                        *ty = now;
                    }
                }
                def.ret = args.pop()?;
                def.params = args;
                self.fn_id(def)
            }
            _ => return None,
        })
    }

    /// Whether `a` and `b` are one type but for what they are written with.
    fn same_head(&self, a: Ty, b: Ty) -> bool {
        match (a, b) {
            (Ty::Struct(a), Ty::Struct(b)) => {
                let name = self.instance_of.get(&a);
                a == b || name.is_some() && name == self.instance_of.get(&b)
            }
            (Ty::Enum(a), Ty::Enum(b)) => {
                let generic = |e: u32| self.enums[e as usize].generic.as_ref().map(|g| g.0);
                a == b || generic(a).is_some() && generic(a) == generic(b)
            }
            (Ty::List(_), Ty::List(_)) | (Ty::Map(_), Ty::Map(_)) => true,
            (Ty::Tuple(_), Ty::Tuple(_)) | (Ty::Func(_), Ty::Func(_)) => {
                self.arguments(a).map(|x| x.len()) == self.arguments(b).map(|x| x.len())
            }
            _ => false,
        }
    }

    /// The one type that `a` and `b` are when the open numbers of each take the
    /// type beside them. Nothing else is made equal. A part that is unknown or
    /// never there says nothing.
    pub(super) fn unite(&mut self, a: Ty, b: Ty) -> Option<Ty> {
        match (a, b) {
            _ if a == b => Some(a),
            (Ty::Unknown | Ty::Never, t) | (t, Ty::Unknown | Ty::Never) => Some(t),
            (Ty::IntLit, t) | (t, Ty::IntLit) => (t.is_int()
                || matches!(t, Ty::Distinct(..)) && self.fits(t, Ty::IntLit))
            .then_some(t),
            _ if self.same_head(a, b) => {
                let both = self.arguments(a)?.into_iter().zip(self.arguments(b)?);
                let both: Vec<_> = both.collect();
                let args: Option<Vec<_>> =
                    both.into_iter().map(|(a, b)| self.unite(a, b)).collect();
                let args = args?;
                let all = self.with_arguments(a, args.clone())?;
                // Functions also differ in how they take and give their values.
                if matches!(a, Ty::Func(_)) {
                    let other = self.with_arguments(b, args)?;
                    return (self.fits(all, other) && self.fits(other, all)).then_some(all);
                }
                Some(all)
            }
            _ => None,
        }
    }

    /// `t` with `i64` for each open number.
    pub(super) fn settled(&mut self, t: Ty) -> Ty {
        if t == Ty::IntLit || !self.has_open(t) {
            return t.defaulted();
        }
        let Some(args) = self.arguments(t) else {
            return t;
        };
        let args = args.into_iter().map(|t| self.settled(t)).collect();
        self.with_arguments(t, args).unwrap_or(t)
    }

    /// The type of the value `e`, found to be `t`, with its open numbers open.
    pub(super) fn open_type(&mut self, e: &SyntaxNode, t: Ty) -> Ty {
        let e = Self::inner_value(e);
        if let Some(open) = self.open.get(&span(&e)) {
            return open.ty;
        }
        if e.kind() == K::TUPLE_EXPR && t.is_opaque() {
            let items: Vec<_> = e.children().filter(|c| is_expr(c.kind())).collect();
            let slots = (items.iter())
                .map(|c| {
                    let t = self.value_type(c);
                    self.open_type(c, t)
                })
                .collect();
            return Ty::Tuple(self.tuple_type(slots));
        }
        match self.expression_item(&e, t) {
            Some(item @ IteratorItem::Tuple(..)) if t.is_opaque() => self.item_type(item),
            _ => t,
        }
    }

    /// The value in brackets, or the last one of a block.
    pub(super) fn inner_value(e: &SyntaxNode) -> SyntaxNode {
        let mut at = Self::ungroup_expr(e);
        while at.kind() == K::BLOCK {
            let last = at.children().last().and_then(|s| {
                if s.kind() == K::EXPR_STMT {
                    s.children().find(|c| is_expr(c.kind()))
                } else {
                    Some(s).filter(|s| is_expr(s.kind()))
                }
            });
            let Some(last) = last else { break };
            at = Self::ungroup_expr(&last);
        }
        at
    }

    /// The type that the value `e` has for now, when `ty` is its type with its
    /// open numbers open.
    pub(super) fn note_open(
        &mut self,
        e: &SyntaxNode,
        ty: Ty,
        parts: Vec<(Part, SyntaxNode)>,
    ) -> Ty {
        let node = Self::inner_value(e);
        if ty == Ty::IntLit || !self.has_open(ty) {
            self.open.remove(&span(&node));
            return ty;
        }
        self.open.insert(span(&node), Open { ty, node, parts });
        self.settled(ty)
    }

    /// Whether the open numbers of `e` can make it a value of type `want`, also
    /// behind a borrow that is written there.
    pub(super) fn takes(&mut self, want: Ty, e: &SyntaxNode) -> bool {
        let e = Self::inner_value(e);
        if let Some(operand) = borrowed_operand(&e) {
            return self.takes(self.deref_ty(want), &operand);
        }
        if let Some(open) = self.open.get(&span(&e)).map(|open| open.ty) {
            let want = self.without_union(want, open);
            return self.unite(want, open) == Some(want);
        }
        let mut values = Vec::new();
        tails(&e, &mut values);
        // A branch that never returns has no value to compare.
        values.retain(|v| !self.never_exprs.contains(&span(v)));
        values != [e] && !values.is_empty() && values.iter().all(|v| self.takes(want, v))
    }

    /// `want`, or its success type where a value of type `found` is no union.
    fn without_union(&self, want: Ty, found: Ty) -> Ty {
        match want {
            Ty::Union(u) if !matches!(found, Ty::Union(_)) => self.unions[u as usize].ok,
            _ => want,
        }
    }

    /// Give the open numbers in `e` the types they have in `want`, in all that
    /// is recorded about it, and check their range again.
    pub(super) fn settle(&mut self, want: Ty, e: &SyntaxNode) {
        let inner = Self::inner_value(e);
        if let Some(operand) = borrowed_operand(&inner) {
            let pointee = self.deref_ty(want);
            let mutable = ref_access(&inner) == Some(BorrowAccess::Exclusive);
            let whole = self.reference(mutable, pointee);
            self.retype(whole, e, &inner);
            return self.settle(pointee, &operand);
        }
        let was = self.value_type(&inner);
        let open = self.open.get_mut(&span(&inner)).map(|open| {
            let parts = std::mem::take(&mut open.parts);
            (std::mem::replace(&mut open.ty, want), parts)
        });
        if let Some((ty, parts)) = open {
            let want = self.without_union(want, ty);
            if let Some(open) = self.open.get_mut(&span(&inner)) {
                open.ty = want;
            }
            for (part, value) in parts {
                let want = self.part_type(want, part);
                self.settle(want, &value);
            }
            self.retype(want, e, &inner);
        } else if inner.kind() == K::TUPLE_EXPR {
            let slots = self.arguments(want).unwrap_or_default();
            let items: Vec<_> = inner.children().filter(|c| is_expr(c.kind())).collect();
            for (slot, item) in slots.into_iter().zip(&items) {
                self.settle(slot, item);
            }
        } else if was == Ty::IntLit {
            let int = match want {
                Ty::Distinct(_, int) | Ty::Int(int) => int,
                _ => return,
            };
            let mut numbers = Vec::new();
            tails(&inner, &mut numbers);
            for number in &numbers {
                self.literal_range(int, number);
                self.retype(want, number, number);
            }
            self.retype(want, e, &inner);
        } else {
            let mut values = Vec::new();
            tails(&inner, &mut values);
            for value in values.iter().filter(|v| **v != inner) {
                self.settle(want, value);
            }
        }
    }

    /// Record `t` as the type of `inner` and of what holds it in `outer`.
    fn retype(&mut self, t: Ty, outer: &SyntaxNode, inner: &SyntaxNode) {
        let held = inner
            .ancestors()
            .take_while(|n| Some(n) != outer.parent().as_ref());
        for e in held.filter(|n| is_expr(n.kind())) {
            for (_table, now, t) in self.recorded(&e, t) {
                #[cfg(test)]
                if _table == FORGOTTEN.get() {
                    continue;
                }
                *now = t;
            }
            self.record_type(span(&e), t);
            self.settled.insert(span(&e), (e, t));
        }
    }

    /// What is recorded about the type of the value `e`, by table, and what it has
    /// to be when `e` is a `t`. A new table with types of values goes in here.
    fn recorded(&mut self, e: &SyntaxNode, t: Ty) -> Vec<(&'static str, &mut Ty, Ty)> {
        let at = &span(e);
        let item = self.part_type(t, Part::Item);
        let result = self.part_type(t, Part::Result);
        let result_item = self.part_type(result, Part::Item);
        let payload = self.prelude_option_payload(result);
        let payload = payload.unwrap_or(Ty::Unknown);
        let pointee = self.deref_ty(t);
        let arg = e.parent().filter(|p| p.kind() == K::ARG);
        let args = arg.and_then(|arg| {
            let list = arg.parent()?;
            let i = list
                .children()
                .filter(|a| a.kind() == K::ARG)
                .position(|a| a == arg)?;
            self.call_args.get_mut(&span(&list.parent()?))?.get_mut(i)
        });
        let noncopy = &mut self.noncopy_reference_pointees;
        let values = &mut self.checked_expression_items;
        let iterables = &mut self.callback_iterable_items;
        let types = [
            ("value_types", &mut self.value_types, t),
            ("shared_pointees", &mut self.shared_pointees, pointee),
            ("exclusive_pointees", &mut self.exclusive_pointees, pointee),
            ("noncopy_reference_pointees", noncopy, pointee),
        ];
        let items = [
            ("checked_expression_items", values, pointee),
            ("checked_inner_items", &mut self.checked_inner_items, item),
            ("callback_items", &mut self.callback_items, result),
            ("callback_iterable_items", iterables, result_item),
        ];
        let types =
            (types.into_iter()).filter_map(|(name, all, t)| Some((name, all.get_mut(at)?, t)));
        let items = items
            .into_iter()
            .filter_map(|(name, all, t)| Some((name, all.get_mut(at)?, t)));
        let options = self.callback_option_items.get_mut(at);
        let options = options.map(|(item, _)| ("callback_option_items", item, payload));
        let items = items
            .chain(options)
            .filter_map(|(name, item, t)| match item {
                IteratorItem::Value(now, _) => Some((name, now, t)),
                IteratorItem::Tuple(..) => None,
            });
        let args = args.map(|now| ("call_args", now, t));
        // What is not known there stays so.
        let known = |now: &Ty| !now.is_opaque() || matches!(now, Ty::Ref(_));
        types
            .chain(items)
            .chain(args)
            .filter(|(_, now, _)| known(now))
            .collect()
    }

    /// The numbers that nothing in the function settled are `i64`. Then all that
    /// is recorded must agree, or the checker stops with an internal error.
    pub(super) fn settle_rest(&mut self) {
        let mut rest: Vec<_> = self.open.values().map(|o| (o.ty, o.node.clone())).collect();
        // A value comes before those in it.
        rest.sort_by_key(|(_, node)| (span(node).start, std::cmp::Reverse(span(node).end)));
        for (_, node) in rest {
            let ty = self.open.get(&span(&node)).map_or(Ty::Unknown, |o| o.ty);
            if self.has_open(ty) {
                let ty = self.settled(ty);
                self.settle(ty, &node);
            }
        }
        for (_, open) in std::mem::take(&mut self.open) {
            assert!(
                self.settled(open.ty) == open.ty,
                "a number is open in `{}`",
                open.node
            );
        }
        for (_, (e, t)) in std::mem::take(&mut self.settled) {
            for (table, now, t) in self.recorded(&e, t) {
                assert!(*now == t, "{table} has an old type of `{e}`");
            }
        }
    }

    /// The one type of `values` that are beside each other, when a number in one
    /// of them is open. Where another has a type, the number takes it.
    pub(super) fn common_type(&mut self, values: &[(Ty, SyntaxNode)]) -> Option<Ty> {
        let types: Vec<_> = values.iter().map(|(t, v)| self.open_type(v, *t)).collect();
        // Tuples are compared by what reads them.
        if types.iter().any(|t| matches!(t, Ty::Tuple(_)))
            || !types.iter().any(|&t| self.has_open(t))
        {
            return None;
        }
        let mut known = types.clone();
        known.retain(|t| !t.is_opaque());
        let all = (known.into_iter()).try_fold(Ty::Never, |all, t| self.unite(all, t))?;
        if !self.has_open(all) {
            for (t, (_, v)) in types.into_iter().zip(values) {
                if self.has_open(t) {
                    self.settle(all, v);
                }
            }
        }
        Some(all)
    }

    /// The type that `e` has for now when `branches` are its values, as in
    /// `common_type`. It has none beside a branch without a type.
    pub(super) fn common_branches(
        &mut self,
        e: &SyntaxNode,
        branches: &[(Ty, SyntaxNode)],
    ) -> Option<Ty> {
        let all = self.common_type(branches)?;
        if branches.iter().any(|(t, _)| t.is_opaque()) {
            return Some(Ty::Unknown);
        }
        let parts = branches.iter().map(|(_, v)| (Part::Same, v.clone()));
        Some(self.note_open(e, all, parts.collect()))
    }

    /// The type that a value of type `t` has at `part`.
    pub(super) fn part_type(&mut self, t: Ty, part: Part) -> Ty {
        match (part, t) {
            (Part::Same, _) => t,
            (Part::Item, Ty::List(l)) => self.composites.elems[l],
            (Part::Result, Ty::Func(f)) => self.fn_tys[f as usize].ret,
            (Part::Field(_, i), Ty::Struct(s)) => {
                let field = &self.structs[s as usize].fields[i];
                field.tuple.map_or(field.ty, |t| self.item_type(t))
            }
            (Part::Field(c, i), Ty::Enum(e)) => {
                let case = &self.enums[e as usize].cases[c];
                case.tuples[i].map_or(case.payload[i], |t| self.item_type(t))
            }
            _ => Ty::Unknown,
        }
    }

    /// `template`, an instance of a generic struct or enum with its parameters
    /// `ids` as arguments, with the arguments that `known` and the values
    /// `given` say: the type of the literal or the case `e`. An error when they do
    /// not say it, and whether that is for a value without a type.
    pub(super) fn construct(
        &mut self,
        e: &SyntaxNode,
        template: Ty,
        ids: &[u32],
        known: &[Option<Ty>],
        given: Vec<Given>,
    ) -> Result<Ty, bool> {
        let mut solved = Solved::default();
        for (&id, t) in ids.iter().zip(known) {
            if let Some(t) = *t {
                solved.types.insert(id, t);
            }
        }
        // Lambdas come after what says the types of their parameters, and
        // `None` takes all from the values beside it.
        let (mut first, mut lambdas, mut late) = (Vec::new(), Vec::new(), Vec::new());
        for (i, (_, _, value)) in given.iter().enumerate() {
            match Self::inner_value(value).kind() {
                K::LAMBDA => lambdas.push(i),
                _ if self.defers(value) => late.push(i),
                _ => first.push(i),
            }
        }
        for &i in &lambdas {
            let lambda = Self::inner_value(&given[i].2);
            let wanted = self.part_type(template, given[i].0);
            for (want, written) in
                (self.arguments(wanted).into_iter().flatten()).zip(lambda_params(&lambda))
            {
                let written = written.children().find(|c| c.kind().is_type());
                if let Some(written) = written {
                    let (t, _) = self.with_discarded_diagnostics(|c| c.lower_written(&written));
                    self.solve(want, t, ids, &given[i].2, &mut solved);
                }
            }
        }
        let mut found = vec![Ty::Unknown; given.len()];
        lambdas.sort_by_key(|&i| given[i].0);
        let mut first = first.into_iter();
        let mut late = late.into_iter();
        while let Some(i) = (first.next())
            .or_else(|| self.next_lambda(template, ids, &given, &mut lambdas, &mut solved))
            .or_else(|| late.next())
        {
            let (part, known, value) = &given[i];
            let template = self.part_type(template, *part);
            let lambda = Self::inner_value(value).kind() == K::LAMBDA;
            let t = match known {
                Some(t) => *t,
                None if lambda => {
                    let mut types = solved.types.clone();
                    types.retain(|_, t| self.settled(*t) == *t);
                    let want = self.subst(template, ids, &types);
                    self.expr_as(value, want)
                }
                None if self.defers(value) => {
                    let want = self.subst(template, ids, &solved.types);
                    self.deferred(value, want)
                }
                None => self.expr_as(value, Ty::Unknown),
            };
            found[i] = self.open_type(value, t);
            self.solve(template, found[i], ids, value, &mut solved);
        }
        let missing = ids.iter().any(|id| !solved.types.contains_key(id));
        let blocked = !missing || !solved.unknown.is_empty() || found.contains(&Ty::Never);
        (solved.types).retain(|id, _| !solved.unknown.contains(id));
        let arg = |id| solved.types.get(id).copied().unwrap_or(Ty::Unknown);
        let args = ids.iter().map(arg).collect();
        let open = self.with_arguments(template, args).unwrap_or(Ty::Unknown);
        let ty = self.settled(open);
        let blank = vec![Ty::Unknown; ids.len()];
        let blank = self.with_arguments(template, blank).unwrap_or(Ty::Unknown);
        for ((part, _, value), found) in given.iter().zip(found) {
            let (field, want) = (self.part_type(template, *part), self.part_type(open, *part));
            let before = self.diags.len();
            // A parameter does not say whether its value is owned.
            let owned = self.part_type(blank, *part);
            self.record_tuple_use(self.type_item(owned), value);
            self.expect_part(want, found, value);
            let first = (ids.iter()).find(|&&id| self.mentions_params(field, &[id]));
            if let Some((id, first)) = first.and_then(|id| Some((*id, solved.from.get(id)?))) {
                if self.errors_since(before) && first != value {
                    self.note_first(ty, ids, id, first);
                }
            }
        }
        if !self.fully_known(open) {
            return Err(blocked);
        }
        let parts = given.into_iter().map(|(part, _, value)| (part, value));
        self.note_open(e, open, parts.collect());
        Ok(ty)
    }

    /// Take the next of `lambdas` out: one that waits for no type, or else the
    /// first field, for which the open numbers it takes become `i64`.
    fn next_lambda(
        &mut self,
        template: Ty,
        ids: &[u32],
        given: &[Given],
        lambdas: &mut Vec<usize>,
        solved: &mut Solved,
    ) -> Option<usize> {
        let mut waits = Vec::new();
        for &i in lambdas.iter() {
            let wanted = self.part_type(template, given[i].0);
            let mut parts = self.arguments(wanted).unwrap_or_default();
            let body = Self::inner_value(&given[i].2).children().last();
            if !body.is_some_and(|b| self.defers(&b)) {
                // What it returns can say the type.
                parts.pop();
            }
            let mut for_ids = ids.to_vec();
            for_ids.retain(|&id| {
                let t = solved.types.get(&id);
                t.is_none_or(|&t| self.settled(t) != t)
                    && parts.iter().any(|&t| self.mentions_params(t, &[id]))
            });
            waits.push(for_ids);
        }
        let at = waits.iter().position(Vec::is_empty).unwrap_or(0);
        for id in waits.get(at)? {
            if let Some(t) = solved.types.get(id).copied() {
                let t = self.settled(t);
                solved.types.insert(*id, t);
            }
        }
        Some(lambdas.remove(at))
    }

    /// Compare a value with the type that the solved arguments give its field.
    pub(super) fn expect_part(&mut self, want: Ty, found: Ty, value: &SyntaxNode) {
        let tuple = matches!(found, Ty::Tuple(_)) || found.is_opaque();
        if matches!(want, Ty::Tuple(_)) && tuple {
            // A written tuple is compared slot by slot.
            let inner = Self::inner_value(value);
            let mut values = Vec::new();
            tails(&inner, &mut values);
            let mut wanted = vec![want; values.len()];
            if inner.kind() == K::TUPLE_EXPR {
                values = inner.children().filter(|c| is_expr(c.kind())).collect();
                wanted = self.arguments(want).unwrap_or_default();
            }
            if values != [inner] && !values.is_empty() && values.len() == wanted.len() {
                for (want, value) in wanted.into_iter().zip(&values) {
                    let found = self.value_type(value);
                    let found = self.open_type(value, found);
                    self.expect_part(want, found, value);
                }
                return;
            }
            if self.untyped_authority(want, found, value) {
                return;
            }
        }
        // Uniting lets an unknown part pass, which `slots_fit` may not.
        let typed = self.has_open(found) && self.fully_known(found);
        if typed && self.unite(want, found) == Some(want) {
            // While a number is open in `want`, it is settled with the whole.
            if !self.has_open(want) {
                self.settle(want, value);
            }
            return;
        }
        let (want, found) = (self.settled(want), self.settled(found));
        let compared = match want {
            Ty::Tuple(_) => found.is_opaque() || self.slots_fit(want, found),
            // An instance with an open argument is not comparable.
            _ if self.fully_known(want) => {
                return self.expect_argument(&(want, None, false), found, value);
            }
            _ => {
                matches!(found, Ty::Unknown | Ty::Ref(_) | Ty::Never)
                    || matches!(want, Ty::Union(_))
                    || self.arguments(want).is_none()
                    || self.same_head(want, found)
            }
        };
        if !compared {
            self.type_mismatch(want, found, value);
        }
    }

    /// Say in the last error which value gave the parameter `id` its type.
    fn note_first(&mut self, ty: Ty, ids: &[u32], id: u32, value: &SyntaxNode) {
        let args = self.arguments(ty).unwrap_or_default();
        let arg = ids.iter().position(|&p| p == id).and_then(|i| args.get(i));
        let name = &self.tparams[id as usize].1;
        let message = arg.map(|&t| format!("this makes `{name}` {}", self.tn(t)));
        if let Some((d, message)) = self.diags.last_mut().zip(message) {
            *d = d.clone().with_label(span(value), message);
        }
    }

    fn slots_fit(&self, want: Ty, found: Ty) -> bool {
        match (want, found) {
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                let (a, b) = (&self.composites.tuples[a], &self.composites.tuples[b]);
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(&a, &b)| self.slots_fit(a, b))
            }
            // Nothing untyped stands in for a capability or a type parameter.
            _ if self.deref_ty(found) == Ty::Unknown => {
                !self.holds_authority(want) && !self.has_params(want)
            }
            (Ty::Tuple(_), Ty::Ref(_) | Ty::Never) => true,
            _ => self.fits(want, found),
        }
    }

    /// Note what the parameters `ids` in `want` stand for where the type of
    /// `value` is `found`.
    fn solve(&mut self, want: Ty, found: Ty, ids: &[u32], value: &SyntaxNode, all: &mut Solved) {
        match (want, found) {
            (_, Ty::Never) => {}
            (_, Ty::Unknown | Ty::Ref(_)) => {
                let in_it = ids.iter().filter(|&&id| self.mentions_params(want, &[id]));
                all.unknown.extend(in_it);
            }
            (Ty::Param(p), _) if ids.contains(&p) => {
                if !self.fully_known(found) {
                    all.unknown.insert(p);
                }
                let before = all.types.get(&p).copied().unwrap_or(Ty::Unknown);
                // Where they differ, the value is compared with the first one.
                if let Some(t) = self.unite(before, found) {
                    if !self.has_open(found) {
                        all.from.entry(p).or_insert_with(|| value.clone());
                    }
                    all.types.insert(p, t);
                }
            }
            (Ty::Union(a), _) => {
                let found = match found {
                    Ty::Union(b) => self.unions[b as usize].ok,
                    _ if self.is_error(found) => return,
                    _ => found,
                };
                self.solve(self.unions[a as usize].ok, found, ids, value, all);
            }
            _ if self.same_head(want, found) => {
                let both = self.arguments(want).into_iter().flatten();
                let both: Vec<_> = both
                    .zip(self.arguments(found).into_iter().flatten())
                    .collect();
                for (want, found) in both {
                    self.solve(want, found, ids, value, all);
                }
            }
            _ => {}
        }
    }
}

/// What `e` borrows, if it is written as a borrow.
fn borrowed_operand(e: &SyntaxNode) -> Option<SyntaxNode> {
    if e.kind() != K::PREFIX_EXPR || ref_access(e).is_none() {
        return None;
    }
    e.children().find(|c| is_expr(c.kind()))
}
