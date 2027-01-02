//! The types of values that declarations give: cases.

use super::*;

impl Checker<'_> {
    /// A call, with the type of the case it makes where `call` gives
    /// it none.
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
        case.map_or(Ty::Unknown, |(id, _)| Ty::Enum(id))
    }
}
