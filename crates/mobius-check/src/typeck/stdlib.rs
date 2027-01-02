//! The standard library as `std.mob` declares it: which names it has, and the
//! whole type of each signature for one kind of receiver.

use super::*;

const DECLARATIONS: &str = include_str!("../std.mob");

thread_local! {
    /// Each block of `std.mob` with its functions, read once.
    static BLOCKS: Vec<(String, Vec<(String, SyntaxNode)>)> = blocks();
}

fn blocks() -> Vec<(String, Vec<(String, SyntaxNode)>)> {
    let name = |n: &SyntaxNode| {
        first_token(n, K::IDENT).map_or_else(String::new, |t| t.text().to_string())
    };
    let root = mobius_syntax::parse(DECLARATIONS).syntax();
    let declared = root.children().filter(|c| c.kind() == K::TRAIT_DECL);
    declared
        .map(|block| {
            let functions = block.descendants().filter(|f| f.kind() == K::FN_DECL);
            (name(&block), functions.map(|f| (name(&f), f)).collect())
        })
        .collect()
}

/// The names that `block` declares, in the order of the file.
pub(super) fn names(block: &str) -> Vec<String> {
    BLOCKS.with(|blocks| {
        let found = blocks.iter().filter(|(b, _)| b == block);
        found
            .flat_map(|(_, f)| f.iter().map(|(n, _)| n.clone()))
            .collect()
    })
}

fn declared(block: &str, name: &str) -> Option<SyntaxNode> {
    BLOCKS.with(|blocks| {
        let (_, functions) = blocks.iter().find(|(b, _)| b == block)?;
        let (_, f) = functions.iter().find(|(n, _)| n == name)?;
        Some(f.clone())
    })
}

/// Whether `block` declares `name`.
pub(super) fn declares(block: &str, name: &str) -> bool {
    declared(block, name).is_some()
}

/// The written result of `f`, as text without spaces.
fn result_text(f: &SyntaxNode) -> Option<String> {
    let result = child(f, K::RET_TYPE)?;
    let result = result.children().find(|c| c.kind().is_type())?;
    Some(result.text().to_string().trim().to_string())
}

/// What `test` says of the block and written result of each `name`.
fn results(name: &str, mut test: impl FnMut(&str, Option<String>)) {
    BLOCKS.with(|blocks| {
        for (block, functions) in blocks {
            for (_, f) in functions.iter().filter(|(n, _)| n == name) {
                test(block, result_text(f));
            }
        }
    });
}

/// Whether some `name` gives a collection of the receiver's own elements.
pub(super) fn keeps_elements(name: &str) -> bool {
    let mut keeps = false;
    results(name, |block, result| {
        keeps |= match result.as_deref() {
            Some("List<T>" | "Iter<T>" | "Iter<&T>" | "Iter<&mut T>") => true,
            Some("Self") => block == "Clone",
            _ => false,
        }
    });
    keeps
}

/// Whether the `name` of a string gives a string.
pub(super) fn gives_string(name: &str) -> bool {
    let mut string = false;
    results(name, |block, result| {
        string |= matches!(block, "Str" | "String")
            && matches!(&result, Some(r) if r == "String" || r == "&str");
    });
    string
}

/// What the string method `name` iterates over: `Some(1)` for strings,
/// `Some(0)` for characters and bytes.
pub(super) fn string_items(name: &str) -> Option<u32> {
    let mut items = None;
    results(name, |block, result| {
        if matches!(block, "Str" | "String") {
            items = items.or(match result.as_deref() {
                Some("Iter<&str>") => Some(1),
                Some("Iter<char>" | "Iter<u8>") => Some(0),
                _ => None,
            });
        }
    });
    items
}

/// Whether the `name` of a list or a map gives a length, an index or a
/// position.
pub(super) fn gives_index(name: &str) -> bool {
    let mut index = false;
    results(name, |block, result| {
        index |= matches!(block, "Seq" | "Map")
            && matches!(result.as_deref(), Some("i64" | "Option<i64>"));
    });
    index
}

/// Whether every `name` gives a value that std alone makes: no collection,
/// and nothing made of the receiver's or a caller's types.
pub(super) fn gives_std_value(name: &str) -> bool {
    let (mut found, mut all) = (false, true);
    results(name, |block, result| {
        found = true;
        all &= result.is_some_and(|r| {
            let number = block == "Number" || r == "T" && name == "sum";
            let generic = r
                .split(|c: char| !c.is_alphanumeric())
                .any(|part| matches!(part, "T" | "K" | "V" | "U" | "A" | "E" | "Self"));
            let collection = ["List<", "Iter<", "Set<", "Map<"]
                .iter()
                .any(|c| r.starts_with(c));
            !collection && (number || !generic)
        });
    });
    found && all
}

