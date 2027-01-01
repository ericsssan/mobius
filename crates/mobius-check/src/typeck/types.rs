//! The tables behind [`Ty`]: each distinct list of slots, element type,
//! reference and map is stored once, so equal types have equal indices and a
//! tuple of tuples costs one entry per level.

use std::ops::Index;

use super::*;

/// Distinct values by index.
pub(super) struct Table<T> {
    values: Vec<T>,
    ids: HashMap<T, u32>,
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Table {
            values: Vec::new(),
            ids: HashMap::new(),
        }
    }
}

impl<T: Clone + Eq + std::hash::Hash> Table<T> {
    /// The index of `value`, which is added when it is new.
    pub(super) fn id(&mut self, value: T) -> u32 {
        if let Some(&id) = self.ids.get(&value) {
            return id;
        }
        let id = self.values.len() as u32;
        self.values.push(value.clone());
        self.ids.insert(value, id);
        id
    }
}

impl<T> Index<u32> for Table<T> {
    type Output = T;

    fn index(&self, id: u32) -> &T {
        &self.values[id as usize]
    }
}

/// What is asked about every slot of a tuple, answered once per tuple: its
/// slots may share their own slots, so a walk over them would repeat.
struct TupleFacts {
    copies: bool,
    owned_copy: bool,
    /// The type parameters in it.
    params: Box<[u32]>,
}

/// The parts of composite types, by the index in [`Ty`].
#[derive(Default)]
pub(super) struct Types {
    /// Elements of lists, slices, iterators and sets.
    pub(super) elems: Table<Ty>,
    /// Elements and lengths of arrays. A length that is not a literal is
    /// not known.
    pub(super) arrays: Table<(Ty, Option<u128>)>,
    /// Keys and values.
    pub(super) maps: Table<(Ty, Ty)>,
    /// Mutability and pointee.
    pub(super) refs: Table<(bool, Ty)>,
    pub(super) tuples: Table<Rc<[Ty]>>,
    /// By the index in `tuples`.
    tuple_facts: Vec<TupleFacts>,
}

