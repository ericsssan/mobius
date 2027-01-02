//! Which values the arms of a match cover.

use std::cell::{Cell, RefCell};

use super::*;

/// The patterns one check may read. Above it the match is refused: the time can
/// double with each column.
const LIMIT: usize = 25_000_000;

/// A match pattern lowered for the exhaustiveness check.
#[derive(Clone)]
pub(super) enum Pat {
    /// Matches every value.
    Wild,
    /// Matches some values of a type with no finite set of constructors.
    Lit,
    /// Matches some or all values of a type that is not known.
    Unseen,
    /// Constructor `.1` of type `.0`, with one pattern per field: a case of an
    /// enum, the only one of a struct or a tuple, or `false` or `true`.
    Ctor(Ty, usize, Vec<Pat>),
    Or(Vec<Pat>),
}

impl Pat {
    /// A pattern for a struct or a tuple of type `ty` with the parts `parts`.
    pub(super) fn whole(ty: Ty, parts: Vec<Self>) -> Self {
        match ty {
            _ if parts.iter().all(|p| matches!(p, Self::Wild)) => Self::Wild,
            Ty::Unknown => Self::Unseen,
            _ => Self::Ctor(ty, 0, parts),
        }
    }

    pub(super) fn is_wild(&self) -> bool {
        match self {
            Self::Wild => true,
            Self::Or(alts) => alts.iter().any(Self::is_wild),
            _ => false,
        }
    }

    /// Whether this may match a value of constructor `c`.
    fn takes(&self, c: usize) -> bool {
        match self {
            Self::Ctor(_, own, _) => *own == c,
            Self::Or(alts) => alts.iter().any(|a| a.takes(c)),
            _ => true,
        }
    }

    pub(super) fn has_unseen(&self) -> bool {
        match self {
            Self::Unseen => true,
            Self::Wild | Self::Lit => false,
            Self::Ctor(_, _, parts) | Self::Or(parts) => parts.iter().any(Self::has_unseen),
        }
    }

    /// This pattern if what is not known matches every value.
    pub(super) fn at_most(&self) -> Self {
        let each = |parts: &[Self]| parts.iter().map(Self::at_most).collect();
        match self {
            Self::Unseen => Self::Wild,
            Self::Wild | Self::Lit => self.clone(),
            Self::Ctor(ty @ (Ty::Struct(_) | Ty::Tuple(_)), _, parts) => {
                Self::whole(*ty, each(parts))
            }
            Self::Ctor(ty, c, parts) => Self::Ctor(*ty, *c, each(parts)),
            Self::Or(alts) => Self::Or(each(alts)),
        }
    }
}

/// How many rows `expand_or` makes of one with this pattern first.
fn alternatives(p: &Pat) -> usize {
    match p {
        Pat::Or(alts) => alts.iter().map(alternatives).sum(),
        _ => 1,
    }
}

/// How many patterns `row` has, with those inside them.
fn size(row: &[Pat]) -> usize {
    let each = row.iter().map(|p| match p {
        Pat::Ctor(_, _, parts) | Pat::Or(parts) => 1 + size(parts),
        _ => 1,
    });
    each.sum()
}

/// Rows with or-patterns in the first column split into one row per
/// alternative.
fn expand_or(row: &[Pat], out: &mut Vec<Vec<Pat>>) {
    match row.first() {
        Some(Pat::Or(alts)) => {
            for a in alts {
                let r: Vec<Pat> = std::iter::once(a.clone())
                    .chain(row[1..].iter().cloned())
                    .collect();
                expand_or(&r, out);
            }
        }
        _ => out.push(row.to_vec()),
    }
}

/// The rows that match constructor `c` (with `n` fields) in the first column,
/// with that column replaced by the patterns of its fields.
fn specialize(rows: &[Vec<Pat>], c: usize, n: usize) -> Vec<Vec<Pat>> {
    rows.iter()
        .filter_map(|r| {
            let head: Vec<Pat> = match &r[0] {
                Pat::Ctor(_, c2, fs) if *c2 == c => fs.clone(),
                Pat::Wild => vec![Pat::Wild; n],
                _ => return None,
            };
            Some(head.into_iter().chain(r[1..].iter().cloned()).collect())
        })
        .collect()
}

/// The rows whose first column matches everything, without that column.
fn default_rows(rows: &[Vec<Pat>]) -> Vec<Vec<Pat>> {
    rows.iter()
        .filter(|r| matches!(r[0], Pat::Wild))
        .map(|r| r[1..].to_vec())
        .collect()
}

/// A constructor of the type of a column.
struct Constructor {
    fields: usize,
    /// A row has it.
    seen: bool,
    /// It has values: no field is of a type without any.
    values: bool,
}

/// One check of a match.
pub(super) struct Cover<'a, 'c> {
    checker: &'a Checker<'c>,
    left: Cell<usize>,
    valued: RefCell<HashMap<Ty, bool>>,
}

