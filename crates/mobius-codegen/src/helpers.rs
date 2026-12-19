//! Run-time helpers generated as Cranelift functions, the program entry
//! point, and the code-building context they share with function bodies.

use std::collections::HashMap;

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    BlockArg, FuncRef, InstBuilder, MemFlags, StackSlotData, StackSlotKind, TrapCode, Type, Value,
    types,
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_module::{FuncId, Linkage, Module};
use mobius_ir::{CaseDef, Ty};

use crate::{Codegen, PTR, sig};

/// The code-building state of one function.
pub(crate) struct Ctx<'a, 'p> {
    pub cg: &'a mut Codegen<'p>,
    pub b: FunctionBuilder<'a>,
    frefs: HashMap<FuncId, FuncRef>,
}

pub(crate) fn args(vals: &[Value]) -> Vec<BlockArg> {
    vals.iter().map(|v| BlockArg::Value(*v)).collect()
}

impl<'a, 'p> Ctx<'a, 'p> {
    pub fn new(cg: &'a mut Codegen<'p>, b: FunctionBuilder<'a>) -> Self {
        Ctx {
            cg,
            b,
            frefs: HashMap::new(),
        }
    }

    pub fn call_id(&mut self, id: FuncId, a: &[Value]) -> Vec<Value> {
        let f = match self.frefs.get(&id) {
            Some(f) => *f,
            None => {
                let f = self.cg.module.declare_func_in_func(id, self.b.func);
                self.frefs.insert(id, f);
                f
            }
        };
        let inst = self.b.ins().call(f, a);
        self.b.inst_results(inst).to_vec()
    }

    pub fn libc(&mut self, name: &str, a: &[Value]) -> Vec<Value> {
        let id = self.cg.libc[name];
        self.call_id(id, a)
    }

    pub fn helper(&mut self, name: &str, a: &[Value]) -> Vec<Value> {
        let id = self.cg.helpers[name];
        self.call_id(id, a)
    }

    pub fn iconst(&mut self, t: Type, v: i64) -> Value {
        self.b.ins().iconst(t, v)
    }

    pub fn zeros(&mut self, tys: &[Type]) -> Vec<Value> {
        tys.iter().map(|t| self.b.ins().iconst(*t, 0)).collect()
    }

    /// A string constant: pointer and length.
    pub fn str_const(&mut self, s: &str) -> Result<[Value; 2], String> {
        let id = self.cg.string(s)?;
        let gv = self.cg.module.declare_data_in_func(id, self.b.func);
        let p = self.b.ins().symbol_value(PTR, gv);
        let n = self.iconst(types::I64, s.len() as i64);
        Ok([p, n])
    }

    /// Continue in a fresh block after a terminator; code there is
    /// unreachable.
    pub fn dead(&mut self) {
        let blk = self.b.create_block();
        self.b.switch_to_block(blk);
    }

    /// Branch to `then` when `c` is true, else continue.
    pub fn when(
        &mut self,
        c: Value,
        f: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let then = self.b.create_block();
        let cont = self.b.create_block();
        self.b.ins().brif(c, then, &[], cont, &[]);
        self.b.switch_to_block(then);
        f(self)?;
        self.b.ins().jump(cont, &[]);
        self.b.switch_to_block(cont);
        Ok(())
    }

