//! The tables behind [`Ty`]: each distinct list of slots, element type,
//! reference and map is stored once, so equal types have equal indices and a
//! tuple of tuples costs one entry per level.

use std::cell::RefCell;
use std::ops::Index;

use super::*;
use crate::moves::MAX_TUPLE_SLOTS;

/// A type as it is written, with all its parts. A value has the part of it
/// that `compared` gives, which is a plain [`Ty`]. Two whole types are not
/// compared by their index, see `same_type`.
#[derive(Clone, Copy)]
pub(super) struct Whole(Ty);

impl Whole {
    pub(super) const UNKNOWN: Self = Whole(Ty::Unknown);

    pub(super) fn named(self) -> bool {
        self.0 != Ty::Unknown
    }

    /// How a result of this type refers to its value.
    pub(super) fn access(self, c: &Checker) -> Option<BorrowAccess> {
        c.result_access(self.0)
    }

    /// For `matched`, which knows the parts that `compared` leaves out.
    pub(super) fn part(self) -> Ty {
        self.0
    }

    /// For a message: `t` where no type is written.
    pub(super) fn or(self, t: Ty) -> Self {
        if self.named() { self } else { Whole(t) }
    }
}

/// A type with no parts that `compared` leaves out.
impl From<Ty> for Whole {
    fn from(ty: Ty) -> Self {
        Whole(ty)
    }
}

/// What a generic type in a whole type is an instance of.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum Generic {
    Struct(Box<str>),
    /// By the index in `generics`.
    Enum(u32),
    /// A list of the argument, or the slice or array that is compared as one.
    Sequence,
}

