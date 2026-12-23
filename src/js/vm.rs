//! The machine: runs compiled functions on one stack, remembering property locations as it goes.

use super::ast::FK;
use super::compile::{Code, Ic, Op};
use super::heap::{Val::*, *};
use super::object::Desc;
use super::{num, Vm, R};
use std::rc::Rc;

#[derive(Clone)]
pub struct Frame { pub code: Rc<Code>, pub pc: u32, pub base: u32, pub env: E, pub this: Val, pub nt: Val, pub func: O, pub tries: u32, pub mode: u8, pub gen: O, pub ctor: bool }
impl Frame {
    /// The function whose `super` this is: arrows borrow it from around them.
    pub fn cfunc(&self, vm: &Vm) -> O { if let Kind::Func(c) = &vm.h.o(self.func).kind { if c.func != NIL { return c.func; } } self.func }
}
#[derive(Clone, Copy)]
pub struct Try { pub pc: u32, pub sp: u32, pub env: E }
pub enum Out { Ret(Val), Yield(Val, Box<Saved>), Raw(Val, Box<Saved>), Await(Val, Box<Saved>), Start(Box<Saved>) }
enum Flow { At(usize), Jump(u32), Load, Out(Out) }

impl Vm {
    // ---- calling ----
    pub fn call(&mut self, f: Val, this: Val, args: &[Val]) -> R<Val> {
        self.stack.push(f);
        self.stack.push(this);
        self.stack.extend_from_slice(args);
        self.call_stack(args.len())
    }
    /// Call what is on the stack: function, this, `n` arguments. Leaves the stack as it was before them.
    pub fn call_stack(&mut self, n: usize) -> R<Val> {
        let at = self.stack.len() - n - 2;
        let r = self.guard().and_then(|_| if self.begin(n)? { self.finish_frame() } else { Ok(self.stack.pop().unwrap_or(Undef)) });
        self.stack.truncate(at);
        if let Ok(v) = r { self.h.temps.push(v); }
        r
    }
    /// Run the frame just pushed to its end.
    pub fn finish_frame(&mut self) -> R<Val> { match self.run(None)? { Out::Ret(v) => Ok(v), _ => Ok(Undef) } }
    /// Start a call. `true` if a frame was pushed; otherwise it already finished and its result is on the stack.
    fn begin(&mut self, n: usize) -> R<bool> {
        let at = self.stack.len() - n - 2;
        let (f, this) = (self.stack[at], self.stack[at + 1]);
        let Obj(o) = f else { return Err(self.not_func(f)) };
        match &self.h.o(o).kind {
            Kind::Func(c) => {
                let x = &c.code.f;
                if x.is_async || x.is_gen { let v = self.start_gen(o, this, n)?; self.stack.truncate(at); self.stack.push(v); return Ok(false); }
                if matches!(x.kind, FK::Ctor | FK::Derived) { let n = self.fn_label(o); return Err(self.te(&format!("Class constructor {n} cannot be invoked without 'new'"))); }
                self.push_frame(o, this, Undef, n, false)?;
                Ok(true)
            }
            Kind::Native(x) => {
                let a = A { base: at as u32 + 2, n: n as u32, this, nt: Undef, f: o };
                let v = self.native(x.f, a)?;
                self.stack.truncate(at);
                self.stack.push(v);
                Ok(false)
            }
            Kind::Bound(b) => {
                let (t, th, extra) = (b.0, b.1, b.2.clone());
                self.stack[at] = t;
                self.stack[at + 1] = th;
                let k = extra.len();
                self.stack.splice(at + 2..at + 2, extra);
                self.guard()?;
                self.begin(n + k)
            }
            Kind::Proxy(t, h, true) => {
                let (t, h) = (*t, *h);
                if h == NIL { return Err(self.te("Cannot perform 'apply' on a proxy that has been revoked")); }
                let args = self.stack.split_off(at + 2);
                let trap = self.method(Obj(h), k::apply)?;
                let v = if trap == Undef { self.call(Obj(t), this, &args)? } else { let a = self.array(args); self.call(trap, Obj(h), &[Obj(t), this, a])? };
                self.stack.truncate(at);
                self.stack.push(v);
                Ok(false)
            }
            _ => Err(self.not_func(f)),
        }
    }
    #[inline]
    fn native(&mut self, f: NativeFn, a: A) -> R<Val> {
        let t = self.h.temps.len();
        self.natives += 1;
        let r = f(self, a);
        self.natives -= 1;
        self.h.temps.truncate(t);
        r
    }
    fn fn_label(&mut self, o: O) -> String { match self.own(o, k::name) { Ok(Some((Str(s), _))) => self.h.flat(s).to_string(), _ => String::new() } }
    /// "x.y is not a function", quoting the script.
    fn not_func(&mut self, v: Val) -> Val {
        let what = match self.frames.last() {
            Some(f) if self.natives == 0 || !f.code.unit.native => { let (a, b) = f.code.pos((f.pc as usize).saturating_sub(1)); let s = f.code.unit.src.get(a as usize..b as usize).unwrap_or("").trim(); if s.is_empty() || s.len() > 80 || self.natives > 0 { self.show(v, 0) } else { s.to_string() } }
            _ => self.show(v, 0),
        };
        self.te(&format!("{what} is not a function"))
    }
    pub fn push_frame(&mut self, o: O, this: Val, nt: Val, n: usize, ctor: bool) -> R<()> {
        if self.frames.len() > 9000 { return Err(self.re("Maximum call stack size exceeded")); }
        let Kind::Func(c) = &self.h.o(o).kind else { return Err(self.te("not a function")) };
        let (code, env) = (c.code.clone(), c.env);
        let arrow = code.f.kind == FK::Arrow;
        let (this, nt) = if arrow { (c.this, c.nt) } else if code.f.kind == FK::Script { (this, c.nt) } else if code.f.strict || matches!(this, Obj(_)) { (this, nt) } else { (match this { Undef | Null => Obj(self.global), Empty => Empty, v => Obj(self.to_obj(v)?) }, nt) };
        let base = self.stack.len() - n;
        let np = code.nparams as usize;
        let mut rest = None;
        if let Some(r) = code.rest { let v = if n > r as usize { self.stack[base + r as usize..].to_vec() } else { vec![] }; rest = Some((r, self.array(v))); }
        let args = match code.args { Some(s) => { let v = self.stack[base..].to_vec(); Some((s, self.arguments(v, o, code.f.strict || !code.f.simple))) } None => None };
        self.stack.truncate(base + np);
        self.stack.resize(base + code.nlocals as usize, Undef);
        if let Some((s, v)) = rest { self.stack[base + s as usize] = v; }
        if let Some((s, v)) = args { self.stack[base + s as usize] = v; }
        self.frames.push(Frame { pc: code.start, code, base: base as u32, env, this, nt, func: o, tries: self.tries.len() as u32, mode: 0, gen: NIL, ctor });
        Ok(())
    }
    fn arguments(&mut self, v: Vec<Val>, f: O, strict: bool) -> Val {
        let n = v.len();
        let o = self.h.obj(self.p.object, Kind::Args(v));
        self.h.add(o, k::length, Num(n as f64), HID);
        let it = Obj(self.p.values);
        self.h.add(o, k::iterator, it, HID);
        if strict { let t = Obj(self.p.thrower); let p = self.h.obj(NIL, Kind::Pair(t, t)); self.h.add(o, k::callee, Obj(p), ACC); } else { self.h.add(o, k::callee, Obj(f), HID); }
        Obj(o)
    }
    pub fn is_ctor(&self, v: Val) -> bool {
        let Obj(o) = v else { return false };
        match &self.h.o(o).kind { Kind::Func(c) => matches!(c.code.f.kind, FK::Normal | FK::Ctor | FK::Derived) && !c.code.f.is_async && !c.code.f.is_gen, Kind::Native(n) => n.ctor, Kind::Bound(b) => self.is_ctor(b.0), Kind::Proxy(t, _, f) => *f && self.is_ctor(Obj(*t)), _ => false }
    }
    /// The prototype a new object gets, from `new.target`.
    pub fn proto_from(&mut self, nt: Val, or: O) -> R<O> { let Obj(o) = nt else { return Ok(or) }; Ok(self.get(o, k::prototype)?.obj().unwrap_or(or)) }
    pub fn construct(&mut self, f: Val, args: &[Val], nt: Val) -> R<Val> {
        if !self.is_ctor(f) { let s = self.show(f, 0); return Err(self.te(&format!("{s} is not a constructor"))); }
        let Obj(o) = f else { return Ok(Undef) };
        self.guard()?;
        let at = self.stack.len();
        self.stack.extend([f, Undef]);
        self.stack.extend_from_slice(args);
        let r = self.build(o, args.len(), nt).and_then(|pushed| if pushed { self.finish_frame() } else { Ok(self.stack.pop().unwrap_or(Undef)) });
        self.stack.truncate(at);
        if let Ok(v) = r { self.h.temps.push(v); }
        r
    }
    /// Like [`begin`], for `new`.
    fn build(&mut self, o: O, n: usize, nt: Val) -> R<bool> {
        let at = self.stack.len() - n - 2;
        match &self.h.o(o).kind {
            Kind::Func(c) => {
                let (kind, init, plain) = (c.code.f.kind, c.init, c.code.f.start == c.code.f.end);
                if kind == FK::Derived {
                    if plain {
                        let up = self.proto_of(o)?;
                        let args = self.stack[at + 2..].to_vec();
                        if !self.is_ctor(up.into()) { return Err(self.te("Super constructor is not a constructor")); }
                        let v = self.construct(Obj(up), &args, nt)?;
                        if init != NIL { self.call(Obj(init), v, &[])?; }
                        self.stack.truncate(at);
                        self.stack.push(v);
                        return Ok(false);
                    }
                    self.push_frame(o, Empty, nt, n, true)?;
                    return Ok(true);
                }
                let p = self.proto_from(nt, self.p.object)?;
                let this = Obj(self.h.obj(p, Kind::Plain));
                self.stack[at + 1] = this;
                if init != NIL { self.call(Obj(init), this, &[])?; }
                self.push_frame(o, this, nt, n, true)?;
                Ok(true)
            }
            Kind::Native(x) => {
                let a = A { base: at as u32 + 2, n: n as u32, this: Undef, nt, f: o };
                let v = self.native(x.f, a)?;
                self.stack.truncate(at);
                self.stack.push(v);
                Ok(false)
            }
            Kind::Bound(b) => {
                let (t, extra) = (b.0, b.2.clone());
                let k = extra.len();
                self.stack[at] = t;
                self.stack.splice(at + 2..at + 2, extra);
                self.guard()?;
                let nt = if nt == Obj(o) { t } else { nt };
                match t { Obj(t) => self.build(t, n + k, nt), _ => Ok(false) }
            }
            Kind::Proxy(t, h, _) => {
                let (t, h) = (*t, *h);
                if h == NIL { return Err(self.te("Cannot perform 'construct' on a proxy that has been revoked")); }
                let args = self.stack.split_off(at + 2);
                let trap = self.method(Obj(h), k::construct)?;
                let v = if trap == Undef { self.construct(Obj(t), &args, if nt == Obj(o) { Obj(o) } else { nt })? } else { let a = self.array(args); let v = self.call(trap, Obj(h), &[Obj(t), a, nt])?; if !matches!(v, Obj(_)) { return Err(self.te("proxy [[Construct]] must return an object")); } v };
                self.stack.truncate(at);
                self.stack.push(v);
                Ok(false)
            }
            _ => Err(self.te("not a constructor")),
        }
    }