    /// A new, empty string builder: a stack slot holding pointer, length
    /// and capacity. Returns its address.
    pub fn new_buf(&mut self) -> Value {
        let slot =
            self.b
                .create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 24, 3));
        let addr = self.b.ins().stack_addr(PTR, slot, 0);
        let z = self.iconst(types::I64, 0);
        for off in [0, 8, 16] {
            self.b.ins().store(MemFlags::trusted(), z, addr, off);
        }
        addr
    }

    pub fn buf_str(&mut self, buf: Value) -> [Value; 2] {
        let p = self.b.ins().load(PTR, MemFlags::trusted(), buf, 0);
        let n = self.b.ins().load(types::I64, MemFlags::trusted(), buf, 8);
        [p, n]
    }

    pub fn push_lit(&mut self, buf: Value, s: &str) -> Result<(), String> {
        if s.is_empty() {
            return Ok(());
        }
        let [p, n] = self.str_const(s)?;
        self.helper("buf_push", &[buf, p, n]);
        Ok(())
    }

    fn push_int(&mut self, buf: Value, v: Value, signed: bool) {
        let t = self.b.func.dfg.value_type(v);
        let v = if t == types::I64 {
            v
        } else if signed {
            self.b.ins().sextend(types::I64, v)
        } else {
            self.b.ins().uextend(types::I64, v)
        };
        let s = self.iconst(types::I8, i64::from(signed));
        self.helper("buf_int", &[buf, v, s]);
    }

    /// Append a value's `Display` form (`${x}`).
    pub fn fmt_display(&mut self, buf: Value, vals: &[Value], t: &Ty) -> Result<(), String> {
        match t {
            Ty::Int(i) => self.push_int(buf, vals[0], i.signed),
            Ty::Bool => {
                let [tp, tn] = self.str_const("true")?;
                let [fp, fnn] = self.str_const("false")?;
                let p = self.b.ins().select(vals[0], tp, fp);
                let n = self.b.ins().select(vals[0], tn, fnn);
                self.helper("buf_push", &[buf, p, n]);
            }
            Ty::Str => {
                self.helper("buf_push", &[buf, vals[0], vals[1]]);
            }
            _ => self.fmt_debug(buf, vals, t)?,
        }
        Ok(())
    }

    /// Append a value's `Debug` form (`${x:?}`).
    pub fn fmt_debug(&mut self, buf: Value, vals: &[Value], t: &Ty) -> Result<(), String> {
        match t {
            Ty::Str => {
                self.push_lit(buf, "\"")?;
                self.helper("buf_push", &[buf, vals[0], vals[1]]);
                self.push_lit(buf, "\"")?;
            }
            Ty::Int(_) | Ty::Bool => self.fmt_display(buf, vals, t)?,
            Ty::Void => self.push_lit(buf, "()")?,
            Ty::Struct(s) => {
                let def = self.cg.prog.structs[*s as usize].clone();
                self.push_lit(buf, &format!("{} {{ ", def.name))?;
                let mut off = 0;
                for (i, (name, ft)) in def.fields.iter().enumerate() {
                    let n = self.cg.layout(ft).len();
                    let sep = if i == 0 { "" } else { ", " };
                    self.push_lit(buf, &format!("{sep}{name}: "))?;
                    self.fmt_debug(buf, &vals[off..off + n], ft)?;
                    off += n;
                }
                self.push_lit(buf, " }")?;
            }
            Ty::Enum(e) => {
                let cases = self.cg.prog.enums[*e as usize].cases.clone();
                let numbered: Vec<(i64, CaseDef)> = cases
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| (i as i64, c))
                    .collect();
                self.fmt_cases(buf, vals[0], &vals[1..], &numbered)?;
            }
            Ty::Err(sets) => {
                let ids: Vec<u32> = match sets {
                    Some(s) => s
                        .iter()
                        .flat_map(|s| self.cg.prog.error_sets[*s as usize].cases.clone())
                        .collect(),
                    None => (1..=self.cg.prog.error_cases.len() as u32).collect(),
                };
                let numbered: Vec<(i64, CaseDef)> = ids
                    .into_iter()
                    .map(|g| {
                        (
                            i64::from(g),
                            self.cg.prog.error_cases[g as usize - 1].clone(),
                        )
                    })
                    .collect();
                self.fmt_cases(buf, vals[0], &vals[1..], &numbered)?;
            }
            other => return Err(format!("no Debug form for {other:?}")),
        }
        Ok(())
    }

    fn fmt_cases(
        &mut self,
        buf: Value,
        tag: Value,
        slots: &[Value],
        cases: &[(i64, CaseDef)],
    ) -> Result<(), String> {
        let done = self.b.create_block();
        for (id, c) in cases {
            let hit = self.b.create_block();
            let next = self.b.create_block();
            let is = self.b.ins().icmp_imm(IntCC::Equal, tag, *id);
            self.b.ins().brif(is, hit, &[], next, &[]);
            self.b.switch_to_block(hit);
            self.push_lit(buf, &c.name)?;
            if !c.fields.is_empty() {
                self.push_lit(buf, "(")?;
                let parts = self.unpack(slots, &c.fields);
                for (i, ((name, ft), v)) in c.fields.iter().zip(parts).enumerate() {
                    let sep = if i == 0 { "" } else { ", " };
                    self.push_lit(buf, &format!("{sep}{name}: "))?;
                    self.fmt_debug(buf, &v, ft)?;
                }
                self.push_lit(buf, ")")?;
            }
            self.b.ins().jump(done, &[]);
            self.b.switch_to_block(next);
        }
        self.b.ins().jump(done, &[]);
        self.b.switch_to_block(done);
        Ok(())
    }

    /// Payload fields out of `i64` slots.
    pub fn unpack(&mut self, slots: &[Value], fields: &[(String, Ty)]) -> Vec<Vec<Value>> {
        let mut out = Vec::new();
        let mut k = 0;
        for (_, ft) in fields {
            let mut v = Vec::new();
            for t in self.cg.layout(ft) {
                let s = slots[k];
                k += 1;
                v.push(if t == types::I64 {
                    s
                } else {
                    self.b.ins().ireduce(t, s)
                });
            }
            out.push(v);
        }
        out
    }

    /// Scalars into `i64` payload slots.
    pub fn pack(&mut self, vals: &[Value]) -> Vec<Value> {
        vals.iter()
            .map(|&v| {
                if self.b.func.dfg.value_type(v) == types::I64 {
                    v
                } else {
                    self.b.ins().uextend(types::I64, v)
                }
            })
            .collect()
    }

    /// Print a panic message and its location, then exit with 101.
    pub fn panic(&mut self, msg: [Value; 2], loc: &str) -> Result<(), String> {
        let [lp, ln] = self.str_const(loc)?;
        self.helper("panic", &[msg[0], msg[1], lp, ln]);
        self.b.ins().trap(TrapCode::unwrap_user(1));
        self.dead();
        Ok(())
    }

    pub fn panic_if(&mut self, c: Value, msg: &str, loc: &str) -> Result<(), String> {
        let m = msg.to_string();
        let l = loc.to_string();
        self.when(c, move |cx| {
            let s = cx.str_const(&m)?;
            cx.panic(s, &l)
        })
    }
}

