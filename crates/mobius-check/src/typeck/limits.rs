//! The limits on instances of generic types (spec §4.6). An instance is built
//! once and then reused, also by declarations that did not build it, so what
//! a file needs is followed through the instances themselves. A type whose
//! `compared` is kept is followed the same way.

use std::collections::{HashMap, HashSet};

use mobius_diagnostics::{Diagnostic, Span};

use super::{Checker, MAX_INSTANCE_DEPTH, MAX_INSTANCES, Ty};

/// Instances whose arguments are not all types, which the checker makes for
/// its own use, do not count. This only stops them from growing without end.
const MAX_OPEN_INSTANCES: usize = 4 * MAX_INSTANCES;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Struct,
    Enum,
}

/// A generic type of which an instance was not built.
#[derive(Clone)]
pub(super) struct Refused {
    pub(super) kind: Kind,
    pub(super) name: String,
    /// Where it is declared, when that is in this file.
    pub(super) at: Option<Span>,
    /// By the number of instances, not their depth.
    pub(super) many: bool,
}

#[derive(Default)]
pub(super) struct Limits {
    /// The types being built, outermost first.
    building: Vec<Ty>,
    /// What building a type asked for.
    parts: HashMap<Ty, Vec<Ty>>,
    /// The types that have a part which was not built.
    cut: HashMap<Ty, Refused>,
    /// The instances looked through; the flag is set for those of this file.
    seen: HashSet<(Ty, bool)>,
    /// How many structs and enums this file needs.
    needed: [usize; 2],
    /// How many were built for the module being read: structs and enums,
    /// then the open ones of each.
    built: [usize; 4],
    /// While another module's declarations are read: whether this file
    /// imports it.
    other: Option<bool>,
    /// The outermost type written in this file that is being read.
    written: Option<Span>,
    /// E0311 for the first limit that this file went over, kept apart from
    /// the diagnostics, which may be dropped where it is found.
    pub(super) over: Option<Diagnostic>,
}

impl Checker<'_> {
    /// Starts on the declarations of another module, `imported` or not, or
    /// with `None` on this file.
    pub(super) fn read_module(&mut self, imported: Option<bool>) {
        self.limits.other = imported;
        self.limits.built = [0; 4];
        // What this file asks for has to reach the instances.
        self.composites.compared.clear();
    }

    /// Whether a type is being built.
    fn building(&self) -> bool {
        !self.limits.building.is_empty()
    }

    /// Runs `f` on a type written at `at`, where a limit is then reported.
    pub(super) fn reading<T>(&mut self, at: Span, f: impl FnOnce(&mut Self) -> T) -> T {
        let outermost = self.limits.written.is_none() && self.cur.is_none() && !self.building();
        if outermost {
            self.limits.written = Some(self.expanding.clone().unwrap_or(at));
        }
        let value = f(self);
        if outermost {
            self.limits.written = None;
        }
        value
    }

    fn is_open(&self, t: Ty) -> bool {
        let facts = self.part_facts(t);
        facts.params || !facts.typed
    }

    /// Whether one more instance with arguments `args` is too many.
    pub(super) fn too_many(&self, kind: Kind, args: &[Ty]) -> bool {
        let open = args.iter().any(|&a| self.is_open(a));
        let max = if open {
            MAX_OPEN_INSTANCES
        } else {
            MAX_INSTANCES
        };
        self.limits.built[kind as usize + 2 * usize::from(open)] >= max
    }

    /// Counts the new instance `t` and runs `f`, which builds its parts.
    pub(super) fn build<T>(
        &mut self,
        kind: Kind,
        t: Ty,
        args: &[Ty],
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let open = args.iter().any(|&a| self.is_open(a));
        self.limits.built[kind as usize + 2 * usize::from(open)] += 1;
        self.part(t, f)
    }

    /// Runs `f`, which builds the parts of `t`, and asks for `t`.
    pub(super) fn part<T>(&mut self, t: Ty, f: impl FnOnce(&mut Self) -> T) -> T {
        self.limits.building.push(t);
        let value = f(self);
        self.limits.building.pop();
        self.ask_for(t);
        value
    }

    /// Notes that `t`, built before, was asked for.
    pub(super) fn ask_for(&mut self, t: Ty) {
        if let Some(&whole) = self.limits.building.last() {
            self.limits.parts.entry(whole).or_default().push(t);
            return;
        }
        let own = self.limits.other.is_none();
        if self.limits.other == Some(false) {
            return;
        }
        let mut next = vec![t];
        while let Some(t) = next.pop() {
            if !self.limits.seen.insert((t, own)) {
                continue;
            }
            // The module that needs too many instances counts and reports
            // them itself.
            let cut = self.limits.cut.get(&t).filter(|r| own || !r.many);
            if let Some(refused) = cut.cloned() {
                self.went_over(refused);
            }
            if own && !self.is_open(t) {
                self.count(t);
            }
            next.extend(self.limits.parts.get(&t).into_iter().flatten());
        }
    }

    /// One more instance that this file needs, built for it or before.
    fn count(&mut self, t: Ty) {
        let (kind, name) = match t {
            Ty::Struct(id) if self.instance_of.contains_key(&id) => {
                (Kind::Struct, &self.structs[id as usize].name)
            }
            Ty::Enum(id) if self.enums[id as usize].generic.is_some() => {
                (Kind::Enum, &self.enums[id as usize].name)
            }
            _ => return,
        };
        let name = name.clone();
        self.limits.needed[kind as usize] += 1;
        if self.limits.needed[kind as usize] > MAX_INSTANCES {
            let (at, many) = (None, true);
            self.went_over(Refused {
                kind,
                name,
                at,
                many,
            });
        }
    }

    /// An instance was not built.
    pub(super) fn refuse(&mut self, refused: Refused) {
        if let Some(&whole) = self.limits.building.last() {
            self.limits.cut.entry(whole).or_insert(refused);
        } else if self.limits.other.is_none() {
            self.went_over(refused);
        }
    }

    /// Keeps the E0311 for the first limit that this file went over.
    fn went_over(&mut self, refused: Refused) {
        let Refused {
            kind,
            name,
            at,
            many,
        } = refused;
        let at = self.limits.written.clone().or(at).unwrap_or(0..0);
        self.limits.over.get_or_insert_with(|| {
            let kind = match kind {
                Kind::Struct => "struct",
                Kind::Enum => "enum",
            };
            let limit = if many {
                format!("checking the file needs more than {MAX_INSTANCES} generic {kind} types")
            } else {
                format!("generic {kind} types nest more than {MAX_INSTANCE_DEPTH} deep")
            };
            Diagnostic::error("E0311", format!("type `{name}` is too large: {limit}"), at)
        });
    }
}
