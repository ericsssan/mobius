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
}
