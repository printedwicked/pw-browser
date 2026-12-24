//! A JavaScript engine written from scratch: no dependencies and no unsafe code.
//!
//! Text goes through [`lex`] and [`parse`] into a tree ([`ast`]), [`compile`] turns each function into
//! instructions, and [`vm`] runs them over the values in [`heap`]. [`lib`] holds the built-in objects.

pub mod ast;
pub mod big;
mod builtins;
pub mod compile;
mod convert;
pub mod heap;
pub mod lex;
mod module;
pub mod num;
mod object;
pub mod parse;
mod promise;
pub mod regex;
mod text;
mod time;
mod typed;
pub mod vm;

use ast::*;
use heap::{Val::*, *};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

pub use object::Desc;
/// `Err` carries the thrown value; `Err(Empty)` is the browser stopping the script, which no `catch` sees.
pub type R<T> = Result<T, Val>;

#[derive(Clone, Copy, Default)]
pub struct Protos {
    pub object: O, pub function: O, pub array: O, pub string: O, pub number: O, pub boolean: O, pub symbol: O, pub bigint: O, pub error: O, pub errors: [O; 7], pub iterator: O, pub async_iterator: O, pub array_iter: O, pub map_iter: O, pub set_iter: O, pub str_iter: O, pub re_iter: O,
    pub gen: O, pub async_gen: O, pub gen_fn: O, pub async_fn: O, pub async_gen_fn: O, pub promise: O, pub regexp: O, pub date: O, pub map: O, pub set: O, pub weak_map: O, pub weak_set: O, pub weak_ref: O, pub registry: O, pub buffer: O, pub shared: O, pub view: O, pub typed: O, pub typeds: [O; 11],
    pub promise_ctor: O, pub array_ctor: O, pub values: O, pub array_next: O, pub thrower: O, pub regexp_ctor: O, pub exec: O, pub buffer_ctor: O,
}
impl Default for O { fn default() -> O { NIL } }
#[derive(Clone, Copy, PartialEq)]
pub enum ErrT { Type, Range, Syntax, Reference, Eval, Uri, Aggregate }

pub enum Job { React { f: Val, arg: Val, cap: O, fail: bool }, Resume { g: O, val: Val, fail: bool }, Thenable { p: O, then: Val, obj: Val } }

/// What the page (or a test) provides.
pub trait Host {
    /// Turn an import's name into an address and fetch its text.
    fn module(&mut self, name: &str, from: &str) -> Result<(String, Option<String>), String>;
    /// Several (name, asked for by) that are about to be wanted.
    fn ahead(&mut self, _names: &[(String, String)]) {}
    fn as_any(&mut self) -> &mut dyn std::any::Any;
}

pub struct Vm {
    pub h: Heap, pub stack: Vec<Val>, pub frames: Vec<vm::Frame>, pub tries: Vec<vm::Try>, pub p: Protos, pub global: O,
    lex: Map<Key, u32>, lexv: Vec<(Val, bool)>, pub jobs: VecDeque<Job>, pub modules: Vec<module::Mod>, roots: Vec<Val>, fresh: Option<O>, ticks: u32, pub stop: Arc<AtomicU8>, natives: u32,
    pub host: Option<Box<dyn Host>>, symbols: Map<Flat, Key>, pub unhandled: Vec<O>, regexes: Map<(Key, Key), Rc<regex::Prog>>, joining: Vec<O>, pub random: u64, pub started: std::time::Instant, pub offset: fn(f64) -> f64, pub zone: String, pub finalizers: Vec<(Val, Val)>, pub kept: Vec<Val>, pub max_natives: u32, eval: Val, default_has: Val, locale_key: Key,
}

impl Vm {
    pub fn new() -> Vm {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
        let mut v = Vm {
            h: Heap::new(), stack: vec![], frames: vec![], tries: vec![], p: Protos::default(), global: NIL, lex: Map::default(), lexv: vec![], jobs: VecDeque::new(), modules: vec![], roots: vec![], fresh: None, ticks: 10000, stop: Arc::new(AtomicU8::new(0)), natives: 0,
            host: None, symbols: Map::default(), unhandled: vec![], regexes: Map::default(), joining: vec![], random: seed, started: std::time::Instant::now(), offset: |_| 0.0, zone: "UTC".into(), finalizers: vec![], kept: vec![], max_natives: 700, eval: Undef, default_has: Undef, locale_key: k::empty,
        };
        v.locale_key = v.h.atom("toLocaleString");
        v.setup();
        v.h.temps.clear();
        v
    }
    pub fn new_obj(&mut self) -> O { self.h.obj(self.p.object, Kind::Plain) }
    pub fn array(&mut self, v: Vec<Val>) -> Val { Obj(self.h.obj(self.p.array, Kind::Array(v))) }
    pub fn text(&mut self, s: &str) -> Val { self.h.str(s) }

