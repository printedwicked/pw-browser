//! Promises, generators and async functions: everything that finishes later.

use super::heap::{Val::*, *};
use super::vm::Out;
use super::{Job, Vm, R};

impl Vm {
    pub fn new_promise(&mut self, proto: O) -> O { self.h.obj(proto, Kind::Promise(Box::new(Prom { st: Pst::Pending, val: Undef, then: vec![], handled: false }))) }
    pub fn promise(&mut self) -> O { self.new_promise(self.p.promise) }
    fn prom(&mut self, p: O) -> &mut Prom { match &mut self.h.m(p).kind { Kind::Promise(x) => x, _ => unreachable!("a promise") } }
    fn settle(&mut self, p: O, st: Pst, v: Val) {
        let x = self.prom(p);
        if x.st != Pst::Pending { return; }
        x.st = st;
        x.val = v;
        let then = std::mem::take(&mut x.then);
        if st == Pst::Failed && !x.handled { self.unhandled.push(p); }
        for t in then { self.react(t, st == Pst::Failed, v); }
    }
    fn react(&mut self, t: (Val, Val, O), fail: bool, v: Val) {
        self.jobs.push_back(match t { (Obj(g), Empty, _) => Job::Resume { g, val: v, fail }, (a, b, cap) => Job::React { f: if fail { b } else { a }, arg: v, cap, fail } });
    }
    pub fn reject(&mut self, p: O, v: Val) { self.settle(p, Pst::Failed, v); }
    /// Settle with a value, or follow it if it is a promise too.
    pub fn resolve(&mut self, p: O, v: Val) {
        let Obj(o) = v else { return self.settle(p, Pst::Done, v) };
        if o == p { let e = self.te("Chaining cycle detected for promise #<Promise>"); return self.reject(p, e); }
        match self.get(o, k::then) {
            Err(e) => self.reject(p, e),
            Ok(f) if self.callable(f) => self.jobs.push_back(Job::Thenable { p, then: f, obj: v }),
            Ok(_) => self.settle(p, Pst::Done, v),
        }
    }
    /// The pair of functions handed to `new Promise(...)`. Only the first call of either counts.
    pub fn resolvers(&mut self, p: O) -> (Val, Val) {
        let once = Obj(self.h.obj(NIL, Kind::Pair(Bool(false), Undef)));
        let f = |vm: &mut Vm, a: A| {
            let (Obj(p), Obj(once)) = (vm.data(a, 0), vm.data(a, 1)) else { return Ok(Undef) };
            if let Kind::Pair(Bool(true), _) = vm.h.o(once).kind { return Ok(Undef); }
            vm.h.m(once).kind = Kind::Pair(Bool(true), Undef);
            let v = vm.arg(a, 0);
            if vm.magic(a) == 1 { vm.reject(p, v) } else { vm.resolve(p, v) }
            Ok(Undef)
        };
        let a = self.native_fn("", 1, f, 0, vec![Obj(p), once]);
        let b = self.native_fn("", 1, f, 1, vec![Obj(p), once]);
        (Obj(a), Obj(b))
    }
    /// `Promise.resolve(v)` for a given constructor.
    pub fn promise_resolve(&mut self, c: Val, v: Val) -> R<O> {
        if let Obj(o) = v { if let Kind::Promise(_) = self.h.o(o).kind { if self.get(o, k::constructor)? == c { return Ok(o); } } }
        if c == Obj(self.p.promise_ctor) { let p = self.promise(); self.resolve(p, v); return Ok(p); }
        let (p, a, _) = self.capability(c)?;
        self.call(a, Undef, &[v])?;
        self.to_obj(p)
    }
    /// A promise made by any constructor, with the functions that settle it.
    pub fn capability(&mut self, c: Val) -> R<(Val, Val, Val)> {
        if c == Obj(self.p.promise_ctor) { let p = self.promise(); let (a, b) = self.resolvers(p); return Ok((Obj(p), a, b)); }
        if !self.is_ctor(c) { return Err(self.te("Promise resolve or reject function is not callable")); }
        let hold = self.h.obj(NIL, Kind::Pair(Undef, Undef));
        let ex = self.native_fn("", 2, |vm, a| {
            let Obj(h) = vm.data(a, 0) else { return Ok(Undef) };
            if !matches!(vm.h.o(h).kind, Kind::Pair(Undef, Undef)) { return Err(vm.te("Promise executor has already been invoked with non-undefined arguments")); }
            vm.h.m(h).kind = Kind::Pair(vm.arg(a, 0), vm.arg(a, 1));
            Ok(Undef)
        }, 0, vec![Obj(hold)]);
        let p = self.construct(c, &[Obj(ex)], c)?;
        let (a, b) = self.pair(Obj(hold));
        if !self.callable(a) || !self.callable(b) { return Err(self.te("Promise resolve or reject function is not callable")); }
        Ok((p, a, b))
    }
    pub fn then(&mut self, p: O, a: Val, b: Val, cap: O) {
        let x = self.prom(p);
        let was = std::mem::replace(&mut x.handled, true);
        let (st, v) = (x.st, x.val);
        if st == Pst::Pending { x.then.push((a, b, cap)); return; }
        if st == Pst::Failed && !was { self.unhandled.retain(|u| *u != p); }
        self.react((a, b, cap), st == Pst::Failed, v);
    }
    pub fn job(&mut self, j: Job) -> R<()> {
        match j {
            Job::React { f, arg, cap, fail } => {
                let r = if self.callable(f) { self.call(f, Undef, &[arg]) } else if fail { Err(arg) } else { Ok(arg) };
                if let Err(Empty) = r { return Err(Empty); }
                if cap == NIL { return Ok(()); }
                if let Kind::Promise(_) = self.h.o(cap).kind { match r { Ok(v) => self.resolve(cap, v), Err(e) => self.reject(cap, e) } } else {
                    let (a, b) = self.pair(Obj(cap));
                    match match r { Ok(v) => self.call(a, Undef, &[v]), Err(e) => self.call(b, Undef, &[e]) } { Err(Empty) => return Err(Empty), _ => {} }
                }
            }
            Job::Thenable { p, then, obj } => { let (a, b) = self.resolvers(p); match self.call(then, obj, &[a, b]) { Err(Empty) => return Err(Empty), Err(e) => { self.call(b, Undef, &[e])?; } Ok(_) => {} } }
            Job::Resume { g, val, fail } => return self.wake(g, val, fail),
        }
        Ok(())
    }