    // ---- pausing and resuming ----
    fn save(&mut self) -> Box<Saved> {
        let f = self.frames.pop().expect("frame");
        let stack = self.stack.split_off(f.base as usize - 2);
        let mut tries = self.tries.split_off(f.tries as usize);
        for t in &mut tries { t.sp -= f.base; }
        Box::new(Saved { frame: f, stack, tries })
    }
    /// Continue a paused function: `mode` 0 sends a value in, 1 throws one, 2 asks it to return one.
    pub fn resume(&mut self, g: O, mode: u8, v: Val) -> R<Out> {
        let Kind::Gen(x) = &mut self.h.m(g).kind else { return Err(self.te("not a generator")) };
        let Some(s) = x.saved.take().map(|s| *s) else { return Ok(Out::Ret(Undef)) };
        let fresh = !std::mem::replace(&mut x.started, true);
        let mut f = s.frame;
        f.base = self.stack.len() as u32 + 2;
        f.tries = self.tries.len() as u32;
        f.mode = mode;
        f.gen = g;
        self.stack.extend(s.stack);
        self.tries.extend(s.tries.into_iter().map(|mut t| { t.sp += f.base; t }));
        let raw = f.pc > 0 && f.code.ops[f.pc as usize - 1] == Op::YieldRaw;
        self.frames.push(f);
        if let Err(e) = self.guard() { return self.run(Some(e)); }
        if raw { self.stack.extend([Num(mode as f64), v]); return self.run(None); }
        if !fresh { if mode == 1 { return self.run(Some(v)); } self.stack.push(v); }
        self.run(None)
    }

    /// Run the top frame until it returns or pauses.
    pub fn run(&mut self, throw: Option<Val>) -> R<Out> {
        let floor = self.frames.len();
        let temps = self.h.temps.len();
        let mut err = throw;
        loop {
            let e = match err.take() {
                Some(e) => e,
                None => match self.steps(floor, temps) { Ok(o) => return Ok(o), Err(e) => e },
            };
            // Find somewhere to land, dropping frames until there is one.
            loop {
                let f = self.frames.last().expect("frame");
                if self.tries.len() > f.tries as usize && e != Empty {
                    let t = self.tries.pop().expect("try");
                    self.stack.truncate(t.sp as usize);
                    self.stack.push(e);
                    let f = self.frames.last_mut().expect("frame");
                    f.env = t.env;
                    f.pc = t.pc;
                    break;
                }
                let (b, t) = (f.base as usize, f.tries as usize);
                self.tries.truncate(t);
                self.stack.truncate(b - 2);
                self.frames.pop();
                if self.frames.len() < floor { return Err(e); }
            }
        }
    }