/// The parts of a type that went over a limit when they were built: the
/// type, the limit and a note. It is for the caller to report.
#[derive(Default)]
#[must_use]
pub(super) struct Over(Vec<(Ty, String, &'static str)>);

impl Over {
    pub(super) fn structs_nest(&mut self) {
        let limit = format!("generic struct types nest more than {MAX_INSTANCE_DEPTH} deep");
        self.0.push((Ty::Unknown, limit, "a generic struct whose fields grow its own type arguments, such as `struct S<T> { next: List<S<List<T>>> }`, has no finite set of types"));
    }

    pub(super) fn enums_nest(&mut self) {
        let limit = format!("generic enum types nest more than {MAX_INSTANCE_DEPTH} deep");
        self.0.push((Ty::Unknown, limit, "a generic enum whose cases grow its own type arguments, such as `enum E<T> { A(E<Option<T>>) }`, has no finite set of types"));
    }
}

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

/// What is asked about every part of a whole type, kept for the same reason.
#[derive(Clone, Copy)]
struct PartFacts {
    /// No part is unknown, nor the length of an array or the error set of a
    /// union.
    known: bool,
    /// Mentions a type parameter.
    params: bool,
    /// As `known`, but for the error sets of unions.
    typed: bool,
    /// Holds a type that a number has when nothing else gives it one.
    number: bool,
    never: bool,
    /// A slice is inside another type, as in `Option<[]T>`.
    holds_slice: bool,
    /// The slots that the type takes in a tuple, see `Storage::slots`.
    slots: usize,
    /// A tuple in it has too many.
    too_wide: bool,
}

/// The target of an alias, the type arguments and the module that names it.
type AliasUse = (SyntaxNode, Vec<Ty>, Option<usize>);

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
    pub(super) generics: Table<(Generic, Vec<Ty>)>,
    /// By the index in `tuples`.
    tuple_facts: Vec<TupleFacts>,
    part_facts: RefCell<HashMap<Ty, PartFacts>>,
    /// What `compared` gives for a type, and for a tuple its slots compared.
    compared: HashMap<Ty, Ty>,
    /// What `whole_of` gives for a type.
    whole_of: HashMap<Ty, Whole>,
    /// The whole type of each alias target. It depends on the type arguments
    /// of the use, and on the module in which the use is read: a name that
    /// module may not see is an error only in the checked one. An alias with
    /// something to report has none here, since it is said at each use.
    pub(super) aliases: HashMap<AliasUse, Whole>,
    /// What `whole` gave for a node. That depends on `env` and `declaring`,
    /// so nothing is kept under them, nor where something was reported.
    read: HashMap<SyntaxNode, Whole>,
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
        // `str` is another name for `&str`, so `&` adds nothing to it.
        if pointee == Ty::Str && !mutable {
            return pointee;
        }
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
            _ => (ty, None),
        };
        match ty {
            Ty::Tuple(id) => IteratorItem::Tuple(id, access),
            _ => IteratorItem::value(ty, access),
        }
    }

    /// The type of `item`, the reverse of `type_item`.
    pub(super) fn item_type(&mut self, item: IteratorItem) -> Ty {
        let (ty, access) = match item {
            IteratorItem::Value(ty, access) => (ty, access),
            IteratorItem::Tuple(id, access) => (Ty::Tuple(id), access),
        };
        match access {
            Some(access) => self.reference(access == BorrowAccess::Exclusive, ty),
            None => ty,
        }
    }

    /// The whole type that the written type `n` stands for.
    pub(super) fn whole(&mut self, n: &SyntaxNode) -> Whole {
        // An alias expansion is not in the source: what is wrong in its
        // alias is reported where the alias is declared.
        let discard = self.expanding.is_none() && detached(n);
        // What is written there names the alias, whose type is known.
        let written = discard.then(|| self.written_at(n)).flatten();
        let n = written.unwrap_or_else(|| n.clone());
        // The parameters of an instance differ each time, and what is wrong
        // in `n` is reported each time.
        let keep = self.env.is_empty();
        if let Some(&whole) = self.composites.read.get(&n).filter(|_| keep) {
            return whole;
        }
        let (reported, found) = (self.diags.len(), self.found);
        let whole = self.lower_node(&n);
        if keep && self.found == found {
            self.composites.read.insert(n, whole);
        }
        if discard {
            for d in self.diags.drain(reported..) {
                self.reported.remove(&(d.code, d.span));
            }
        }
        whole
    }

    /// Where `n`, a part of an expansion, is written, unless an alias around
    /// it stands for it there.
    fn written_at(&self, n: &SyntaxNode) -> Option<SyntaxNode> {
        let Some(parent) = n.parent() else {
            return Some(self.pkg.origin(n));
        };
        let around = self.written_at(&parent)?;
        let head = |n: &SyntaxNode| child(n, K::PATH).map(|p| p.text().to_string());
        let same = around.kind() == parent.kind() && head(&around) == head(&parent);
        let at = around
            .children_with_tokens()
            .nth(n.index())
            .filter(|_| same);
        at?.into_node()
    }

    /// The written type `n` seen as an item, its slots as they are compared.
    pub(super) fn written_item(&mut self, n: &SyntaxNode) -> IteratorItem {
        self.item_to(n, None)
    }

    /// `written_item`, with `over` as in `lower_to`.
    pub(super) fn item_to(&mut self, n: &SyntaxNode, over: Option<&mut Over>) -> IteratorItem {
        let whole = self.whole(n);
        let mut found = Over::default();
        let slot = self.compared_slot(whole.0, &mut found);
        self.pass_over(n, found, over);
        self.type_item(slot)
    }

    /// The part of `whole` that values are compared with: no tuple, set or
    /// iterator, no reference inside another type, and a list for a slice or
    /// an array. Only a list or a map keeps a tuple that it holds. Instances
    /// of generic types are built; one over a limit is unknown.
    pub(super) fn compared(&mut self, whole: Whole) -> (Ty, Over) {
        let mut over = Over::default();
        (self.compared_in(whole.0, &mut over), over)
    }

    fn compared_in(&mut self, t: Ty, over: &mut Over) -> Ty {
        if matches!(t, Ty::Ref(_) | Ty::Tuple(_) | Ty::Set(_) | Ty::Iter(_)) {
            return Ty::Unknown;
        }
        if let Some(&done) = self.composites.compared.get(&t) {
            return done;
        }
        let before = over.0.len();
        let compared = self.compared_new(t, over);
        // Over a limit it depends on how deep the instances nest here.
        if over.0.len() == before {
            self.composites.compared.insert(t, compared);
        }
        compared
    }

    fn compared_new(&mut self, t: Ty, over: &mut Over) -> Ty {
        #[cfg(test)]
        STEPS.set(STEPS.get() + 1);
        match t {
            Ty::List(i) => {
                let element = self.compared_item(self.composites.elems[i], over);
                Ty::List(self.composites.elems.id(element))
            }
            Ty::Slice(i) => {
                let element = self.compared_part(self.composites.elems[i], over);
                self.list_of(element)
            }
            Ty::Array(i) => {
                let element = self.compared_part(self.composites.arrays[i].0, over);
                self.list_of(element)
            }
            Ty::Map(i) => {
                let (key, value) = self.composites.maps[i];
                let entry = (
                    self.compared_part(key, over),
                    self.compared_item(value, over),
                );
                Ty::Map(self.composites.maps.id(entry))
            }
            Ty::Union(i) => {
                let UnionDef { set, ok } = self.unions[i as usize].clone();
                let ok = self.compared_part(ok, over);
                Ty::Union(self.union(set, ok))
            }
            Ty::Func(i) => {
                let mut def = self.fn_tys[i as usize].clone();
                if def.items.is_empty() {
                    let slots: Vec<Ty> = def
                        .params
                        .iter()
                        .map(|&p| self.compared_slot(p, over))
                        .collect();
                    def.items = (slots.iter())
                        .map(|&slot| match self.type_item(slot) {
                            IteratorItem::Value(_, None) => None,
                            item => Some(item),
                        })
                        .collect();
                }
                for part in def.params.iter_mut().chain([&mut def.ret]) {
                    *part = self.compared_part(*part, over);
                }
                self.fn_id(def)
            }
            Ty::Generic(i) => {
                let (generic, args) = self.composites.generics[i].clone();
                if generic == Generic::Sequence {
                    let element = self.compared_item(args[0], over);
                    return Ty::List(self.composites.elems.id(element));
                }
                let compared: Vec<Ty> = args.iter().map(|&a| self.compared_part(a, over)).collect();
                let mut inner = Over::default();
                let built = match generic {
                    Generic::Struct(name) => self
                        .build_struct(&name, compared, &mut inner)
                        .map(Ty::Struct),
                    Generic::Enum(g) => {
                        // `Option<&T>` is known without its payload.
                        let option = self.prelude_option_id() == Some(g);
                        let left_out = |(arg, &part): (&Ty, &Ty)| {
                            part == Ty::Unknown && !(option && matches!(arg, Ty::Ref(_)))
                        };
                        if args.iter().zip(&compared).any(left_out) {
                            return Ty::Unknown;
                        }
                        self.build_enum(g, compared, &mut inner).map(Ty::Enum)
                    }
                    Generic::Sequence => None,
                };
                // What is too large in its declaration is not written here.
                if let Some((_, limit, note)) = inner.0.into_iter().next() {
                    over.0.push((t, limit, note));
                }
                built.unwrap_or(Ty::Unknown)
            }
            _ => t,
        }
    }

    fn compared_part(&mut self, t: Ty, over: &mut Over) -> Ty {
        self.compared_in(t, over).erased()
    }

    /// The element of a list or the value of a map.
    fn compared_item(&mut self, t: Ty, over: &mut Over) -> Ty {
        match t {
            Ty::Tuple(_) => self.compared_slot(t, over),
            _ => self.compared_part(t, over),
        }
    }

    /// A slot of a tuple, or a parameter of a function type as the item that
    /// its callback gets: a reference stays one, to what is compared.
    fn compared_slot(&mut self, t: Ty, over: &mut Over) -> Ty {
        match t {
            Ty::Tuple(id) => {
                if let Some(&done) = self.composites.compared.get(&t) {
                    return done;
                }
                #[cfg(test)]
                STEPS.set(STEPS.get() + 1);
                let before = over.0.len();
                let slots = self.composites.tuples[id].clone();
                let slots = slots
                    .iter()
                    .map(|&slot| self.compared_slot(slot, over))
                    .collect();
                let tuple = Ty::Tuple(self.tuple_type(slots));
                if over.0.len() == before {
                    self.composites.compared.insert(t, tuple);
                }
                tuple
            }
            Ty::Ref(r) => {
                let (mutable, pointee) = self.composites.refs[r];
                let pointee = self.compared_item(pointee, over);
                self.reference(mutable, pointee)
            }
            Ty::Slice(_) => {
                let list = self.compared_part(t, over);
                self.reference(false, list)
            }
            _ => self.compared_part(t, over),
        }
    }

    /// Keeps the E0311 for the generic `kind` type `name`, declared at `at`
    /// when that is in this file. `many`: by the number of instances, not
    /// their depth.
    pub(super) fn went_over(&mut self, kind: &str, name: &str, at: Option<Span>, many: bool) {
        self.over_limit.get_or_insert_with(|| {
            let limit = if many {
                format!("checking the file needs more than {MAX_INSTANCES} generic {kind} types")
            } else {
                format!("generic {kind} types nest more than {MAX_INSTANCE_DEPTH} deep")
            };
            let message = format!("type `{name}` is too large: {limit}");
            Diagnostic::error("E0311", message, at.unwrap_or(0..0))
        });
    }

    /// Give `over` what `compared` found too large in `n`, or without it
    /// report E0311 at each place where that is written.
    pub(super) fn pass_over(&mut self, n: &SyntaxNode, found: Over, over: Option<&mut Over>) {
        if let Some(over) = over {
            return over.0.extend(found.0);
        }
        if found.0.is_empty() {
            return;
        }
        // An expansion has no place in the source.
        let n = &self.pkg.origin(n);
        let mut places: HashMap<Ty, Vec<SyntaxNode>> = HashMap::new();
        for t in n.descendants().filter(|t| t.kind().is_type()) {
            let (whole, _) = self.with_discarded_diagnostics(|c| c.whole(&t));
            places.entry(whole.0).or_default().push(t);
        }
        for (ty, limit, note) in found.0 {
            let mut at = places.get(&ty).cloned().unwrap_or_default();
            // It may be in an alias, which has no place of its own here.
            if at.is_empty() {
                at.push(n.clone());
            }
            for n in at {
                let d = Diagnostic::error(
                    "E0311",
                    format!(
                        "type `{}` is too large: {limit}",
                        n.text().to_string().trim()
                    ),
                    span(&n),
                )
                .with_note(note);
                self.report_once(&n, d);
            }
        }
    }

    /// The element of a list or the value of a map, see `compared_item`.
    pub(super) fn lower_held(&mut self, n: &SyntaxNode) -> Whole {
        match n.kind() {
            K::TUPLE_TYPE => self.lower_item(n),
            _ => self.lower_node(n),
        }
    }

    /// A type that `compared_slot` reads.
    pub(super) fn lower_item(&mut self, n: &SyntaxNode) -> Whole {
        match n.kind() {
            K::TUPLE_TYPE | K::REF_TYPE => self.lower_composite(n, true),
            _ => self.lower_node(n),
        }
    }

    /// A reference, slice, array or tuple type. `item`: `lower_item` reads it.
    pub(super) fn lower_composite(&mut self, n: &SyntaxNode, item: bool) -> Whole {
        let inner: Vec<SyntaxNode> = n.children().filter(|c| c.kind().is_type()).collect();
        let lower = |c: &mut Self| -> Vec<Ty> {
            let part = if item {
                Self::lower_item
            } else {
                Self::lower_node
            };
            inner.iter().map(|t| part(c, t).0).collect()
        };
        let parts = lower(self);
        Whole(match (n.kind(), parts.as_slice()) {
            (K::REF_TYPE, &[pointee]) => {
                let mutable = first_token(n, K::AMP_MUT).is_some();
                self.reference(mutable, pointee)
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
        })
    }

    /// `Set<T>` or `Iter<T>`, when `name` is one of them.
    pub(super) fn std_items(&mut self, args: &SyntaxNode, name: &str) -> Option<Whole> {
        let mut args = args.children().filter(|c| c.kind().is_type());
        let (Some(arg), None) = (args.next(), args.next()) else {
            return None;
        };
        let item = self.lower_node(&arg);
        let id = self.composites.elems.id(item.0);
        match name {
            "Set" => Some(Whole(Ty::Set(id))),
            "Iter" => Some(Whole(Ty::Iter(id))),
            _ => None,
        }
    }

    /// The alias that `n` names, with its type arguments.
    pub(super) fn alias_use(&mut self, n: &SyntaxNode) -> Option<AliasUse> {
        let (target, _) = self.alias_target(n, self.scope_mod())?;
        let args = child(n, K::GENERIC_ARGS);
        let args = (args.into_iter().flat_map(|args| args.children()))
            .filter(|c| c.kind().is_type())
            .map(|a| self.lower_node(&a).0)
            .collect();
        Some((target, args, self.cur))
    }

    pub(super) fn whole_list(&mut self, element: Whole) -> Whole {
        Whole(Ty::List(self.composites.elems.id(element.0)))
    }

    pub(super) fn whole_map(&mut self, key: Whole, value: Whole) -> Whole {
        Whole(Ty::Map(self.composites.maps.id((key.0, value.0))))
    }

    pub(super) fn whole_generic(&mut self, generic: Generic, args: Vec<Whole>) -> Whole {
        let args = args.into_iter().map(|a| a.0).collect();
        Whole(Ty::Generic(self.composites.generics.id((generic, args))))
    }

    pub(super) fn whole_union(&mut self, set: Option<Vec<u32>>, ok: Whole) -> Whole {
        Whole(Ty::Union(self.union_id(set, ok.0)))
    }

    pub(super) fn whole_fn(&mut self, params: Vec<Whole>, ret: Whole, escaping: bool) -> Whole {
        Whole(self.fn_id(FnTy {
            params: params.into_iter().map(|p| p.0).collect(),
            items: Vec::new(),
            ret: ret.0,
            ret_access: None,
            escaping,
        }))
    }

    /// How a value of type `t` refers to another, as the type says: `str` and
    /// `&str` are one type.
    pub(super) fn result_access(&self, t: Ty) -> Option<BorrowAccess> {
        match self.type_item(t) {
            IteratorItem::Value(_, access) | IteratorItem::Tuple(_, access) => access,
        }
    }

    /// Whether `t` is `&mut str`, however it is written.
    pub(super) fn refers_to_view(&self, t: Whole) -> bool {
        matches!(t.0, Ty::Ref(r) if self.composites.refs[r].1 == Ty::Str)
    }

    /// The whole type of a compared type, as the argument of an instance is
    /// one: a generic type is its name and arguments again. Whether a list in
    /// it was written as one is not known.
    pub(super) fn whole_of(&mut self, t: Ty) -> Whole {
        if let Some(&done) = self.composites.whole_of.get(&t) {
            return done;
        }
        #[cfg(test)]
        STEPS.set(STEPS.get() + 1);
        let whole = self.whole_of_new(t);
        self.composites.whole_of.insert(t, whole);
        whole
    }

    fn whole_of_new(&mut self, t: Ty) -> Whole {
        let all = |c: &mut Self, parts: &[Ty]| -> Vec<Whole> {
            parts.iter().map(|&part| c.whole_of(part)).collect()
        };
        match t {
            Ty::List(i) => {
                let element = self.whole_of(self.composites.elems[i]);
                self.whole_generic(Generic::Sequence, vec![element])
            }
            Ty::Map(i) => {
                let (key, value) = self.composites.maps[i];
                let (key, value) = (self.whole_of(key), self.whole_of(value));
                self.whole_map(key, value)
            }
            Ty::Ref(i) => {
                let (mutable, pointee) = self.composites.refs[i];
                let pointee = self.whole_of(pointee).0;
                Whole(self.reference(mutable, pointee))
            }
            Ty::Tuple(i) => {
                let slots = self.composites.tuples[i].clone();
                let slots = all(self, &slots).into_iter().map(|slot| slot.0).collect();
                Whole(Ty::Tuple(self.tuple_type(slots)))
            }
            Ty::Union(i) => {
                let UnionDef { set, ok } = self.unions[i as usize].clone();
                let ok = self.whole_of(ok);
                self.whole_union(set, ok)
            }
            Ty::Func(i) => {
                let mut def = self.fn_tys[i as usize].clone();
                // The items repeat what the whole parameters say.
                for (i, item) in std::mem::take(&mut def.items).into_iter().enumerate() {
                    if let Some(item) = item {
                        def.params[i] = self.item_type(item);
                    }
                }
                for part in def.params.iter_mut().chain([&mut def.ret]) {
                    *part = self.whole_of(*part).0;
                }
                Whole(self.fn_id(def))
            }
            Ty::Struct(i) if !self.structs[i as usize].args.is_empty() => {
                let def = &self.structs[i as usize];
                let (name, args) = (def.name.as_str().into(), def.args.clone());
                let args = all(self, &args);
                self.whole_generic(Generic::Struct(name), args)
            }
            Ty::Enum(i) => match self.enums[i as usize].generic.clone() {
                // `Option<&T>` is known without its payload.
                Some((g, args)) if !args.contains(&Ty::Unknown) => {
                    let args = all(self, &args);
                    self.whole_generic(Generic::Enum(g), args)
                }
                _ => t.into(),
            },
            _ => t.into(),
        }
    }

    /// What `ok` is, when it cannot be the success type of an error union.
    pub(super) fn no_success_type(&self, ok: Whole) -> Option<&'static str> {
        match ok.0 {
            Ty::Union(_) => Some("an error union"),
            Ty::Enum(id) if self.enums[id as usize].error_set => Some("an error set"),
            _ => None,
        }
    }

    /// A type's name for messages. Not an identity: long names are cut.
    pub(super) fn tn(&self, t: impl Into<Whole>) -> String {
        let mut out = String::new();
        self.write_tn(t.into().0, &mut out);
        cut_type_name(out)
    }

    /// What is wrong in the written type `n`, whether or not a value has it,
    /// and E0311 for a tuple in it with too many slots. Every other reading
    /// of a type may drop what it finds: it is said here. An alias is
    /// reported where it is used.
    pub(super) fn check_written(&mut self, n: &SyntaxNode) {
        let inside = |a: SyntaxNode| a.kind().is_type() || a.kind() == K::TYPE_ALIAS;
        if !n.kind().is_type() || n.ancestors().skip(1).any(inside) {
            return;
        }
        let whole = self.whole(n);
        if self.part_facts(whole.0).too_wide {
            self.diags.push(crate::moves::tuple_too_large(span(n)));
        }
    }

    fn part_facts(&self, t: Ty) -> PartFacts {
        if let Some(&facts) = self.composites.part_facts.borrow().get(&t) {
            return facts;
        }
        let mut facts = PartFacts {
            known: match t {
                Ty::Array(i) => self.composites.arrays[i].1.is_some(),
                Ty::Union(u) => self.unions[u as usize].set.is_some(),
                Ty::Generic(i) => self.composites.generics[i].0 != Generic::Sequence,
                _ => t != Ty::Unknown,
            },
            params: matches!(t, Ty::Param(_)),
            typed: t != Ty::Unknown,
            number: matches!(t, Ty::IntLit | Ty::Int(Int::I64) | Ty::F64),
            never: t == Ty::Never,
            holds_slice: false,
            slots: 0,
            too_wide: false,
        };
        self.any_part(t, |part| {
            let inner = self.part_facts(part);
            facts.known &= inner.known;
            facts.params |= inner.params;
            facts.typed &= inner.typed;
            facts.number |= inner.number;
            facts.never |= inner.never;
            facts.holds_slice |= matches!(part, Ty::Slice(_)) || inner.holds_slice;
            facts.slots = facts.slots.saturating_add(inner.slots);
            facts.too_wide |= inner.too_wide;
            false
        });
        if let Ty::Func(f) = t {
            let items = self.fn_tys[f as usize].items.iter().flatten();
            facts.params |= items.copied().any(|item| match item {
                IteratorItem::Value(ty, _) => self.has_params(ty),
                IteratorItem::Tuple(id, _) => self.has_params(Ty::Tuple(id)),
            });
        }
        let option = self.prelude_option_id();
        match t {
            Ty::Tuple(_) => {
                facts.too_wide |= facts.slots > MAX_TUPLE_SLOTS;
                facts.slots = facts.slots.saturating_add(1);
            }
            Ty::List(_) | Ty::Iter(_) => {}
            Ty::Generic(i) if matches!(self.composites.generics[i].0, Generic::Enum(g) if Some(g) == option) =>
                {}
            _ => facts.slots = 1,
        }
        self.composites.part_facts.borrow_mut().insert(t, facts);
        facts
    }

    /// `T` where `e` is a `Set<T>`.
    pub(super) fn set_item(&mut self, e: &SyntaxNode) -> Option<Ty> {
        if let Some(IteratorValue::Set(item, _)) = self.iterator_value(e) {
            return Some(item);
        }
        let e = Self::ungroup_expr(e);
        let name = first_token(&e, K::IDENT).filter(|_| e.kind() == K::FIELD_EXPR)?;
        let base = e.children().find(|c| is_expr(c.kind()))?;
        let Ty::Struct(id) = self.receiver_type(&base) else {
            return None;
        };
        let mut fields = self.structs[id as usize].fields.iter();
        match fields.find(|f| f.name == name.text())?.written.0 {
            Ty::Set(item) => Some(self.compared(Whole(self.composites.elems[item])).0),
            _ => None,
        }
    }

    /// The type of a value as patterns compare it. Unlike other places, they
    /// look into tuples, sets and iterators. `never` can be any of them.
    pub(super) fn matched(&mut self, whole: Whole) -> Ty {
        match self.deref_ty(whole.0) {
            t @ (Ty::Tuple(_) | Ty::Set(_) | Ty::Iter(_)) => t,
            Ty::Never => Ty::Unknown,
            t => self.compared(Whole(t)).0,
        }
    }

    /// Whether every part of `t` is known.
    pub(super) fn is_known(&self, t: Ty) -> bool {
        self.part_facts(t).known
    }

    /// Whether no part of `t` is unknown.
    pub(super) fn fully_known(&self, t: Ty) -> bool {
        self.part_facts(t).typed
    }

    /// Whether `t` holds the type of a number by default, and whether `never`.
    pub(super) fn holds_default(&self, t: Ty) -> (bool, bool) {
        let facts = self.part_facts(t);
        (facts.number, facts.never)
    }

    /// Whether `t` mentions a type parameter.
    pub(super) fn has_params(&self, t: Ty) -> bool {
        self.part_facts(t).params
    }

    /// Whether `t` holds a slice inside another type, as `Option<[]T>` does.
    pub(super) fn holds_slice(&self, t: Whole) -> bool {
        self.part_facts(t.0).holds_slice
    }

    /// Whether two written types are the same, or None when a part of them is
    /// unknown: `(i64, _)` need not be the same type as `(i64, _)`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no check compares whole types yet")
    )]
    pub(super) fn same_type(&self, a: Whole, b: Whole) -> Option<bool> {
        let known = self.part_facts(a.0).known && self.part_facts(b.0).known;
        known.then_some(a.0 == b.0)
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
            Ty::Generic(i) => parts.generics[i].1.iter().any(|&a| test(a)),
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
    pub(super) fn shown_type(&self, e: &SyntaxNode, t: Ty) -> Whole {
        if !self.record_types {
            return t.into();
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
        written.map_or(t.into(), |w| w.or(t))
    }
}

#[cfg(test)]
thread_local! {
    /// How many types were read or compared, each part counted.
    pub(crate) static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `same_type` for the written types of the last two parameters, or for the
/// first field of the struct that the first one is.
#[cfg(test)]
pub(crate) fn same_parameters(pkg: &Pkg, field: bool) -> Option<bool> {
    let reads = HashSet::new();
    let mut c = declared(pkg, 0, false, &reads);
    let params = pkg.mods[0].root.descendants();
    let types: Vec<SyntaxNode> = (params.filter(|n| n.kind() == K::PARAM))
        .filter_map(|p| p.children().find(|c| c.kind().is_type()))
        .collect();
    let [.., a, b] = types.as_slice() else {
        panic!("no parameters");
    };
    let (mut a, b) = (c.whole(a), c.whole(b));
    if field {
        let Ty::Struct(id) = c.compared(a).0 else {
            panic!("no struct");
        };
        a = c.structs[id as usize].fields[0].written;
    }
    c.same_type(a, b)
}