    // ---- generators ----
    /// Call a generator or async function: runs up to its first pause.
    pub fn start_gen(&mut self, f: O, this: Val, n: usize) -> R<Val> {
        let Kind::Func(c) = &self.h.o(f).kind else { return Ok(Undef) };
        let (is_async, is_gen) = (c.code.f.is_async, c.code.f.is_gen);
        let base = self.stack.len() - n - 2;
        if is_async && !is_gen {
            let p = self.promise();
            let g = self.h.obj(NIL, Kind::Gen(Box::new(Gen { saved: None, running: true, done: false, promise: p, queue: Default::default(), started: true })));
            self.push_frame(f, this, Undef, n, false)?;
            if let Some(fr) = self.frames.last_mut() { fr.gen = g; }
            let r = self.guard().and_then(|_| self.run(None));
            if matches!(r, Err(Empty)) { return Err(Empty); }
            self.after(g, r)?;
            self.stack.truncate(base);
            return Ok(Obj(p));
        }
        self.push_frame(f, this, Undef, n, false)?;
        let out = self.run(None)?;
        let proto = self.proto_from(Obj(f), if is_async { self.p.async_gen } else { self.p.gen })?;
        let g = self.h.obj(proto, Kind::Gen(Box::new(Gen { saved: None, running: false, done: false, promise: NIL, queue: Default::default(), started: false })));
        if let (Out::Start(s), Kind::Gen(x)) = (out, &mut self.h.m(g).kind) { x.saved = Some(s); }
        self.stack.truncate(base);
        Ok(Obj(g))
    }
    fn gen(&mut self, g: O) -> &mut Gen { match &mut self.h.m(g).kind { Kind::Gen(x) => x, _ => unreachable!("a generator") } }
    pub fn iter_result(&mut self, v: Val, done: bool) -> Val { let o = self.new_obj(); self.h.add(o, k::value, v, ALL); self.h.add(o, k::done, Bool(done), ALL); Obj(o) }
    /// `next`, `throw` and `return` of an ordinary generator.
    pub fn gen_step(&mut self, g: O, mode: u8, v: Val) -> R<Val> {
        let x = self.gen(g);
        if x.running { return Err(self.te("Generator is already running")); }
        if !x.started && mode != 0 { x.done = true; x.saved = None; }
        if x.done { return match mode { 0 => Ok(self.iter_result(Undef, true)), 1 => Err(v), _ => Ok(self.iter_result(v, true)) }; }
        x.running = true;
        let r = self.resume(g, mode, v);
        let x = self.gen(g);
        x.running = false;
        match r {
            Ok(Out::Yield(v, s)) => { x.saved = Some(s); Ok(self.iter_result(v, false)) }
            Ok(Out::Raw(v, s)) => { x.saved = Some(s); Ok(v) }
            Ok(Out::Ret(v)) => { x.done = true; Ok(self.iter_result(v, true)) }
            Ok(_) => Ok(Undef),
            Err(e) => { self.gen(g).done = true; Err(e) }
        }
    }
    /// An awaited promise settled.
    fn wake(&mut self, g: O, v: Val, fail: bool) -> R<()> {
        if self.gen(g).saved.is_none() { // an async generator asked to return something it had to wait for
            self.gen(g).running = false;
            self.reply(g, if fail { Err(v) } else { Ok((v, true)) });
            return self.drain(g);
        }
        let r = self.resume(g, fail as u8, v);
        if matches!(r, Err(Empty)) { return Err(Empty); }
        self.after(g, r)
    }
    /// Wait for `v`, then carry on with `g`.
    fn wait(&mut self, g: O, v: Val) -> R<()> {
        match self.promise_resolve(Obj(self.p.promise_ctor), v) { Ok(p) => { self.then(p, Obj(g), Empty, NIL); Ok(()) } Err(e) => { self.jobs.push_back(Job::Resume { g, val: e, fail: true }); Ok(()) } }
    }
    pub fn after(&mut self, g: O, r: R<Out>) -> R<()> {
        let p = self.gen(g).promise;
        match r {
            Ok(Out::Await(v, s)) => { self.gen(g).saved = Some(s); self.wait(g, v) }
            _ if p != NIL => { self.gen(g).done = true; match r { Ok(Out::Ret(v)) => self.resolve(p, v), Err(e) => self.reject(p, e), Ok(Out::Start(s)) => self.gen(g).saved = Some(s), _ => {} } Ok(()) }
            Ok(Out::Yield(v, s) | Out::Raw(v, s)) => { let x = self.gen(g); x.saved = Some(s); x.running = false; self.reply(g, Ok((v, false))); self.drain(g) }
            Ok(Out::Ret(v)) => { let x = self.gen(g); x.done = true; x.running = false; self.reply(g, Ok((v, true))); self.drain(g) }
            Err(e) => { let x = self.gen(g); x.done = true; x.running = false; self.reply(g, Err(e)); self.drain(g) }
            Ok(Out::Start(_)) => Ok(()),
        }
    }
    fn reply(&mut self, g: O, r: Result<(Val, bool), Val>) {
        let Some((_, _, p)) = self.gen(g).queue.pop_front() else { return };
        match r { Ok((v, d)) => { let r = self.iter_result(v, d); self.resolve(p, r) } Err(e) => self.reject(p, e) }
    }
    pub fn async_gen_step(&mut self, a: A, mode: u8) -> R<Val> {
        let p = self.promise();
        let g = match a.this { Obj(o) if matches!(&self.h.o(o).kind, Kind::Gen(x) if x.promise == NIL && matches!(&x.saved, Some(s) if s.frame.code.f.is_async) || matches!(&self.h.o(o).kind, Kind::Gen(x) if x.promise == NIL) && self.in_chain(o, self.p.async_gen)) => o, _ => { let e = self.te("not an async generator"); self.reject(p, e); return Ok(Obj(p)); } };
        let v = self.arg(a, 0);
        self.gen(g).queue.push_back((mode, v, p));
        self.drain(g)?;
        Ok(Obj(p))
    }
    pub fn in_chain(&self, o: O, p: O) -> bool { let mut x = self.h.o(o).proto; while x != NIL { if x == p { return true; } x = self.h.o(x).proto; } false }
    /// Serve the requests waiting on an async generator, in order.
    fn drain(&mut self, g: O) -> R<()> {
        while !self.gen(g).running {
            let x = self.gen(g);
            let Some(&(mode, v, _)) = x.queue.front() else { break };
            if !x.started && mode != 0 { x.done = true; x.saved = None; }
            if x.done {
                match mode { 0 => self.reply(g, Ok((Undef, true))), 1 => self.reply(g, Err(v)), _ => { x.running = true; x.saved = None; match self.promise_resolve(Obj(self.p.promise_ctor), v) { Ok(p) => self.then(p, Obj(g), Empty, NIL), Err(e) => { self.gen(g).running = false; self.reply(g, Err(e)); } } } }
                continue;
            }
            x.running = true;
            let r = self.resume(g, mode, v);
            if matches!(r, Err(Empty)) { return Err(Empty); }
            self.after(g, r)?;
        }
        Ok(())
    }
    /// Let `for await` walk an ordinary iterator.
    pub fn async_from_sync(&mut self, it: Val, next: Val) -> R<(Val, Val)> {
        let f = |vm: &mut Vm, a: A| {
            let (it, mode) = (vm.data(a, 0), vm.magic(a));
            let p = vm.promise();
            let v = vm.arg(a, 0);
            let r = (|| {
                let f = match mode { 0 => vm.data(a, 1), 1 => vm.method(it, k::throw)?, _ => vm.method(it, k::return_)? };
                if f == Undef {
                    if mode == 2 { return Ok(None); }
                    let r = vm.method(it, k::return_)?;
                    if r != Undef { vm.call(r, it, &[])?; }
                    return Err(vm.te("The iterator does not provide a 'throw' method"));
                }
                let r = if a.n > 0 { vm.call(f, it, &[v])? } else { vm.call(f, it, &[])? };
                let Obj(o) = r else { return Err(vm.te("iterator result is not an object")) };
                let d = vm.get(o, k::done)?;
                let d = vm.truthy(d);
                let x = vm.get(o, k::value)?;
                match vm.promise_resolve(Obj(vm.p.promise_ctor), x) { Ok(p) => Ok(Some((p, d))), Err(e) => Err(if d || mode == 2 { e } else { vm.close_iter(it, e) }) }
            })();
            match r {
                Err(e) => vm.reject(p, e),
                Ok(None) => { let r = vm.iter_result(v, true); vm.resolve(p, r) }
                Ok(Some((q, d))) => {
                    let ok = vm.native_fn("", 1, |vm, a| { let v = vm.arg(a, 0); let d = vm.data(a, 0) == Bool(true); Ok(vm.iter_result(v, d)) }, 0, vec![Bool(d)]);
                    let bad = if d || mode == 2 { Undef } else { Obj(vm.native_fn("", 1, |vm, a| { let e = vm.arg(a, 0); let it = vm.data(a, 0); Err(vm.close_iter(it, e)) }, 0, vec![it])) };
                    vm.then(q, Obj(ok), bad, p);
                }
            }
            Ok(Obj(p))
        };
        let o = self.h.obj(self.p.async_iterator, Kind::Plain);
        let n = self.native_fn("next", 1, f, 0, vec![it, next]);
        let t = self.native_fn("throw", 1, f, 1, vec![it]);
        let r = self.native_fn("return", 1, f, 2, vec![it]);
        for (key, f) in [(k::next, n), (k::throw, t), (k::return_, r)] { self.h.add(o, key, Obj(f), HID); }
        Ok((Obj(o), Obj(n)))
    }
}