    fn steps(&mut self, floor: usize, temps: usize) -> R<Out> {
        let mut fi = self.frames.len() - 1;
        let mut code = self.frames[fi].code.clone();
        let mut pc = self.frames[fi].pc as usize;
        let mut base = self.frames[fi].base as usize;
        macro_rules! pop { () => { match self.stack.pop() { Some(v) => v, None => Undef } } }
        macro_rules! push { ($v:expr) => { { let v = $v; self.stack.push(v) } } }
        macro_rules! top { ($n:expr) => { { let i = self.stack.len() - 1 - $n; &mut self.stack[i] } } }
        macro_rules! save { () => { self.frames[fi].pc = pc as u32 } }
        macro_rules! load { () => { { fi = self.frames.len() - 1; let f = &self.frames[fi]; code = f.code.clone(); pc = f.pc as usize; base = f.base as usize; } } }
        macro_rules! safe { () => { {
            self.ticks -= 1;
            if self.ticks == 0 { save!(); self.tick()?; }
            if self.h.spent > self.h.limit { self.h.temps.truncate(temps); self.gc(); } else if self.h.temps.len() > temps + 8192 { self.h.temps.truncate(temps); }
        } } }
        macro_rules! jump { ($t:expr) => { { let t = $t as usize; if t < pc { safe!(); } pc = t; } } }
        macro_rules! arith { ($f:expr, $slow:expr) => { { let b = pop!(); let a = *top!(0); let r = if let (Num(x), Num(y)) = (a, b) { Num($f(x, y)) } else { save!(); self.arith(code.ops[pc - 1], a, b)? }; *top!(0) = r; } } }
        macro_rules! bits { ($f:expr) => { { let b = pop!(); let a = *top!(0); let r = if let (Num(x), Num(y)) = (a, b) { Num($f(num::to_i32(x), num::to_i32(y)) as f64) } else { save!(); self.arith(code.ops[pc - 1], a, b)? }; *top!(0) = r; } } }
        macro_rules! less { ($op:tt, $b:expr) => { { let b = pop!(); let a = pop!(); if let (Num(x), Num(y)) = (a, b) { x $op y } else { save!(); self.compare(a, b, $b)? } } } }
        loop {
            let op = code.ops[pc];
            pc += 1;
            match op {
                Op::Get(i) => push!(self.stack[base + i as usize]),
                Op::Put(i) => { let v = pop!(); self.stack[base + i as usize] = v; }
                Op::Enter(i) => for &s in &code.enters[i as usize] { self.stack[base + s as usize] = Empty; },
                Op::Get2(a, b) => {
                    let (x, y) = (self.stack[base + a as usize], self.stack[base + b as usize]);
                    // The next step often finishes the job: a sum, a comparison, an item read.
                    if let (Num(m), Num(n)) = (x, y) {
                        let r = match code.ops[pc] { Op::Add => Num(m + n), Op::Sub => Num(m - n), Op::Mul => Num(m * n), Op::JNLt(t) => { pc += 1; if !(m < n) { jump!(t); } continue; } _ => { push!(x); push!(y); continue; } };
                        pc += 1;
                        push!(r);
                        continue;
                    }
                    if code.ops[pc] == Op::GetElem { if let Some(v) = self.elem_fast(x, y) { pc += 1; push!(v); continue; } }
                    push!(x);
                    push!(y);
                }
                Op::GetCk(i) => { let v = self.stack[base + i as usize]; if v == Empty { save!(); return Err(self.early(&code, pc)); } push!(v); }
                Op::PutCk(i) => { if self.stack[base + i as usize] == Empty { save!(); return Err(self.early(&code, pc)); } let v = pop!(); self.stack[base + i as usize] = v; }
                Op::Inc(i) => { let s = base + i as usize; if let Num(n) = self.stack[s] { self.stack[s] = Num(n + 1.0); } else { save!(); let v = self.stack[s]; let v = self.numeric(v)?; self.stack[s] = self.step(v, 1); } }
                Op::GetProp1(s, ic) => { let v = self.stack[base + s as usize]; let r = match self.quick(v, &code, ic) { Some(r) => r, None => { save!(); self.get_ic(v, &code, ic)? } }; push!(r); }
                Op::GetProp(ic) => { let v = *top!(0); let r = match self.quick(v, &code, ic) { Some(r) => r, None => { save!(); self.get_ic(v, &code, ic)? } }; *top!(0) = r; }
                Op::GetMethod(ic) => { let v = *top!(0); let r = match self.quick(v, &code, ic) { Some(r) => r, None => { save!(); self.get_ic(v, &code, ic)? } }; *top!(0) = r; push!(v); }
                Op::PutProp(ic) => {
                    let v = pop!();
                    let o = pop!();
                    let c = code.ics[ic as usize].get();
                    let mut hit = false;
                    if let Obj(o) = o {
                        let x = &mut self.h.objs[o.0 as usize];
                        if x.shape == c.shape {
                            if c.holder == NIL { x.slots[c.slot as usize] = v; hit = true; }
                            else if c.epoch == self.h.epoch { x.shape = c.next; x.slots.push(v); self.h.spent += 16; hit = true; }
                        }
                    }
                    if !hit { save!(); self.put_ic(o, v, &code, ic)?; }
                    push!(v);
                }
                Op::InitProp(ic) => {
                    let v = pop!();
                    let Obj(o) = *top!(0) else { continue };
                    let c = code.ics[ic as usize].get();
                    let x = &mut self.h.objs[o.0 as usize];
                    if x.shape == c.shape { x.shape = c.next; x.slots.push(v); self.h.spent += 16; } else {
                        let before = x.shape;
                        let fresh = matches!(x.kind, Kind::Plain) && self.h.find(o, c.key).is_none();
                        if fresh { self.h.add(o, c.key, v, ALL); let next = self.h.o(o).shape; if next != DICT { code.ics[ic as usize].set(Ic { shape: before, next, ..c }); } } else { save!(); self.create(o, c.key, v)?; }
                    }
                }
                Op::GetElem => { let i = pop!(); let o = *top!(0); let r = match self.elem_fast(o, i) { Some(v) => v, None => { save!(); self.elem(o, i)? } }; *top!(0) = r; }
                Op::GetElemM => { let i = pop!(); let o = *top!(0); let r = match self.elem_fast(o, i) { Some(v) => v, None => { save!(); self.elem(o, i)? } }; *top!(0) = r; push!(o); }
                Op::PutElem => {
                    let v = pop!();
                    let i = pop!();
                    let o = pop!();
                    let mut hit = false;
                    if let (Obj(o), Num(n)) = (o, i) {
                        let u = n as usize;
                        if u as f64 == n { if let (Kind::Typed { ty, buf, off, .. }, Num(x)) = (&self.h.objs[o.0 as usize].kind, v) { let (ty, buf, off) = (*ty, *buf, *off as usize); if ty.size() < 8 || ty == Ty::F64 { if let Some((.., len)) = self.typed(o) { if u < len { let raw = match ty { Ty::F64 => x.to_bits(), Ty::F32 => (x as f32).to_bits() as u64, Ty::C8 => x.clamp(0.0, 255.0).round_ties_even() as u64, _ => num::to_i32(x) as u32 as u64 }; self.write_raw(buf, off + u * ty.size(), ty, raw, true); hit = true; } } } } else if let Kind::Array(a) = &mut self.h.objs[o.0 as usize].kind { if u < a.len() { if a[u] != Empty { a[u] = v; hit = true; } } else if u == a.len() { a.push(v); self.h.spent += 16; hit = true; } } }
                    }
                    if !hit { save!(); self.put_elem(o, i, v, code.f.strict)?; }
                    push!(v);
                }
                Op::GetEnv(d, i) => { let mut e = self.frames[fi].env; for _ in 0..d { e = self.h.envs[e.0 as usize].up; } push!(self.h.envs[e.0 as usize].vars[i as usize]); }
                Op::GetEnvCk(d, i) => { let mut e = self.frames[fi].env; for _ in 0..d { e = self.h.envs[e.0 as usize].up; } let v = self.h.envs[e.0 as usize].vars[i as usize]; if v == Empty { save!(); return Err(self.early(&code, pc)); } push!(v); }
                Op::PutEnv(d, i) => { let v = pop!(); let mut e = self.frames[fi].env; for _ in 0..d { e = self.h.envs[e.0 as usize].up; } self.h.envs[e.0 as usize].vars[i as usize] = v; }
                Op::PutEnvCk(d, i) => { let mut e = self.frames[fi].env; for _ in 0..d { e = self.h.envs[e.0 as usize].up; } if self.h.envs[e.0 as usize].vars[i as usize] == Empty { save!(); return Err(self.early(&code, pc)); } let v = pop!(); self.h.envs[e.0 as usize].vars[i as usize] = v; }
                Op::PushEnv(n) => { let e = self.h.env(self.frames[fi].env, n as usize); self.frames[fi].env = e; }
                Op::PopEnv => { let e = self.frames[fi].env; self.frames[fi].env = self.h.envs[e.0 as usize].up; }
                Op::Const(i) => push!(code.consts[i as usize]),
                Op::Int(i) => {
                    if let Some(Num(n)) = self.stack.last_mut() {
                        let m = i as f64;
                        match code.ops[pc] {
                            Op::Add => { *n += m; pc += 1; continue; }
                            Op::Sub => { *n -= m; pc += 1; continue; }
                            Op::Mul => { *n *= m; pc += 1; continue; }
                            Op::Or => { *n = (num::to_i32(*n) | i) as f64; pc += 1; continue; }
                            Op::And => { *n = (num::to_i32(*n) & i) as f64; pc += 1; continue; }
                            Op::JNLt(t) => { let r = *n < m; self.stack.pop(); pc += 1; if !r { jump!(t); } continue; }
                            Op::JNSeq(t) => { let r = *n == m; self.stack.pop(); pc += 1; if !r { jump!(t); } continue; }
                            Op::JSeq(t) => { let r = *n == m; self.stack.pop(); pc += 1; if r { jump!(t); } continue; }
                            _ => {}
                        }
                    }
                    push!(Num(i as f64));
                }
                Op::Undef => push!(Undef),
                Op::Null => push!(Null),
                Op::True => push!(Bool(true)),
                Op::False => push!(Bool(false)),
                Op::This => push!(self.frames[fi].this),
                Op::Pop => { self.stack.pop(); }
                Op::Dup => push!(*top!(0)),
                Op::Dup2 => { let (a, b) = (*top!(1), *top!(0)); push!(a); push!(b); }
                Op::Swap => { let n = self.stack.len(); self.stack.swap(n - 1, n - 2); }
                Op::Add => {
                    let b = pop!();
                    let a = *top!(0);
                    let r = match (a, b) {
                        (Num(x), Num(y)) => Num(x + y),
                        (Str(x), Str(y)) => match self.h.concat(x, y) { Some(s) => Str(s), None => { save!(); return Err(self.re("Invalid string length")); } },
                        _ => { save!(); self.add(a, b)? }
                    };
                    *top!(0) = r;
                }
                Op::Sub => arith!(|x: f64, y: f64| x - y, 0),
                Op::Mul => arith!(|x: f64, y: f64| x * y, 0),
                Op::Div => arith!(|x: f64, y: f64| x / y, 0),
                Op::Mod => arith!(|x: f64, y: f64| if x > 0.0 && y > 0.0 && x <= 4294967295.0 && y <= 4294967295.0 && x == (x as u32) as f64 && y == (y as u32) as f64 { (x as u32 % y as u32) as f64 } else { x % y }, 0),
                Op::And => bits!(|x: i32, y: i32| x & y),
                Op::Or => bits!(|x: i32, y: i32| x | y),
                Op::Xor => bits!(|x: i32, y: i32| x ^ y),
                Op::Shl => bits!(|x: i32, y: i32| x.wrapping_shl(y as u32)),
                Op::Shr => bits!(|x: i32, y: i32| x.wrapping_shr(y as u32)),
                Op::Ushr => { let b = pop!(); let a = pop!(); let r = if let (Num(x), Num(y)) = (a, b) { Num((num::to_i32(x) as u32).wrapping_shr(num::to_i32(y) as u32) as f64) } else { save!(); self.arith(op, a, b)? }; push!(r); }
                Op::Seq => { let b = pop!(); let a = pop!(); let r = self.strict_eq(a, b); push!(Bool(r)); }
                Op::Sne => { let b = pop!(); let a = pop!(); let r = self.strict_eq(a, b); push!(Bool(!r)); }
                Op::Lt => { let r = less!(<, 0); push!(Bool(r)); }
                Op::Gt => { let r = less!(>, 1); push!(Bool(r)); }
                Op::Le => { let r = less!(<=, 2); push!(Bool(r)); }
                Op::Ge => { let r = less!(>=, 3); push!(Bool(r)); }
                Op::JNLt(t) => if !less!(<, 0) { jump!(t); },
                Op::JNGt(t) => if !less!(>, 1) { jump!(t); },
                Op::JNLe(t) => if !less!(<=, 2) { jump!(t); },
                Op::JNGe(t) => if !less!(>=, 3) { jump!(t); },
                Op::JNSeq(t) => { let b = pop!(); let a = pop!(); if !self.strict_eq(a, b) { jump!(t); } }
                Op::JSeq(t) => { let b = pop!(); let a = pop!(); if self.strict_eq(a, b) { jump!(t); } }
                Op::Not => { let v = *top!(0); let r = !self.truthy(v); *top!(0) = Bool(r); }
                Op::Neg => { let v = *top!(0); let r = if let Num(n) = v { Num(-n) } else { save!(); match self.numeric(v)? { Num(n) => Num(-n), Big(b) => { let x = self.h.get_big(b).neg(); self.h.big(x) } v => v } }; *top!(0) = r; }
                Op::IncV => { let v = *top!(0); let r = if let Num(n) = v { Num(n + 1.0) } else { save!(); let v = self.numeric(v)?; self.step(v, 1) }; *top!(0) = r; }
                Op::DecV => { let v = *top!(0); let r = if let Num(n) = v { Num(n - 1.0) } else { save!(); let v = self.numeric(v)?; self.step(v, -1) }; *top!(0) = r; }
                Op::ToNum => { let v = *top!(0); if !matches!(v, Num(_)) { save!(); let r = self.numeric(v)?; *top!(0) = r; } }
                Op::Jmp(t) => jump!(t),
                Op::JmpT(t) => { let v = pop!(); if self.truthy(v) { jump!(t); } }
                Op::JmpF(t) => { let v = pop!(); if !self.truthy(v) { jump!(t); } }
                Op::KeepT(t) => { let v = *top!(0); if self.truthy(v) { jump!(t); } else { self.stack.pop(); } }
                Op::KeepF(t) => { let v = *top!(0); if !self.truthy(v) { jump!(t); } else { self.stack.pop(); } }
                Op::KeepNN(t) => { if !top!(0).nullish() { jump!(t); } else { self.stack.pop(); } }
                Op::Nullish(t) => if top!(0).nullish() { self.stack.pop(); jump!(t); },
                Op::NotUndef(t) => if *top!(0) != Undef { jump!(t); } else { self.stack.pop(); },
                Op::Call(n) => {
                    save!();
                    safe!();
                    // A built-in finishes here; a script function becomes the new top frame.
                    if self.begin(n as usize)? { load!(); }
                }
                Op::New(n) => {
                    save!();
                    safe!();
                    let at = self.stack.len() - n as usize - 2;
                    let f = self.stack[at];
                    if !self.is_ctor(f) { let v = self.not_func(f); let v = self.rename(v, "a function", "a constructor"); return Err(v); }
                    if let Obj(o) = f { if self.build(o, n as usize, f)? { load!(); } }
                }
                Op::Ret => {
                    let v = pop!();
                    let f = self.frames.pop().expect("frame");
                    let v = if f.ctor && !matches!(v, Obj(_)) { f.this } else { v };
                    self.stack.truncate(f.base as usize - 2);
                    self.tries.truncate(f.tries as usize);
                    if self.frames.len() < floor { return Ok(Out::Ret(v)); }
                    push!(v);
                    load!();
                }
                Op::Closure(i) => { let v = self.closure(&code, i as usize, fi); push!(v); }
                Op::Object => { let o = self.new_obj(); push!(Obj(o)); }
                Op::Array(n) => { let v = self.stack.split_off(self.stack.len() - n as usize); let a = self.array(v); push!(a); }
                Op::Str => { let v = *top!(0); if !matches!(v, Str(_)) { save!(); let s = self.to_str(v)?; *top!(0) = Str(s); } }
                Op::GetGlobal(ic) | Op::TypeofGlobal(ic) => {
                    let c = code.ics[ic as usize].get();
                    if c.shape == LEX { let v = self.lexv[c.slot as usize].0; if v != Empty { push!(v); continue; } }
                    else if c.shape == GLOB { let g = &self.h.objs[self.global.0 as usize]; if let Some(d) = &g.dict { if d.keys.get(c.slot as usize).is_some_and(|x| x.0 == c.key) { push!(g.slots[c.slot as usize]); continue; } } }
                    save!();
                    let v = self.get_global(&code, ic, matches!(op, Op::TypeofGlobal(_)))?;
                    push!(v);
                }
                Op::Next(s, t) => {
                    let at = base + s as usize;
                    if let (Num(i), Obj(o)) = (self.stack[at + 1], self.stack[at]) {
                        let v = if let Kind::Array(a) = &self.h.objs[o.0 as usize].kind { a.get(i as usize).copied() } else { let n = self.len(o)?; if i < n { Some(self.get(o, Key::int(i as u32))?) } else { None } };
                        match v { Some(v) => { self.stack[at + 1] = Num(i + 1.0); push!(if v == Empty { self.get(o, Key::int(i as u32))? } else { v }); } None => { self.stack[at + 2] = Bool(true); pc = t as usize; } }
                        continue;
                    }
                    save!();
                    match self.iter_step(at)? { Some(v) => push!(v), None => pc = t as usize }
                }
                _ => {
                    save!();
                    match self.rare(op, &code, pc, fi, base)? {
                        Flow::At(p) => pc = p,
                        Flow::Jump(t) => jump!(t),
                        Flow::Load => load!(),
                        Flow::Out(o) => return Ok(o),
                    }
                }
            }
        }
    }
    /// Everything that doesn't run often enough to belong in the main loop.
    #[inline(never)]
    fn rare(&mut self, op: Op, code: &Rc<Code>, pc: usize, fi: usize, base: usize) -> R<Flow> {
        let mut pc = pc;
        macro_rules! pop { () => { match self.stack.pop() { Some(v) => v, None => Undef } } }
        macro_rules! push { ($v:expr) => { { let v = $v; self.stack.push(v) } } }
        macro_rules! top { ($n:expr) => { { let i = self.stack.len() - 1 - $n; &mut self.stack[i] } } }
        macro_rules! save { () => { self.frames[fi].pc = pc as u32 } }
        match op {
                Op::InitElem => { let v = pop!(); let i = pop!(); if let Obj(o) = *top!(0) { save!(); let key = self.to_key(i)?; self.create(o, key, v)?; } }
                Op::CopyEnv => { let e = self.frames[fi].env; let (up, vars) = { let x = &self.h.envs[e.0 as usize]; (x.up, x.vars.clone()) }; let n = self.h.env(up, 0); self.h.spent += vars.len() * 16; self.h.envs[n.0 as usize].vars = vars; self.frames[fi].env = n; }
                Op::GetImport(i) => { save!(); let m = code.unit.module.unwrap_or(0); let v = self.import_value(m, i)?; push!(v); }
                Op::ConstErr(ic) => { save!(); let key = code.ics[ic as usize].get().key; if key == k::empty { return Err(self.error(super::ErrT::Reference, "Unsupported reference to 'super'")); } return Err(self.te("Assignment to constant variable.")); }
                Op::Hole => push!(Empty),
                Op::Callee => push!(Obj(self.frames[fi].func)),
                Op::NewTarget => push!(self.frames[fi].nt),
                Op::Meta => { save!(); let m = code.unit.module.unwrap_or(0); let v = self.import_meta(m)?; push!(v); }
                Op::Rot3 => { let n = self.stack.len(); self.stack[n - 3..].rotate_right(1); }
                Op::Rot4 => { let n = self.stack.len(); self.stack[n - 4..].rotate_right(1); }
                Op::Nop => {}
                Op::Exp => { let b = pop!(); let a = pop!(); save!(); let r = self.arith(op, a, b)?; push!(r); }
                Op::Eq => { let b = pop!(); let a = pop!(); save!(); let r = self.loose(a, b)?; push!(Bool(r)); }
                Op::Ne => { let b = pop!(); let a = pop!(); save!(); let r = self.loose(a, b)?; push!(Bool(!r)); }
                Op::In => { let b = pop!(); let a = pop!(); save!(); let Obj(o) = b else { let (x, y) = (self.show(a, 0), self.show(b, 0)); return Err(self.te(&format!("Cannot use 'in' operator to search for '{x}' in {y}"))); }; let key = self.to_key(a)?; let r = self.has(o, key)?; push!(Bool(r)); }
                Op::Inst => { let b = pop!(); let a = pop!(); save!(); let r = self.instance_of(a, b)?; push!(Bool(r)); }
                Op::Plus => { let v = *top!(0); if !matches!(v, Num(_)) { save!(); let n = self.to_num(v)?; *top!(0) = Num(n); } }
                Op::BitNot => { let v = *top!(0); save!(); let r = match self.numeric(v)? { Num(n) => Num(!num::to_i32(n) as f64), Big(b) => { let x = self.h.get_big(b).neg().sub(&super::big::Big::from_u64(1)); self.h.big(x) } v => v }; *top!(0) = r; }
                Op::Typeof => { let v = *top!(0); let r = self.type_of(v); *top!(0) = r; }
                Op::CallArr => { save!(); let a = pop!(); let n = self.spill(a); if self.begin(n)? { return Ok(Flow::Load); } }
                Op::NewArr => {
                    save!();
                    let a = pop!();
                    let n = self.spill(a);
                    let f = self.stack[self.stack.len() - n - 2];
                    if !self.is_ctor(f) { let s = self.show(f, 0); return Err(self.te(&format!("{s} is not a constructor"))); }
                    if let Obj(o) = f { if self.build(o, n, f)? { return Ok(Flow::Load); } }
                }
                Op::Super(_) | Op::SuperArr => {
                    save!();
                    let args = if let Op::Super(n) = op { self.stack.split_off(self.stack.len() - n as usize) } else { let a = pop!(); let n = self.spill(a); self.stack.split_off(self.stack.len() - n) };
                    let f = self.frames[fi].cfunc(self);
                    let up: Val = self.proto_of(f)?.into();
                    if !self.is_ctor(up) { let s = self.show(up, 0); return Err(self.te(&format!("Super constructor {s} of anonymous class is not a constructor"))); }
                    let nt = self.frames[fi].nt;
                    let v = self.construct(up, &args, nt)?;
                    push!(v);
                }
                Op::BindThis => {
                    save!();
                    let old = pop!();
                    if old != Empty { return Err(self.error(super::ErrT::Reference, "Super constructor may only be called once")); }
                    let v = *top!(0);
                    let f = self.frames[fi].cfunc(self);
                    let init = if let Kind::Func(c) = &self.h.o(f).kind { c.init } else { NIL };
                    self.frames[fi].this = v;
                    if init != NIL { self.call(Obj(init), v, &[])?; }
                }
                Op::Eval(n, scope) => {
                    save!();
                    let at = self.stack.len() - n as usize - 2;
                    if self.stack[at] == self.eval_fn() { let v = if n > 0 { self.stack[at + 2] } else { Undef }; let r = self.direct_eval(v, scope)?; self.stack.truncate(at); push!(r); } else if self.begin(n as usize)? { return Ok(Flow::Load); }
                }
                Op::Import => { save!(); let o = pop!(); let s = pop!(); let url = code.unit.url.clone(); let v = self.import_call(s, o, &url)?; push!(v); }
                Op::CtorRet(t) => { let v = *top!(0); if matches!(v, Obj(_)) { return Ok(Flow::Jump(t)); } else if v == Undef { self.stack.pop(); } else { save!(); return Err(self.te("Derived constructors may only return object or undefined")); } }
                Op::Class(i) => { save!(); self.make_class(&code, i as usize, fi)?; }
                Op::Method(m) => {
                    let f = pop!();
                    let key = pop!();
                    save!();
                    let target = if m & 16 != 0 { *top!(0) } else if m & 1 != 0 { *top!(1) } else { *top!(0) };
                    self.add_method(target, key, f, m)?;
                }
                Op::SetInit => { let f = pop!(); let (c, p) = (*top!(1), *top!(0)); if let (Obj(f), Obj(c), Obj(p)) = (f, c, p) { if let Kind::Func(x) = &mut self.h.m(f).kind { x.home = p; } if let Kind::Func(x) = &mut self.h.m(c).kind { x.init = f; } } }
                Op::RunStatic => { let f = pop!(); save!(); let c = *top!(1); if let (Obj(f), Obj(c)) = (f, c) { if let Kind::Func(x) = &mut self.h.m(f).kind { x.home = c; } } self.call(f, c, &[])?; }
                Op::NameKey => { let (key, f) = (*top!(1), *top!(0)); save!(); let key = self.to_key(key)?; let n = self.key_name(key, ""); if let Obj(o) = f { if self.h.o(o).lazy { if let Kind::Func(x) = &mut self.h.m(o).kind { x.name = n; } } else if let Kind::Func(_) = self.h.o(o).kind { let own = self.own(o, k::name)?; if own.is_none_or(|(v, f)| f & ACC == 0 && v == Str(self.h.atoms[0].s)) { self.define(o, k::name, Desc::data(n, CF))?; } } } }
                Op::Push => { let v = pop!(); if let Obj(o) = *top!(0) { if let Kind::Array(a) = &mut self.h.m(o).kind { a.push(v); self.h.spent += 16; } } }
                Op::PushHole => if let Obj(o) = *top!(0) { if let Kind::Array(a) = &mut self.h.m(o).kind { a.push(Empty); } },
                Op::PushAll => { let v = pop!(); save!(); let items = self.iterate(v)?; if let Obj(o) = *top!(0) { self.h.spent += items.len() * 16; if let Kind::Array(a) = &mut self.h.m(o).kind { a.extend(items); } } }
                Op::Spread => { let v = pop!(); save!(); if let Obj(o) = *top!(0) { self.copy_props(o, v, &[])?; } }
                Op::RestObj(n) => { let keys = self.stack.split_off(self.stack.len() - n as usize); let v = pop!(); save!(); let mut ks = vec![]; for x in keys { ks.push(self.to_key(x)?); } let o = self.new_obj(); self.copy_props(o, v, &ks)?; push!(Obj(o)); }
                Op::SetProto => { let v = pop!(); if let (Obj(o), true) = (*top!(0), matches!(v, Obj(_) | Null)) { self.h.reproto(o, v.obj().unwrap_or(NIL)); } }
                Op::Regex(i, _) => { save!(); let (Str(a), Str(b)) = (code.consts[i as usize], code.consts[i as usize + 1]) else { return Ok(Flow::At(pc)) }; let (a, b) = (self.h.flat(a), self.h.flat(b)); let v = self.new_regex(a, b, self.p.regexp)?; push!(v); }
                Op::Template(i) => {
                    let (parts, cache) = &code.tpls[i as usize];
                    if cache.get() == NIL {
                        let c: Vec<Val> = parts.0.iter().map(|x| x.map_or(Undef, |x| self.h.key_val(x))).collect();
                        let r: Vec<Val> = parts.1.iter().map(|x| self.h.key_val(*x)).collect();
                        let (a, b) = (self.array(c), self.array(r));
                        if let (Obj(a), Obj(b)) = (a, b) { self.define(a, k::raw, Desc::data(Obj(b), 0))?; self.freeze(b, true)?; self.freeze(a, true)?; self.roots.push(Obj(a)); cache.set(a); }
                    }
                    push!(Obj(cache.get()));
                }
                Op::Concat(n) => { let at = self.stack.len() - n as usize; let mut s = if n == 0 { self.h.atoms[0].s } else if let Str(s) = self.stack[at] { s } else { self.h.atoms[0].s }; for i in 1..n as usize { if let Str(b) = self.stack[at + i] { match self.h.concat(s, b) { Some(x) => s = x, None => { save!(); return Err(self.re("Invalid string length")); } } } } self.stack.truncate(at); push!(Str(s)); }
                Op::ToKey => { let v = *top!(0); if !matches!(v, Str(_) | Sym(_) | Num(_)) { save!(); let key = self.to_key(v)?; *top!(0) = self.h.key_val(key); } }
                Op::GetSuper => { let key = pop!(); let this = pop!(); save!(); let home = self.home(fi); let up = self.proto_of(home)?; let key = self.to_key(key)?; let v = self.get_from(up, key, this)?; push!(v); }
                Op::PutSuper => { let v = pop!(); let key = pop!(); let this = pop!(); save!(); let home = self.home(fi); let up = self.proto_of(home)?; let key = self.to_key(key)?; let ok = if up == NIL { if let Obj(t) = this { self.set(t, key, v, this)? } else { false } } else { self.set(up, key, v, this)? }; if !ok && code.f.strict { let n = self.h.key_text(key); return Err(self.te(&format!("Cannot assign to read only property '{n}' of object"))); } push!(v); }
                Op::HasWith(ic) => {
                    let v = pop!();
                    save!();
                    let key = code.ics[ic as usize].get().key;
                    let mut r = false;
                    if let Obj(o) = v { if self.has(o, key)? { r = true; if let Obj(u) = self.get(o, k::unscopables)? { let b = self.get(u, key)?; r = !self.truthy(b); } } }
                    push!(Bool(r));
                }
                Op::GetPriv | Op::GetPrivM => { let key = pop!(); let o = pop!(); save!(); let v = self.get_priv(o, key)?; push!(v); if op == Op::GetPrivM { push!(o); } }
                Op::PutPriv => { let v = pop!(); let key = pop!(); let o = pop!(); save!(); self.put_priv(o, key, v)?; push!(v); }
                Op::InitPriv => { let v = pop!(); let key = pop!(); save!(); if let (Obj(o), Sym(key)) = (*top!(0), key) { if self.h.find(o, key).is_some() { return Err(self.te("Cannot initialize a private field twice on the same object")); } if !self.h.o(o).ext { return Err(self.te("Cannot add a private field to an object that is not extensible")); } self.h.add(o, key, v, WR); } }
                Op::HasPriv => { let o = pop!(); let key = pop!(); save!(); let Obj(o) = o else { return Err(self.te("Cannot use 'in' operator to search for a private field in a non-object")) }; let r = if let Sym(key) = key { self.find_priv(o, key).is_some() } else { false }; push!(Bool(r)); }
                Op::NewPriv(ic) => { let n = self.h.atoms[code.ics[ic as usize].get().key.0 as usize].text.clone(); let s = self.h.symbol(Some(n), PRIVATE); push!(Sym(s)); }
                Op::DelElem => { let key = pop!(); let v = pop!(); save!(); if v.nullish() { return Err(self.te("Cannot convert undefined or null to object")); } let o = self.to_obj(v)?; let key = self.to_key(key)?; let r = self.delete(o, key)?; if !r && code.f.strict { let n = self.h.key_text(key); return Err(self.te(&format!("Cannot delete property '{n}' of object"))); } push!(Bool(r)); }
                Op::DelGlobal(ic) => { let key = code.ics[ic as usize].get().key; let r = if self.lex.contains_key(&key) { false } else { self.delete(self.global, key)? }; push!(Bool(r)); }
                Op::PutGlobal(ic) => {
                    let v = pop!();
                    save!();
                    let key = code.ics[ic as usize].get().key;
                    if let Some(&i) = self.lex.get(&key) {
                        if self.lexv[i as usize].0 == Empty { return Err(self.early(&code, pc)); }
                        if self.lexv[i as usize].1 { return Err(self.te("Assignment to constant variable.")); }
                        self.lexv[i as usize].0 = v;
                    } else {
                        let g = self.global;
                        if code.f.strict && !self.has(g, key)? { let n = self.h.key_text(key); return Err(self.error(super::ErrT::Reference, &format!("{n} is not defined"))); }
                        if !self.set(g, key, v, Obj(g))? && code.f.strict { let n = self.h.key_text(key); return Err(self.te(&format!("Cannot assign to read only property '{n}' of object"))); }
                    }
                }
                Op::DeclVar(ic) => { save!(); let key = code.ics[ic as usize].get().key; let g = self.global; if self.own(g, key)?.is_none() { let eval = &*code.unit.url == "eval"; self.define(g, key, Desc::data(Undef, if eval { ALL } else { WR | EN }))?; } }
                Op::DeclFn(ic) => { let v = pop!(); save!(); let key = code.ics[ic as usize].get().key; let g = self.global; let old = self.own(g, key)?; let ok = match old { Some((_, f)) if f & CF == 0 => { if f & ACC != 0 || f & (WR | EN) != WR | EN { return Err(self.te("Cannot redefine a global property")); } self.set(g, key, v, Obj(g))? } _ => self.define(g, key, Desc::data(v, WR | EN))? }; if !ok { return Err(self.te("Cannot define a global function")); } }
                Op::DeclLex(ic, c) => { let key = code.ics[ic as usize].get().key; self.lexv.push((Empty, c)); self.lex.insert(key, self.lexv.len() as u32 - 1); }
                Op::InitLex(ic) => { let v = pop!(); let key = code.ics[ic as usize].get().key; match self.lex.get(&key) { Some(&i) => self.lexv[i as usize].0 = v, None => { let g = self.global; self.set(g, key, v, Obj(g))?; } } }
                Op::Iter(s, a) => { let v = pop!(); save!(); self.start_iter(v, base + s as usize, a)?; }
                Op::Step(s) => { save!(); let at = base + s as usize; let v = if self.stack[at + 2] == Bool(true) { None } else { self.iter_step(at)? }; push!(v.unwrap_or(Undef)); }
                Op::RestArr(s) => { save!(); let at = base + s as usize; let mut v = vec![]; while self.stack[at + 2] != Bool(true) { match self.iter_step(at)? { Some(x) => { v.push(x); self.h.temps.push(x); } None => break } } let a = self.array(v); push!(a); }
                Op::Close(s) => { save!(); let at = base + s as usize; if self.stack[at + 2] != Bool(true) { self.stack[at + 2] = Bool(true); let it = self.stack[at]; if !matches!(self.stack[at + 1], Num(_)) { let f = self.method(it, k::return_)?; if f != Undef { let r = self.call(f, it, &[])?; if !matches!(r, Obj(_)) { let s = self.show(r, 0); return Err(self.te(&format!("{s} is not an object"))); } } } } }
                Op::CloseQuiet(s) => { let at = base + s as usize; if self.stack[at + 2] != Bool(true) { self.stack[at + 2] = Bool(true); let it = self.stack[at]; if !matches!(self.stack[at + 1], Num(_)) { save!(); match self.method(it, k::return_) { Ok(Undef) => {} Ok(f) => { if let Err(Empty) = self.call(f, it, &[]) { return Err(Empty); } } Err(Empty) => return Err(Empty), Err(_) => {} } } } }
                Op::CloseAsync(s) => { save!(); let at = base + s as usize; self.stack[at + 2] = Bool(true); let it = self.stack[at]; let f = self.method(it, k::return_)?; if f == Undef { self.stack[at + 1] = Empty; push!(Undef); } else { let r = self.call(f, it, &[])?; push!(r); } }
                Op::CloseCheck(s) => { let v = pop!(); if self.stack[base + s as usize + 1] != Empty && !matches!(v, Obj(_)) { save!(); return Err(self.te("iterator result is not an object")); } }
                Op::AsyncNext(s) => { save!(); let at = base + s as usize; let (it, f) = (self.stack[at], self.stack[at + 1]); self.stack[at + 2] = Bool(true); let r = self.call(f, it, &[])?; push!(r); }
                Op::AsyncStep(s, t) => { save!(); let at = base + s as usize; let Obj(r) = pop!() else { return Err(self.te("iterator result is not an object")) }; let d = self.get(r, k::done)?; if self.truthy(d) { pc = t as usize; } else { let v = self.get(r, k::value)?; self.stack[at + 2] = Bool(false); push!(v); } }
                Op::NeedObj => { let v = *top!(0); save!(); let o = self.to_obj(v)?; *top!(0) = Obj(o); }
                Op::NeedCoerce => if top!(0).nullish() { save!(); let v = *top!(0); let s = self.show(v, 0); return Err(self.te(&format!("Cannot destructure '{s}' as it is {s}."))); },
                Op::ForIn(s) => { let v = pop!(); save!(); let v = self.for_in(v)?; self.stack[base + s as usize] = v; }
                Op::ForInNext(s, t) => {
                    save!();
                    let Obj(it) = self.stack[base + s as usize] else { pc = t as usize; return Ok(Flow::At(pc)) };
                    let mut got = None;
                    loop {
                        let Kind::ForIn(f) = &mut self.h.m(it).kind else { break };
                        let Some(&key) = f.0.get(f.1) else { break };
                        f.1 += 1;
                        let o = f.2;
                        if self.has(o, key)? { got = Some(key); break; }
                    }
                    match got { Some(key) => { let v = self.h.key_val(key); push!(v); } None => pc = t as usize }
                }
                Op::Try(t) => { let env = self.frames[fi].env; self.tries.push(Try { pc: t, sp: self.stack.len() as u32, env }); }
                Op::EndTry => { self.tries.pop(); }
                Op::Throw => { let v = pop!(); save!(); return Err(v); }
                Op::Rethrow(s) => if self.stack[base + s as usize] == Num(1.0) { save!(); return Err(self.stack[base + s as usize + 1]); },
                Op::Kind(..) => {}
                Op::Yield => { let v = pop!(); save!(); return Ok(Flow::Out(Out::Yield(v, self.save()))); }
                Op::YieldRaw => { let v = pop!(); self.stack.pop(); save!(); return Ok(Flow::Out(Out::Raw(v, self.save()))); }
                Op::Await => { let v = pop!(); save!(); return Ok(Flow::Out(Out::Await(v, self.save()))); }
                Op::GenStart | Op::ModStart => { save!(); return Ok(Flow::Out(Out::Start(self.save()))); }
                Op::IfRet(t) => { if self.frames[fi].mode != 2 { pc = t as usize; } self.frames[fi].mode = 0; }
                Op::Deleg(a) => {
                    // iterator, next, mode, received
                    save!();
                    let v = pop!();
                    let (it, next, mode) = (*top!(2), *top!(1), *top!(0));
                    let r = match mode {
                        Num(1.0) => { let f = self.method(it, k::throw)?; if f == Undef { let r = self.method(it, k::return_)?; if r != Undef { self.call(r, it, &[])?; } return Err(self.te("The iterator does not provide a 'throw' method")); } self.call(f, it, &[v])? }
                        Num(2.0) => { let f = self.method(it, k::return_)?; if f == Undef { *top!(0) = Num(3.0); v } else { self.call(f, it, &[v])? } }
                        _ => if let Num(_) = next { self.array_result(base, it)? } else { self.call(next, it, &[v])? },
                    };
                    let _ = a;
                    push!(r);
                }
                Op::DelegDone(a, t) => {
                    save!();
                    let r = pop!();
                    let mode = *top!(0);
                    if mode == Num(3.0) { let n = self.stack.len(); self.stack.truncate(n - 3); push!(r); self.frames[fi].mode = 2; pc = t as usize; return Ok(Flow::At(pc)); }
                    let Obj(o) = r else { return Err(self.te("iterator result is not an object")) };
                    let d = self.get(o, k::done)?;
                    if self.truthy(d) { let v = self.get(o, k::value)?; let n = self.stack.len(); self.stack.truncate(n - 3); push!(v); self.frames[fi].mode = if mode == Num(2.0) { 2 } else { 0 }; pc = t as usize; }
                    else if a { let v = self.get(o, k::value)?; push!(v); } else { push!(r); }
                }
            _ => {}
        }
        Ok(Flow::At(pc))
    }
    fn array_result(&mut self, _base: usize, it: Val) -> R<Val> { let _ = it; Ok(Undef) }
    fn rename(&mut self, v: Val, a: &str, b: &str) -> Val { if let Obj(o) = v { if let Ok(Some((Str(s), _))) = self.own(o, k::message) { let t = self.h.flat(s).to_string().replace(a, b); return self.te(&t); } } v }
    fn early(&mut self, code: &Code, pc: usize) -> Val {
        // Work the variable's name out from where it lives.
        let op = code.ops[pc - 1];
        let sc = code.unit.scopes.borrow();
        let n = match op {
            Op::GetCk(i) | Op::PutCk(i) => sc.iter().flat_map(|s| &s.vars).find(|v| !v.captured && v.at == i && code.enters.iter().any(|e| e.contains(&i)) && v.kind != super::ast::VK::Var).map(|v| v.name),
            Op::PutGlobal(i) | Op::GetGlobal(i) | Op::TypeofGlobal(i) => Some(code.ics[i as usize].get().key),
            _ => None,
        };
        let src = code.unit.src.get(code.pos(pc - 1).0 as usize..).unwrap_or("");
        let word: String = src.chars().take_while(|c| super::lex::id_part(*c)).collect();
        drop(sc);
        let n = if word.is_empty() { n.map_or("variable".into(), |n| self.h.key_text(n)) } else { word };
        if n == "this" || n == "super" || n == "return" || matches!(n.as_str(), "constructor") { return self.error(super::ErrT::Reference, "Must call super constructor in derived class before accessing 'this' or returning from derived constructor"); }
        self.error(super::ErrT::Reference, &format!("Cannot access '{n}' before initialization"))
    }
    /// The object whose prototype `super` looks in.
    fn home(&self, fi: usize) -> O { self.home_of(self.frames[fi].func) }
    /// Replace an argument array on the stack by its items.
    fn spill(&mut self, a: Val) -> usize {
        let Obj(o) = a else { return 0 };
        let Kind::Array(v) = &self.h.o(o).kind else { return 0 };
        self.stack.extend(v.iter().map(|&x| if x == Empty { Undef } else { x }));
        v.len()
    }