/// A signature with complete types.
pub(super) struct StdSig {
    /// The parameters after the receiver.
    pub(super) params: Vec<Whole>,
    pub(super) result: Whole,
    /// For each parameter, whether it is a callback that may keep the item
    /// it gets: every callback of a std method is.
    #[cfg_attr(not(test), expect(dead_code, reason = "no check reads it yet"))]
    pub(super) keeps: Vec<bool>,
}

impl Checker<'_> {
    /// The signature of `name` in `block`, with the types that `env` gives
    /// for `T`, `K`, `V`, `N` and `Self`. Other parameters stay open.
    pub(super) fn std_signature(
        &mut self,
        block: &str,
        name: &str,
        env: &[(&str, Ty)],
    ) -> Option<StdSig> {
        let f = declared(block, name)?;
        let list = child(&f, K::PARAM_LIST)?;
        let written = list.children().filter(|p| p.kind() == K::PARAM);
        let params: Vec<Whole> = written
            .map(|p| {
                let t = p.children().find(|c| c.kind().is_type());
                t.map_or(Whole::UNKNOWN, |t| self.std_type(&f, &t, env))
            })
            .collect();
        let result = child(&f, K::RET_TYPE);
        let result = result.and_then(|r| r.children().find(|c| c.kind().is_type()));
        let result = result.map_or(Ty::Void.into(), |t| self.std_type(&f, &t, env));
        let keeps = (params.iter())
            .map(|p| matches!(p.part(), Ty::Func(_)))
            .collect();
        Some(StdSig {
            params,
            result,
            keeps,
        })
    }

    /// A type as `std.mob` writes it: no name in it is one of the package.
    fn std_type(&mut self, f: &SyntaxNode, n: &SyntaxNode, env: &[(&str, Ty)]) -> Whole {
        let parts: Vec<Whole> = (n.children().filter(|c| c.kind().is_type()))
            .map(|t| self.std_type(f, &t, env))
            .collect();
        match n.kind() {
            K::REF_TYPE => {
                let mutable = first_token(n, K::AMP_MUT).is_some();
                let pointee = parts.first().map_or(Ty::Unknown, |p| p.part());
                self.reference(mutable, pointee).into()
            }
            K::SLICE_TYPE => {
                let element = parts.first().map_or(Ty::Unknown, |p| p.part());
                Ty::Slice(self.composites.elems.id(element)).into()
            }
            K::TUPLE_TYPE if parts.is_empty() => Ty::Void.into(),
            K::TUPLE_TYPE => {
                let slots = parts.iter().map(|p| p.part()).collect();
                Ty::Tuple(self.tuple_type(slots)).into()
            }
            K::ERROR_UNION_TYPE => {
                let ok = parts.last().copied().unwrap_or(Whole::UNKNOWN);
                self.whole_union(None, ok)
            }
            K::FN_TYPE => {
                let result = child(n, K::RET_TYPE);
                let result = result.and_then(|r| r.children().find(|c| c.kind().is_type()));
                let result = result.map_or(Ty::Void.into(), |t| self.std_type(f, &t, env));
                self.whole_fn(parts, result, false)
            }
            K::PATH_TYPE => {
                let name = child(n, K::PATH)
                    .map_or_else(String::new, |p| p.text().to_string().trim().to_string());
                let args: Vec<Whole> = (child(n, K::GENERIC_ARGS).into_iter())
                    .flat_map(|args| args.children())
                    .filter(|c| c.kind().is_type())
                    .map(|t| self.std_type(f, &t, env))
                    .collect();
                self.std_named(f, &name, args, env)
            }
            _ => Whole::UNKNOWN,
        }
    }

    fn std_named(
        &mut self,
        f: &SyntaxNode,
        name: &str,
        args: Vec<Whole>,
        env: &[(&str, Ty)],
    ) -> Whole {
        if let Some(&(_, ty)) = env.iter().find(|(n, _)| *n == name) {
            return ty.into();
        }
        if let Some(ty) = prim(name) {
            return ty.into();
        }
        match (name, args.as_slice()) {
            ("String", []) => Ty::String.into(),
            ("List", &[element]) => self.whole_list(element),
            ("Iter", &[item]) => Ty::Iter(self.composites.elems.id(item.part())).into(),
            ("Set", &[item]) => Ty::Set(self.composites.elems.id(item.part())).into(),
            ("Map", &[key, value]) => self.whole_map(key, value),
            ("Option", _) => self.prelude_option_id().map_or(Whole::UNKNOWN, |g| {
                self.whole_generic(Generic::Enum(g), args)
            }),
            _ => match Cap::from_name(name) {
                Some(cap) => Ty::Cap(cap).into(),
                // Types that the checker does not have.
                None if matches!(name, "Instant" | "FsError") => Whole::UNKNOWN,
                None => Ty::Param(self.param_id(f.clone(), name)).into(),
            },
        }
    }
}

