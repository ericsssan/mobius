//! The tables behind [`Ty`]: each distinct list of slots, element type,
//! reference and map is stored once, so equal types have equal indices and a
//! tuple of tuples costs one entry per level.

use std::cell::RefCell;
use std::ops::{Deref, Index};

use super::*;

/// A type as it is written, with all its parts. A value has the part of it
/// that `compared` gives, which is a plain [`Ty`]. Two whole types are not
/// compared by their index, see `same_type`.
#[derive(Clone, Copy)]
pub(super) struct Whole(Ty);

impl Whole {
    pub(super) const UNKNOWN: Self = Whole(Ty::Unknown);

    /// For a message.
    pub(super) fn ty(self) -> Ty {
        self.0
    }

    /// For a message: `t` where no type is written.
    pub(super) fn or(self, t: Ty) -> Ty {
        if self.0 == Ty::Unknown { t } else { self.0 }
    }
}

/// The fields of a struct or the cases of an enum. An instance of a generic
/// one that only a whole type names has none yet: `compared` builds it, so the
/// type of a value always has them.
pub(super) struct Built<T>(Option<Vec<T>>);

impl<T> Built<T> {
    pub(super) const NAMED: Self = Built(None);

    pub(super) fn built(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn of(parts: Vec<T>) -> Self {
        Built(Some(parts))
    }
}

impl<T> Deref for Built<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        (self.0.as_deref()).expect("the instance is only named, `compared` builds it")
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
    /// No part is unknown, nor is the length of an array.
    known: bool,
    /// A slice is inside another type, as in `Option<[]T>`.
    holds_slice: bool,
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
    part_facts: RefCell<HashMap<Ty, PartFacts>>,
    /// What `compared` gives for a type, and for a tuple its slots compared.
    compared: HashMap<Ty, Ty>,
    /// The whole type of each alias with the type arguments it is used with.
    pub(super) aliases: HashMap<(SyntaxNode, Vec<Ty>), Ty>,
    /// What `whole` gave for a node.
    read: HashMap<SyntaxNode, Ty>,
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
            Some(BorrowAccess::Shared) if ty == Ty::Str => ty,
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
        let keep = self.env.is_empty() && self.reported.is_empty();
        if let Some(&ty) = self.composites.read.get(&n).filter(|_| keep) {
            return Whole(ty);
        }
        let reported = self.diags.len();
        let ty = self.lower_node(&n);
        if keep && self.diags.len() == reported {
            self.composites.read.insert(n, ty);
        }
        if discard {
            for d in self.diags.drain(reported..) {
                self.reported.remove(&(d.code, d.span));
            }
        }
        Whole(ty)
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
        let whole = self.whole(n);
        let slot = self.compared_slot(whole.0);
        if !self.too_large.is_empty() {
            self.report_too_large(n);
        }
        self.type_item(slot)
    }

    /// The part of `whole` that values are compared with: no tuple, set or
    /// iterator, no reference inside another type, and a list for a slice or
    /// an array. Only a list or a map keeps a tuple that it holds. Instances
    /// of generic types are built; one over a limit is unknown and noted in
    /// `too_large`.
    pub(super) fn compared(&mut self, whole: Whole) -> Ty {
        let t = whole.0;
        if matches!(t, Ty::Ref(_) | Ty::Tuple(_) | Ty::Set(_) | Ty::Iter(_)) {
            return Ty::Unknown;
        }
        if let Some(&done) = self.composites.compared.get(&t) {
            return done;
        }
        let compared = self.compared_new(t);
        // Over a limit it depends on how deep the instances nest here.
        if self.too_large.is_empty() && !self.struct_too_deep {
            self.composites.compared.insert(t, compared);
        }
        compared
    }

    fn compared_new(&mut self, t: Ty) -> Ty {
        #[cfg(test)]
        STEPS.set(STEPS.get() + 1);
        match t {
            Ty::List(i) => {
                let element = self.compared_item(self.composites.elems[i]);
                Ty::List(self.composites.elems.id(element))
            }
            Ty::Slice(i) => {
                let element = self.compared_part(self.composites.elems[i]);
                self.list_of(element)
            }
            Ty::Array(i) => {
                let element = self.compared_part(self.composites.arrays[i].0);
                self.list_of(element)
            }
            Ty::Map(i) => {
                let (key, value) = self.composites.maps[i];
                let entry = (self.compared_part(key), self.compared_item(value));
                Ty::Map(self.composites.maps.id(entry))
            }
            Ty::Union(i) => {
                let UnionDef { set, ok } = self.unions[i as usize].clone();
                let ok = self.compared_part(ok);
                Ty::Union(self.union(set, ok))
            }
            Ty::Func(i) => {
                let mut def = self.fn_tys[i as usize].clone();
                if def.items.is_empty() {
                    let slots: Vec<Ty> =
                        def.params.iter().map(|&p| self.compared_slot(p)).collect();
                    def.items = (slots.iter())
                        .map(|&slot| match self.type_item(slot) {
                            IteratorItem::Value(_, None) => None,
                            item => Some(item),
                        })
                        .collect();
                }
                for part in def.params.iter_mut().chain([&mut def.ret]) {
                    *part = self.compared_part(*part);
                }
                self.fn_id(def)
            }
            Ty::Struct(i) if !self.structs[i as usize].args.is_empty() => {
                let name = self.instance_of[&i].clone();
                let args = self.structs[i as usize].args.clone();
                let args = args.iter().map(|&a| self.compared_part(a)).collect();
                if self.struct_depth == 0 {
                    self.struct_too_deep = false;
                }
                let id = self.struct_instance(&name, args);
                if self.struct_depth == 0 && std::mem::take(&mut self.struct_too_deep) {
                    self.too_large.push((
                        t,
                        format!("generic struct types nest more than {MAX_INSTANCE_DEPTH} deep"),
                        "a generic struct whose fields grow its own type arguments, such as `struct S<T> { next: List<S<List<T>>> }`, has no finite set of types",
                    ));
                }
                id.map_or(Ty::Unknown, Ty::Struct)
            }
            Ty::Enum(i) => {
                let Some((generic, args)) = self.enums[i as usize].generic.clone() else {
                    return t;
                };
                let compared: Vec<Ty> = args.iter().map(|&a| self.compared_part(a)).collect();
                // `Option<&T>` is known without its payload.
                let option = self.prelude_option_id() == Some(generic);
                let left_out = |(arg, &part): (&Ty, &Ty)| {
                    part == Ty::Unknown && !(option && matches!(arg, Ty::Ref(_)))
                };
                if args.iter().zip(&compared).any(left_out) {
                    return Ty::Unknown;
                }
                let id = self.instantiate(generic, compared);
                if id.is_none() {
                    let limit = if self.instance_count >= MAX_INSTANCES {
                        format!("the file needs more than {MAX_INSTANCES} generic enum types")
                    } else {
                        format!("generic enum types nest more than {MAX_INSTANCE_DEPTH} deep")
                    };
                    self.too_large.push((
                        t,
                        limit,
                        "a generic enum whose cases grow its own type arguments, such as `enum E<T> { A(E<Option<T>>) }`, has no finite set of types",
                    ));
                }
                id.map_or(Ty::Unknown, Ty::Enum)
            }
            _ => t,
        }
    }

    fn compared_part(&mut self, t: Ty) -> Ty {
        self.compared(Whole(t)).erased()
    }

    /// The element of a list or the value of a map.
    fn compared_item(&mut self, t: Ty) -> Ty {
        match t {
            Ty::Tuple(_) => self.compared_slot(t),
            _ => self.compared_part(t),
        }
    }

    /// A slot of a tuple, or a parameter of a function type as the item that
    /// its callback gets: a reference stays one, to what is compared.
    fn compared_slot(&mut self, t: Ty) -> Ty {
        match t {
            Ty::Tuple(id) => {
                if let Some(&done) = self.composites.compared.get(&t) {
                    return done;
                }
                #[cfg(test)]
                STEPS.set(STEPS.get() + 1);
                let slots = self.composites.tuples[id].clone();
                let slots = slots.iter().map(|&slot| self.compared_slot(slot)).collect();
                let tuple = Ty::Tuple(self.tuple_type(slots));
                if self.too_large.is_empty() && !self.struct_too_deep {
                    self.composites.compared.insert(t, tuple);
                }
                tuple
            }
            Ty::Ref(r) => {
                let (mutable, pointee) = self.composites.refs[r];
                let pointee = self.compared_item(pointee);
                self.reference(mutable, pointee)
            }
            Ty::Slice(_) => {
                let list = self.compared_part(t);
                self.reference(false, list)
            }
            _ => self.compared_part(t),
        }
    }

    /// E0311 for what `compared` found too large in `n`, at each place where
    /// it is written.
    pub(super) fn report_too_large(&mut self, n: &SyntaxNode) {
        for (ty, limit, note) in std::mem::take(&mut self.too_large) {
            let mut at: Vec<SyntaxNode> = n.descendants().filter(|t| t.kind().is_type()).collect();
            at.retain(|t| {
                let (whole, _) = self.with_discarded_diagnostics(|c| c.lower_node(t));
                whole == ty
            });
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
    pub(super) fn lower_held(&mut self, n: &SyntaxNode) -> Ty {
        match n.kind() {
            K::TUPLE_TYPE => self.lower_item(n),
            _ => self.lower_node(n),
        }
    }

    /// A type that `compared_slot` reads.
    pub(super) fn lower_item(&mut self, n: &SyntaxNode) -> Ty {
        match n.kind() {
            K::TUPLE_TYPE | K::REF_TYPE => self.lower_composite(n, true),
            _ => self.lower_node(n),
        }
    }

    /// A reference, slice, array or tuple type. `item`: `lower_item` reads it.
    pub(super) fn lower_composite(&mut self, n: &SyntaxNode, item: bool) -> Ty {
        let inner: Vec<SyntaxNode> = n.children().filter(|c| c.kind().is_type()).collect();
        let lower = |c: &mut Self| -> Vec<Ty> {
            let part = if item {
                Self::lower_item
            } else {
                Self::lower_node
            };
            inner.iter().map(|t| part(c, t)).collect()
        };
        let parts = match n.kind() {
            // No value is compared with these parts. `check_types` reports
            // what is wrong in them.
            K::REF_TYPE | K::TUPLE_TYPE if !item => self.with_discarded_diagnostics(lower).0,
            _ => lower(self),
        };
        match (n.kind(), parts.as_slice()) {
            (K::REF_TYPE, &[pointee]) => {
                let mutable = first_token(n, K::AMP_MUT).is_some();
                // `str` is another name for `&str`.
                let named = self.pkg.expand(&inner[0]);
                let str = child(&named, K::PATH).is_some_and(|p| p.text() == "str");
                if str && !mutable {
                    return pointee;
                }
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
        }
    }

    /// `Set<T>` or `Iter<T>`, when `name` is one of them.
    pub(super) fn std_items(&mut self, args: &SyntaxNode, name: &str) -> Option<Ty> {
        let mut args = args.children().filter(|c| c.kind().is_type());
        let (Some(arg), None) = (args.next(), args.next()) else {
            return None;
        };
        let (item, _) = self.with_discarded_diagnostics(|c| c.lower_node(&arg));
        let id = self.composites.elems.id(item);
        match name {
            "Set" => Some(Ty::Set(id)),
            "Iter" => Some(Ty::Iter(id)),
            _ => None,
        }
    }

    /// The alias that `n` names, with its type arguments.
    pub(super) fn alias_use(&mut self, n: &SyntaxNode) -> Option<(SyntaxNode, Vec<Ty>)> {
        // While declarations are read, their types are not known yet.
        if self.declaring {
            return None;
        }
        let (target, _) = self.alias_target(n, self.scope_mod())?;
        let args = child(n, K::GENERIC_ARGS);
        let args = (args.into_iter().flat_map(|args| args.children()))
            .filter(|c| c.kind().is_type())
            .map(|a| self.lower_node(&a))
            .collect();
        Some((target, args))
    }

    /// The instance of the generic struct `name`, which may be only named.
    pub(super) fn named_struct(&mut self, name: &str, args: Vec<Ty>) -> Option<u32> {
        let key = (name.to_string(), args);
        if let Some(&id) = self.struct_instances.get(&key) {
            return Some(id);
        }
        let generic = self.generic_structs.get(name)?;
        if generic.params.len() != key.1.len() {
            return None;
        }
        let id = self.structs.len() as u32;
        self.structs.push(StructDef {
            name: name.to_string(),
            args: key.1.clone(),
            fields: Built::NAMED,
            module: generic.module,
        });
        self.unbuilt_structs += 1;
        self.struct_display
            .insert(id, self.instance_name(name, &key.1));
        self.instance_of.insert(id, name.to_string());
        self.struct_instances.insert(key, id);
        Some(id)
    }

    /// The instance of the generic enum `g`, which may be only named.
    pub(super) fn named_enum(&mut self, g: u32, args: Vec<Ty>) -> u32 {
        let key = (g, args);
        if let Some(&id) = self.instances.get(&key) {
            return id;
        }
        let id = self.enums.len() as u32;
        let def = &self.generics[g as usize];
        self.enums.push(EnumDef {
            display: self.instance_name(&def.name, &key.1),
            name: def.name.clone(),
            name_span: def.name_span.clone(),
            cases: Built::NAMED,
            generic: Some(key.clone()),
            error_set: false,
            foreign: def.module.is_some(),
        });
        self.instances.insert(key, id);
        id
    }

    fn part_facts(&self, t: Ty) -> PartFacts {
        if let Some(&facts) = self.composites.part_facts.borrow().get(&t) {
            return facts;
        }
        let mut facts = PartFacts {
            known: match t {
                Ty::Array(i) => self.composites.arrays[i].1.is_some(),
                _ => t != Ty::Unknown,
            },
            holds_slice: false,
        };
        self.any_part(t, |part| {
            let inner = self.part_facts(part);
            facts.known &= inner.known;
            facts.holds_slice |= matches!(part, Ty::Slice(_)) || inner.holds_slice;
            false
        });
        self.composites.part_facts.borrow_mut().insert(t, facts);
        facts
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
        written.map_or(t, |w| w.or(t))
    }
}

#[cfg(test)]
thread_local! {
    /// How many types were read or compared, each part counted.
    pub(crate) static STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `same_type` for the written types of parameters 0 and 1, 2 and 3 and so
/// on of the last function.
#[cfg(test)]
pub(crate) fn same_parameter_types(pkg: &Pkg) -> Vec<Option<bool>> {
    let reads = HashSet::new();
    let mut c = declared(pkg, 0, false, &reads);
    let functions = pkg.mods[0]
        .root
        .children()
        .filter_map(|f| child(&f, K::PARAM_LIST));
    let params = functions.last().unwrap();
    let types: Vec<Whole> = (params.children())
        .filter_map(|p| p.children().find(|c| c.kind().is_type()))
        .map(|t| c.whole(&t))
        .collect();
    types
        .chunks(2)
        .map(|two| c.same_type(two[0], two[1]))
        .collect()
}