impl<'a, 'c> Cover<'a, 'c> {
    pub(super) fn new(checker: &'a Checker<'c>) -> Self {
        Self {
            checker,
            left: Cell::new(LIMIT),
            valued: RefCell::default(),
        }
    }

    /// Whether the check stopped at the limit: what it said then is not proven.
    pub(super) fn too_large(&self) -> bool {
        self.left.get() == 0
    }

    /// Count the work on `rows` with one alternative in the first column each,
    /// before it is done. False at the limit.
    fn go_on(&self, rows: &[Vec<Pat>]) -> bool {
        let mut left = self.left.get().saturating_sub(1);
        for r in rows {
            let made = r.first().map_or(1, alternatives);
            left = left.saturating_sub(made.saturating_mul(size(r)));
            if left == 0 {
                break;
            }
        }
        self.left.set(left);
        left > 0
    }

    /// Whether `ty` has a value: not `never`, nor what always holds one.
    pub(super) fn has_values(&self, ty: Ty) -> bool {
        if !matches!(ty, Ty::Never | Ty::Enum(_) | Ty::Struct(_) | Ty::Tuple(_)) {
            return true;
        }
        if let Some(&known) = self.valued.borrow().get(&ty) {
            return known;
        }
        // A type inside itself is taken to have one.
        self.valued.borrow_mut().insert(ty, true);
        let all = |types: &[Ty]| types.iter().all(|&t| self.has_values(t));
        let found = match ty {
            Ty::Enum(e) => {
                let cases = &self.checker.enums[e as usize].cases;
                cases.iter().any(|c| all(&c.payload))
            }
            Ty::Struct(s) => {
                (self.checker.structs[s as usize].fields.iter()).all(|f| match f.tuple {
                    Some(IteratorItem::Tuple(t, _)) => self.has_values(Ty::Tuple(t)),
                    _ => self.has_values(f.ty),
                })
            }
            Ty::Tuple(t) => all(&self.checker.composites.tuples[t]),
            _ => false,
        };
        self.valued.borrow_mut().insert(ty, found);
        found
    }

    /// The constructors of the type of the first column of `rows`, which is
    /// known when a row has one.
    fn constructors(&self, rows: &[Vec<Pat>]) -> Option<(Ty, Vec<Constructor>)> {
        let mut found: Option<(Ty, Vec<Constructor>)> = None;
        for r in rows {
            let Pat::Ctor(ty, c, fs) = &r[0] else {
                continue;
            };
            let (_, all) = found.get_or_insert_with(|| {
                let new = |fields, values| Constructor {
                    fields,
                    seen: false,
                    values,
                };
                let all = match ty {
                    Ty::Enum(e) => (self.checker.enums[*e as usize].cases.iter())
                        .map(|c| {
                            let values = c.payload.iter().all(|&t| self.has_values(t));
                            new(c.payload.len(), values)
                        })
                        .collect(),
                    Ty::Bool => vec![new(0, true), new(0, true)],
                    _ => vec![new(fs.len(), self.has_values(*ty))],
                };
                (*ty, all)
            });
            all[*c].seen = true;
        }
        found
    }

