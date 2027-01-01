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
    /// The value of a `const`: its written type.
    Const,
    /// An argument of a call. `call_inner` and `declared_call` compare it
    /// with the parameter.
    Argument,
    /// The body of an arm: what the match has to give, or what the earlier
    /// arms give. `match_expr` compares it.
    Arm,
    /// Compared with the type of the place by the code that reads the holder.
    Typed,
    /// Nothing is wanted here, or not a type.
    Any,
}

/// The place that a value directly below a node of kind `holder` is in.
/// None when such a node holds no value.
pub(crate) fn place(holder: K) -> Option<Place> {
    Some(match holder {
        K::IF_EXPR | K::WHILE_EXPR | K::MATCH_GUARD => Place::Condition,
        K::INDEX_EXPR => Place::Index,
        K::FOR_EXPR => Place::Iterable,
        K::CONST_DECL => Place::Const,
        K::ARG => Place::Argument,
        K::MATCH_ARM => Place::Arm,
        K::LET_STMT | K::VAR_STMT | K::ASSIGN_STMT | K::RETURN_EXPR | K::BREAK_EXPR => Place::Typed,
        K::FN_DECL | K::FN_BODY | K::LAMBDA | K::PARAM | K::FIELD | K::FIELD_INIT => Place::Typed,
        K::LIST_EXPR | K::SPREAD | K::BIN_EXPR | K::PREFIX_EXPR | K::RANGE_EXPR => Place::Typed,
        K::CAST_EXPR | K::CALL_EXPR | K::FIELD_EXPR | K::UNWRAP_EXPR => Place::Typed,
        K::CATCH_EXPR | K::CATCH_HANDLER | K::LET_COND | K::MATCH_EXPR => Place::Typed,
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
        let first = holder.children().find(|c| is_expr(c.kind()));
        let first = first.filter(|_| child(&holder, K::LET_COND).is_none());
        let head = first.as_ref() == Some(e);
        let found = match found {
            Ty::Unknown => self.value_type(e),
            _ => found,
        };
        match place.unwrap_or(Place::Any) {
            Place::Condition if head => self.expect(Ty::Bool, found, e),
            Place::Index if !head && e.kind() != K::RANGE_EXPR => {
                let base = first.map_or(Ty::Unknown, |b| self.receiver_type(&b));
                match self.deref_ty(base) {
                    Ty::List(_) => self.expect(Ty::IntLit, found, e),
                    Ty::Map(map) => self.expect_key(self.entry(map).0, found, e),
                    _ => {}
                }
            }
            Place::Iterable if head => match self.deref_ty(found) {
                Ty::Unknown | Ty::Param(_) => {}
                Ty::List(_) | Ty::Map(_) | Ty::Set(_) | Ty::Iter(_) => {}
                // It may implement `Iterator`.
                t if self.owner_name(t).is_some_and(|owner| {
                    self.method_decls.contains_key(&(owner, "next".to_string()))
                }) => {}
                _ => {
                    let (list, before) = (self.list_of(Ty::Unknown), self.diags.len());
                    self.expect(list, found, e);
                    if let Some(d) = self.diags.get_mut(before) {
                        let note = "`for` runs over a list, slice, array, map, set or iterator";
                        d.notes.push(format!("{note} (spec §5.1)"));
                    }
                }
            },
            Place::Const => {
                if let Some(written) = holder.children().find(|c| c.kind().is_type()) {
                    let (want, _) = self.with_discarded_diagnostics(|c| c.lower(&written));
                    // `const_type` refuses a capability.
                    if !self.holds_authority(want) {
                        self.expect_late(want, found, e);
                    }
                }
            }
            Place::Condition | Place::Index | Place::Iterable => {}
            Place::Argument | Place::Arm | Place::Typed | Place::Any => {}
        }
    }

    /// `expect` for a value that was typed without `expected`, so that its
    /// literals have not taken their type from it.
    pub(super) fn expect_late(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) {
        if let Some(found) = self.late_type(expected, found, at) {
            self.expect(expected, found, at);
        }
    }

    /// The type to compare with `expected` for a value typed as `found` without
    /// it. None when that does not say whether the value fits: its literals can
    /// still take the type `expected`, or a type argument is open (`Box<_>`).
    pub(super) fn late_type(&mut self, expected: Ty, found: Ty, at: &SyntaxNode) -> Option<Ty> {
        let at = Self::ungroup_expr(at);
        // A method's lambda gets no type, but it is a function.
        if at.kind() == K::LAMBDA && found == Ty::Unknown && !matches!(expected, Ty::Func(_)) {
            return Some(self.fn_ty(vec![Ty::Unknown; lambda_arity(&at)], Ty::Unknown, false));
        }
        let open = match (expected, found) {
            (Ty::Struct(_), Ty::Struct(_)) | (Ty::Enum(_), Ty::Enum(_)) => !self.is_known(found),
            _ => false,
        };
        (self.fits(expected, found) || !open && !self.literal_branch_fits(expected, &at))
            .then_some(found)
    }

    /// `expect_late` for the key of a map. A `&str` for a `String` is let through.
    pub(super) fn expect_key(&mut self, key: Ty, found: Ty, at: &SyntaxNode) {
        if (key, self.deref_ty(found)) != (Ty::String, Ty::Str) {
            self.expect_late(key, found, at);
        }
    }
}
