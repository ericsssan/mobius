//! Mobius compiler: `mobius-codegen`.
//!
//! Native code generation with Cranelift (spec §19). The IR from
//! `mobius-ir` becomes one object file, which the platform linker turns
//! into an executable.
//!
//! Values are flattened into scalars: an integer is one Cranelift integer
//! of its width, `bool` is an `i8`, a string is a pointer and a length, a
//! struct is its fields in order, an enum is an `i64` tag followed by
//! `i64` payload slots (as many as its largest case needs), an error is
//! its case id and the program-wide payload slots, and `E!T` is a tag (0
//! for success, else the error case id), the scalars of `T`, then the
//! error payload slots. Capabilities have no run-time data.
//!
//! The generated code calls only the platform C library (`write`,
//! `malloc`, `open`, ...), which every program links anyway; the small
//! run-time helpers it needs (panics, string building) are
//! generated here as Cranelift functions, so building a program never
//! compiles C.

mod func;
mod helpers;

use std::collections::HashMap;
use std::path::Path;

use cranelift_codegen::ir::{AbiParam, Signature, Type, types};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module, default_libcall_names};
use cranelift_object::{ObjectBuilder, ObjectModule};
use mobius_ir::{Program, Ty};

/// Name of this compiler component.
pub const COMPONENT: &str = "codegen";

const PTR: Type = types::I64;

/// The C library functions the generated code calls, with their
/// parameter and result types.
const LIBC: &[(&str, &[Type], &[Type])] = &[
    ("write", &[types::I32, PTR, types::I64], &[types::I64]),
    ("malloc", &[types::I64], &[PTR]),
    ("realloc", &[PTR, types::I64], &[PTR]),
    ("memcpy", &[PTR, PTR, types::I64], &[PTR]),
    ("memcmp", &[PTR, PTR, types::I64], &[types::I32]),
    ("getenv", &[PTR], &[PTR]),
    ("strlen", &[PTR], &[types::I64]),
    ("exit", &[types::I32], &[]),
];

/// Compile a program to an object file at `out`.
pub fn compile(prog: &Program, out: &Path) -> Result<(), String> {
    let mut flags = settings::builder();
    let set = |f: &mut settings::Builder, k: &str, v: &str| {
        f.set(k, v)
            .map_err(|e| format!("cranelift setting {k}: {e}"))
    };
    set(
        &mut flags,
        "opt_level",
        if prog.release { "speed" } else { "none" },
    )?;
    set(&mut flags, "is_pic", "true")?;
    set(&mut flags, "enable_multi_ret_implicit_sret", "true")?;
    let isa: OwnedTargetIsa = cranelift_native::builder()
        .map_err(|e| format!("this host is not supported by Cranelift: {e}"))?
        .finish(settings::Flags::new(flags))
        .map_err(|e| format!("cranelift: {e}"))?;
    if isa.pointer_bits() != 64 {
        return Err("only 64-bit targets are supported".into());
    }
    let builder = ObjectBuilder::new(isa, "mobius", default_libcall_names())
        .map_err(|e| format!("cranelift: {e}"))?;
    let module = ObjectModule::new(builder);
    let mut cg = Codegen::new(prog, module)?;
    cg.helpers()?;
    cg.functions()?;
    cg.entry()?;
    let product = cg.module.finish();
    let bytes = product.emit().map_err(|e| format!("object file: {e}"))?;
    use std::io::Write;
    // `create_new` never follows or reuses an existing file or symlink.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| format!("cannot write {}: {e}", out.display()))
}

/// The linker driver: `$MOBIUS_LINKER`, then `$CC`, then `cc`.
pub fn linker() -> std::ffi::OsString {
    ["MOBIUS_LINKER", "CC"]
        .iter()
        .filter_map(std::env::var_os)
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "cc".into())
}

