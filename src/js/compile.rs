//! Tree into instructions for the machine in [`super::vm`]. Functions are compiled the first time they are called.

use super::ast::*;
use super::heap::{k, Heap, Key, Val, NIL, O};
use std::cell::Cell;
use std::rc::Rc;

/// What a property access remembers from last time.
#[derive(Clone, Copy, Debug)]
pub struct Ic { pub key: Key, pub shape: u32, pub slot: u32, pub holder: O, pub next: u32, pub epoch: u32 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Const(u32), Int(i32), Undef, Null, True, False, Hole, This, Callee, NewTarget, Meta,
    Pop, Dup, Dup2, Swap, Rot3, Rot4, Nop,
    Get(u32), Put(u32), GetCk(u32), PutCk(u32), Inc(u32), GetProp1(u16, u32), Get2(u16, u16), Enter(u32),
    GetEnv(u16, u32), PutEnv(u16, u32), GetEnvCk(u16, u32), PutEnvCk(u16, u32), PushEnv(u32), PopEnv, CopyEnv, GetImport(u32),
    ConstErr(u32), GetGlobal(u32), TypeofGlobal(u32), PutGlobal(u32), DeclVar(u32), DeclFn(u32), DeclLex(u32, bool), InitLex(u32),
    GetProp(u32), GetMethod(u32), PutProp(u32), InitProp(u32), GetElem, GetElemM, PutElem, InitElem, ToKey, GetSuper, PutSuper, HasWith(u32),
    GetPriv, GetPrivM, PutPriv, InitPriv, HasPriv, NewPriv(u32), DelElem, DelGlobal(u32),
    Add, Sub, Mul, Div, Mod, Exp, Shl, Shr, Ushr, And, Or, Xor, Eq, Ne, Seq, Sne, Lt, Gt, Le, Ge, In, Inst, Neg, Plus, Not, BitNot, Typeof, IncV, DecV, ToNum,
    Jmp(u32), JmpT(u32), JmpF(u32), KeepT(u32), KeepF(u32), KeepNN(u32), Nullish(u32), NotUndef(u32), JNLt(u32), JNGt(u32), JNLe(u32), JNGe(u32), JNSeq(u32), JSeq(u32),
    Call(u32), CallArr, New(u32), NewArr, Super(u32), SuperArr, Eval(u16, u32), Import, Closure(u32), Class(u32), Method(u8), SetInit, RunStatic, NameKey, CtorRet(u32), BindThis,
    Object, Array(u32), Push, PushHole, PushAll, Spread, RestObj(u32), SetProto, Regex(u32, u16), Template(u32), Concat(u32), Str,
    Iter(u16, bool), Next(u16, u32), Step(u16), RestArr(u16), Close(u16), CloseQuiet(u16), CloseAsync(u16), CloseCheck(u16), AsyncNext(u16), AsyncStep(u16, u32), NeedObj, NeedCoerce, ForIn(u16), ForInNext(u16, u32),
    Try(u32), EndTry, Throw, Kind(u16, u32), Rethrow(u16), Ret, Yield, YieldRaw, Await, GenStart, ModStart, IfRet(u32), Deleg(bool), DelegDone(bool, u32),
}
/// A function's instructions once made; kept by the code around it, so nothing holds on to itself.
pub type Cache = std::cell::OnceCell<Rc<Code>>;
pub struct ClassInfo { pub ctor: Option<Rc<Func>>, pub code: Cache, pub derived: bool, pub name: Key, pub start: u32, pub end: u32 }
pub struct Code {
    pub ops: Vec<Op>, pub consts: Vec<Val>, pub ics: Vec<Cell<Ic>>, pub funcs: Vec<(Rc<Func>, Key, Cache)>, pub classes: Vec<ClassInfo>, pub enters: Vec<Vec<u32>>, pub tpls: Vec<(Rc<(Vec<Option<Key>>, Vec<Key>)>, Cell<O>)>,
    pub nparams: u32, pub nlocals: u32, pub rest: Option<u32>, pub args: Option<u32>, pub f: Rc<Func>, pub unit: Rc<Unit>, pub lines: Vec<(u32, u32, u32)>, pub start: u32, pub scope: u32,
}
impl Code {
    pub fn pos(&self, pc: usize) -> (u32, u32) { let i = self.lines.partition_point(|x| x.0 as usize <= pc); if i == 0 { (self.f.start, self.f.start) } else { let l = self.lines[i - 1]; (l.1, l.2) } }
}

#[derive(Clone, Copy, PartialEq)]
enum Exit { Ret, Break(usize), Cont(usize) }
enum Ctl {
    Target { labels: Vec<Key>, looped: bool, plain: bool, breaks: Vec<usize>, conts: Vec<usize> },
    Env, Try, Iter(u16, bool), Finally { slot: u32, jumps: Vec<usize>, exits: Vec<Exit> },
}
enum Loc { Local(u32), Env(u16, u32), Global, Import(u32) }
#[derive(Clone, Copy)]
enum Ref { Var(Key), Prop(Key), Elem, Super, Priv }

pub struct Comp<'a> {
    h: &'a mut Heap, unit: Rc<Unit>, f: Rc<Func>, scope: u32, c: Code, top: u32, ctl: Vec<Ctl>, cv: Option<u32>, inited: std::collections::HashSet<(u32, u32)>, enters: Vec<(u32, usize)>,
    switchy: Vec<u32>, last_label: Cell<usize>,
}

pub fn compile(h: &mut Heap, unit: &Rc<Unit>, f: &Rc<Func>, want_value: bool) -> Rc<Code> {
    let code = Code { ops: vec![], consts: vec![], ics: vec![], funcs: vec![], classes: vec![], enters: vec![], tpls: vec![], nparams: f.params.len() as u32, nlocals: 0, rest: None, args: None, f: f.clone(), unit: unit.clone(), lines: vec![], start: 0, scope: f.scope };
    let mut c = Comp { h, unit: unit.clone(), f: f.clone(), scope: f.scope, c: code, top: f.params.len() as u32, ctl: vec![], cv: None, inited: Default::default(), enters: vec![], switchy: vec![], last_label: Cell::new(usize::MAX) };
    c.function(want_value);
    c.c.nlocals = c.c.nlocals.max(c.top);
    c.c.start = c.c.enters[0].is_empty() as u32;
    Rc::new(c.c)
}

