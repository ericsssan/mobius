//! What each place that holds a value wants of it.

use super::*;

/// A place that holds a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The head of `if` and `while`, and a guard: a `bool`.
    Condition,
    /// `xs[i]`: an integer for a list, the key for a map.
    Index,
    /// What `for` runs over.
    Iterable,
    /// An end of a range: an integer.
    Bound,
    /// An argument of a call: its parameter (`call_inner` and `pipe`).
    Argument,
    /// The body of an arm: what the match or the arms before it give (`match_expr`).
    Arm,
    /// Compared with the type of the place by the code that reads the holder.
    Typed,
    /// The items of a spread. They are not compared.
    Spread,
    /// Nothing is wanted here, or not a type.
    Any,
}

const FOR_NOTE: &str =
    "`for` runs over a range, list, slice, array, map, set or iterator (spec §5.1)";

/// What an argument has to be: its type, how a reference in it is written, and
/// whether it is the key of a map.
pub(super) type Wanted = (Ty, Option<ReferenceExpectation>, bool);

/// The place that a value directly below a node of kind `holder` is in.
/// None when such a node holds no value.
pub(crate) fn place(holder: K) -> Option<Place> {
    Some(match holder {
        K::IF_EXPR | K::WHILE_EXPR | K::MATCH_GUARD => Place::Condition,
        K::INDEX_EXPR => Place::Index,
        K::FOR_EXPR => Place::Iterable,
        K::RANGE_EXPR => Place::Bound,
        K::SPREAD => Place::Spread,
        K::ARG => Place::Argument,
        K::MATCH_ARM => Place::Arm,
        K::LET_STMT | K::VAR_STMT | K::ASSIGN_STMT | K::RETURN_EXPR | K::BREAK_EXPR => Place::Typed,
        K::CONST_DECL | K::FN_DECL | K::FN_BODY | K::LAMBDA | K::PARAM => Place::Typed,
        K::FIELD | K::FIELD_INIT | K::LIST_EXPR | K::BIN_EXPR | K::PREFIX_EXPR => Place::Typed,
        K::CAST_EXPR | K::UNWRAP_EXPR | K::CATCH_EXPR | K::CATCH_HANDLER => Place::Typed,
        // The patterns, the name after the dot or the arguments are checked against it.
        K::LET_COND | K::MATCH_EXPR | K::FIELD_EXPR | K::CALL_EXPR => Place::Any,
        // The value is that of the holder, or a part of it.
        K::PAREN_EXPR | K::TUPLE_EXPR | K::COMPTIME_EXPR | K::EXPR_STMT | K::BLOCK => Place::Any,
        K::STRUCT_LIT | K::LOOP_EXPR | K::DEFER_STMT | K::TEST_DECL => Place::Any,
        K::INTERPOLATION | K::ARRAY_TYPE | K::TYPE_ALIAS | K::CONTRACT | K::ERROR => Place::Any,
        _ => return None,
    })
}