/// Link an object file into an executable with the platform linker,
/// reached through a C compiler driver used only to link: no C source is
/// compiled (spec §19).
pub fn link(obj: &Path, exe: &Path) -> Result<(), String> {
    let driver = linker();
    let out = match std::process::Command::new(&driver)
        .arg("-o")
        .arg(exe)
        .arg(obj)
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            let hint = if cfg!(target_os = "macos") {
                "install the Xcode command line tools: `xcode-select --install`"
            } else {
                "install a linker driver: `build-essential`, `gcc` or `clang`"
            };
            return Err(format!(
                "cannot run the linker driver `{}`: {e}\n{hint}; it is used only to link, no C is compiled \
(set MOBIUS_LINKER or CC to use another driver)",
                driver.to_string_lossy()
            ));
        }
    };
    if !out.status.success() {
        return Err(format!(
            "the linker failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

pub(crate) struct Codegen<'p> {
    prog: &'p Program,
    module: ObjectModule,
    call_conv: CallConv,
    libc: HashMap<&'static str, FuncId>,
    helpers: HashMap<&'static str, FuncId>,
    fns: Vec<FuncId>,
    strings: HashMap<String, DataId>,
    /// Payload slots of an error value: the most any error case needs.
    err_slots: usize,
}

impl<'p> Codegen<'p> {
    fn new(prog: &'p Program, mut module: ObjectModule) -> Result<Self, String> {
        let call_conv = module.target_config().default_call_conv;
        let mut libc = HashMap::new();
        for (name, params, rets) in LIBC {
            let sig = sig(call_conv, params, rets);
            let id = module
                .declare_function(name, Linkage::Import, &sig)
                .map_err(|e| e.to_string())?;
            libc.insert(*name, id);
        }
        let mut cg = Codegen {
            prog,
            module,
            call_conv,
            libc,
            helpers: HashMap::new(),
            fns: Vec::new(),
            strings: HashMap::new(),
            err_slots: 0,
        };
        cg.err_slots = prog
            .error_cases
            .iter()
            .map(|c| {
                c.fields
                    .iter()
                    .map(|f| cg.layout(&f.1).len())
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0);
        Ok(cg)
    }

    /// The scalars a value of type `t` is made of.
    pub(crate) fn layout(&self, t: &Ty) -> Vec<Type> {
        let mut out = Vec::new();
        self.layout_into(t, &mut out);
        out
    }

    fn layout_into(&self, t: &Ty, out: &mut Vec<Type>) {
        match t {
            Ty::Int(i) | Ty::Distinct(_, _, i) => out.push(match i.bits {
                8 => types::I8,
                16 => types::I16,
                32 => types::I32,
                _ => types::I64,
            }),
            Ty::Bool => out.push(types::I8),
            Ty::Str => out.extend([PTR, types::I64]),
            Ty::Void | Ty::Never | Ty::Cap(_) => {}
            Ty::Writer => out.push(types::I32),
            Ty::Struct(s) => {
                for f in &self.prog.structs[*s as usize].fields {
                    self.layout_into(&f.1, out);
                }
            }
            Ty::Enum(e) => {
                out.push(types::I64);
                let n = self.enum_slots(*e);
                out.extend(std::iter::repeat_n(types::I64, n));
            }
            Ty::Err(_) => {
                out.push(types::I64);
                out.extend(std::iter::repeat_n(types::I64, self.err_slots));
            }
            Ty::Union(ok, _) => {
                out.push(types::I64);
                self.layout_into(ok, out);
                out.extend(std::iter::repeat_n(types::I64, self.err_slots));
            }
        }
    }

    pub(crate) fn enum_slots(&self, e: u32) -> usize {
        self.prog.enums[e as usize]
            .cases
            .iter()
            .map(|c| {
                c.fields
                    .iter()
                    .map(|f| self.layout(&f.1).len())
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0)
    }

    /// Read-only data holding `s`'s bytes.
    pub(crate) fn string(&mut self, s: &str) -> Result<DataId, String> {
        if let Some(&id) = self.strings.get(s) {
            return Ok(id);
        }
        let id = self
            .module
            .declare_anonymous_data(false, false)
            .map_err(|e| e.to_string())?;
        let mut d = DataDescription::new();
        let mut bytes = s.as_bytes().to_vec();
        // Never empty, so every string has a valid address.
        bytes.push(0);
        d.define(bytes.into_boxed_slice());
        self.module.define_data(id, &d).map_err(|e| e.to_string())?;
        self.strings.insert(s.to_string(), id);
        Ok(id)
    }

    fn functions(&mut self) -> Result<(), String> {
        for f in &self.prog.funcs {
            let mut params = Vec::new();
            for &p in &f.params {
                params.extend(self.layout(&f.locals[p as usize]));
            }
            let rets = self.layout(&f.ret);
            let s = sig(self.call_conv, &params, &rets);
            let sym = format!("mob${}", f.name.replace('.', "$"));
            let id = self
                .module
                .declare_function(&sym, Linkage::Local, &s)
                .map_err(|e| e.to_string())?;
            self.fns.push(id);
        }
        for i in 0..self.prog.funcs.len() {
            func::define(self, i)?;
        }
        Ok(())
    }
}

pub(crate) fn sig(cc: CallConv, params: &[Type], rets: &[Type]) -> Signature {
    let mut s = Signature::new(cc);
    s.params.extend(params.iter().map(|t| AbiParam::new(*t)));
    s.returns.extend(rets.iter().map(|t| AbiParam::new(*t)));
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn component_name() {
        assert_eq!(super::COMPONENT, "codegen");
    }

    /// A lowered program in which one value has another type than its place.
    #[test]
    fn a_value_of_another_type_than_its_place_ends_the_build() {
        use mobius_ir::{BuildOptions, Expr, ExprKind, Program, Stmt, Ty, lower_package};
        type Change<'a> = &'a dyn Fn(&mut Program);
        let src = "struct Held { e: Env }
struct Pair { a: i64, b: i64 }
enum Maybe { Has(e: Env), Not }
error Bad { With(n: i64) }
fn give(e: Env) Env = e
fn hold(e: Env) Held = Held { e }
fn wrap(e: Env) Maybe = Maybe.Has(e)
fn fail() Bad!Env = error.With(n: 1)
fn turn(e: Env) Env = loop {
    break {
        if true { break e }
        e
    }
}
fn text(p: Pair) String = loop {
    break {
        if true { break \"x\" }
        \"y\"
    }
}
fn slot(e: Env) { let x = e }
fn part(h: Held) { let x = h.e }
fn called(e: Env) { let x = give(e) }
fn put(e: Env) {
    var x = e
    x = e
}
fn pick(e: Env, b: bool) Env = if b { e } else { e }
fn good(e: Env) Bad!Env = ok(e)
pub fn main(caps: Caps) {
    let e = give(caps.env)
    let s = e.get(\"X\")
    let h = hold(caps.env)
    let m = wrap(caps.env)
    let f = fail() catch caps.env
    let t = turn(caps.env)
    let u = text(Pair { a: 1, b: 2 })
    slot(caps.env)
    part(h)
    called(caps.env)
    put(caps.env)
    let v = pick(caps.env, true)
    let w = good(caps.env) catch caps.env
}
";
        let out = std::env::temp_dir().join(format!("mobius-places-{}.o", std::process::id()));
        let build = |release: bool, change: Change| {
            let modules = [("main.mob".into(), "test".into(), "main".into(), src.into())];
            let mut prog = lower_package(&modules, BuildOptions::default()).expect("lowers");
            prog.release = release;
            change(&mut prog);
            let result = super::compile(&prog, &out);
            (result, std::fs::remove_file(&out).is_ok())
        };
        fn func<'p>(p: &'p mut Program, name: &str) -> &'p mut mobius_ir::Func {
            let named = |f: &&mut mobius_ir::Func| f.name.ends_with(name);
            p.funcs.iter_mut().find(named).expect(name)
        }
        /// Gives `let x = ..` at the end of `name` another type, with its local.
        fn retype(p: &mut Program, name: &str) {
            let f = func(p, name);
            *f.locals.last_mut().unwrap() = Ty::Cap("Clock");
            let ExprKind::Block(stmts, _) = &mut f.body.kind else {
                panic!("`{name}` is a block");
            };
            let Some(Stmt::Let(_, x)) = stmts.last_mut() else {
                panic!("`{name}` ends with `let`");
            };
            x.ty = Ty::Cap("Clock");
        }
        /// Changes the value of the `break` inside the value of another one.
        fn inner_break(e: &mut Expr, change: &mut dyn FnMut(&mut Expr)) {
            let (ExprKind::Loop(_, body) | ExprKind::Block(_, Some(body))) = &mut e.kind else {
                panic!("a loop that ends with `break`: {e:?}");
            };
            let ExprKind::Break(_, Some(outer)) = &mut body.kind else {
                return inner_break(body, change);
            };
            let ExprKind::Block(stmts, _) = &mut outer.kind else {
                panic!("the value is a block");
            };
            let Stmt::Expr(branch) = &mut stmts[0] else {
                panic!("the block starts with `if`");
            };
            let ExprKind::If(_, then, _) = &mut branch.kind else {
                panic!("the block starts with `if`");
            };
            let ExprKind::Block(_, Some(inner)) = &mut then.kind else {
                panic!("`if` ends with `break`");
            };
            let ExprKind::Break(_, Some(value)) = &mut inner.kind else {
                panic!("`if` ends with `break`");
            };
            change(value);
        }
        let clock = || Ty::Cap("Clock");
        let changes: [(&str, Change); 18] = [
            ("argument", &|p| func(p, "give").locals[0] = clock()),
            ("result", &|p| func(p, "give").ret = clock()),
            ("struct field", &|p| p.structs[0].fields[0].1 = clock()),
            ("enum field", &|p| {
                let maybe = p.enums.iter_mut().find(|e| e.name.ends_with("Maybe"));
                maybe.expect("Maybe").cases[0].fields[0].1 = clock();
            }),
            ("error field", &|p| {
                let with = p.error_cases.iter_mut().find(|c| c.name.ends_with("With"));
                with.expect("With").fields[0].1 = Ty::Str;
            }),
            ("local", &|p| {
                *func(p, "slot").locals.last_mut().unwrap() = clock()
            }),
            ("local that is read", &|p| retype(p, "slot")),
            ("field that is read", &|p| retype(p, "part")),
            ("call", &|p| retype(p, "called")),
            ("assignment", &|p| {
                let ExprKind::Block(stmts, _) = &mut func(p, "put").body.kind else {
                    panic!("`put` is a block");
                };
                let Some(Stmt::Assign(.., x)) = stmts.last_mut() else {
                    panic!("`put` ends with an assignment");
                };
                x.kind = ExprKind::Unit;
                x.ty = clock();
            }),
            ("first branch", &|p| {
                let ExprKind::If(_, x, _) = &mut func(p, "pick").body.kind else {
                    panic!("`pick` is an `if`");
                };
                x.kind = ExprKind::Unit;
                x.ty = clock();
            }),
            ("second branch", &|p| {
                let ExprKind::If(.., Some(x)) = &mut func(p, "pick").body.kind else {
                    panic!("`pick` is an `if`");
                };
                x.kind = ExprKind::Unit;
                x.ty = clock();
            }),
            ("error value", &|p| {
                let ExprKind::WrapErr(x) = &mut func(p, "fail").body.kind else {
                    panic!("`fail` is an error");
                };
                x.ty = Ty::Err(None);
            }),
            ("success value", &|p| {
                let ExprKind::WrapOk(x) = &mut func(p, "good").body.kind else {
                    panic!("`good` is `ok(..)`");
                };
                x.kind = ExprKind::Unit;
                x.ty = clock();
            }),
            ("nested break", &|p| {
                inner_break(&mut func(p, "turn").body, &mut |x| {
                    x.kind = ExprKind::Unit;
                    x.ty = clock();
                });
            }),
            ("nested break of a struct", &|p| {
                let text = func(p, "text");
                let pair = text.locals[0].clone();
                inner_break(&mut text.body, &mut |x| {
                    x.kind = ExprKind::Local(0);
                    x.ty = pair.clone();
                });
            }),
            ("error union", &|p| {
                func(p, "fail").ret = Ty::Union(Box::new(clock()), None)
            }),
            ("receiver", &|p| {
                let ExprKind::Block(stmts, _) = &mut func(p, "main").body.kind else {
                    panic!("main is a block");
                };
                let Stmt::Let(_, get) = &mut stmts[1] else {
                    panic!("`s` is a `let`");
                };
                let ExprKind::Intrinsic(_, args) = &mut get.kind else {
                    panic!("`e.get` is a built-in");
                };
                args[0].kind = ExprKind::Unit;
                args[0].ty = clock();
            }),
        ];
        for release in [false, true] {
            assert_eq!(build(release, &|_| {}), (Ok(()), true));
            for (place, change) in &changes {
                let (result, written) = build(release, change);
                let error = result.expect_err(place);
                assert!(error.starts_with("internal error in"), "{place}: {error}");
                assert!(!written, "{place}");
            }
        }
    }
}