/// Every block of `std.mob` with each name it declares.
#[cfg(test)]
pub(crate) fn declared_functions() -> Vec<(String, String)> {
    BLOCKS.with(|blocks| {
        let functions = blocks.iter().flat_map(|(block, functions)| {
            (functions.iter()).map(move |(name, _)| (block.clone(), name.clone()))
        });
        functions.collect()
    })
}

/// The checker of the one module `source`, with its declarations read.
#[cfg(test)]
fn with_checker<T>(source: &str, test: impl FnOnce(&mut Checker, &Pkg) -> T) -> T {
    let module = crate::ModuleSource {
        path: String::new(),
        package: String::new(),
        name: String::new(),
        src: source.to_string(),
    };
    let parse = mobius_syntax::parse(&module.src);
    assert!(parse.diagnostics.is_empty(), "{source}");
    let (pkg, _) = crate::modules::resolve(std::slice::from_ref(&module), &[parse.syntax()]);
    let reads = HashSet::new();
    let mut c = super::declared(&pkg, 0, false, &reads);
    test(&mut c, &pkg)
}

/// The whole types that the parameters of `source` are written with.
#[cfg(test)]
fn parameters(c: &mut Checker, pkg: &Pkg) -> Vec<Ty> {
    let written: Vec<SyntaxNode> = (pkg.mods[0].root.descendants())
        .filter(|n| n.kind() == K::PARAM)
        .filter_map(|p| p.children().find(|c| c.kind().is_type()))
        .collect();
    written.iter().map(|t| c.whole(t).part()).collect()
}

/// Whether `i64` for `T` in the type `generic` gives the type `expected`.
#[cfg(test)]
pub(crate) fn substitutes(generic: &str, expected: &str) -> bool {
    let source = format!("fn f<T>(a: {generic}, b: {expected}) {{}}\n");
    with_checker(&source, |c, pkg| {
        let types = parameters(c, pkg);
        let ps: Vec<u32> = (0..c.tparams.len() as u32).collect();
        let map = ps.iter().map(|&p| (p, Ty::Int(Int::I64))).collect();
        c.subst(types[0], &ps, &map) == types[1]
    })
}

/// Whether the only payload of the only case of the enum in `source` is kept
/// as the type of the only parameter.
#[cfg(test)]
pub(crate) fn payload_is_whole(source: &str) -> bool {
    with_checker(source, |c, pkg| {
        let expected = parameters(c, pkg);
        let found = c
            .enums
            .iter()
            .find(|e| e.cases.iter().any(|c| c.name == "Only"));
        let written = found.map(|e| e.cases[0].written[0].part());
        written == expected.last().copied()
    })
}

/// Whether the call `call`, written as a function type, is what `block`
/// declares for `name` on a receiver of the type `receiver`.
#[cfg(test)]
pub(crate) fn matches_call(block: &str, name: &str, receiver: &str, call: &str) -> bool {
    let source = format!("error E {{ A }}\nfn f(r: {receiver}, call: {call}) {{}}\n");
    with_checker(&source, |c, pkg| {
        let types = parameters(c, pkg);
        matches_signature(c, block, name, types[0], types[1])
    })
}

#[cfg(test)]
fn matches_signature(c: &mut Checker, block: &str, name: &str, receiver: Ty, call: Ty) -> bool {
    let Ty::Func(call) = call else {
        panic!("no call");
    };
    let call = c.fn_tys[call as usize].clone();
    let shared = match receiver {
        Ty::Ref(r) => c.composites.refs[r].1,
        t => t,
    };
    // The parameters of a method of its own are numbers here.
    let number = Ty::Int(Int::I64);
    let mut env = vec![
        ("Self", shared),
        ("U", number),
        ("A", number),
        ("E", number),
    ];
    env.push(("V", number));
    match shared {
        Ty::List(i) | Ty::Slice(i) | Ty::Iter(i) | Ty::Set(i) => {
            env.insert(0, ("T", c.composites.elems[i]));
        }
        Ty::Array(i) => env.insert(0, ("T", c.composites.arrays[i].0)),
        Ty::Map(i) => {
            let (key, value) = c.composites.maps[i];
            env.insert(0, ("K", key));
            env.insert(0, ("V", value));
        }
        Ty::Union(u) => env.insert(0, ("T", c.unions[u as usize].ok)),
        Ty::Generic(i) => env.insert(0, ("T", c.composites.generics[i].1[0])),
        Ty::Str | Ty::String => env.insert(0, ("N", number)),
        t => env.insert(0, ("N", t)),
    }
    if block == "Builtin" || block == "Ambient" {
        env = vec![("T", number)];
    }
    let signature = c.std_signature(block, name, &env).expect(name);
    let params: Vec<Ty> = signature.params.iter().map(|p| p.part()).collect();
    // `keeps` marks the callbacks, and nothing else.
    let callbacks = params.iter().map(|p| matches!(p, Ty::Func(_)));
    assert!(callbacks.eq(signature.keeps.iter().copied()), "{name}");
    params == call.params && signature.result.part() == call.ret
}