impl Codegen<'_> {
    /// Define a helper function from a body-building closure.
    fn helper_fn(
        &mut self,
        name: &'static str,
        params: &[Type],
        rets: &[Type],
        body: impl FnOnce(&mut Ctx, &[Value]) -> Result<(), String>,
    ) -> Result<(), String> {
        let s = sig(self.call_conv, params, rets);
        let id = self
            .module
            .declare_function(&format!("mob$rt${name}"), Linkage::Local, &s)
            .map_err(|e| e.to_string())?;
        self.helpers.insert(name, id);
        self.define_with(id, s, body)
    }

    pub(crate) fn define_with(
        &mut self,
        id: FuncId,
        s: cranelift_codegen::ir::Signature,
        body: impl FnOnce(&mut Ctx, &[Value]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut ctx = self.module.make_context();
        ctx.func.signature = s;
        let mut fctx = FunctionBuilderContext::new();
        {
            let b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
            let mut c = Ctx::new(self, b);
            let entry = c.b.create_block();
            c.b.append_block_params_for_function_params(entry);
            c.b.switch_to_block(entry);
            let ps = c.b.block_params(entry).to_vec();
            body(&mut c, &ps)?;
            c.b.seal_all_blocks();
            c.b.finalize();
        }
        self.module
            .define_function(id, &mut ctx)
            .map_err(|e| format!("cranelift: {e:?}"))
    }

    pub(crate) fn helpers(&mut self) -> Result<(), String> {
        let i64t = types::I64;
        let i32t = types::I32;
        let i8t = types::I8;
        let fs_ids: Vec<i64> = self.prog.error_sets[0]
            .cases
            .iter()
            .map(|g| i64::from(*g))
            .collect();

        // write_all(fd, ptr, len): write everything, giving up on an error.
        self.helper_fn("write_all", &[i32t, PTR, i64t], &[], |c, p| {
            let head = c.b.create_block();
            let body = c.b.create_block();
            let exit = c.b.create_block();
            c.b.append_block_param(head, PTR);
            c.b.append_block_param(head, i64t);
            c.b.ins().jump(head, &args(&[p[1], p[2]]));
            c.b.switch_to_block(head);
            let hp = c.b.block_params(head).to_vec();
            let more = c.b.ins().icmp_imm(IntCC::SignedGreaterThan, hp[1], 0);
            c.b.ins().brif(more, body, &[], exit, &[]);
            c.b.switch_to_block(body);
            let n = c.libc("write", &[p[0], hp[0], hp[1]])[0];
            let ok = c.b.ins().icmp_imm(IntCC::SignedGreaterThan, n, 0);
            let np = c.b.ins().iadd(hp[0], n);
            let nl = c.b.ins().isub(hp[1], n);
            c.b.ins().brif(ok, head, &args(&[np, nl]), exit, &[]);
            c.b.switch_to_block(exit);
            c.b.ins().return_(&[]);
            Ok(())
        })?;

        // panic(msg, len, loc, len): never returns.
        self.helper_fn("panic", &[PTR, i64t, PTR, i64t], &[], |c, p| {
            let two = c.iconst(i32t, 2);
            for part in [None, Some((p[0], p[1])), Some((p[2], p[3]))] {
                let (ptr, len) = match part {
                    Some(x) => x,
                    None => {
                        let [a, b] = c.str_const("panic: ")?;
                        (a, b)
                    }
                };
                c.helper("write_all", &[two, ptr, len]);
                if part == Some((p[0], p[1])) {
                    let [a, b] = c.str_const("\n  at ")?;
                    c.helper("write_all", &[two, a, b]);
                }
            }
            let [a, b] = c.str_const("\n")?;
            c.helper("write_all", &[two, a, b]);
            let code = c.iconst(i32t, 101);
            c.libc("exit", &[code]);
            c.b.ins().trap(TrapCode::unwrap_user(1));
            Ok(())
        })?;

        // buf_push(buf, src, n): append bytes to a string builder.
        self.helper_fn("buf_push", &[PTR, PTR, i64t], &[], |c, p| {
            let (buf, src, n) = (p[0], p[1], p[2]);
            let empty = c.b.ins().icmp_imm(IntCC::Equal, n, 0);
            c.when(empty, |c| {
                c.b.ins().return_(&[]);
                c.dead();
                Ok(())
            })?;
            let f = MemFlags::trusted();
            let len = c.b.ins().load(i64t, f, buf, 8);
            let cap = c.b.ins().load(i64t, f, buf, 16);
            let need = c.b.ins().iadd(len, n);
            let grow = c.b.ins().icmp(IntCC::UnsignedGreaterThan, need, cap);
            c.when(grow, |c| {
                let dbl = c.b.ins().imul_imm(cap, 2);
                let a = c.b.ins().umax(dbl, need);
                let sixteen = c.iconst(i64t, 16);
                let newcap = c.b.ins().umax(a, sixteen);
                let old = c.b.ins().load(PTR, f, buf, 0);
                let np = c.libc("realloc", &[old, newcap])[0];
                let null = c.b.ins().icmp_imm(IntCC::Equal, np, 0);
                c.panic_if(null, "out of memory", "runtime")?;
                c.b.ins().store(f, np, buf, 0);
                c.b.ins().store(f, newcap, buf, 16);
                Ok(())
            })?;
            let base = c.b.ins().load(PTR, f, buf, 0);
            let dst = c.b.ins().iadd(base, len);
            c.libc("memcpy", &[dst, src, n]);
            c.b.ins().store(f, need, buf, 8);
            c.b.ins().return_(&[]);
            Ok(())
        })?;

        // buf_int(buf, v, signed): append a decimal integer.
        self.helper_fn("buf_int", &[PTR, i64t, i8t], &[], |c, p| {
            let (buf, v, signed) = (p[0], p[1], p[2]);
            let slot =
                c.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 32, 0));
            let base = c.b.ins().stack_addr(PTR, slot, 0);
            let lt0 = c.b.ins().icmp_imm(IntCC::SignedLessThan, v, 0);
            let neg = c.b.ins().band(lt0, signed);
            let zero = c.iconst(i64t, 0);
            let negv = c.b.ins().isub(zero, v);
            let mag = c.b.ins().select(neg, negv, v);
            let head = c.b.create_block();
            c.b.append_block_param(head, i64t);
            c.b.append_block_param(head, i64t);
            let start = c.iconst(i64t, 32);
            c.b.ins().jump(head, &args(&[mag, start]));
            c.b.switch_to_block(head);
            let hp = c.b.block_params(head).to_vec();
            let pos = c.b.ins().iadd_imm(hp[1], -1);
            let d = c.b.ins().urem_imm(hp[0], 10);
            let ch = c.b.ins().iadd_imm(d, 48);
            let ch8 = c.b.ins().ireduce(i8t, ch);
            let at = c.b.ins().iadd(base, pos);
            c.b.ins().store(MemFlags::trusted(), ch8, at, 0);
            let rest = c.b.ins().udiv_imm(hp[0], 10);
            let more = c.b.ins().icmp_imm(IntCC::NotEqual, rest, 0);
            let after = c.b.create_block();
            c.b.append_block_param(after, i64t);
            c.b.ins()
                .brif(more, head, &args(&[rest, pos]), after, &args(&[pos]));
            c.b.switch_to_block(after);
            let pos = c.b.block_params(after)[0];
            let fin = c.b.create_block();
            c.b.append_block_param(fin, i64t);
            let minus = c.b.create_block();
            c.b.ins().brif(neg, minus, &[], fin, &args(&[pos]));
            c.b.switch_to_block(minus);
            let mpos = c.b.ins().iadd_imm(pos, -1);
            let at = c.b.ins().iadd(base, mpos);
            let dash = c.iconst(i8t, 45);
            c.b.ins().store(MemFlags::trusted(), dash, at, 0);
            c.b.ins().jump(fin, &args(&[mpos]));
            c.b.switch_to_block(fin);
            let pos = c.b.block_params(fin)[0];
            let at = c.b.ins().iadd(base, pos);
            let n = c.b.ins().isub(start, pos);
            c.helper("buf_push", &[buf, at, n]);
            c.b.ins().return_(&[]);
            Ok(())
        })?;

        // str_eq(a, alen, b, blen) -> bool
        self.helper_fn("str_eq", &[PTR, i64t, PTR, i64t], &[i8t], |c, p| {
            let same_len = c.b.ins().icmp(IntCC::Equal, p[1], p[3]);
            let cmp = c.b.create_block();
            let no = c.b.create_block();
            c.b.ins().brif(same_len, cmp, &[], no, &[]);
            c.b.switch_to_block(no);
            let f = c.iconst(i8t, 0);
            c.b.ins().return_(&[f]);
            c.b.switch_to_block(cmp);
            let empty = c.b.ins().icmp_imm(IntCC::Equal, p[1], 0);
            c.when(empty, |c| {
                let t = c.iconst(i8t, 1);
                c.b.ins().return_(&[t]);
                c.dead();
                Ok(())
            })?;
            let r = c.libc("memcmp", &[p[0], p[2], p[1]])[0];
            let eq = c.b.ins().icmp_imm(IntCC::Equal, r, 0);
            c.b.ins().return_(&[eq]);
            Ok(())
        })?;

        // cstr(p, len) -> a NUL-terminated copy.
        self.helper_fn("cstr", &[PTR, i64t], &[PTR], |c, p| {
            let n1 = c.b.ins().iadd_imm(p[1], 1);
            let m = c.libc("malloc", &[n1])[0];
            let null = c.b.ins().icmp_imm(IntCC::Equal, m, 0);
            c.panic_if(null, "out of memory", "runtime")?;
            c.libc("memcpy", &[m, p[0], p[1]]);
            let end = c.b.ins().iadd(m, p[1]);
            let z = c.iconst(i8t, 0);
            c.b.ins().store(MemFlags::trusted(), z, end, 0);
            c.b.ins().return_(&[m]);
            Ok(())
        })?;

        // errno_err() -> the FsError case for errno.
        let ids = fs_ids.clone();
        self.helper_fn("errno_err", &[], &[i64t], move |c, _| {
            let loc = c.libc(ERRNO_NAME, &[])[0];
            let e = c.b.ins().load(i32t, MemFlags::trusted(), loc, 0);
            let not_found = c.iconst(i64t, ids[0]);
            let denied = c.iconst(i64t, ids[1]);
            let other = c.iconst(i64t, ids[2]);
            let is_nf = c.b.ins().icmp_imm(IntCC::Equal, e, 2);
            let is_perm = c.b.ins().icmp_imm(IntCC::Equal, e, 1);
            let is_acc = c.b.ins().icmp_imm(IntCC::Equal, e, 13);
            let is_pd = c.b.ins().bor(is_perm, is_acc);
            let r = c.b.ins().select(is_pd, denied, other);
            let r = c.b.ins().select(is_nf, not_found, r);
            c.b.ins().return_(&[r]);
            Ok(())
        })?;

        // fs_read(path, len) -> (tag, ptr, len)
        self.helper_fn("fs_read", &[PTR, i64t], &[i64t, PTR, i64t], |c, p| {
            let path = c.helper("cstr", &[p[0], p[1]])[0];
            let rd = c.iconst(i32t, 0);
            let fd = c.libc("open", &[path, rd])[0];
            let bad = c.b.ins().icmp_imm(IntCC::SignedLessThan, fd, 0);
            c.when(bad, |c| {
                let e = c.helper("errno_err", &[])[0];
                let z = c.iconst(i64t, 0);
                c.b.ins().return_(&[e, z, z]);
                c.dead();
                Ok(())
            })?;
            let buf = c.new_buf();
            let chunk = c.b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                4096,
                3,
            ));
            let head = c.b.create_block();
            let done = c.b.create_block();
            c.b.ins().jump(head, &[]);
            c.b.switch_to_block(head);
            let at = c.b.ins().stack_addr(PTR, chunk, 0);
            let cap = c.iconst(i64t, 4096);
            let n = c.libc("read", &[fd, at, cap])[0];
            let failed = c.b.ins().icmp_imm(IntCC::SignedLessThan, n, 0);
            c.when(failed, |c| {
                let e = c.helper("errno_err", &[])[0];
                c.libc("close", &[fd]);
                let z = c.iconst(i64t, 0);
                c.b.ins().return_(&[e, z, z]);
                c.dead();
                Ok(())
            })?;
            let eof = c.b.ins().icmp_imm(IntCC::Equal, n, 0);
            let more = c.b.create_block();
            c.b.ins().brif(eof, done, &[], more, &[]);
            c.b.switch_to_block(more);
            c.helper("buf_push", &[buf, at, n]);
            c.b.ins().jump(head, &[]);
            c.b.switch_to_block(done);
            c.libc("close", &[fd]);
            let [sp, sl] = c.buf_str(buf);
            let ok = c.iconst(i64t, 0);
            c.b.ins().return_(&[ok, sp, sl]);
            Ok(())
        })?;

        // fs_write(path, len, text, len) -> tag
        self.helper_fn("fs_write", &[PTR, i64t, PTR, i64t], &[i64t], |c, p| {
            let path = c.helper("cstr", &[p[0], p[1]])[0];
            let mode = c.iconst(i32t, 0o644);
            let fd = c.libc("creat", &[path, mode])[0];
            let bad = c.b.ins().icmp_imm(IntCC::SignedLessThan, fd, 0);
            c.when(bad, |c| {
                let e = c.helper("errno_err", &[])[0];
                c.b.ins().return_(&[e]);
                c.dead();
                Ok(())
            })?;
            let head = c.b.create_block();
            let body = c.b.create_block();
            let done = c.b.create_block();
            c.b.append_block_param(head, PTR);
            c.b.append_block_param(head, i64t);
            c.b.ins().jump(head, &args(&[p[2], p[3]]));
            c.b.switch_to_block(head);
            let hp = c.b.block_params(head).to_vec();
            let more = c.b.ins().icmp_imm(IntCC::SignedGreaterThan, hp[1], 0);
            c.b.ins().brif(more, body, &[], done, &[]);
            c.b.switch_to_block(body);
            let n = c.libc("write", &[fd, hp[0], hp[1]])[0];
            let failed = c.b.ins().icmp_imm(IntCC::SignedLessThan, n, 0);
            c.when(failed, |c| {
                let e = c.helper("errno_err", &[])[0];
                c.libc("close", &[fd]);
                c.b.ins().return_(&[e]);
                c.dead();
                Ok(())
            })?;
            let np = c.b.ins().iadd(hp[0], n);
            let nl = c.b.ins().isub(hp[1], n);
            c.b.ins().jump(head, &args(&[np, nl]));
            c.b.switch_to_block(done);
            c.libc("close", &[fd]);
            let ok = c.iconst(i64t, 0);
            c.b.ins().return_(&[ok]);
            Ok(())
        })?;

        // fs_remove(path, len) -> tag
        self.helper_fn("fs_remove", &[PTR, i64t], &[i64t], |c, p| {
            let path = c.helper("cstr", &[p[0], p[1]])[0];
            let r = c.libc("unlink", &[path])[0];
            let bad = c.b.ins().icmp_imm(IntCC::SignedLessThan, r, 0);
            c.when(bad, |c| {
                let e = c.helper("errno_err", &[])[0];
                c.b.ins().return_(&[e]);
                c.dead();
                Ok(())
            })?;
            let ok = c.iconst(i64t, 0);
            c.b.ins().return_(&[ok]);
            Ok(())
        })?;

        // env_get(name, len) -> (found, ptr, len)
        self.helper_fn("env_get", &[PTR, i64t], &[i8t, PTR, i64t], |c, p| {
            let name = c.helper("cstr", &[p[0], p[1]])[0];
            let r = c.libc("getenv", &[name])[0];
            let null = c.b.ins().icmp_imm(IntCC::Equal, r, 0);
            c.when(null, |c| {
                let f = c.iconst(i8t, 0);
                let z = c.iconst(i64t, 0);
                c.b.ins().return_(&[f, z, z]);
                c.dead();
                Ok(())
            })?;
            let n = c.libc("strlen", &[r])[0];
            let t = c.iconst(i8t, 1);
            c.b.ins().return_(&[t, r, n]);
            Ok(())
        })?;
        Ok(())
    }

    /// The C `main`: runs Mobius `main`, and when it returns an error
    /// prints the error's `Debug` form and exits 1 (spec §19).
    pub(crate) fn entry(&mut self) -> Result<(), String> {
        let s = sig(self.call_conv, &[types::I32, PTR], &[types::I32]);
        let id = self
            .module
            .declare_function("main", Linkage::Export, &s)
            .map_err(|e| e.to_string())?;
        let main = self.fns[self.prog.main as usize];
        let ret = self.prog.funcs[self.prog.main as usize].ret.clone();
        self.define_with(id, s, |c, _| {
            let r = c.call_id(main, &[]);
            if let Ty::Union(ok, sets) = &ret {
                let n = c.cg.layout(ok).len();
                let failed = c.b.ins().icmp_imm(IntCC::NotEqual, r[0], 0);
                let mut err = vec![r[0]];
                err.extend_from_slice(&r[1 + n..]);
                let et = Ty::Err(sets.clone());
                c.when(failed, |c| {
                    let buf = c.new_buf();
                    c.push_lit(buf, "error: ")?;
                    c.fmt_debug(buf, &err, &et)?;
                    c.push_lit(buf, "\n")?;
                    let [p, n] = c.buf_str(buf);
                    let two = c.iconst(types::I32, 2);
                    c.helper("write_all", &[two, p, n]);
                    let one = c.iconst(types::I32, 1);
                    c.b.ins().return_(&[one]);
                    c.dead();
                    Ok(())
                })?;
            }
            let zero = c.iconst(types::I32, 0);
            c.b.ins().return_(&[zero]);
            Ok(())
        })
    }
}

const ERRNO_NAME: &str = crate::ERRNO;