    // ---- errors ----
    pub fn error(&mut self, t: ErrT, m: &str) -> Val {
        let m = self.h.str(m);
        let o = self.h.obj(self.p.errors[t as usize], Kind::Error);
        self.h.add(o, k::stack, Undef, HID);
        self.h.add(o, k::message, m, HID);
        self.fresh = Some(o);
        self.trace(o);
        Obj(o)
    }
    pub fn te(&mut self, m: &str) -> Val { self.error(ErrT::Type, m) }
    pub fn re(&mut self, m: &str) -> Val { self.error(ErrT::Range, m) }
    pub fn se(&mut self, m: &str) -> Val { self.error(ErrT::Syntax, m) }
    /// Fill in an error's `stack`.
    pub fn trace(&mut self, o: O) {
        let mut s = String::new();
        for f in self.frames.iter().rev().take(10) {
            if f.code.unit.native { continue; }
            let (l, c) = f.code.unit.place(f.code.pos((f.pc as usize).saturating_sub(1)).0);
            let n = self.h.key_text(f.code.f.name);
            let place = format!("{}:{l}:{c}", f.code.unit.url);
            s += &if n.is_empty() { format!("\n    at {place}") } else { format!("\n    at {n} ({place})") };
        }
        let head = self.error_text(o);
        let v = self.h.str(&format!("{head}{s}"));
        if let Some((i, _)) = self.h.find(o, k::stack) { self.h.m(o).slots[i as usize] = v; }
    }
    /// `TypeError: message`, without running any script.
    fn error_text(&mut self, o: O) -> String {
        let peek = |s: &mut Self, key| { let mut x = o; while x != NIL { if let Some((i, f)) = s.h.find(x, key) { if f & ACC == 0 { if let Str(t) = s.h.o(x).slots[i as usize] { return s.h.flat(t).to_string(); } } return String::new(); } x = s.h.o(x).proto; } String::new() };
        let (n, m) = (peek(self, k::name), peek(self, k::message));
        if m.is_empty() { n } else if n.is_empty() { m } else { format!("{n}: {m}") }
    }
    /// A thrown value in words, for the console.
    pub fn describe(&mut self, v: Val) -> String {
        if v == Empty { return "The script was stopped".into(); }
        if let Obj(o) = v { if let Ok(Str(s)) = self.get(o, k::stack) { let s = self.h.flat(s).to_string(); if !s.is_empty() { return s; } } }
        self.show(v, 0)
    }

