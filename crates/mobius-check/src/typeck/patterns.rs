//! Patterns against the type of the value they are matched against.

use super::*;

impl Checker<'_> {
    /// Compare `pat`, already declared, with the type of its value, in a place
    /// that must match every value: each name in it is a new one.
    pub(super) fn check_binding_pattern(&mut self, pat: &SyntaxNode, ty: Ty) {
        self.new_names = true;
        self.lower_pattern(pat, ty);
        self.new_names = false;
        // A name alone has its type from its declaration.
        if pat.kind() != K::IDENT_PAT {
            self.declare_known(pat, ty);
        }
    }

    /// Whether the literals of a literal or range pattern have the type `ty`;
    /// E0401 or E0101 when not. A distinct type takes the integers of its base.
    pub(super) fn literal_pattern_fits(&mut self, pat: &SyntaxNode, ty: Ty) -> bool {
        let mut negative = false;
        let mut below = false;
        for t in pat.children_with_tokens().filter_map(|t| t.into_token()) {
            let found = match t.kind() {
                K::INT => Ty::IntLit,
                K::FLOAT => Ty::F64,
                K::STRING | K::RAW_STRING => Ty::Str,
                K::TRUE_KW | K::FALSE_KW => Ty::Bool,
                K::CHAR => Ty::Char,
                K::MINUS => {
                    negative = true;
                    continue;
                }
                K::DOT2 => {
                    below = true;
                    continue;
                }
                _ => continue,
            };
            let fits = match (ty, found) {
                (Ty::Int(int) | Ty::Distinct(_, int), Ty::IntLit) => match int_value(t.text()) {
                    // The range ends one below it.
                    Some(v) if below && !negative && v.checked_sub(1) == Some(int.max()) => true,
                    Some(v) if !self.check_literal_range(int, pat, negative, v) => return false,
                    _ => true,
                },
                (Ty::String, Ty::Str) => true,
                _ => self.fits(ty, found),
            };
            if !fits {
                self.type_mismatch(ty, found, pat);
                return false;
            }
            negative = false;
        }
        true
    }

    /// E0501 for the name of case `name` of enum `id` where a pattern has to match
    /// every value of it: the name is not a new one.
    pub(super) fn case_for_every_value(&mut self, pat: &SyntaxNode, name: &str, id: u32) {
        let owner = &self.enums[id as usize].display;
        let message =
            format!("`{name}` is a case of enum `{owner}`, so it does not match every value of it");
        let note = "use another name to bind the value, or `if let` or `match` to match the case";
        let d = Diagnostic::error("E0501", message, span(pat));
        self.diags.push(d.with_note(note));
    }

    /// `part` of a value of type `ty`: behind a reference, it is one as well.
    pub(super) fn behind(&mut self, ty: Ty, part: Ty) -> Ty {
        match (ty, part) {
            (_, Ty::Unknown | Ty::Ref(_)) => part,
            (Ty::Ref(r), _) => self.reference(self.composites.refs[r].0, part),
            _ => part,
        }
    }

    /// The types of the values that the parts of a struct, tuple or slice
    /// pattern are matched against, in their order. None after an error.
    pub(super) fn pattern_parts(&mut self, pat: &SyntaxNode, ty: Ty) -> Option<Vec<Ty>> {
        let count = pat.children().count();
        let what = match (pat.kind(), ty) {
            (_, Ty::Unknown) => return Some(vec![Ty::Unknown; count]),
            (K::TUPLE_PAT, Ty::Void) if count == 0 => return Some(Vec::new()),
            (K::STRUCT_PAT, Ty::Struct(id)) => return self.struct_pattern_fields(pat, id),
            (K::TUPLE_PAT, Ty::Tuple(id)) if self.composites.tuples[id].len() == count => {
                return Some(self.composites.tuples[id].to_vec());
            }
            (K::SLICE_PAT, Ty::List(list)) => {
                return Some(vec![self.composites.elems[list]; count]);
            }
            (K::SLICE_PAT, Ty::Array(array)) => {
                return Some(vec![self.composites.arrays[array].0; count]);
            }
            (K::STRUCT_PAT, _) => "struct pattern".to_string(),
            (K::TUPLE_PAT, _) => format!("tuple pattern with {count} parts"),
            _ => "slice pattern".to_string(),
        };
        self.diags.push(Diagnostic::error(
            "E0401",
            format!("a {what} cannot match a value of type {}", self.tn(ty)),
            span(pat),
        ));
        self.hidden_exprs.insert(span(pat));
        None
    }

    /// Whether every value of type `ty` has as many items as the slice pattern
    /// `pat` wants.
    pub(super) fn slice_length(&self, pat: &SyntaxNode, ty: Ty) -> bool {
        let rest = child(pat, K::REST_PAT).is_some();
        let items = pat.children().count() - usize::from(rest);
        let length = match ty {
            Ty::Array(array) => self.composites.arrays[array].1,
            _ => None,
        };
        match length {
            Some(n) if rest => items as u128 <= n,
            Some(n) => items as u128 == n,
            None => rest && items == 0,
        }
    }

    /// The type `known` of the matched value `e`, with the lengths of its arrays
    /// where a declaration gives them: values are compared as lists.
    pub(super) fn with_lengths(&mut self, e: &SyntaxNode, known: Ty) -> Ty {
        let e = Self::ungroup_expr(e);
        let inner: Vec<SyntaxNode> = e.children().filter(|c| is_expr(c.kind())).collect();
        let written = match (e.kind(), known, inner.as_slice()) {
            (K::TUPLE_EXPR, Ty::Tuple(id), _) => {
                let slots = self.composites.tuples[id].clone();
                let slots = (inner.iter().zip(slots.iter()))
                    .map(|(e, &slot)| self.with_lengths(e, slot))
                    .collect();
                return Ty::Tuple(self.tuple_type(slots));
            }
            (K::PREFIX_EXPR, Ty::Ref(r), [inner]) if ref_access(&e).is_some() => {
                let (mutable, pointee) = self.composites.refs[r];
                let pointee = self.with_lengths(inner, pointee);
                return self.reference(mutable, pointee);
            }
            (K::CALL_EXPR, _, [callee, ..]) => {
                let name = single_ident(callee).filter(|n| self.lookup(n.text()).is_none());
                let function = name.and_then(|n| Some(self.fns.get(n.text())?.written_ret));
                function.or_else(|| Some(self.declared_callee(callee)?.0.written_ret))
            }
            _ => Some(self.written_place(&e)),
        };
        self.arrays_of(known, written.map_or(Ty::Unknown, Whole::part))
    }

    /// `known` with an array for each list that `written` has as one.
    pub(super) fn arrays_of(&mut self, known: Ty, written: Ty) -> Ty {
        match (known, written) {
            (Ty::Ref(r), _) => {
                let (mutable, pointee) = self.composites.refs[r];
                let pointee = self.arrays_of(pointee, self.deref_ty(written));
                self.reference(mutable, pointee)
            }
            (_, Ty::Ref(r)) => self.arrays_of(known, self.composites.refs[r].1),
            (Ty::List(list), Ty::Array(array)) => {
                let (element, length) = self.composites.arrays[array];
                let element = self.arrays_of(self.composites.elems[list], element);
                Ty::Array(self.composites.arrays.id((element, length)))
            }
            (Ty::List(a), Ty::List(b) | Ty::Slice(b)) => {
                let element = self.arrays_of(self.composites.elems[a], self.composites.elems[b]);
                Ty::List(self.composites.elems.id(element))
            }
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                let (slots, written) = (&self.composites.tuples[a], &self.composites.tuples[b]);
                let both: Vec<_> = (slots.iter().copied().zip(written.iter().copied())).collect();
                let slots = both
                    .into_iter()
                    .map(|(t, w)| self.arrays_of(t, w))
                    .collect();
                Ty::Tuple(self.tuple_type(slots))
            }
            _ => known,
        }
    }
}