impl Checker<'_> {
    /// Compare the value `e` of type `found` with what its place wants.
    pub(super) fn compare_in_place(&mut self, e: &SyntaxNode, found: Ty) {
        let Some(holder) = e.parent() else { return };
        let place = place(holder.kind());
        debug_assert!(place.is_some(), "no place for a value in {holder:?}");
        // Lazy: a list, for one, can hold any number of values.
        let first = || holder.children().find(|c| is_expr(c.kind()));
        let head = || child(&holder, K::LET_COND).is_none() && first().as_ref() == Some(e);
        let found = match found {
            Ty::Unknown => self.value_type(e),
            _ => found,
        };
        match place.unwrap_or(Place::Any) {
            Place::Condition if head() => self.expect(Ty::Bool, found, e),
            Place::Index if !head() && e.kind() != K::RANGE_EXPR => {
                let base = first().map_or(Ty::Unknown, |b| self.receiver_type(&b));
                match self.deref_ty(base) {
                    Ty::List(_) => self.expect(Ty::IntLit, found, e),
                    Ty::Map(map) => {
                        self.expect_argument(&(self.entry(map).0, None, true), found, e)
                    }
                    _ => {}
                }
            }
            Place::Iterable if head() => match self.deref_ty(found) {
                Ty::Unknown | Ty::Param(_) => {}
                Ty::List(_) | Ty::Map(_) | Ty::Set(_) | Ty::Iter(_) => {}
                // It may implement `Iterator`.
                t if self.owner_name(t).is_some_and(|owner| {
                    self.method_decls.contains_key(&(owner, "next".to_string()))
                }) => {}
                _ => {
                    let (list, before) = (self.list_of(Ty::Unknown), self.diags.len());
                    self.expect(list, found, e);
                    for d in self.diags.iter_mut().skip(before) {
                        d.notes.push(FOR_NOTE.to_string());
                    }
                }
            },
            Place::Bound => self.expect(Ty::IntLit, found, e),
            Place::Condition | Place::Index | Place::Iterable => {}
            Place::Argument | Place::Arm | Place::Typed | Place::Spread | Place::Any => {}
        }
    }

    /// What arguments with these `labels` have to be: the parameters they fill of
    /// `function` or the method `callee`, or what its `push` or `insert` stores. A
    /// parameter with a part not known here, such as an impl's `T`, wants nothing.
    pub(super) fn wanted_arguments(
        &mut self,
        function: Option<Rc<FnSig>>,
        callee: &SyntaxNode,
        labels: &[Option<SyntaxToken>],
    ) -> Vec<Wanted> {
        let function = function.map(|sig| (sig, 0));
        if let Some((sig, skip)) = function.or_else(|| self.declared_callee(callee)) {
            let slots = argument_slots(&sig, skip, labels.iter().map(Option::as_ref));
            let wanted = |slot: usize| {
                let ty = sig.params[slot];
                // `declared_call` compares one that promises `never`.
                let wants = self.is_known(ty)
                    && self.foreign_params(&[ty]).is_empty()
                    && !self.never_unproven(ty, Ty::Unknown);
                let reference = sig.param_references[slot].clone().filter(|_| wants);
                (if wants { ty } else { Ty::Unknown }, reference, false)
            };
            return slots.unwrap_or_default().into_iter().map(wanted).collect();
        }
        let (Some(base), Some(method)) = (
            callee.children().find(|c| is_expr(c.kind())),
            first_token(callee, K::IDENT).filter(|_| callee.kind() == K::FIELD_EXPR),
        ) else {
            return Vec::new();
        };
        let set = self.set_item(&base);
        let t = self.receiver_type(&base);
        let stored = match (self.deref_ty(t), method.text()) {
            (_, "insert") if set.is_some() => set.into_iter().collect(),
            (Ty::List(list), "push") => vec![self.element(list)],
            (Ty::List(list), "insert") => vec![Ty::Unknown, self.element(list)],
            (Ty::Map(map), "insert") => <[Ty; 2]>::from(self.entry(map)).to_vec(),
            _ => Vec::new(),
        };
        if stored.len() != labels.len() || labels.iter().any(Option::is_some) {
            return Vec::new();
        }
        let wanted = |(i, ty)| (ty, None, i == 0 && labels.len() == 2);
        stored.into_iter().enumerate().map(wanted).collect()
    }

    /// Compare an argument of type `found` with what is wanted of it.
    pub(super) fn expect_argument(&mut self, wanted: &Wanted, found: Ty, at: &SyntaxNode) {
        let &(ty, ref reference, key) = wanted;
        let at = &Self::ungroup_expr(at);
        let found = match found {
            // A method's lambda gets no type, but it is a function.
            Ty::Unknown if at.kind() == K::LAMBDA && !matches!(ty, Ty::Func(_)) => {
                self.fn_ty(vec![Ty::Unknown; lambda_arity(at)], Ty::Unknown, false)
            }
            Ty::Unknown => self.value_type(at),
            _ => found,
        };
        let open = key && matches!((ty, found), (Ty::String, Ty::Str));
        if self.fits(ty, found) || !open && !self.argument_fits(ty, found, at) {
            self.expect_reference(ty, reference.as_ref(), found, at, true);
        }
    }

    /// Whether `value` of type `found` fits `want`, as written: an open type
    /// argument (`Box<_>`) and a literal can still take the wanted type.
    pub(super) fn argument_fits(&self, want: Ty, found: Ty, value: &SyntaxNode) -> bool {
        let as_written = || match (want, found) {
            (Ty::Struct(_), Ty::Struct(_)) | (Ty::Enum(_), Ty::Enum(_))
                if !self.is_known(found) =>
            {
                true
            }
            (_, Ty::Func(_) | Ty::Ref(_)) => false,
            _ => self.literal_branch_fits(want, &Self::ungroup_expr(value)),
        };
        self.fits(want, found) || as_written()
    }
}