    /// Whether pattern row `q` matches a value that no row of `rows` matches.
    /// True at the limit.
    pub(super) fn useful(&self, rows: &[Vec<Pat>], q: &[Pat]) -> bool {
        if rows.iter().any(|r| r.iter().all(Pat::is_wild)) {
            return false;
        }
        let Some((head, rest)) = q.split_first() else {
            return true;
        };
        if !self.go_on(rows) {
            return true;
        }
        let mut flat = Vec::new();
        for r in rows {
            expand_or(r, &mut flat);
        }
        let concat = |a: &[Pat], b: &[Pat]| -> Vec<Pat> { a.iter().chain(b).cloned().collect() };
        match head {
            Pat::Or(alts) => alts
                .iter()
                .any(|a| self.useful(&flat, &concat(std::slice::from_ref(a), rest))),
            Pat::Ctor(_, c, fs) => self.useful(&specialize(&flat, *c, fs.len()), &concat(fs, rest)),
            Pat::Lit | Pat::Unseen => self.useful(&default_rows(&flat), rest),
            Pat::Wild => match self.constructors(&flat) {
                Some((_, all)) if all.iter().all(|c| c.seen || !c.values) => all
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.values)
                    .any(|(i, c)| {
                        let q = concat(&vec![Pat::Wild; c.fields], rest);
                        self.useful(&specialize(&flat, i, c.fields), &q)
                    }),
                _ => self.useful(&default_rows(&flat), rest),
            },
        }
    }

    /// A value no row of `rows` matches, as one pattern for each of the
    /// `columns` (`_` where any value will do), or None if every value is
    /// matched. Any value at the limit.
    pub(super) fn witness(&self, rows: &[Vec<Pat>], columns: usize) -> Option<Vec<String>> {
        let any = || "_".to_string();
        if rows.iter().any(|r| r.iter().all(Pat::is_wild)) {
            return None;
        }
        let Some(rest) = columns.checked_sub(1) else {
            return Some(Vec::new());
        };
        if !self.go_on(rows) {
            return Some(vec![any(); columns]);
        }
        let mut flat = Vec::new();
        for r in rows {
            expand_or(r, &mut flat);
        }
        let found = self.constructors(&flat);
        let missing = found.as_ref().and_then(|(ty, all)| {
            let c = all.iter().position(|c| !c.seen && c.values)?;
            Some(self.render(*ty, c, &vec![any(); all[c].fields]))
        });
        let (Some((ty, all)), None) = (found, &missing) else {
            let mut w = self.witness(&default_rows(&flat), rest)?;
            w.insert(0, missing.unwrap_or_else(any));
            return Some(w);
        };
        let valued = all.iter().enumerate().filter(|(_, c)| c.values);
        valued.into_iter().find_map(|(i, c)| {
            let n = c.fields;
            let mut w = self.witness(&specialize(&flat, i, n), n + rest)?;
            let head = self.render(ty, i, &w[..n]);
            w.splice(..n, [head]);
            Some(w)
        })
    }

    /// For case `c` of enum `id` that `rows` do not fully cover, the payload
    /// patterns no row matches (`Wrap(Blue)` when only `Wrap(Red)` is
    /// written), or its name when the whole case is missing.
    pub(super) fn missing_case(&self, rows: &[Vec<Pat>], id: u32, c: usize) -> Option<String> {
        let case = &self.checker.enums[id as usize].cases[c];
        if !case.payload.iter().all(|&t| self.has_values(t)) {
            return None;
        }
        // The rows of the other cases are only passed over.
        let rows: Vec<_> = (rows.iter().filter(|r| r[0].takes(c)).cloned()).collect();
        if !self.go_on(&rows) {
            return Some(case.name.clone());
        }
        let mut flat = Vec::new();
        for r in &rows {
            expand_or(r, &mut flat);
        }
        let n = case.payload.len();
        let fields = self.witness(&specialize(&flat, c, n), n)?;
        Some(if fields.iter().all(|f| f == "_") {
            case.name.clone()
        } else {
            self.render(Ty::Enum(id), c, &fields)
        })
    }

    /// Constructor `c` of type `ty` as a pattern with the patterns `fields`.
    fn render(&self, ty: Ty, c: usize, fields: &[String]) -> String {
        let any = fields.iter().all(|f| f == "_");
        let name = match ty {
            Ty::Enum(e) => &self.checker.enums[e as usize].cases[c].name,
            Ty::Bool => return (c == 1).to_string(),
            _ if any => return "_".to_string(),
            Ty::Struct(id) => {
                let names = self.checker.structs[id as usize].fields.iter();
                let written = names.zip(fields).filter(|(_, f)| *f != "_");
                let mut parts: Vec<String> =
                    written.map(|(n, f)| format!("{}: {f}", n.name)).collect();
                if parts.len() < fields.len() {
                    parts.push("..".to_string());
                }
                return format!("{{ {} }}", parts.join(", "));
            }
            _ if fields.len() == 1 => return format!("({},)", fields[0]),
            _ => return format!("({})", fields.join(", ")),
        };
        if fields.is_empty() {
            name.clone()
        } else if any {
            format!("{name}(..)")
        } else {
            format!("{name}({})", fields.join(", "))
        }
    }
}

impl Checker<'_> {
    /// The rows `rows` of `arms`, read in each way that has to cover every
    /// value. There is one way, unless a pattern meets a type that is not
    /// known. Then `None` there may be a case or a new name, so the arms have
    /// to cover everything when each such pattern matches all it can, and also
    /// when a struct, a tuple or a `bool` is not looked into.
    // TODO: remove with `Pat::Unseen` and `blunt_patterns` once every payload
    // has a type (tuples, sets and references inside a case).
    pub(super) fn readings(
        &mut self,
        arms: &[SyntaxNode],
        ty: Ty,
        rows: Vec<Vec<Pat>>,
    ) -> Vec<Vec<Vec<Pat>>> {
        if !rows.iter().flatten().any(Pat::has_unseen) {
            return vec![rows];
        }
        let most = rows.iter().map(|r| r.iter().map(Pat::at_most).collect());
        let most = most.collect();
        self.blunt_patterns = true;
        let (blunt, _) = self.with_discarded_diagnostics(|c| {
            let sure = arms.iter().filter(|a| child(a, K::MATCH_GUARD).is_none());
            sure.filter_map(|a| Some(vec![c.lower_pattern(&arm_pattern(a)?, ty)?]))
                .collect()
        });
        self.blunt_patterns = false;
        vec![most, blunt]
    }

    /// E0501 for a match at `at` that is too large to check.
    pub(super) fn match_too_large(&mut self, at: Span) {
        let message = "this match is too large to check that it covers every value";
        let d = Diagnostic::error("E0501", message, at);
        self.diags
            .push(d.with_note("add a last arm `_ => ..` for the values that no other arm matches"));
    }
}