impl Checker<'_> {
    pub(super) fn tuple_type(&mut self, slots: Vec<Ty>) -> u32 {
        let id = self.composites.tuples.id(slots.into());
        if id as usize == self.composites.tuple_facts.len() {
            let items = || self.slots(id);
            let params = (0..self.tparams.len() as u32)
                .filter(|&p| items().any(|slot| self.iterator_item_mentions_params(slot, &[p])))
                .collect();
            let facts = TupleFacts {
                copies: items().all(|slot| self.iterator_item_copies(slot)),
                owned_copy: items().all(|slot| self.iterator_item_is_owned_copy(slot)),
                params,
            };
            self.composites.tuple_facts.push(facts);
        }
        id
    }

    pub(super) fn reference(&mut self, mutable: bool, pointee: Ty) -> Ty {
        Ty::Ref(self.composites.refs.id((mutable, pointee)))
    }

    /// Whether a copy of each slot can be made.
    pub(super) fn tuple_copies(&self, id: u32) -> bool {
        self.composites.tuple_facts[id as usize].copies
    }

    /// Whether each slot is a copy type and no reference.
    pub(super) fn tuple_is_owned_copy(&self, id: u32) -> bool {
        self.composites.tuple_facts[id as usize].owned_copy
    }

    pub(super) fn tuple_params(&self, id: u32) -> &[u32] {
        &self.composites.tuple_facts[id as usize].params
    }

    pub(super) fn slots(&self, id: u32) -> impl Iterator<Item = IteratorItem> + '_ {
        (self.composites.tuples[id].iter()).map(|&slot| self.type_item(slot))
    }

    pub(super) fn slot(&self, id: u32, index: usize) -> Option<IteratorItem> {
        (self.composites.tuples[id].get(index)).map(|&slot| self.type_item(slot))
    }

    /// The type `ty` seen as an item: what it refers to, and how.
    pub(super) fn type_item(&self, ty: Ty) -> IteratorItem {
        let (ty, access) = match ty {
            Ty::Ref(r) => match self.composites.refs[r] {
                (true, pointee) => (pointee, Some(BorrowAccess::Exclusive)),
                (false, pointee) => (pointee, Some(BorrowAccess::Shared)),
            },
            Ty::Str => (ty, Some(BorrowAccess::Shared)),
            _ => (ty, None),
        };
        match ty {
            Ty::Tuple(id) => IteratorItem::Tuple(id, access),
            _ => IteratorItem::Value(ty, access),
        }
    }

    /// The type of `item`, the reverse of `type_item`.
    pub(super) fn item_type(&mut self, item: IteratorItem) -> Ty {
        let (ty, access) = match item {
            IteratorItem::Value(ty, access) => (ty, access),
            IteratorItem::Tuple(id, access) => (Ty::Tuple(id), access),
        };
        match access {
            Some(BorrowAccess::Shared) if ty == Ty::Str => ty,
            Some(access) => self.reference(access == BorrowAccess::Exclusive, ty),
            None => ty,
        }
    }

    /// The whole type that the written type `n` stands for. `lower` gives
    /// only the part that values are compared with: no tuple, set or
    /// iterator, no reference inside another type, and a list for a slice or
    /// an array. What is wrong with `n` is reported by `lower`, which gave
    /// `compared` for it.
    pub(super) fn written_type(&mut self, n: Option<&SyntaxNode>, compared: Ty) -> Ty {
        let Some(n) = n else {
            return Ty::Unknown;
        };
        // A plain name has no parts to leave out.
        let n = &self.pkg.expand(n);
        if n.kind() == K::PATH_TYPE && child(n, K::GENERIC_ARGS).is_none() {
            return compared;
        }
        let outer = std::mem::replace(&mut self.whole, true);
        let (ty, _) = self.with_discarded_diagnostics(|c| c.lower(n));
        self.whole = outer;
        ty
    }

    /// `t` as a part of a composite type: as it is in a whole type.
    pub(super) fn part(&self, t: Ty) -> Ty {
        if self.whole { t } else { t.erased() }
    }

    /// `n`, a kind of type that only `written_type` looks into.
    pub(super) fn lower_whole(&mut self, n: &SyntaxNode) -> Ty {
        let inner: Vec<SyntaxNode> = n.children().filter(|c| c.kind().is_type()).collect();
        let parts: Vec<Ty> = inner.iter().map(|t| self.lower(t)).collect();
        match (n.kind(), parts.as_slice()) {
            (K::REF_TYPE, &[pointee]) => {
                let mutable = first_token(n, K::AMP_MUT).is_some();
                if pointee == Ty::Str && !mutable {
                    Ty::Str
                } else {
                    self.reference(mutable, pointee)
                }
            }
            (K::SLICE_TYPE, &[element]) => Ty::Slice(self.composites.elems.id(element)),
            (K::ARRAY_TYPE, &[element]) => {
                let length = (n.children().find(|c| c.kind() == K::LITERAL))
                    .and_then(|e| int_value(first_token(&e, K::INT)?.text()));
                Ty::Array(self.composites.arrays.id((element, length)))
            }
            // `()` is another name for `void`, and `(T)` for `T`.
            (K::TUPLE_TYPE, []) => Ty::Void,
            (K::TUPLE_TYPE, &[inner]) if first_token(n, K::COMMA).is_none() => inner,
            (K::TUPLE_TYPE, _) => Ty::Tuple(self.tuple_type(parts)),
            _ => Ty::Unknown,
        }
    }

    /// The whole type of `Set<T>` or `Iter<T>`, when `name` is one of them.
    pub(super) fn whole_std_type(&mut self, args: &SyntaxNode, name: &str) -> Option<Ty> {
        let mut args = args.children().filter(|c| c.kind().is_type());
        let (Some(arg), None) = (args.next(), args.next()) else {
            return None;
        };
        match name {
            "Set" => {
                let element = self.lower(&arg);
                Some(Ty::Set(self.composites.elems.id(element)))
            }
            "Iter" => {
                let item = self.lower(&arg);
                Some(Ty::Iter(self.composites.elems.id(item)))
            }
            _ => None,
        }
    }

    /// Whether `t` holds a slice inside another type, as `Option<[]T>` does.
    pub(super) fn holds_slice(&self, t: Ty) -> bool {
        self.any_part(t, |part| {
            matches!(part, Ty::Slice(_)) || self.holds_slice(part)
        })
    }

    /// Whether `test` holds for a type that `t` is written with.
    pub(super) fn any_part(&self, t: Ty, mut test: impl FnMut(Ty) -> bool) -> bool {
        let parts = &self.composites;
        match t {
            Ty::Ref(r) => test(parts.refs[r].1),
            Ty::List(i) | Ty::Slice(i) | Ty::Iter(i) | Ty::Set(i) => test(parts.elems[i]),
            Ty::Array(i) => test(parts.arrays[i].0),
            Ty::Map(m) => test(parts.maps[m].0) || test(parts.maps[m].1),
            Ty::Tuple(id) => parts.tuples[id].iter().any(|&slot| test(slot)),
            Ty::Union(u) => test(self.unions[u as usize].ok),
            Ty::Func(f) => {
                let f = &self.fn_tys[f as usize];
                f.params.iter().any(|&p| test(p)) || test(f.ret)
            }
            Ty::Enum(e) => {
                let generic = self.enums[e as usize].generic.as_ref();
                generic.is_some_and(|(_, args)| args.iter().any(|&a| test(a)))
            }
            Ty::Struct(s) => self.structs[s as usize].args.iter().any(|&a| test(a)),
            _ => false,
        }
    }

    /// The whole type of the expression `e` when it names a local or a field
    /// with a written type, else its type `t`. Names must be in scope.
    pub(super) fn shown_type(&self, e: &SyntaxNode, t: Ty) -> Ty {
        if !self.record_types {
            return t;
        }
        let name = first_token(e, K::IDENT).or_else(|| single_ident(e));
        let written = name.and_then(|name| match e.kind() {
            K::PATH_EXPR => Some(self.lookup(name.text())?.written),
            // A field without a type may be hidden or not proven to be there.
            K::FIELD_EXPR if t != Ty::Unknown => {
                let owner = e.children().find(|c| is_expr(c.kind()))?;
                let Ty::Struct(id) = self.place_type(&owner)? else {
                    return None;
                };
                let fields = &self.structs[id as usize].fields;
                Some(fields.iter().find(|f| f.name == name.text())?.written)
            }
            _ => None,
        });
        written.filter(|&w| w != Ty::Unknown).unwrap_or(t)
    }
}