impl Comp<'_> {
    fn op(&mut self, o: Op) -> usize {
        // Join the commonest pairs into one step.
        if let (Op::GetProp(ic), Some(&Op::Get(s))) = (o, self.c.ops.last()) { if s < 65536 && !self.is_target() { let n = self.c.ops.len() - 1; self.c.ops[n] = Op::GetProp1(s as u16, ic); return n; } }
        if let (Op::Get(b), Some(&Op::Get(a))) = (o, self.c.ops.last()) { if a < 65536 && b < 65536 && !self.is_target() { let n = self.c.ops.len() - 1; self.c.ops[n] = Op::Get2(a as u16, b as u16); return n; } }
        self.c.ops.push(o);
        self.c.ops.len() - 1
    }
    /// Could something jump to the next instruction? Then it mustn't be merged with the one before.
    fn is_target(&self) -> bool { self.last_label.get() == self.c.ops.len() }
    fn here(&self) -> u32 { self.last_label.set(self.c.ops.len()); self.c.ops.len() as u32 }
    fn patch(&mut self, at: usize) {
        let t = self.here();
        use Op::*;
        match &mut self.c.ops[at] {
            Jmp(x) | JmpT(x) | JmpF(x) | KeepT(x) | KeepF(x) | KeepNN(x) | Nullish(x) | NotUndef(x) | JNLt(x) | JNGt(x) | JNLe(x) | JNGe(x) | JNSeq(x) | JSeq(x) | Try(x) | IfRet(x) | CtorRet(x) | Next(_, x) | ForInNext(_, x) | DelegDone(_, x) | AsyncStep(_, x) | Kind(_, x) => *x = t,
            _ => {}
        }
    }
    fn patch_all(&mut self, v: Vec<usize>) { for x in v { self.patch(x); } }
    fn mark(&mut self, start: u32, end: u32) { let pc = self.c.ops.len() as u32; match self.c.lines.last_mut() { Some(l) if l.0 == pc => *l = (pc, start, end), _ => self.c.lines.push((pc, start, end)) } }
    fn ic(&mut self, key: Key) -> u32 { self.c.ics.push(Cell::new(Ic { key, shape: u32::MAX - 9, slot: 0, holder: NIL, next: 0, epoch: 0 })); self.c.ics.len() as u32 - 1 }
    fn temp(&mut self, n: u32) -> u32 { let t = self.top; self.top += n; self.c.nlocals = self.c.nlocals.max(self.top); t }
    fn constant(&mut self, v: Val) { self.c.consts.push(v); let i = self.c.consts.len() as u32 - 1; self.op(Op::Const(i)); }
    fn key(&mut self, key: Key) { let v = self.h.key_val(key); self.constant(v); }
    fn num(&mut self, n: f64) { if n as i32 as f64 == n && !(n == 0.0 && n.is_sign_negative()) { self.op(Op::Int(n as i32)); } else { self.constant(Val::Num(n)); } }

    // ---- variables ----
    /// Where a name lives, seen from here. The list holds any `with` objects to try first.
    fn find(&self, name: Key) -> (Loc, Option<(u32, u32, VK)>, Vec<(u16, u32)>) {
        let sc = self.unit.scopes.borrow();
        let (mut s, mut depth, mut outside, mut withs) = (self.scope, 0u16, false, vec![]);
        loop {
            let x = &sc[s as usize];
            if x.kind == SK::With && name != k::with { withs.push((depth, 0)); }
            if let Some(&i) = x.map.get(&name).filter(|_| x.kind != SK::Global && !(x.kind == SK::With)) {
                let v = &x.vars[i as usize];
                let info = Some((s, i, v.kind));
                if v.kind == VK::Import { return (Loc::Import(v.at), info, withs); }
                if v.captured { return (Loc::Env(depth, v.at), info, withs); }
                if !outside { return (Loc::Local(v.at), info, withs); }
            }
            if matches!(x.kind, SK::Func(_)) && name != k::with { if let Some(&i) = x.map.get(&k::with) { withs.push((depth, x.vars[i as usize].at)); } }
            if x.has_env() { depth += 1; }
            if matches!(x.kind, SK::Func(_)) { outside = true; }
            s = x.up;
            if s == u32::MAX { return (Loc::Global, None, withs); }
        }
    }
    fn lexical(kind: VK) -> bool { matches!(kind, VK::Let | VK::Const | VK::Class | VK::This | VK::Hidden | VK::Late) }
    fn needs_check(&mut self, info: Option<(u32, u32, VK)>, local: bool) -> bool {
        let Some((s, i, kind)) = info else { return false };
        if !Self::lexical(kind) || kind == VK::Hidden { return false; }
        if self.inited.contains(&(s, i)) && !self.switchy.contains(&s) { return false; }
        if local { if let Some(e) = self.enters.iter().rev().find(|e| e.0 == s) { let at = self.unit.scopes.borrow()[s as usize].vars[i as usize].at; let l = &mut self.c.enters[e.1]; if !l.contains(&at) { l.push(at); } } }
        true
    }
    fn get_var(&mut self, name: Key) { self.get_var_as(name, false) }
    fn get_var_as(&mut self, name: Key, type_of: bool) {
        let (loc, info, withs) = self.find(name);
        let mut ends = vec![];
        for (d, i) in withs {
            self.op(Op::GetEnv(d, i));
            let ic = self.ic(name);
            self.op(Op::HasWith(ic));
            let j = self.op(Op::JmpF(0));
            self.op(Op::GetEnv(d, i));
            self.op(Op::GetProp(ic));
            ends.push(self.op(Op::Jmp(0)));
            self.patch(j);
        }
        match loc {
            Loc::Local(s) => { let ck = self.needs_check(info, true); self.op(if ck { Op::GetCk(s) } else { Op::Get(s) }); }
            Loc::Env(d, i) => { let ck = self.needs_check(info, false); self.op(if ck { Op::GetEnvCk(d, i) } else { Op::GetEnv(d, i) }); }
            Loc::Import(i) => { self.op(Op::GetImport(i)); }
            Loc::Global if name == k::undefined => { self.op(Op::Undef); }
            Loc::Global => { let ic = self.ic(name); self.op(if type_of { Op::TypeofGlobal(ic) } else { Op::GetGlobal(ic) }); }
        }
        self.patch_all(ends);
    }
    /// Store the top of the stack and drop it.
    fn put_var(&mut self, name: Key) {
        let (loc, info, withs) = self.find(name);
        let mut ends = vec![];
        for (d, i) in withs {
            self.op(Op::GetEnv(d, i));
            let ic = self.ic(name);
            self.op(Op::HasWith(ic));
            let j = self.op(Op::JmpF(0));
            self.op(Op::GetEnv(d, i));
            self.op(Op::Swap);
            self.op(Op::PutProp(ic));
            self.op(Op::Pop);
            ends.push(self.op(Op::Jmp(0)));
            self.patch(j);
        }
        let kind = info.map(|i| i.2);
        let bad = matches!(kind, Some(VK::Const | VK::Import));
        if kind == Some(VK::FnName) { if self.f.strict { let ic = self.ic(name); self.op(Op::ConstErr(ic)); } else { self.op(Op::Pop); } }
        else {
            match loc {
                Loc::Local(s) => { let ck = self.needs_check(info, true); if bad { if ck { self.op(Op::GetCk(s)); } let ic = self.ic(name); self.op(Op::ConstErr(ic)); } else { self.op(if ck { Op::PutCk(s) } else { Op::Put(s) }); } }
                Loc::Env(d, i) => { let ck = self.needs_check(info, false); if bad { if ck { self.op(Op::GetEnvCk(d, i)); } let ic = self.ic(name); self.op(Op::ConstErr(ic)); } else { self.op(if ck { Op::PutEnvCk(d, i) } else { Op::PutEnv(d, i) }); } }
                Loc::Import(_) => { let ic = self.ic(name); self.op(Op::ConstErr(ic)); }
                Loc::Global => { let ic = self.ic(name); self.op(Op::PutGlobal(ic)); }
            }
        }
        self.patch_all(ends);
    }
    /// First value of a declared variable: no checks.
    fn init_var(&mut self, name: Key, kind: VK) {
        if kind == VK::Var { return self.put_var(name); }
        let (loc, info, _) = self.find(name);
        match loc {
            Loc::Local(s) => { self.op(Op::Put(s)); }
            Loc::Env(d, i) => { self.op(Op::PutEnv(d, i)); }
            _ => { let ic = self.ic(name); self.op(if kind == VK::Func { Op::DeclFn(ic) } else { Op::InitLex(ic) }); }
        }
        if let Some((s, i, _)) = info { self.inited.insert((s, i)); }
    }
    /// Go into a scope: give its variables a home and set up its functions.
    fn enter(&mut self, s: u32, body: &[Node]) -> u32 {
        self.scope = s;
        let top = self.top;
        let (nenv, vars) = { let sc = self.unit.scopes.borrow(); let x = &sc[s as usize]; (x.nenv, x.vars.clone()) };
        let mut lets = false;
        for (i, v) in vars.iter().enumerate() {
            if v.captured || v.kind == VK::Import { continue; }
            let at = self.temp(1);
            self.unit.scopes.borrow_mut()[s as usize].vars[i].at = at;
            lets |= Self::lexical(v.kind);
        }
        if lets { self.c.enters.push(vec![]); let n = self.c.enters.len() - 1; self.enters.push((s, n)); self.op(Op::Enter(n as u32)); }
        if nenv > 0 { self.op(Op::PushEnv(nenv)); self.ctl.push(Ctl::Env); }
        self.functions(body, true);
        top
    }
    fn functions(&mut self, body: &[Node], _block: bool) {
        for n in body {
            let mut n = n;
            while let K::Label(_, b) = &n.k { n = b; }
            if let K::FuncDecl(f) = &n.k { let name = f.name; self.closure(f, None); let name = if name == k::default { k::star } else { name }; if self.f.kind == FK::Script && self.scope == self.f.scope && self.scope != 0 { let (l, _, w) = self.find(name); if !(w.is_empty() && matches!(l, Loc::Global)) { self.put_var(name); continue; } } self.init_var(name, VK::Func); }
        }
    }
    fn leave(&mut self, top: u32) {
        let (up, env) = { let sc = self.unit.scopes.borrow(); let x = &sc[self.scope as usize]; (x.up, x.has_env()) };
        if env { self.op(Op::PopEnv); self.ctl.pop(); }
        if self.enters.last().is_some_and(|e| e.0 == self.scope) { self.enters.pop(); }
        self.scope = up;
        self.top = top;
    }

    // ---- functions ----
    fn function(&mut self, want_value: bool) {
        let f = self.f.clone();
        let s = f.scope as usize;
        let kind = self.unit.scopes.borrow()[s].kind;
        let (nenv, vars) = { let sc = self.unit.scopes.borrow(); (sc[s].nenv, sc[s].vars.clone()) };
        self.c.enters.push(vec![]);
        self.enters.push((f.scope, 0));
        self.op(Op::Enter(0));
        if want_value { self.cv = Some(self.temp(1)); self.op(Op::Undef); let c = self.cv.unwrap_or(0); self.op(Op::Put(c)); }
        if nenv > 0 && kind != SK::Module { self.op(Op::PushEnv(nenv)); }
        // Plain parameters keep the slot they arrive in.
        let mut slot_of: std::collections::HashMap<Key, u32> = Default::default();
        for (i, p) in f.params.iter().enumerate() {
            let n = match &p.k { K::Ident(n) => Some(*n), K::Assign(_, t, _) => if let K::Ident(n) = t.k { Some(n) } else { None }, K::Spread(t) => { self.c.rest = Some(i as u32); if let K::Ident(n) = t.k { Some(n) } else { None } } _ => None };
            if let (Some(n), true) = (n, f.simple) { slot_of.insert(n, i as u32); }
        }
        for (i, v) in vars.iter().enumerate() {
            if kind == SK::Global || v.kind == VK::Import { continue; }
            if v.captured { if matches!(v.kind, VK::Var | VK::Func | VK::Catch) { self.op(Op::Undef); self.op(Op::PutEnv(0, v.at)); } continue; }
            let at = match slot_of.get(&v.name) { Some(&s) => s, None => self.temp(1) };
            if v.kind == VK::Late { self.c.enters[0].push(at); }
            self.unit.scopes.borrow_mut()[s].vars[i].at = at;
        }
        for v in &vars {
            match v.kind {
                VK::Args => { let t = self.temp(1); self.c.args = Some(t); self.op(Op::Get(t)); self.init_var(k::arguments, VK::Args); }
                VK::FnName => { self.op(Op::Callee); self.init_var(v.name, VK::FnName); }
                VK::Hidden if v.name == k::with => { self.op(Op::Undef); self.op(Op::PutEnv(0, v.at)); }
                VK::This if !v.captured => { self.op(Op::Hole); let at = self.unit.scopes.borrow()[s].vars.iter().find(|x| x.name == k::this).map_or(0, |x| x.at); self.op(Op::Put(at)); }
                _ => {}
            }
        }
        for (i, p) in f.params.iter().enumerate() {
            let p = if let K::Spread(t) = &p.k { t } else { p };
            if let K::Ident(n) = p.k { if !matches!(self.find(n).0, Loc::Local(s) if s == i as u32) { self.op(Op::Get(i as u32)); self.init_var(n, VK::Late); } continue; }
            self.op(Op::Get(i as u32));
            self.bind(p, Some(VK::Late));
        }
        if kind == SK::Global {
            for v in &vars { let ic = self.ic(v.name); match v.kind { VK::Let | VK::Class => { self.op(Op::DeclLex(ic, false)); } VK::Const => { self.op(Op::DeclLex(ic, true)); } VK::Var => { self.op(Op::DeclVar(ic)); } _ => {} } }
        }
        self.functions(&f.body, false);
        if f.kind == FK::Module { self.op(Op::ModStart); } else if f.is_gen { self.op(Op::GenStart); }
        for n in &f.body { self.stmt(n); }
        match self.cv { Some(c) => { self.op(Op::Get(c)); } None => { self.op(Op::Undef); } }
        if f.kind == FK::Derived { self.ctor_ret(); }
        self.op(Op::Ret);
    }
    fn ctor_ret(&mut self) { let j = self.op(Op::CtorRet(0)); self.get_var(k::this); self.patch(j); }
    fn closure(&mut self, f: &Rc<Func>, name: Option<Key>) {
        self.c.funcs.push((f.clone(), name.unwrap_or(if f.name == k::star { k::default } else { f.name }), Cache::new()));
        let i = self.c.funcs.len() as u32 - 1;
        self.op(Op::Closure(i));
    }
    /// An expression whose value takes `name` if it is a nameless function.
    fn named(&mut self, n: &Node, name: Key) {
        match &n.k {
            K::Paren(e) => self.named(e, name),
            K::Func(f) if f.name == k::empty => self.closure(f, Some(name)),
            K::Class(c) if c.name.is_none() => self.class(c, name),
            _ => self.expr(n),
        }
    }
    fn nameless(n: &Node) -> bool { if let K::Paren(e) = &n.k { return Self::nameless(e); } matches!(&n.k, K::Func(f) if f.name == k::empty) || matches!(&n.k, K::Class(c) if c.name.is_none()) }
    fn prop_key(&mut self, key: &PKey) {
        match key { PKey::Name(n) => self.key(*n), PKey::Computed(e) => { self.expr(e); self.op(Op::ToKey); } PKey::Priv(n) | PKey::Hidden(n) => self.get_var(*n) }
    }
    fn class(&mut self, c: &Class, name: Key) {
        let top = self.enter(c.scope, &[]);
        for &p in &c.privs { let ic = self.ic(p); self.op(Op::NewPriv(ic)); self.init_var(p, VK::Hidden); }
        if let Some(b) = &c.base { self.expr(b); }
        self.c.classes.push(ClassInfo { ctor: c.ctor.clone(), code: Cache::new(), derived: c.base.is_some(), name: c.name.filter(|n| *n != k::star).unwrap_or(if name == k::star { k::default } else { name }), start: c.start, end: c.end });
        self.mark(c.start, c.start);
        let i = self.c.classes.len() as u32 - 1;
        self.op(Op::Class(i));
        let mut hidden = c.hidden.iter().peekable();
        for i in 0..=c.members.len() {
            while let Some((_, var, e)) = hidden.next_if(|h| h.0 <= i) { self.expr(e); self.op(Op::ToKey); self.init_var(*var, VK::Hidden); }
            let Some(m) = c.members.get(i) else { break };
            self.prop_key(&m.key);
            self.closure(&m.f, None);
            self.op(Op::Method(m.is_static as u8 | match m.t { PT::Get => 2, PT::Set => 4, _ => 0 } | if matches!(m.key, PKey::Name(_)) { 0 } else { 8 }));
        }
        if let Some(f) = &c.init { self.closure(f, None); self.op(Op::SetInit); }
        if let Some(n) = c.name { if self.unit.scopes.borrow()[c.scope as usize].map.contains_key(&n) { self.op(Op::Swap); self.op(Op::Dup); self.init_var(n, VK::Const); self.op(Op::Swap); } }
        if let Some(f) = &c.sinit { self.closure(f, None); self.op(Op::RunStatic); }
        self.op(Op::Pop);
        self.leave(top);
    }

    // ---- patterns ----
    /// Take the top of the stack apart into names (`Some(kind)`) or existing places (`None`).
    fn bind(&mut self, t: &Node, kind: Option<VK>) {
        match &t.k {
            K::Paren(e) => self.bind(e, kind),
            K::Ident(n) => match kind { Some(k) => self.init_var(*n, k), None => self.put_var(*n) },
            K::Assign(AsOp::Set, t, d) => { let j = self.op(Op::NotUndef(0)); if let K::Ident(n) = t.k { self.named(d, n); } else { self.expr(d); } self.patch(j); self.bind(t, kind); }
            K::Object(props) => {
                self.mark(t.pos, t.pos);
                self.op(Op::NeedCoerce);
                let src = self.temp(1);
                self.op(Op::Put(src));
                let rest = props.last().is_some_and(|p| p.t == PT::Spread);
                let mut keys = vec![];
                for p in props {
                    if p.t == PT::Spread {
                        let r = if kind.is_none() { self.reference(&p.val) } else { None };
                        self.op(Op::Get(src));
                        for &k in &keys { self.op(Op::Get(k)); }
                        self.op(Op::RestObj(keys.len() as u32));
                        match r { Some(r) if !matches!(r, Ref::Var(_)) => { self.put_ref(r); self.op(Op::Pop); } _ => self.bind(&p.val, kind) }
                        break;
                    }
                    let mut slot = None;
                    if rest || matches!(p.key, PKey::Computed(_)) { let k = self.temp(1); self.prop_key(&p.key); self.op(Op::Put(k)); keys.push(k); slot = Some(k); }
                    let (target, def) = match &p.val.k { K::Assign(AsOp::Set, t, d) => (&**t, Some(&**d)), _ => (&p.val, None) };
                    let r = if kind.is_none() && matches!(target.k, K::Member(..) | K::Index(..) | K::Priv(..)) { self.reference(target) } else { None };
                    self.op(Op::Get(src));
                    match (&p.key, slot) { (PKey::Name(n), _) => { self.mark(p.val.pos, p.val.pos); let ic = self.ic(*n); self.op(Op::GetProp(ic)); } (_, Some(s)) => { self.op(Op::Get(s)); self.op(Op::GetElem); } _ => {} }
                    if let Some(d) = def { let j = self.op(Op::NotUndef(0)); if let K::Ident(n) = target.k { self.named(d, n); } else { self.expr(d); } self.patch(j); }
                    match r { Some(r) => { self.put_ref(r); self.op(Op::Pop); } None => self.bind(target, kind) }
                }
            }
            K::Array(v) => {
                let it = self.temp(3) as u16;
                self.mark(t.pos, t.pos);
                self.op(Op::Iter(it, false));
                let h = self.op(Op::Try(0));
                self.ctl.push(Ctl::Iter(it, false));
                for e in v {
                    match &e.k {
                        K::Hole => { self.op(Op::Step(it)); self.op(Op::Pop); }
                        K::Spread(t) => {
                            let r = if kind.is_none() && matches!(t.k, K::Member(..) | K::Index(..) | K::Priv(..)) { self.reference(t) } else { None };
                            self.op(Op::RestArr(it));
                            match r { Some(r) => { self.put_ref(r); self.op(Op::Pop); } None => self.bind(t, kind) }
                        }
                        _ => {
                            let (target, def) = match &e.k { K::Assign(AsOp::Set, t, d) => (&**t, Some(&**d)), _ => (e, None) };
                            let r = if kind.is_none() && matches!(target.k, K::Member(..) | K::Index(..) | K::Priv(..)) { self.reference(target) } else { None };
                            self.op(Op::Step(it));
                            if let Some(d) = def { let j = self.op(Op::NotUndef(0)); if let K::Ident(n) = target.k { self.named(d, n); } else { self.expr(d); } self.patch(j); }
                            match r { Some(r) => { self.put_ref(r); self.op(Op::Pop); } None => self.bind(target, kind) }
                        }
                    }
                }
                self.ctl.pop();
                self.op(Op::EndTry);
                self.op(Op::Close(it));
                let j = self.op(Op::Jmp(0));
                self.patch(h);
                self.op(Op::CloseQuiet(it));
                self.op(Op::Throw);
                self.patch(j);
            }
            _ => { // a member: the value is on top, so the object goes under it
                let v = self.temp(1);
                self.op(Op::Put(v));
                if let Some(r) = self.reference(t) { self.op(Op::Get(v)); self.put_ref(r); self.op(Op::Pop); }
            }
        }
    }
    /// Put whatever an assignment target needs on the stack.
    fn reference(&mut self, n: &Node) -> Option<Ref> {
        Some(match &n.k {
            K::Paren(e) => return self.reference(e),
            K::Ident(a) => Ref::Var(*a),
            K::Member(o, a, _) if matches!(o.k, K::Super) => { self.this(); self.key(*a); Ref::Super }
            K::Index(o, i, _) if matches!(o.k, K::Super) => { self.this(); self.expr(i); Ref::Super }
            K::Member(o, a, _) => { self.expr(o); Ref::Prop(*a) }
            K::Index(o, i, _) => { self.expr(o); self.expr(i); Ref::Elem }
            K::Priv(o, a, _) => { self.expr(o); self.get_var(*a); Ref::Priv }
            _ => return None,
        })
    }
    fn get_ref_keep(&mut self, r: Ref) {
        match r {
            Ref::Var(n) => self.get_var(n),
            Ref::Prop(a) => { self.op(Op::Dup); let ic = self.ic(a); self.op(Op::GetProp(ic)); }
            Ref::Elem => { self.op(Op::ToKey); self.op(Op::Dup2); self.op(Op::GetElem); }
            Ref::Super => { self.op(Op::ToKey); self.op(Op::Dup2); self.op(Op::GetSuper); }
            Ref::Priv => { self.op(Op::Dup2); self.op(Op::GetPriv); }
        }
    }
    /// Store the top of the stack; it stays there as the expression's value.
    fn put_ref(&mut self, r: Ref) {
        match r {
            Ref::Var(n) => { self.op(Op::Dup); self.put_var(n); }
            Ref::Prop(a) => { let ic = self.ic(a); self.op(Op::PutProp(ic)); }
            Ref::Elem => { self.op(Op::PutElem); }
            Ref::Super => { self.op(Op::PutSuper); }
            Ref::Priv => { self.op(Op::PutPriv); }
        }
    }
    fn this(&mut self) {
        // Only a derived constructor has `this` as a variable: it isn't there until super() returns.
        let found = { let sc = self.unit.scopes.borrow(); let mut s = self.scope; loop { let x = &sc[s as usize]; if x.map.contains_key(&k::this) { break true; } if matches!(x.kind, SK::Func(f) if f != FK::Arrow) || x.up == u32::MAX { break false; } s = x.up; } };
        if found { self.get_var(k::this); } else { self.op(Op::This); }
    }

    // ---- leaving early ----
    fn exit(&mut self, e: Exit) {
        let stop = match e { Exit::Ret => 0, Exit::Break(i) | Exit::Cont(i) => i + 1 };
        let mut i = self.ctl.len();
        while i > stop {
            i -= 1;
            match &mut self.ctl[i] {
                Ctl::Env => { if e != Exit::Ret || self.ctl[..i].iter().any(|c| matches!(c, Ctl::Iter(..) | Ctl::Finally { .. })) { self.c.ops.push(Op::PopEnv); } }
                Ctl::Try => { self.c.ops.push(Op::EndTry); }
                Ctl::Iter(s, is_async) => {
                    let (s, a) = (*s, *is_async);
                    self.c.ops.push(Op::EndTry);
                    if a { self.c.ops.push(Op::CloseAsync(s)); self.c.ops.push(Op::Await); self.c.ops.push(Op::CloseCheck(s)); } else { self.c.ops.push(Op::Close(s)); }
                }
                Ctl::Finally { slot, jumps, exits } => {
                    let slot = *slot;
                    let n = exits.iter().position(|x| *x == e).unwrap_or_else(|| { exits.push(e); exits.len() - 1 });
                    let at = self.c.ops.len();
                    let mut v = vec![Op::EndTry];
                    if e == Exit::Ret { v.push(Op::Put(slot + 1)); }
                    v.extend([Op::Int(n as i32 + 2), Op::Put(slot), Op::Jmp(0)]);
                    jumps.push(at + v.len() - 1);
                    self.c.ops.extend(v);
                    return;
                }
                Ctl::Target { .. } => {}
            }
        }
        match e {
            Exit::Ret => { if self.f.kind == FK::Derived { self.ctor_ret(); } self.op(Op::Ret); }
            Exit::Break(i) => { let j = self.op(Op::Jmp(0)); if let Ctl::Target { breaks, .. } = &mut self.ctl[i] { breaks.push(j); } }
            Exit::Cont(i) => { let j = self.op(Op::Jmp(0)); if let Ctl::Target { conts, .. } = &mut self.ctl[i] { conts.push(j); } }
        }
    }
    fn target(&mut self, labels: Vec<Key>, looped: bool, plain: bool) -> usize { self.ctl.push(Ctl::Target { labels, looped, plain, breaks: vec![], conts: vec![] }); self.ctl.len() - 1 }
    fn conts(&mut self, i: usize) { if let Ctl::Target { conts, .. } = &mut self.ctl[i] { let v = std::mem::take(conts); self.patch_all(v); } }
    fn done(&mut self) { if let Some(Ctl::Target { breaks, .. }) = self.ctl.pop() { self.patch_all(breaks); } }

    // ---- statements ----
    fn stmt(&mut self, n: &Node) { self.labelled(n, vec![]) }
    fn labelled(&mut self, n: &Node, labels: Vec<Key>) {
        let top = self.top;
        self.stmt_in(n, labels);
        self.top = top;
    }
    fn stmt_in(&mut self, n: &Node, mut labels: Vec<Key>) {
        match &n.k {
            K::Empty | K::Debugger => {}
            K::Expr(e) => { if let Some(c) = self.cv { self.expr(e); self.op(Op::Put(c)); } else { self.effect(e); } }
            K::Var(kind, v) => for (t, i) in v {
                match (&t.k, i) {
                    (K::Ident(a), Some(i)) => { self.named(i, *a); self.mark(t.pos, t.pos); self.init_var(*a, *kind); }
                    (K::Ident(a), None) => if *kind != VK::Var { self.op(Op::Undef); self.init_var(*a, *kind); },
                    (_, Some(i)) => { self.expr(i); self.bind(t, Some(*kind)); }
                    _ => {}
                }
            },
            K::FuncDecl(f) => {
                // The old-style copy of a block's function out to the function around it.
                if self.f.strict || f.is_gen || f.is_async { return; }
                let sc = self.unit.scopes.borrow();
                if sc[self.scope as usize].kind != SK::Block || self.scope == self.f.scope { return; }
                let mut s = sc[self.scope as usize].up;
                while !sc[s as usize].var_scope() { if let Some(&v) = sc[s as usize].map.get(&f.name) { if !matches!(sc[s as usize].vars[v as usize].kind, VK::Func | VK::Catch) { return; } } s = sc[s as usize].up; }
                if !sc[s as usize].map.get(&f.name).is_some_and(|&v| matches!(sc[s as usize].vars[v as usize].kind, VK::Var | VK::Func | VK::Param)) { return; }
                drop(sc);
                self.get_var(f.name);
                let here = self.scope;
                // Look the name up again from outside the blocks, without changing how deep the environments are.
                let mut depth = 0;
                { let sc = self.unit.scopes.borrow(); let mut x = here; while x != s { if sc[x as usize].has_env() { depth += 1; } x = sc[x as usize].up; } }
                self.scope = s;
                match self.find(f.name).0 { Loc::Local(l) => { self.op(Op::Put(l)); } Loc::Env(d, i) => { self.op(Op::PutEnv(d + depth, i)); } _ => { let ic = self.ic(f.name); self.op(Op::PutGlobal(ic)); } }
                self.scope = here;
            }
            K::ClassDecl(c) => { let n = c.name.unwrap_or(k::star); self.class(c, n); self.init_var(n, VK::Class); }
            K::ExportDefault(e) => { self.named(e, k::default); self.init_var(k::star, VK::Const); }
            K::Return(e) => {
                match e { Some(e) => self.expr(e), None => { self.op(Op::Undef); } }
                if self.f.is_async && self.f.is_gen && e.is_some() { self.op(Op::Await); }
                self.exit(Exit::Ret);
            }
            K::If(c, a, b) => {
                let j = self.jump_unless(c);
                self.stmt(a);
                match b { Some(b) => { let e = self.op(Op::Jmp(0)); self.patch_all(j); self.stmt(b); self.patch(e); } None => self.patch_all(j) }
            }
            K::Label(l, b) => {
                labels.push(*l);
                if matches!(b.k, K::For(..) | K::ForIn(..) | K::ForOf(..) | K::While(..) | K::Do(..) | K::Label(..)) { return self.labelled(b, labels); }
                self.target(labels, false, false);
                self.stmt(b);
                self.done();
            }
            K::Break(l) | K::Continue(l) => {
                let cont = matches!(n.k, K::Continue(_));
                let i = self.ctl.iter().rposition(|c| match c { Ctl::Target { labels, looped, plain, .. } => match l { Some(l) => labels.contains(l) && (!cont || *looped), None => if cont { *looped } else { *plain } }, _ => false });
                if let Some(i) = i { self.exit(if cont { Exit::Cont(i) } else { Exit::Break(i) }); }
            }
            K::Block(s, v) => { let top = self.enter(*s, v); for n in v { self.stmt(n); } self.leave(top); }
            K::While(c, b) => {
                let t = self.target(labels, true, true);
                let start = self.here();
                let j = self.jump_unless(c);
                self.stmt(b);
                self.conts(t);
                self.op(Op::Jmp(start));
                self.patch_all(j);
                self.done();
            }
            K::Do(b, c) => {
                let t = self.target(labels, true, true);
                let start = self.here();
                self.stmt(b);
                self.conts(t);
                self.expr(c);
                self.op(Op::JmpT(start));
                self.done();
            }
            K::For(s, init, c, u, b) => {
                let top = self.enter(*s, &[]);
                match init.as_ref().map(|i| &i.k) { Some(K::Var(..)) => { if let Some(i) = init { self.stmt_in(i, vec![]); } } Some(_) => if let Some(i) = init { self.effect(i); }, None => {} }
                let env = self.unit.scopes.borrow()[*s as usize].has_env();
                let t = self.target(labels, true, true);
                if env { self.op(Op::CopyEnv); }
                let start = self.here();
                let j = c.as_ref().map(|c| self.jump_unless(c));
                self.stmt(b);
                self.conts(t);
                if env { self.op(Op::CopyEnv); }
                if let Some(u) = u { self.effect(u); }
                self.op(Op::Jmp(start));
                if let Some(j) = j { self.patch_all(j); }
                self.done();
                self.leave(top);
            }
            K::ForIn(s, t, e, b) => {
                let it = self.temp(1) as u16;
                if let K::Var(VK::Var, d) = &t.k { if let (K::Ident(a), Some(i)) = (&d[0].0.k, &d[0].1) { self.named(i, *a); self.put_var(*a); } }
                let top = self.enter(*s, &[]);
                self.expr(e);
                self.leave(top);
                self.op(Op::ForIn(it));
                let c = self.target(labels, true, true);
                let start = self.here();
                let j = self.op(Op::ForInNext(it, 0));
                let top = self.enter(*s, &[]);
                self.loop_bind(t);
                self.stmt(b);
                self.leave(top);
                self.conts(c);
                self.op(Op::Jmp(start));
                self.patch(j);
                self.done();
            }
            K::ForOf(s, t, e, b, is_await) => {
                let it = self.temp(3) as u16;
                let top = self.enter(*s, &[]);
                self.expr(e);
                self.leave(top);
                self.mark(e.pos, e.pos);
                self.op(Op::Iter(it, *is_await));
                let h = self.op(Op::Try(0));
                let brk = self.target(labels.clone(), false, true);
                self.ctl.push(Ctl::Iter(it, *is_await));
                let c = self.target(labels, true, false);
                let start = self.here();
                let j = if *is_await { self.op(Op::AsyncNext(it)); self.op(Op::Await); self.op(Op::AsyncStep(it, 0)) } else { self.op(Op::Next(it, 0)) };
                let top = self.enter(*s, &[]);
                self.loop_bind(t);
                self.stmt(b);
                self.leave(top);
                self.conts(c);
                self.op(Op::Jmp(start));
                self.patch(j);
                self.op(Op::EndTry);
                self.done();
                self.ctl.pop();
                let e = self.op(Op::Jmp(0));
                self.patch(h);
                self.op(Op::CloseQuiet(it));
                self.op(Op::Throw);
                self.patch(e);
                let _ = brk;
                self.done();
            }
            K::Throw(e) => { self.expr(e); self.mark(n.pos, n.pos); self.op(Op::Throw); }
            K::Try(b, c, f) => {
                let fin = f.as_ref().map(|_| { let slot = self.temp(2); let h = self.op(Op::Try(0)); self.ctl.push(Ctl::Finally { slot, jumps: vec![], exits: vec![] }); (slot, h) });
                if let Some((s, p, body)) = c {
                    let h = self.op(Op::Try(0));
                    self.ctl.push(Ctl::Try);
                    self.stmt(b);
                    self.ctl.pop();
                    self.op(Op::EndTry);
                    let j = self.op(Op::Jmp(0));
                    self.patch(h);
                    let v = self.temp(1);
                    self.op(Op::Put(v));
                    let top = self.enter(*s, &[]);
                    if let Some(p) = p { self.op(Op::Get(v)); self.bind(p, Some(VK::Let)); }
                    self.stmt(body);
                    self.leave(top);
                    self.patch(j);
                } else { self.stmt(b); }
                if let (Some((slot, h)), Some(f)) = (fin, f) {
                    let Some(Ctl::Finally { jumps, exits, .. }) = self.ctl.pop() else { return };
                    self.op(Op::EndTry);
                    self.op(Op::Int(0));
                    self.op(Op::Put(slot));
                    let j = self.op(Op::Jmp(0));
                    self.patch(h);
                    self.op(Op::Put(slot + 1));
                    self.op(Op::Int(1));
                    self.op(Op::Put(slot));
                    self.patch(j);
                    self.patch_all(jumps);
                    let cv = self.cv.take();
                    self.stmt(f);
                    self.cv = cv;
                    self.op(Op::Rethrow(slot as u16));
                    for (i, e) in exits.into_iter().enumerate() {
                        self.op(Op::Get(slot));
                        self.op(Op::Int(i as i32 + 2));
                        let j = self.op(Op::JNSeq(0));
                        if e == Exit::Ret { self.op(Op::Get(slot + 1)); }
                        self.exit(e);
                        self.patch(j);
                    }
                }
            }
            K::Switch(d, s, cases) => {
                let v = self.temp(1);
                self.expr(d);
                self.op(Op::Put(v));
                let body: Vec<Node> = cases.iter().flat_map(|c| c.1.iter().filter(|n| matches!(n.k, K::FuncDecl(_) | K::Label(..))).cloned()).collect();
                let top = self.enter(*s, &body);
                self.switchy.push(*s);
                self.target(labels, false, true);
                let mut jumps = vec![];
                for (t, _) in cases { jumps.push(match t { Some(t) => { self.op(Op::Get(v)); self.expr(t); self.op(Op::JSeq(0)) } None => usize::MAX }); }
                let miss = self.op(Op::Jmp(0));
                let mut default = false;
                for ((_, b), j) in cases.iter().zip(jumps) {
                    if j == usize::MAX { self.patch(miss); default = true; } else { self.patch(j); }
                    for n in b { self.stmt(n); }
                }
                if !default { self.patch(miss); }
                self.done();
                self.switchy.pop();
                self.leave(top);
            }
            K::With(o, s, b) => {
                self.expr(o);
                self.op(Op::NeedObj);
                let t = self.temp(1);
                self.op(Op::Put(t));
                let top = self.enter(*s, &[]);
                self.op(Op::Get(t));
                self.op(Op::PutEnv(0, 0));
                self.stmt(b);
                self.leave(top);
            }
            K::Field(key, val) => {
                self.op(Op::This);
                self.prop_key(key);
                match (key, val) {
                    (_, None) => { self.op(Op::Undef); }
                    (PKey::Name(n) | PKey::Priv(n), Some(v)) => self.named(v, *n),
                    (_, Some(v)) => { self.expr(v); if Self::nameless(v) { self.op(Op::NameKey); } }
                }
                self.op(if matches!(key, PKey::Priv(_)) { Op::InitPriv } else { Op::InitElem });
                self.op(Op::Pop);
            }
            _ => { self.expr(n); self.op(Op::Pop); }
        }
    }
    /// The loop variable of for-in and for-of; its value is on the stack.
    fn loop_bind(&mut self, t: &Node) { match &t.k { K::Var(kind, d) => self.bind(&d[0].0, Some(*kind)), _ => self.bind(t, None) } }

    // ---- expressions ----
    /// Jump away when the condition is false; returns the jumps to patch.
    fn jump_unless(&mut self, c: &Node) -> Vec<usize> {
        match &c.k {
            K::Paren(e) => self.jump_unless(e),
            K::True => vec![],
            K::Logic(Lg::And, a, b) => { let mut v = self.jump_unless(a); v.extend(self.jump_unless(b)); v }
            K::Bin(b @ (Bin::Lt | Bin::Gt | Bin::Le | Bin::Ge | Bin::Seq | Bin::Sne), x, y) => {
                self.expr(x);
                self.expr(y);
                self.mark(c.pos, c.pos);
                vec![self.op(match b { Bin::Lt => Op::JNLt(0), Bin::Gt => Op::JNGt(0), Bin::Le => Op::JNLe(0), Bin::Ge => Op::JNGe(0), Bin::Seq => Op::JNSeq(0), _ => Op::JSeq(0) })]
            }
            K::Unary(Un::Not, e) => { self.expr(e); vec![self.op(Op::JmpT(0))] }
            _ => { self.expr(c); vec![self.op(Op::JmpF(0))] }
        }
    }
    /// Run for its effect; the value is thrown away.
    fn effect(&mut self, n: &Node) {
        match &n.k {
            K::Paren(e) => return self.effect(e),
            K::Seq(v) => return v.iter().for_each(|e| self.effect(e)),
            K::Update(inc, _, t) => if let K::Ident(a) = t.k {
                let (loc, info, withs) = self.find(a);
                if let (Loc::Local(s), true, true, false) = (loc, *inc, withs.is_empty(), info.is_some_and(|i| matches!(i.2, VK::Const | VK::FnName))) { if !self.needs_check(info, true) { self.op(Op::Inc(s)); return; } }
                return self.update(*inc, true, t, n.pos, false);
            } else { return self.update(*inc, true, t, n.pos, false) },
            K::Assign(AsOp::Set, t, v) => if let K::Ident(a) = t.k { if self.find(a).2.is_empty() { self.named(v, a); self.mark(n.pos, n.pos); return self.put_var(a); } },
            _ => {}
        }
        self.expr(n);
        self.op(Op::Pop);
    }
    fn update(&mut self, inc: bool, prefix: bool, t: &Node, pos: u32, want: bool) {
        self.mark(pos, pos);
        let Some(r) = self.reference(t) else { return };
        self.get_ref_keep(r);
        let step = if inc { Op::IncV } else { Op::DecV };
        if prefix || !want { self.op(step); self.put_ref(r); if !want { self.op(Op::Pop); } return; }
        self.op(Op::ToNum);
        let old = self.temp(1);
        self.op(Op::Dup);
        self.op(Op::Put(old));
        self.op(step);
        self.put_ref(r);
        self.op(Op::Pop);
        self.op(Op::Get(old));
    }
    /// Arguments on the stack. True if they had to be gathered in an array because of `...`.
    fn args(&mut self, a: &[Node]) -> bool {
        if !a.iter().any(|x| matches!(x.k, K::Spread(_))) { a.iter().for_each(|x| self.expr(x)); return false; }
        self.array(a);
        true
    }
    fn array(&mut self, v: &[Node]) {
        let lead = v.iter().take(1000).take_while(|e| !matches!(e.k, K::Spread(_) | K::Hole | K::Empty)).count();
        v[..lead].iter().for_each(|e| self.expr(e));
        self.op(Op::Array(lead as u32));
        for e in &v[lead..] {
            match &e.k { K::Spread(e) => { self.expr(e); self.mark(e.pos, e.pos); self.op(Op::PushAll); } K::Hole => { self.op(Op::PushHole); } K::Empty => {} _ => { self.expr(e); self.op(Op::Push); } }
        }
    }
    /// The function and its `this`, ready for a call. `chain` collects the exits of `?.`.
    fn callee(&mut self, f: &Node, chain: &mut Vec<usize>) {
        match &f.k {
            K::Member(o, a, opt) if matches!(o.k, K::Super) => { let _ = opt; self.this(); self.key(*a); self.op(Op::GetSuper); self.this(); }
            K::Index(o, i, _) if matches!(o.k, K::Super) => { self.this(); self.expr(i); self.op(Op::GetSuper); self.this(); }
            K::Member(o, a, opt) => { self.link(o, chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.mark(f.pos, f.pos); let ic = self.ic(*a); self.op(Op::GetMethod(ic)); }
            K::Index(o, i, opt) => { self.link(o, chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.expr(i); self.mark(f.pos, f.pos); self.op(Op::GetElemM); }
            K::Priv(o, a, opt) => { self.link(o, chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.get_var(*a); self.mark(f.pos, f.pos); self.op(Op::GetPrivM); }
            K::Paren(e) if matches!(e.k, K::Member(..) | K::Index(..) | K::Priv(..)) => self.callee(e, chain),
            K::Paren(e) if matches!(e.k, K::Chain(_)) => {
                let K::Chain(e) = &e.k else { return };
                let mut inner = vec![];
                self.callee(e, &mut inner);
                let j = self.op(Op::Jmp(0));
                self.patch_all(inner);
                self.op(Op::Undef);
                self.op(Op::Undef);
                self.patch(j);
            }
            K::Ident(a) if !self.find(*a).2.is_empty() => {
                let (_, _, withs) = self.find(*a);
                let mut ends = vec![];
                for (d, i) in withs { self.op(Op::GetEnv(d, i)); let ic = self.ic(*a); self.op(Op::HasWith(ic)); let j = self.op(Op::JmpF(0)); self.op(Op::GetEnv(d, i)); self.op(Op::GetMethod(ic)); ends.push(self.op(Op::Jmp(0))); self.patch(j); }
                self.get_var(*a);
                self.op(Op::Undef);
                self.patch_all(ends);
            }
            _ => { self.link(f, chain); self.op(Op::Undef); }
        }
    }
    /// One part of an optional chain.
    fn link(&mut self, n: &Node, chain: &mut Vec<usize>) {
        match &n.k {
            K::Member(o, a, opt) if !matches!(o.k, K::Super) => { self.link(o, chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.mark(n.pos, n.pos); let ic = self.ic(*a); self.op(Op::GetProp(ic)); }
            K::Index(o, i, opt) if !matches!(o.k, K::Super) => { self.link(o, chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.expr(i); self.mark(n.pos, n.pos); self.op(Op::GetElem); }
            K::Priv(o, a, opt) => { self.link(o, chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.get_var(*a); self.mark(n.pos, n.pos); self.op(Op::GetPriv); }
            K::Call(f, a, opt) if !matches!(f.k, K::Super) => {
                self.callee(f, chain);
                if *opt { self.op(Op::Swap); let j = self.op(Op::Nullish(0)); self.op(Op::Swap); let ok = self.op(Op::Jmp(0)); self.patch(j); self.op(Op::Pop); chain.push(self.op(Op::Jmp(0))); self.patch(ok); }
                let direct = matches!(f.k, K::Ident(k::eval));
                let spread = self.args(a);
                self.mark(f.pos.min(start_of(f)), n.pos);
                if spread { self.op(Op::CallArr); } else if direct && a.len() < 65536 { let s = self.scope; self.op(Op::Eval(a.len() as u16, s)); } else { self.op(Op::Call(a.len() as u32)); }
            }
            _ => self.expr(n),
        }
    }
    fn expr(&mut self, n: &Node) {
        match &n.k {
            K::Num(x) => self.num(*x),
            K::Str(a) => self.key(*a),
            K::Big(a) => { let t = self.h.key_text(*a); let b = super::big::Big::parse(t.strip_prefix("0d").unwrap_or(&t)).unwrap_or_default(); let v = self.h.big(b); self.constant(v); }
            K::Regex(a, f) => { let i = self.c.consts.len() as u32; let (x, y) = (self.h.key_val(*a), self.h.key_val(*f)); self.c.consts.extend([x, y]); self.op(Op::Regex(i, 0)); }
            K::Null => { self.op(Op::Null); }
            K::True => { self.op(Op::True); }
            K::False => { self.op(Op::False); }
            K::This => self.this(),
            K::NewTarget => { self.op(Op::NewTarget); }
            K::ImportMeta => { self.op(Op::Meta); }
            K::Paren(e) => self.expr(e),
            K::Ident(a) => { self.mark(n.pos, n.pos); self.get_var(*a) }
            K::Tpl(s, e) => {
                let mut parts = 0;
                for (i, s) in s.iter().enumerate() {
                    if self.h.key_text(*s) != "" || (i == 0 && e.is_empty()) { self.key(*s); parts += 1; }
                    if let Some(e) = e.get(i) { self.expr(e); self.op(Op::Str); parts += 1; }
                }
                self.op(Op::Concat(parts));
            }
            K::Tagged(t, parts, e) => {
                self.callee(t, &mut vec![]);
                self.c.tpls.push((parts.clone(), Cell::new(NIL)));
                self.op(Op::Template(self.c.tpls.len() as u32 - 1));
                e.iter().for_each(|e| self.expr(e));
                self.mark(t.pos, n.pos);
                self.op(Op::Call(e.len() as u32 + 1));
            }
            K::Array(v) => self.array(v),
            K::Object(v) => {
                self.op(Op::Object);
                for p in v {
                    match (p.t, &p.key) {
                        (PT::Spread, _) => { self.expr(&p.val); self.op(Op::Spread); }
                        (PT::Init, PKey::Name(k::proto)) => { self.expr(&p.val); self.op(Op::SetProto); }
                        (PT::Init | PT::Short, PKey::Name(a)) => { self.named(&p.val, *a); if a.idx().is_some() { let v = self.temp(1); self.op(Op::Put(v)); self.key(*a); self.op(Op::Get(v)); self.op(Op::InitElem); } else { let ic = self.ic(*a); self.op(Op::InitProp(ic)); } }
                        (PT::Init | PT::Short, key) => { self.prop_key(key); self.expr(&p.val); if Self::nameless(&p.val) { self.op(Op::NameKey); } self.op(Op::InitElem); }
                        (t, key) => {
                            self.prop_key(key);
                            if let K::Func(f) = &p.val.k { self.closure(f, None); }
                            self.op(Op::Method(16 | match t { PT::Get => 2, PT::Set => 4, _ => 0 } | if matches!(key, PKey::Name(_)) { 0 } else { 8 }));
                        }
                    }
                }
            }
            K::Func(f) => self.closure(f, None),
            K::Class(c) => self.class(c, k::empty),
            K::Unary(u, e) => {
                match u {
                    Un::Delete => {
                        let mut x = &**e;
                        while let K::Paren(i) = &x.k { x = i; }
                        self.mark(n.pos, n.pos);
                        let mut chain = vec![];
                        let x = if let K::Chain(i) = &x.k { i } else { x };
                        match &x.k {
                            K::Member(o, a, opt) if !matches!(o.k, K::Super) => { self.link(o, &mut chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.key(*a); self.op(Op::DelElem); }
                            K::Index(o, i, opt) if !matches!(o.k, K::Super) => { self.link(o, &mut chain); if *opt { chain.push(self.op(Op::Nullish(0))); } self.expr(i); self.op(Op::DelElem); }
                            K::Member(..) | K::Index(..) => { self.this(); let ic = self.ic(k::empty); self.op(Op::ConstErr(ic)); }
                            K::Ident(a) => { let (l, _, w) = self.find(*a); let mut ends = vec![]; for (d, i) in w { self.op(Op::GetEnv(d, i)); let ic = self.ic(*a); self.op(Op::HasWith(ic)); let j = self.op(Op::JmpF(0)); self.op(Op::GetEnv(d, i)); self.key(*a); self.op(Op::DelElem); ends.push(self.op(Op::Jmp(0))); self.patch(j); } if matches!(l, Loc::Global) { let ic = self.ic(*a); self.op(Op::DelGlobal(ic)); } else { self.op(Op::False); } self.patch_all(ends); }
                            _ => { self.effect(e); self.op(Op::True); }
                        }
                        if !chain.is_empty() { let j = self.op(Op::Jmp(0)); self.patch_all(chain); self.op(Op::True); self.patch(j); }
                        return;
                    }
                    Un::Typeof => { let mut x = &**e; while let K::Paren(i) = &x.k { x = i; } if let K::Ident(a) = x.k { self.get_var_as(a, true); } else { self.expr(e); } self.op(Op::Typeof); return; }
                    Un::Void => { self.effect(e); self.op(Op::Undef); return; }
                    Un::Neg => if let K::Num(x) = e.k { return self.num(-x); },
                    _ => {}
                }
                self.expr(e);
                self.mark(n.pos, n.pos);
                self.op(match u { Un::Neg => Op::Neg, Un::Plus => Op::Plus, Un::Not => Op::Not, _ => Op::BitNot });
            }
            K::Update(inc, prefix, t) => self.update(*inc, *prefix, t, n.pos, true),
            K::Bin(b, x, y) => { self.expr(x); self.expr(y); self.mark(n.pos, n.pos); self.op(bin(*b)); }
            K::Logic(l, a, b) => { self.expr(a); let j = self.op(match l { Lg::And => Op::KeepF(0), Lg::Or => Op::KeepT(0), Lg::Nullish => Op::KeepNN(0) }); self.expr(b); self.patch(j); }
            K::Assign(AsOp::Set, t, v) => {
                match &t.k {
                    K::Array(_) | K::Object(_) => { self.expr(v); self.op(Op::Dup); self.bind(t, None); }
                    K::Ident(a) => { self.named(v, *a); self.mark(n.pos, n.pos); self.op(Op::Dup); self.put_var(*a); }
                    _ => { let r = self.reference(t); self.expr(v); self.mark(t.pos, t.pos); if let Some(r) = r { self.put_ref(r); } }
                }
            }
            K::Assign(op, t, v) => {
                self.mark(t.pos, t.pos);
                let Some(r) = self.reference(t) else { return };
                self.get_ref_keep(r);
                match op {
                    AsOp::Bin(b) => { self.expr(v); self.mark(n.pos, n.pos); self.op(bin(*b)); self.put_ref(r); }
                    AsOp::Lg(l) => {
                        let j = self.op(match l { Lg::And => Op::KeepF(0), Lg::Or => Op::KeepT(0), Lg::Nullish => Op::KeepNN(0) });
                        if let K::Ident(a) = t.k { self.named(v, a); } else { self.expr(v); }
                        self.put_ref(r);
                        let under = match r { Ref::Var(_) => 0, Ref::Prop(_) => 1, _ => 2 };
                        if under == 0 { self.patch(j); return; }
                        let e = self.op(Op::Jmp(0));
                        self.patch(j);
                        for _ in 0..under { self.op(Op::Swap); self.op(Op::Pop); }
                        self.patch(e);
                    }
                    AsOp::Set => {}
                }
            }
            K::Cond(c, a, b) => { let j = self.jump_unless(c); self.expr(a); let e = self.op(Op::Jmp(0)); self.patch_all(j); self.expr(b); self.patch(e); }
            K::Call(f, a, _) if matches!(f.k, K::Super) => {
                let s = self.args(a);
                self.mark(n.pos, n.pos);
                self.op(if s { Op::SuperArr } else { Op::Super(a.len() as u32) });
                // `this` springs into being here, once.
                let (loc, info, _) = self.find(k::this);
                let _ = info;
                match loc { Loc::Local(s) => { self.op(Op::Get(s)); self.op(Op::BindThis); self.op(Op::Dup); self.op(Op::Put(s)); } Loc::Env(d, i) => { self.op(Op::GetEnv(d, i)); self.op(Op::BindThis); self.op(Op::Dup); self.op(Op::PutEnv(d, i)); } _ => {} }
            }
            K::New(f, a) => {
                self.expr(f);
                self.op(Op::Dup);
                let s = self.args(a);
                self.mark(start_of(f), a.first().map_or(n.pos, |_| n.pos));
                self.op(if s { Op::NewArr } else { Op::New(a.len() as u32) });
            }
            K::Member(o, a, _) if matches!(o.k, K::Super) => { self.this(); self.key(*a); self.mark(n.pos, n.pos); self.op(Op::GetSuper); }
            K::Index(o, i, _) if matches!(o.k, K::Super) => { self.this(); self.expr(i); self.mark(n.pos, n.pos); self.op(Op::GetSuper); }
            K::Member(..) | K::Index(..) | K::Priv(..) | K::Call(..) => self.link(n, &mut vec![]),
            K::Chain(e) => { let mut c = vec![]; self.link(e, &mut c); let j = self.op(Op::Jmp(0)); self.patch_all(c); self.op(Op::Undef); self.patch(j); }
            K::PrivIn(a, e) => { self.get_var(*a); self.expr(e); self.op(Op::HasPriv); }
            K::Seq(v) => { for (i, e) in v.iter().enumerate() { if i + 1 < v.len() { self.effect(e); } else { self.expr(e); } } }
            K::Await(e) => { self.expr(e); self.op(Op::Await); }
            K::Yield(e, false) => {
                match e { Some(e) => self.expr(e), None => { self.op(Op::Undef); } }
                if self.f.is_async { self.op(Op::Await); }
                self.op(Op::Yield);
                self.returned();
            }
            K::Yield(e, true) => {
                let a = self.f.is_async;
                let it = self.temp(3);
                if let Some(e) = e { self.expr(e); }
                self.op(Op::Iter(it as u16, a));
                self.op(Op::Get(it));
                self.op(Op::Get(it + 1));
                self.op(Op::Int(0));
                self.op(Op::Undef);
                let start = self.here();
                self.op(Op::Deleg(a));
                if a { self.op(Op::Await); }
                let j = self.op(Op::DelegDone(a, 0));
                self.op(Op::YieldRaw);
                self.op(Op::Jmp(start));
                self.patch(j);
                self.returned();
            }
            K::Import(e, o) => { self.expr(e); match o { Some(o) => self.expr(o), None => { self.op(Op::Undef); } } self.op(Op::Import); }
            K::Spread(e) => self.expr(e),
            _ => { self.op(Op::Undef); }
        }
    }
    /// After a yield: the caller may have asked the generator to return instead.
    fn returned(&mut self) {
        let j = self.op(Op::IfRet(0));
        if self.f.is_async { self.op(Op::Await); }
        self.exit(Exit::Ret);
        self.patch(j);
    }
}
fn start_of(n: &Node) -> u32 { match &n.k { K::Member(o, ..) | K::Index(o, ..) | K::Priv(o, ..) | K::Call(o, ..) | K::Paren(o) => start_of(o).min(n.pos), _ => n.pos } }
fn bin(b: Bin) -> Op {
    match b {
        Bin::Add => Op::Add, Bin::Sub => Op::Sub, Bin::Mul => Op::Mul, Bin::Div => Op::Div, Bin::Mod => Op::Mod, Bin::Exp => Op::Exp, Bin::Shl => Op::Shl, Bin::Shr => Op::Shr, Bin::Ushr => Op::Ushr, Bin::And => Op::And, Bin::Or => Op::Or, Bin::Xor => Op::Xor,
        Bin::Eq => Op::Eq, Bin::Ne => Op::Ne, Bin::Seq => Op::Seq, Bin::Sne => Op::Sne, Bin::Lt => Op::Lt, Bin::Gt => Op::Gt, Bin::Le => Op::Le, Bin::Ge => Op::Ge, Bin::In => Op::In, Bin::Inst => Op::Inst,
    }
}