    // ---- running scripts ----
    fn syntax(&mut self, e: lex::Err, url: &str, src: &str) -> Val {
        let u = Unit::new(src.into(), url.into(), vec![], None, false);
        let (l, c) = u.place(e.pos);
        let v = self.error(ErrT::Syntax, &e.msg);
        if let Obj(o) = v { let s = self.h.str(&format!("SyntaxError: {}\n    at {url}:{l}:{c}", e.msg)); if let Some((i, _)) = self.h.find(o, k::stack) { self.h.m(o).slots[i as usize] = s; } }
        v
    }
    /// Run a script in the page's global scope and give back its last value.
    pub fn run_script(&mut self, src: &str, url: &str) -> R<Val> { self.script(src, url, parse::Goal::Script, false) }
    pub fn script(&mut self, src: &str, url: &str, goal: parse::Goal, native: bool) -> R<Val> {
        let ctx = parse::Ctx { strict: false, scope: 0, can: (false, false, false), in_init: false, trusted: native };
        let (f, scopes, info) = parse::program(&mut self.h, src, goal, vec![], ctx).map_err(|e| self.syntax(e, url, src))?;
        self.leaks(&info.leaks, &scopes, 0, E(0))?;
        let unit = Rc::new(Unit::new(src.into(), url.into(), scopes, None, native));
        // Clashing `let`s are an error before anything runs.
        let names: Vec<(Key, VK)> = unit.scopes.borrow()[0].vars.iter().map(|v| (v.name, v.kind)).collect();
        for (n, kind) in names {
            let lexical = matches!(kind, VK::Let | VK::Const | VK::Class);
            let clash = self.lex.contains_key(&n) || (lexical && self.own(self.global, n)?.is_some_and(|x| x.1 & CF == 0));
            if clash { let m = format!("Identifier '{}' has already been declared", self.h.key_text(n)); return Err(self.se(&m)); }
        }
        let f = Rc::new(f);
        let code = self.compile(&unit, &f, true);
        let o = self.h.obj(self.p.function, Kind::Func(Box::new(Closure { code, env: E(0), home: NIL, init: NIL, this: Undef, nt: Undef, func: NIL, name: Undef, src: (0, 0) })));
        let this = Obj(self.global);
        self.call(Obj(o), this, &[])
    }
    pub fn compile(&mut self, unit: &Rc<Unit>, f: &Rc<Func>, want: bool) -> Rc<compile::Code> {
        let c = compile::compile(&mut self.h, unit, f, want);
        for v in &c.consts { match v { Str(s) if self.h.strs[s.0 as usize].key != NOKEY.0 && Key(self.h.strs[s.0 as usize].key).idx().is_none() => {} Str(_) | Big(_) => self.roots.push(*v), _ => {} } }
        c
    }
    /// A script's `eval(...)`, seeing the variables around it.
    fn direct_eval(&mut self, v: Val, scope: u32) -> R<Val> {
        let Str(s) = v else { return Ok(v) };
        let src = self.h.flat(s).to_string();
        let fr = self.frames.last().expect("frame").clone();
        let unit = fr.code.unit.clone();
        let scopes = unit.scopes.borrow().clone();
        let mut fs = scope;
        let kind = loop { let x = &scopes[fs as usize]; if let SK::Func(k) = x.kind { if k != FK::Arrow { break Some(k); } } if x.up == u32::MAX { break None; } fs = x.up; };
        let can = match kind { None => (false, false, false), Some(k) => (true, k != FK::Normal, k == FK::Derived) };
        let ctx = parse::Ctx { strict: fr.code.f.strict, scope, can, in_init: kind == Some(FK::Init), trusted: false };
        let (f, scopes, info) = parse::program(&mut self.h, &src, parse::Goal::Eval, scopes, ctx).map_err(|e| self.syntax(e, "eval", &src))?;
        self.leaks(&info.leaks, &scopes, scope, fr.env)?;
        let unit = Rc::new(Unit::new(src.as_str().into(), "eval".into(), scopes, unit.module, false));
        let f = Rc::new(f);
        let code = self.compile(&unit, &f, true);
        let env = fr.env;
        let o = self.h.obj(self.p.function, Kind::Func(Box::new(Closure { code, env, home: self.home_of(fr.func), init: NIL, this: fr.this, nt: fr.nt, func: fr.cfunc(self), name: Undef, src: (0, 0) })));
        self.stack.extend([Obj(o), fr.this]);
        self.push_frame(o, fr.this, fr.nt, 0, false)?;
        self.finish_frame()
    }
    /// Variables an old-style `eval` adds to the function around it, or to the page.
    fn leaks(&mut self, names: &[Key], scopes: &[Scope], from: u32, env: E) -> R<()> {
        for &n in names {
            let (mut s, mut env) = (from, env);
            loop {
                let x = &scopes[s as usize];
                let old = x.map.get(&n).map(|&v| x.vars[v as usize].kind);
                if x.kind == SK::Global {
                    if self.lex.contains_key(&n) { let m = format!("Identifier '{}' has already been declared", self.h.key_text(n)); return Err(self.se(&m)); }
                    let g = self.global;
                    if self.own(g, n)?.is_none() && !self.define(g, n, Desc::data(Undef, ALL))? { return Err(self.te("Cannot define a global variable")); }
                    break;
                }
                if x.var_scope() && x.kind != SK::Eval || matches!(x.kind, SK::Eval) && !x.map.contains_key(&n) && x.up == u32::MAX {
                    if old.is_some_and(|o| matches!(o, VK::Let | VK::Const | VK::Class)) { let m = format!("Identifier '{}' has already been declared", self.h.key_text(n)); return Err(self.se(&m)); }
                    if let (None, Some(&w)) = (old, x.map.get(&k::with)) {
                        let at = x.vars[w as usize].at as usize;
                        let o = match self.h.envs[env.0 as usize].vars[at] { Obj(o) => o, _ => { let o = self.h.obj(NIL, Kind::Plain); self.h.envs[env.0 as usize].vars[at] = Obj(o); o } };
                        if self.h.find(o, n).is_none() { self.h.add(o, n, Undef, ALL); }
                    }
                    break;
                }
                if old.is_some_and(|o| !matches!(o, VK::Catch | VK::Var)) { let m = format!("Identifier '{}' has already been declared", self.h.key_text(n)); return Err(self.se(&m)); }
                if x.has_env() { env = self.h.envs[env.0 as usize].up; }
                s = x.up;
            }
        }
        Ok(())
    }
    pub fn home_of(&self, f: O) -> O { if let Kind::Func(c) = &self.h.o(f).kind { c.home } else { NIL } }

