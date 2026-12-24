//! ES modules: finding them, joining their imports to each other's variables, and running them in order.

use super::ast::*;
use super::heap::{Val::*, *};
use super::parse::{self, Goal};
use super::vm::Out;
use super::{Desc, ErrT, Vm, R};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage { New, Linked, Running, Done }
#[derive(Clone, Copy, Debug)]
enum Link { Var(E, u32), Space(u32), Missing }
pub struct Mod { pub url: Rc<str>, unit: Rc<Unit>, f: Option<Rc<Func>>, info: ModInfo, deps: Vec<u32>, links: Vec<Link>, pub env: E, pub ns: O, pub meta: O, pub promise: O, pub gen: O, pub err: Val, stage: Stage, names: Option<Vec<Key>> }

impl Vm {
    /// Load, join up and start a module. The promise settles when it, and all it imports, has run.
    pub fn run_module(&mut self, src: Option<&str>, url: &str) -> R<O> {
        // The same file asked for by two script tags runs once.
        let m = match self.modules.iter().position(|m| *m.url == *url) { Some(i) => i as u32, None => self.load(url, src, "")? };
        self.start_module(m)
    }
    fn start_module(&mut self, m: u32) -> R<O> { self.link(m)?; self.evaluate(m) }
    fn load(&mut self, url: &str, src: Option<&str>, from: &str) -> R<u32> {
        let first = self.modules.len();
        let top = self.add_module(url, src, from)?;
        // Everything new needs its own imports found, which may bring in more.
        let (mut i, mut seen) = (first, first);
        while i < self.modules.len() {
            if i == seen {
                seen = self.modules.len();
                let ask: Vec<(String, String)> = self.modules[i..].iter().flat_map(|m| m.info.requests.iter().map(|n| (self.h.key_text(*n), m.url.to_string()))).collect();
                if let Some(h) = &mut self.host { h.ahead(&ask); }
            }
            let (names, from) = (self.modules[i].info.requests.clone(), self.modules[i].url.clone());
            for n in names {
                let name = self.h.key_text(n);
                match self.add_module(&name, None, &from) { Ok(d) => self.modules[i].deps.push(d), Err(e) => { self.modules.truncate(first); return Err(e); } }
            }
            i += 1;
        }
        Ok(top)
    }
    fn add_module(&mut self, name: &str, src: Option<&str>, from: &str) -> R<u32> {
        let (url, text) = match src {
            Some(s) => (name.to_string(), s.to_string()),
            None => {
                let Some(mut h) = self.host.take() else { return Err(self.te("This page can't load modules")) };
                let r = h.module(name, from);
                self.host = Some(h);
                let (url, text) = r.map_err(|e| self.te(&e))?;
                if let Some(i) = self.modules.iter().position(|m| *m.url == *url) { return Ok(i as u32); }
                match text { Some(t) => (url, t), None => return Err(self.te(&format!("Failed to fetch module {name}"))) }
            }
        };
        let id = self.modules.len() as u32;
        let ctx = parse::Ctx { strict: true, scope: 0, can: (false, false, false), in_init: false, trusted: false };
        let json = url.split(['?', '#']).next().unwrap_or("").ends_with(".json");
        let text = if json { format!("export default {text}") } else { text };
        let (f, scopes, info) = parse::program(&mut self.h, &text, Goal::Module, vec![], ctx).map_err(|e| self.syntax(e, &url, &text))?;
        let unit = Rc::new(Unit::new(text.as_str().into(), url.as_str().into(), scopes, Some(id), false));
        self.modules.push(Mod { url: url.as_str().into(), unit, f: Some(Rc::new(f)), info, deps: vec![], links: vec![], env: E(0), ns: NIL, meta: NIL, promise: NIL, gen: NIL, err: Empty, stage: Stage::New, names: None });
        Ok(id)
    }
    /// Join imports to exports, and set up functions so that modules that import each other can call across.
    fn link(&mut self, top: u32) -> R<()> {
        let mut order = vec![];
        let mut stack = vec![top];
        while let Some(m) = stack.pop() { if self.modules[m as usize].stage == Stage::New && !order.contains(&m) { order.push(m); stack.extend(&self.modules[m as usize].deps); } }
        for &m in &order {
            let n = self.modules[m as usize].unit.scopes.borrow()[0].nenv as usize;
            self.modules[m as usize].env = self.h.env(E(0), n);
        }
        for &m in &order {
            let imports = self.modules[m as usize].info.imports.clone();
            for (i, (r, name, local)) in imports.into_iter().enumerate() {
                let dep = self.modules[m as usize].deps[r as usize];
                let l = match name { None => Link::Space(dep), Some(n) => match self.find_export(dep, n, &mut vec![]) { Link::Missing => { let (a, b) = (self.h.key_text(n), self.modules[dep as usize].url.clone()); return Err(self.se(&format!("The requested module '{b}' does not provide an export named '{a}'"))); } l => l } };
                self.modules[m as usize].links.push(l);
                let u = self.modules[m as usize].unit.clone();
                let mut sc = u.scopes.borrow_mut();
                if let Some(&v) = sc[0].map.get(&local) { sc[0].vars[v as usize].at = i as u32; }
            }
            for (_, r, n) in self.modules[m as usize].info.again.clone() { if let Some(n) = n { let dep = self.modules[m as usize].deps[r as usize]; if let Link::Missing = self.find_export(dep, n, &mut vec![]) { let a = self.h.key_text(n); return Err(self.se(&format!("The requested module does not provide an export named '{a}'"))); } } }
        }
        for &m in &order {
            let (unit, f, env) = { let x = &mut self.modules[m as usize]; (x.unit.clone(), x.f.take(), x.env) };
            let Some(f) = f else { continue };
            let code = self.compile(&unit, &f, false);
            let o = self.h.obj(self.p.function, Kind::Func(Box::new(Closure { code, env, home: NIL, init: NIL, this: Undef, nt: Undef, func: NIL, name: Undef, src: (0, 0) })));
            let p = self.promise();
            let g = self.h.obj(NIL, Kind::Gen(Box::new(Gen { saved: None, running: true, done: false, promise: p, queue: Default::default(), started: false })));
            self.modules[m as usize].gen = g;
            self.stack.extend([Obj(o), Undef]);
            self.push_frame(o, Undef, Undef, 0, false)?;
            if let Out::Start(s) = self.run(None)? { if let Kind::Gen(x) = &mut self.h.m(g).kind { x.saved = Some(s); } }
            self.modules[m as usize].stage = Stage::Linked;
        }
        Ok(())
    }
    fn find_export(&mut self, m: u32, name: Key, seen: &mut Vec<(u32, Key)>) -> Link {
        if seen.contains(&(m, name)) { return Link::Missing; }
        seen.push((m, name));
        let x = &self.modules[m as usize];
        if let Some(&(_, local)) = x.info.exports.iter().find(|e| e.0 == name) {
            let sc = x.unit.scopes.borrow();
            let Some(&i) = sc[0].map.get(&local) else { return Link::Missing };
            let v = &sc[0].vars[i as usize];
            if v.kind == VK::Import {
                let Some(&(r, from, _)) = x.info.imports.iter().find(|i| i.2 == local) else { return Link::Missing };
                let dep = x.deps[r as usize];
                drop(sc);
                return match from { None => Link::Space(dep), Some(n) => self.find_export(dep, n, seen) };
            }
            return Link::Var(x.env, v.at);
        }
        if let Some(&(_, r, from)) = x.info.again.iter().find(|e| e.0 == name) { let dep = x.deps[r as usize]; return match from { None => Link::Space(dep), Some(n) => self.find_export(dep, n, seen) }; }
        if name == k::default { return Link::Missing; }
        let stars: Vec<u32> = x.info.stars.iter().map(|&r| x.deps[r as usize]).collect();
        let mut got = Link::Missing;
        for d in stars {
            match (self.find_export(d, name, seen), got) { (Link::Missing, _) => {} (l, Link::Missing) => got = l, (Link::Var(a, b), Link::Var(c, d)) if a == c && b == d => {} (Link::Space(a), Link::Space(b)) if a == b => {} _ => return Link::Missing }
        }
        got
    }
    /// Run a module after the ones it needs. Returns a promise for its end.
    fn evaluate(&mut self, m: u32) -> R<O> {
        if self.modules[m as usize].promise != NIL { return Ok(self.modules[m as usize].promise); }
        let p = self.promise();
        self.modules[m as usize].promise = p;
        self.modules[m as usize].stage = Stage::Running;
        let mut waits = vec![];
        for d in self.modules[m as usize].deps.clone() {
            if self.modules[d as usize].stage == Stage::Running { continue; } // a cycle, or one waiting on a top-level await
            let q = self.evaluate(d)?;
            match &self.h.o(q).kind { Kind::Promise(x) if x.st == Pst::Failed => { let e = x.val; self.then(q, Undef, Undef, NIL); self.reject(p, e); self.modules[m as usize].stage = Stage::Done; return Ok(p); } Kind::Promise(x) if x.st == Pst::Pending => waits.push(q), _ => {} }
        }
        for d in self.modules[m as usize].deps.clone() { let q = self.modules[d as usize].promise; if q != NIL && self.modules[d as usize].stage == Stage::Running && !self.reaches(d, m) && !waits.contains(&q) { waits.push(q); } }
        if waits.is_empty() { self.body(m)?; return Ok(p); }
        let left = self.h.obj(NIL, Kind::Pair(Num(waits.len() as f64), Num(m as f64)));
        let ok = self.native_fn("", 0, |vm, a| { let Obj(l) = vm.data(a, 0) else { return Ok(Undef) }; if let Kind::Pair(Num(n), Num(m)) = vm.h.o(l).kind { vm.h.m(l).kind = Kind::Pair(Num(n - 1.0), Num(m)); if n == 1.0 { vm.body(m as u32)?; } } Ok(Undef) }, 0, vec![Obj(left)]);
        let bad = self.native_fn("", 1, |vm, a| { if let Obj(p) = vm.data(a, 0) { let e = vm.arg(a, 0); vm.reject(p, e); } Ok(Undef) }, 0, vec![Obj(p)]);
        for q in waits { self.then(q, Obj(ok), Obj(bad), NIL); }
        Ok(p)
    }
    fn reaches(&self, from: u32, to: u32) -> bool { let (mut seen, mut stack) = (vec![], vec![from]); while let Some(x) = stack.pop() { if x == to { return true; } if !seen.contains(&x) { seen.push(x); stack.extend(&self.modules[x as usize].deps); } } false }
    fn body(&mut self, m: u32) -> R<()> {
        let (g, p) = (self.modules[m as usize].gen, self.modules[m as usize].promise);
        if let Kind::Gen(x) = &mut self.h.m(g).kind { x.promise = p; }
        let r = self.resume(g, 0, Undef);
        if matches!(r, Err(Empty)) { return Err(Empty); }
        self.after(g, r)?;
        if let Kind::Promise(x) = &self.h.o(p).kind { if x.st != Pst::Pending { self.modules[m as usize].stage = Stage::Done; } }
        Ok(())
    }
    pub fn import_value(&mut self, m: u32, i: u32) -> R<Val> {
        match self.modules[m as usize].links[i as usize] {
            Link::Var(e, i) => { let v = self.h.envs[e.0 as usize].vars[i as usize]; if v == Empty { return Err(self.error(ErrT::Reference, "Cannot access an imported variable before initialization")); } Ok(v) }
            Link::Space(d) => self.namespace(d).map(Obj),
            Link::Missing => Ok(Undef),
        }
    }
    pub fn export_names(&mut self, m: u32) -> Vec<Key> {
        if let Some(n) = &self.modules[m as usize].names { return n.clone(); }
        let mut out = vec![];
        self.gather(m, &mut out, &mut vec![]);
        out.retain(|&n| !matches!(self.find_export(m, n, &mut vec![]), Link::Missing));
        out.sort_by_cached_key(|&n| self.h.key_text(n).encode_utf16().collect::<Vec<_>>());
        out.dedup();
        self.modules[m as usize].names = Some(out.clone());
        out
    }
    fn gather(&self, m: u32, out: &mut Vec<Key>, seen: &mut Vec<u32>) {
        if seen.contains(&m) { return; }
        seen.push(m);
        let x = &self.modules[m as usize];
        out.extend(x.info.exports.iter().map(|e| e.0).chain(x.info.again.iter().map(|e| e.0)));
        for &r in &x.info.stars { let mut v = vec![]; self.gather(x.deps[r as usize], &mut v, seen); out.extend(v.into_iter().filter(|&n| n != k::default)); }
    }
    pub fn export(&mut self, m: u32, name: Key) -> Option<Val> {
        if !self.export_names(m).contains(&name) { return None; }
        match self.find_export(m, name, &mut vec![]) { Link::Var(e, i) => Some(self.h.envs[e.0 as usize].vars[i as usize]), Link::Space(d) => self.namespace(d).ok().map(Obj), Link::Missing => None }
    }
    pub fn namespace(&mut self, m: u32) -> R<O> {
        if self.modules[m as usize].ns != NIL { return Ok(self.modules[m as usize].ns); }
        let o = self.h.obj(NIL, Kind::Module(m));
        let t = self.h.str("Module");
        self.h.add(o, k::toStringTag, t, 0);
        self.h.to_dict(o);
        self.h.m(o).ext = false;
        self.modules[m as usize].ns = o;
        Ok(o)
    }
    pub fn import_meta(&mut self, m: u32) -> R<Val> {
        if self.modules[m as usize].meta == NIL { let o = self.h.obj(NIL, Kind::Plain); let u = self.modules[m as usize].url.clone(); let u = self.h.str(&u); self.define(o, k::url, Desc::data(u, ALL))?; self.modules[m as usize].meta = o; }
        Ok(Obj(self.modules[m as usize].meta))
    }
    /// `import(...)`: always answers with a promise.
    pub fn import_call(&mut self, name: Val, _opts: Val, from: &str) -> R<Val> {
        let p = self.promise();
        let r = (|| { let n = self.to_string(name)?; let m = self.load(&n, None, from)?; let q = self.start_module(m)?; Ok((m, q)) })();
        match r {
            Err(Empty) => return Err(Empty),
            Err(e) => self.reject(p, e),
            Ok((m, q)) => { let ok = self.native_fn("", 0, |vm, a| { let Num(m) = vm.data(a, 0) else { return Ok(Undef) }; vm.namespace(m as u32).map(Obj) }, 0, vec![Num(m as f64)]); self.then(q, Obj(ok), Undef, p); }
        }
        Ok(Obj(p))
    }
}
