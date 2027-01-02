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
}