    // ---- property access with memory ----
    #[inline(always)]
    fn quick(&self, v: Val, code: &Code, ic: u32) -> Option<Val> {
        let c = code.ics[ic as usize].get();
        match v {
            Obj(o) => {
                let x = &self.h.objs[o.0 as usize];
                if x.shape == c.shape {
                    if c.holder == NIL { return Some(x.slots[c.slot as usize]); }
                    if c.epoch == self.h.epoch { return Some(self.h.objs[c.holder.0 as usize].slots[c.slot as usize]); }
                }
                if c.key == k::length { if let Kind::Array(a) = &x.kind { return Some(Num(a.len() as f64)); } }
                None
            }
            Str(s) => if c.shape == TEXT && c.epoch == self.h.epoch { Some(self.h.objs[c.holder.0 as usize].slots[c.slot as usize]) } else if c.key == k::length { Some(Num(self.h.slen(s) as f64)) } else { None },
            _ => None,
        }
    }
    fn get_ic(&mut self, v: Val, code: &Code, ic: u32) -> R<Val> {
        let c = code.ics[ic as usize].get();
        let Obj(start) = v else {
            if let (Str(_), false, None) = (v, c.key == k::length, c.key.idx()) { let p = self.p.string; if let Some((i, f)) = self.h.find(p, c.key) { if f & ACC == 0 { code.ics[ic as usize].set(Ic { shape: TEXT, slot: i, holder: p, epoch: self.h.epoch, ..c }); } } }
            return self.get_v(v, c.key);
        };
        if c.key.idx().is_some() { return self.get_from(start, c.key, v); }
        let shape = self.h.o(start).shape;
        // Only plain chains can be remembered: nothing on the way may answer for itself.
        let mut o = start;
        while o != NIL {
            match &self.h.o(o).kind { Kind::Proxy(..) | Kind::Typed { .. } | Kind::Module(_) => return self.get_from(start, c.key, v), Kind::Array(_) | Kind::Slow(..) | Kind::Prim(Str(_)) if c.key == k::length => return self.get_from(start, c.key, v), _ => {} }
            if self.h.o(o).lazy && matches!(c.key, k::name | k::length | k::prototype) { return self.get_from(start, c.key, v); }
            if let Some((i, f)) = self.h.find(o, c.key) {
                if f & ACC != 0 || c.key.idx().is_some() { return self.get_from(start, c.key, v); }
                if o == start { if shape != DICT { code.ics[ic as usize].set(Ic { shape, slot: i, holder: NIL, ..c }); } } else if shape != DICT { code.ics[ic as usize].set(Ic { shape, slot: i, holder: o, epoch: self.h.epoch, ..c }); }
                return Ok(self.h.o(o).slots[i as usize]);
            }
            o = self.h.o(o).proto;
        }
        Ok(Undef)
    }
    fn put_ic(&mut self, o: Val, v: Val, code: &Code, ic: u32) -> R<()> {
        let c = code.ics[ic as usize].get();
        let Obj(b) = o else { return self.put_prim(o, c.key, v, code.f.strict) };
        let x = self.h.o(b);
        let shape = x.shape;
        if shape != DICT && !x.lazy && c.key.idx().is_none() && !matches!(x.kind, Kind::Proxy(..) | Kind::Typed { .. } | Kind::Module(_)) && !(c.key == k::length && matches!(x.kind, Kind::Array(_) | Kind::Slow(..) | Kind::Prim(_))) {
            if let Some((i, f)) = self.h.find(b, c.key) {
                if f & (WR | ACC) == WR { code.ics[ic as usize].set(Ic { shape, slot: i, holder: NIL, ..c }); self.h.m(b).slots[i as usize] = v; return Ok(()); }
            } else if !self.h.o(b).is_proto {
                self.put_named(b, c.key, v, code)?;
                let next = self.h.o(b).shape;
                if next != DICT && self.h.shapes[next as usize].n == self.h.shapes[shape as usize].n + 1 && self.h.find(b, c.key).is_some_and(|x| x.0 + 1 == self.h.shapes[next as usize].n) { code.ics[ic as usize].set(Ic { shape, next, holder: b, epoch: self.h.epoch, ..c }); }
                return Ok(());
            }
        }
        self.put_named(b, c.key, v, code)
    }
    fn put_named(&mut self, o: O, key: Key, v: Val, code: &Code) -> R<()> {
        if self.set(o, key, v, Obj(o))? || !code.f.strict { return Ok(()); }
        let n = self.h.key_text(key);
        let has = self.has(o, key)?;
        Err(self.te(&if has { format!("Cannot assign to read only property '{n}' of object") } else { format!("Cannot add property {n}, object is not extensible") }))
    }
    fn put_prim(&mut self, v: Val, key: Key, x: Val, strict: bool) -> R<()> {
        if v.nullish() || v == Empty { let n = self.h.key_text(key); let w = if v == Null { "null" } else { "undefined" }; return Err(self.te(&format!("Cannot set properties of {w} (setting '{n}')"))); }
        let p = self.proto_for(v);
        let ok = self.set(p, key, x, v)?;
        if !ok && strict { let n = self.h.key_text(key); let t = self.show(v, 0); return Err(self.te(&format!("Cannot create property '{n}' on {t}"))); }
        Ok(())
    }
    #[inline]
    fn elem_fast(&mut self, o: Val, i: Val) -> Option<Val> {
        match (o, i) {
            (Obj(o), Num(n)) => {
                let u = n as usize;
                if u as f64 != n { return None; }
                match &self.h.objs[o.0 as usize].kind {
                    Kind::Array(a) => a.get(u).copied().filter(|v| *v != Empty),
                    Kind::Typed { ty, buf, off, .. } => {
                        let (ty, buf, off) = (*ty, *buf, *off as usize);
                        let (_, _, _, n) = self.typed(o)?;
                        if u >= n { return None; }
                        let Kind::Buffer(b, ..) = &self.h.objs[buf.0 as usize].kind else { return None };
                        Some(Num(match ty { Ty::U8 | Ty::C8 => b[off + u] as f64, Ty::F32 => { let p = off + u * 4; f32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]) as f64 } _ => return Some(self.read_raw(buf, off + u * ty.size(), ty, true)) }))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
    pub fn elem(&mut self, o: Val, i: Val) -> R<Val> {
        if o.nullish() { let n = self.show(i, 0); let w = if o == Null { "null" } else { "undefined" }; return Err(self.te(&format!("Cannot read properties of {w} (reading '{n}')"))); }
        let key = self.to_key(i)?;
        self.get_v(o, key)
    }
    fn put_elem(&mut self, o: Val, i: Val, v: Val, strict: bool) -> R<()> {
        if o.nullish() { return self.put_prim(o, k::empty, v, strict).map_err(|_| { let n = self.show(i, 0); let w = if o == Null { "null" } else { "undefined" }; self.te(&format!("Cannot set properties of {w} (setting '{n}')")) }); }
        let key = self.to_key(i)?;
        let Obj(x) = o else { return self.put_prim(o, key, v, strict) };
        if !self.set(x, key, v, o)? && strict { let n = self.h.key_text(key); return Err(self.te(&format!("Cannot assign to read only property '{n}' of object"))); }
        Ok(())
    }
    fn get_global(&mut self, code: &Code, ic: u32, quiet: bool) -> R<Val> {
        let c = code.ics[ic as usize].get();
        if let Some(&i) = self.lex.get(&c.key) {
            code.ics[ic as usize].set(Ic { shape: LEX, slot: i, ..c });
            let v = self.lexv[i as usize].0;
            if v == Empty { let n = self.h.key_text(c.key); return Err(self.error(super::ErrT::Reference, &format!("Cannot access '{n}' before initialization"))); }
            return Ok(v);
        }
        let g = self.global;
        if let (Some((i, f)), DICT) = (self.h.find(g, c.key), self.h.o(g).shape) { if f & ACC == 0 { code.ics[ic as usize].set(Ic { shape: GLOB, slot: i, ..c }); return Ok(self.h.o(g).slots[i as usize]); } }
        if self.has(g, c.key)? { return self.get(g, c.key); }
        if quiet { return Ok(Undef); }
        let n = self.h.key_text(c.key);
        Err(self.error(super::ErrT::Reference, &format!("{n} is not defined")))
    }

    // ---- making functions and classes ----
    fn closure(&mut self, code: &Rc<Code>, i: usize, fi: usize) -> Val {
        let (f, name, cache) = &code.funcs[i];
        let c = match cache.get() { Some(c) => c.clone(), None => { let c = self.compile(&code.unit, f, false); let _ = cache.set(c.clone()); c } };
        let fr = &self.frames[fi];
        let (env, this, nt) = (fr.env, fr.this, fr.nt);
        let arrow = f.kind == FK::Arrow;
        let (home, func) = if arrow { (self.home_of(fr.func), fr.cfunc(self)) } else { (NIL, NIL) };
        let name = self.key_name(*name, "");
        let proto = match (f.is_async, f.is_gen) { (false, false) => self.p.function, (true, false) => self.p.async_fn, (false, true) => self.p.gen_fn, _ => self.p.async_gen_fn };
        let o = self.h.obj(proto, Kind::Func(Box::new(Closure { code: c, env, home, init: NIL, this: if arrow { this } else { Undef }, nt: if arrow { nt } else { Undef }, func, name, src: (f.start, f.end) })));
        self.h.m(o).lazy = true;
        Obj(o)
    }
    fn make_class(&mut self, code: &Rc<Code>, i: usize, fi: usize) -> R<()> {
        let info = &code.classes[i];
        let (mut pp, mut cp) = (self.p.object, self.p.function);
        if info.derived {
            let b = self.stack.pop().unwrap_or(Undef);
            if b == Null { pp = NIL; } else {
                if !self.is_ctor(b) { let s = self.show(b, 0); return Err(self.te(&format!("Class extends value {s} is not a constructor or null"))); }
                let Obj(bo) = b else { return Ok(()) };
                cp = bo;
                pp = match self.get(bo, k::prototype)? { Obj(p) => p, Null => NIL, v => { let s = self.show(v, 0); return Err(self.te(&format!("Class extends value does not have valid prototype property {s}"))); } };
            }
        }
        let cached = info.code.get().cloned();
        let f = match (&info.ctor, &cached) {
            (_, Some(c)) => c.f.clone(),
            (Some(f), _) => f.clone(),
            _ => {
                let mut sc = code.unit.scopes.borrow_mut();
                let kind = if info.derived { FK::Derived } else { FK::Ctor };
                let mut s = super::ast::Scope { up: u32::MAX, kind: super::ast::SK::Func(kind), vars: vec![], map: Default::default(), refs: Default::default(), hoisted: vec![], nenv: 0, eval: false };
                if info.derived { s.map.insert(k::this, 0); s.vars.push(super::ast::V { name: k::this, kind: super::ast::VK::This, captured: false, at: 0 }); }
                sc.push(s);
                Rc::new(super::ast::Func { name: info.name, params: vec![], body: vec![], scope: sc.len() as u32 - 1, kind, is_async: false, is_gen: false, strict: true, len: 0, start: info.start, end: info.start, simple: true })
            }
        };
        let proto = self.h.obj(pp, Kind::Plain);
        let c = match cached { Some(c) => c, None => { let c = self.compile(&code.unit, &f, false); let _ = info.code.set(c.clone()); c } };
        let name = self.key_name(info.name, "");
        let env = self.frames[fi].env;
        let o = self.h.obj(cp, Kind::Func(Box::new(Closure { code: c, env, home: proto, init: NIL, this: Undef, nt: Undef, func: NIL, name, src: (info.start, info.end) })));
        self.h.add(o, k::length, Num(f.len as f64), CF);
        self.h.add(o, k::name, name, CF);
        self.h.add(o, k::prototype, Obj(proto), 0);
        self.h.add(proto, k::constructor, Obj(o), HID);
        self.stack.extend([Obj(o), Obj(proto)]);
        Ok(())
    }
    /// bits: 1 static, 2 getter, 4 setter, 8 name worked out at run time, 16 object literal
    fn add_method(&mut self, target: Val, key: Val, f: Val, m: u8) -> R<()> {
        let (Obj(t), Obj(fo)) = (target, f) else { return Ok(()) };
        let key = if let Sym(s) = key { s } else { self.to_key(key)? };
        let name = self.key_name(key, if m & 2 != 0 { "get " } else if m & 4 != 0 { "set " } else { "" });
        if let Kind::Func(c) = &mut self.h.m(fo).kind { c.home = t; c.name = name; }
        let e = if m & 16 != 0 { EN } else { 0 };
        if self.h.is_private(key) {
            if m & 6 == 0 { self.h.add(t, key, f, 0); return Ok(()); }
            let old = self.h.find(t, key).map(|x| self.h.o(t).slots[x.0 as usize]);
            let (g, s) = old.map_or((Undef, Undef), |v| self.pair(v));
            let p = Obj(self.h.obj(NIL, if m & 2 != 0 { Kind::Pair(f, s) } else { Kind::Pair(g, f) }));
            match self.h.find(t, key) { Some((i, _)) => self.h.m(t).slots[i as usize] = p, None => self.h.add(t, key, p, ACC) }
            return Ok(());
        }
        let d = match m & 6 { 0 => Desc::data(f, WR | CF | e), 2 => Desc { get: Some(f), e: Some(e != 0), c: Some(true), ..Desc::default() }, _ => Desc { set: Some(f), e: Some(e != 0), c: Some(true), ..Desc::default() } };
        if !self.define(t, key, d)? { let n = self.h.key_text(key); return Err(self.te(&format!("Cannot redefine property: {n}"))); }
        Ok(())
    }
    /// A private member: fields sit on the object, methods on the class's prototype.
    fn find_priv(&mut self, o: O, key: Key) -> Option<(O, u32, u8)> {
        if let Some((i, f)) = self.h.find(o, key) { return Some((o, i, f)); }
        let mut p = self.h.o(o).proto;
        while p != NIL { if let Some((i, f)) = self.h.find(p, key) { return if f & WR == 0 && !matches!(self.h.o(p).kind, Kind::Func(_)) { Some((p, i, f)) } else { None }; } if matches!(self.h.o(p).kind, Kind::Proxy(..)) { return None; } p = self.h.o(p).proto; }
        None
    }
    fn get_priv(&mut self, v: Val, key: Val) -> R<Val> {
        let Sym(key) = key else { return Ok(Undef) };
        if let Obj(o) = v { if let Some((h, i, f)) = self.find_priv(o, key) { let x = self.h.o(h).slots[i as usize]; if f & ACC == 0 { return Ok(x); } let g = self.pair(x).0; if g == Undef { return Err(self.te("This private field has no getter")); } return self.call(g, v, &[]); } }
        let n = self.h.key_text(key);
        Err(self.te(&format!("Cannot read private member {n} from an object whose class did not declare it")))
    }
    fn put_priv(&mut self, o: Val, key: Val, v: Val) -> R<()> {
        let Sym(key) = key else { return Ok(()) };
        if let Obj(x) = o { if let Some((h, i, f)) = self.find_priv(x, key) { if f & ACC != 0 { let s = self.h.o(h).slots[i as usize]; let s = self.pair(s).1; if s == Undef { return Err(self.te("This private field has no setter")); } self.call(s, o, &[v])?; return Ok(()); } if f & WR == 0 { return Err(self.te("Private method is not writable")); } self.h.m(h).slots[i as usize] = v; return Ok(()); } }
        let n = self.h.key_text(key);
        Err(self.te(&format!("Cannot write private member {n} to an object whose class did not declare it")))
    }

    // ---- iterating ----
    /// Are arrays still iterated the built-in way?
    pub fn plain_iter(&mut self) -> bool {
        let a = self.h.find(self.p.array, k::iterator).map(|x| self.h.o(self.p.array).slots[x.0 as usize]) == Some(Obj(self.p.values));
        a && self.h.find(self.p.array_iter, k::next).map(|x| self.h.o(self.p.array_iter).slots[x.0 as usize]) == Some(Obj(self.p.array_next))
    }
    fn start_iter(&mut self, v: Val, at: usize, is_async: bool) -> R<()> {
        self.stack[at + 2] = Bool(false);
        if let (Obj(o), false) = (v, is_async) { if matches!(self.h.o(o).kind, Kind::Array(_)) && self.h.o(o).proto == self.p.array && self.h.find(o, k::iterator).is_none() && self.plain_iter() && !self.frames.last().is_some_and(|f| f.code.ops.get(f.pc as usize + 2) == Some(&Op::Int(0))) { self.stack[at] = v; self.stack[at + 1] = Num(0.0); return Ok(()); } }
        let (it, next) = self.get_iter(v, is_async)?;
        self.stack[at] = it;
        self.stack[at + 1] = next;
        Ok(())
    }
    pub fn get_iter(&mut self, v: Val, is_async: bool) -> R<(Val, Val)> {
        let mut f = Undef;
        if is_async { f = self.method(v, k::asyncIterator)?; }
        let mut wrap = false;
        if f == Undef { f = self.method(v, k::iterator)?; wrap = is_async; }
        if f == Undef { let s = self.show(v, 0); return Err(self.te(&format!("{s} is not iterable"))); }
        let it = self.call(f, v, &[])?;
        let Obj(o) = it else { return Err(self.te("Result of the Symbol.iterator method is not an object")) };
        let next = self.get(o, k::next)?;
        if wrap { return self.async_from_sync(it, next); }
        Ok((it, next))
    }
    /// One step of the iterator kept at `at`; `None` when it has finished.
    fn iter_step(&mut self, at: usize) -> R<Option<Val>> {
        let (it, next) = (self.stack[at], self.stack[at + 1]);
        if let (Num(i), Obj(o)) = (next, it) {
            let n = self.len(o)?;
            if i >= n { self.stack[at + 2] = Bool(true); return Ok(None); }
            self.stack[at + 1] = Num(i + 1.0);
            return self.get(o, Key::int(i as u32)).map(Some);
        }
        self.stack[at + 2] = Bool(true);
        let r = self.step_iter(it, next)?;
        if r.is_some() { self.stack[at + 2] = Bool(false); }
        Ok(r)
    }
    pub fn step_iter(&mut self, it: Val, next: Val) -> R<Option<Val>> {
        // The built-in iterators can skip making a result object.
        if let (Obj(o), Obj(n)) = (it, next) { if let Kind::Native(f) = &self.h.o(n).kind { if f.magic == super::builtins::FAST_NEXT { if let Some(r) = self.advance(o)? { return Ok(r); } } } }
        let Obj(r) = self.call(next, it, &[])? else { return Err(self.te("iterator result is not an object")) };
        let d = self.get(r, k::done)?;
        if self.truthy(d) { return Ok(None); }
        self.get(r, k::value).map(Some)
    }
    /// Everything an iterable yields.
    pub fn iterate(&mut self, v: Val) -> R<Vec<Val>> {
        if let Obj(o) = v { if let Kind::Array(a) = &self.h.o(o).kind { let a = a.clone(); if self.h.o(o).proto == self.p.array && self.h.find(o, k::iterator).is_none() && self.plain_iter() { return Ok(a.into_iter().map(|x| if x == Empty { Undef } else { x }).collect()); } } }
        let (it, next) = self.get_iter(v, false)?;
        let mut out = vec![];
        while let Some(x) = self.step_iter(it, next)? { out.push(x); self.h.temps.push(x); self.ticks -= 1; if self.ticks == 0 { self.tick()?; } }
        Ok(out)
    }
    /// Tell an iterator we are leaving early because of `e`.
    pub fn close_iter(&mut self, it: Val, e: Val) -> Val {
        if e == Empty { return e; }
        if let Ok(f) = self.method(it, k::return_) { if f != Undef { if let Err(Empty) = self.call(f, it, &[]) { return Empty; } } }
        e
    }
    fn for_in(&mut self, v: Val) -> R<Val> {
        let mut keys = vec![];
        let mut root = NIL;
        if !v.nullish() {
            let mut o = self.to_obj(v)?;
            root = o;
            let mut seen: Map<Key, ()> = Map::default();
            while o != NIL {
                for key in self.keys(o)? {
                    if key.idx().is_none() && self.h.is_sym(key) { continue; }
                    let Some((_, f)) = self.own(o, key)? else { continue };
                    if seen.insert(key, ()).is_none() && f & EN != 0 { keys.push(key); }
                }
                o = self.proto_of(o)?;
            }
        }
        Ok(Obj(self.h.obj(NIL, Kind::ForIn(Box::new((keys, 0, root))))))
    }
    /// `{...v}` minus some keys.
    pub fn copy_props(&mut self, to: O, v: Val, skip: &[Key]) -> R<()> {
        if v.nullish() { return Ok(()); }
        let o = self.to_obj(v)?;
        for key in self.keys(o)? {
            if skip.contains(&key) { continue; }
            if let Some((_, f)) = self.own(o, key)? { if f & EN != 0 { let x = self.get(o, key)?; self.create(to, key, x)?; } }
        }
        Ok(())
    }
}
const LEX: u32 = u32::MAX - 1;
const GLOB: u32 = u32::MAX - 2;
/// A remembered method of strings.
const TEXT: u32 = u32::MAX - 3;