    // ---- between scripts ----
    /// Run every waiting promise reaction. Errors thrown by the reactions go to their promises.
    pub fn run_jobs(&mut self) -> R<()> {
        while let Some(j) = self.jobs.pop_front() {
            let r = self.job(j);
            self.tidy();
            r?;
        }
        Ok(())
    }
    /// Between tasks nothing is half done, so this is a cheap moment to collect garbage.
    pub fn tidy(&mut self) {
        if self.frames.is_empty() && self.natives == 0 { self.h.temps.clear(); if self.h.spent > self.h.limit / 2 { self.gc(); } }
    }
    pub fn gc(&mut self) {
        let mut roots: Vec<Val> = self.stack.clone();
        roots.extend_from_slice(&self.h.temps);
        roots.extend_from_slice(&self.roots);
        roots.extend_from_slice(&self.kept);
        roots.extend(self.lexv.iter().map(|x| x.0));
        roots.push(Obj(self.global));
        let p = &self.p;
        roots.extend([p.object, p.function, p.array, p.string, p.number, p.boolean, p.symbol, p.bigint, p.error, p.iterator, p.async_iterator, p.array_iter, p.map_iter, p.set_iter, p.str_iter, p.re_iter, p.gen, p.async_gen, p.gen_fn, p.async_fn, p.async_gen_fn, p.promise, p.regexp, p.date, p.map, p.set, p.weak_map, p.weak_set, p.weak_ref, p.registry, p.buffer, p.shared, p.view, p.typed, p.promise_ctor, p.array_ctor, p.values, p.array_next, p.thrower, p.regexp_ctor, p.exec, p.buffer_ctor].map(Val::from));
        roots.extend(p.errors.iter().chain(&p.typeds).map(|&o| Val::from(o)));
        roots.extend(self.unhandled.iter().chain(&self.joining).map(|&o| Obj(o)));
        roots.extend(self.fresh.map(Obj));
        roots.extend(self.finalizers.iter().flat_map(|x| [x.0, x.1]));
        let mut envs = vec![];
        for f in &self.frames { envs.push(f.env); roots.extend([f.this, f.nt, f.func.into(), f.gen.into()]); }
        envs.extend(self.tries.iter().map(|t| t.env));
        for j in &self.jobs { match j { Job::React { f, arg, cap, .. } => roots.extend([*f, *arg, (*cap).into()]), Job::Resume { g, val, .. } => roots.extend([Obj(*g), *val]), Job::Thenable { p, then, obj } => roots.extend([Obj(*p), *then, *obj]) } }
        for m in &self.modules { envs.push(m.env); roots.extend([m.ns.into(), m.promise.into(), m.meta.into(), m.err, m.gen.into()]); }
        let due = self.h.collect(roots.into_iter(), envs.into_iter());
        self.finalizers.extend(due);
    }
    #[cold]
    fn tick(&mut self) -> R<()> {
        self.ticks = 10000;
        if self.stop.load(Ordering::Relaxed) != 0 { return Err(Empty); }
        Ok(())
    }
    /// Keep runaway recursion through built-ins from exhausting the real stack.
    pub fn guard(&mut self) -> R<()> { if self.natives >= self.max_natives || self.frames.len() > 9000 { Err(self.re("Maximum call stack size exceeded")) } else { Ok(()) } }
}
