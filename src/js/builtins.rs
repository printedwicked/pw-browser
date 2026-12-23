//! The built-in objects: Object, Function, Array, Number, Math, Map, JSON, Reflect and the rest.


use super::heap::{Val::*, *};
use super::{num, Desc, ErrT, Vm, R};

pub const FAST_NEXT: i32 = 7777;
pub type F = NativeFn;

fn undef(_: &mut Vm, _: A) -> R<Val> { Ok(Undef) }

impl Vm {
    pub fn native_fn(&mut self, name: &str, len: u32, f: F, magic: i32, data: Vec<Val>) -> O {
        let o = self.h.obj(self.p.function, Kind::Native(Box::new(Native { f, ctor: false, data, magic })));
        let n = self.h.str(name);
        self.h.add(o, k::length, Num(len as f64), CF);
        self.h.add(o, k::name, n, CF);
        o
    }
    pub fn key(&mut self, n: &str) -> Key { match n.strip_prefix("@@") { Some(s) => match s { "iterator" => k::iterator, "asyncIterator" => k::asyncIterator, "toStringTag" => k::toStringTag, "hasInstance" => k::hasInstance, "toPrimitive" => k::toPrimitive, "match" => k::match_, "matchAll" => k::matchAll, "replace" => k::replace, "search" => k::search, "split" => k::split, _ => k::species }, None => self.h.atom(n) } }
    pub fn fns(&mut self, o: O, list: &[(&str, u32, F, i32)]) {
        for &(n, len, f, m) in list {
            let key = self.key(n);
            let label = if n.starts_with("@@") { format!("[Symbol.{}]", &n[2..]) } else { n.to_string() };
            let v = self.native_fn(&label, len, f, m, vec![]);
            self.h.add(o, key, Obj(v), HID);
        }
    }
    pub fn getter(&mut self, o: O, n: &str, get: F, set: Option<F>, magic: i32) {
        let key = self.key(n);
        let label = if n.starts_with("@@") { format!("[Symbol.{}]", &n[2..]) } else { n.to_string() };
        let g = self.native_fn(&format!("get {label}"), 0, get, magic, vec![]);
        let s = set.map_or(Undef, |s| Obj(self.native_fn(&format!("set {label}"), 1, s, magic, vec![])));
        let p = self.h.obj(NIL, Kind::Pair(Obj(g), s));
        self.h.add(o, key, Obj(p), ACC | CF);
    }
    pub fn tag(&mut self, o: O, t: &str) { let v = self.h.str(t); self.h.add(o, k::toStringTag, v, CF); }
    /// A constructor, its prototype object, and its place in the global scope.
    pub fn ctor(&mut self, name: &str, len: u32, f: F, proto: O, magic: i32) -> O {
        let o = self.native_fn(name, len, f, magic, vec![]);
        if let Kind::Native(n) = &mut self.h.m(o).kind { n.ctor = true; }
        self.h.add(o, k::prototype, Obj(proto), 0);
        self.h.add(proto, k::constructor, Obj(o), HID);
        let key = self.h.atom(name);
        self.h.add(self.global, key, Obj(o), HID);
        o
    }
    fn plain(&mut self) -> O { self.h.obj(self.p.object, Kind::Plain) }
    pub fn eval_fn(&self) -> Val { self.eval }

    pub fn setup(&mut self) {
        let object = self.h.obj(NIL, Kind::Plain);
        self.p.object = object;
        let function = self.h.obj(object, Kind::Native(Box::new(Native { f: undef, ctor: false, data: vec![], magic: 0 })));
        self.p.function = function;
        self.h.add(function, k::length, Num(0.0), CF);
        let e = Str(self.h.atoms[0].s);
        self.h.add(function, k::name, e, CF);
        self.global = self.plain();
        let g = self.global;
        self.h.to_dict(g);
        self.h.add(g, k::global, Obj(g), HID);
        for (n, v) in [("undefined", Undef), ("NaN", Num(f64::NAN)), ("Infinity", Num(f64::INFINITY))] { let key = self.h.atom(n); self.h.add(g, key, v, 0); }

        let c = self.ctor("Object", 1, object_ctor, object, 0);
        self.fns(c, &[
            ("assign", 2, assign, 0), ("create", 2, create, 0), ("defineProperty", 3, define_property, 0), ("defineProperties", 2, |v, a| { let Obj(o) = v.arg(a, 0) else { return Err(v.te("Object.defineProperties called on non-object")) }; let d = v.arg(a, 1); v.define_all(o, d)?; Ok(Obj(o)) }, 0),
            ("entries", 1, entries, 2), ("keys", 1, entries, 0), ("values", 1, entries, 1), ("freeze", 1, |v, a| { if let Obj(o) = v.arg(a, 0) { if !v.freeze(o, true)? { return Err(v.te("Cannot freeze")); } } Ok(v.arg(a, 0)) }, 0),
            ("seal", 1, |v, a| { if let Obj(o) = v.arg(a, 0) { if !v.freeze(o, false)? { return Err(v.te("Cannot seal")); } } Ok(v.arg(a, 0)) }, 0),
            ("preventExtensions", 1, |v, a| { if let Obj(o) = v.arg(a, 0) { if !v.prevent_ext(o)? { return Err(v.te("Cannot prevent extensions")); } } Ok(v.arg(a, 0)) }, 0),
            ("isExtensible", 1, |v, a| Ok(Bool(match v.arg(a, 0) { Obj(o) => v.extensible(o)?, _ => false })), 0), ("isFrozen", 1, is_frozen, 1), ("isSealed", 1, is_frozen, 0),
            ("fromEntries", 1, from_entries, 0),
            ("getOwnPropertyDescriptor", 2, |v, a| { let x = v.arg(a, 0); let o = v.to_obj(x)?; let key = v.arg(a, 1); let key = v.to_key(key)?; v.own_desc(o, key) }, 0),
            ("getOwnPropertyDescriptors", 1, |v, a| { let x = v.arg(a, 0); let o = v.to_obj(x)?; let r = v.new_obj(); for key in v.keys(o)? { let d = v.own_desc(o, key)?; if d != Undef { v.create(r, key, d)?; } } Ok(Obj(r)) }, 0),
            ("getOwnPropertyNames", 1, own_names, 0), ("getOwnPropertySymbols", 1, own_names, 1),
            ("getPrototypeOf", 1, |v, a| { let x = v.arg(a, 0); let o = v.to_obj(x)?; v.proto_of(o).map(Val::from) }, 0),
            ("setPrototypeOf", 2, |v, a| { let (x, p) = (v.arg(a, 0), v.arg(a, 1)); if x.nullish() { return Err(v.te("Object.setPrototypeOf called on null or undefined")); } if !matches!(p, Obj(_) | Null) { return Err(v.te("Object prototype may only be an Object or null")); } if let Obj(o) = x { if !v.set_proto(o, p.obj().unwrap_or(NIL))? { return Err(v.te("Cannot set prototype of this object")); } } Ok(x) }, 0),
            ("is", 2, |v, a| { let (x, y) = (v.arg(a, 0), v.arg(a, 1)); Ok(Bool(v.same(x, y))) }, 0),
            ("hasOwn", 2, |v, a| { let x = v.arg(a, 0); let o = v.to_obj(x)?; let key = v.arg(a, 1); let key = v.to_key(key)?; Ok(Bool(v.own(o, key)?.is_some())) }, 0),
        ]);
        self.fns(object, &[
            ("hasOwnProperty", 1, |v, a| { let key = v.arg(a, 0); let key = v.to_key(key)?; let o = v.to_obj(a.this)?; Ok(Bool(v.own(o, key)?.is_some())) }, 0),
            ("isPrototypeOf", 1, |v, a| { let Obj(x) = v.arg(a, 0) else { return Ok(Bool(false)) }; let o = v.to_obj(a.this)?; let mut p = v.proto_of(x)?; while p != NIL { if p == o { return Ok(Bool(true)); } p = v.proto_of(p)?; } Ok(Bool(false)) }, 0),
            ("propertyIsEnumerable", 1, |v, a| { let key = v.arg(a, 0); let key = v.to_key(key)?; let o = v.to_obj(a.this)?; Ok(Bool(v.own(o, key)?.is_some_and(|x| x.1 & EN != 0))) }, 0),
            ("toLocaleString", 0, |v, a| v.invoke(a.this, k::toString, &[]), 0), ("toString", 0, object_string, 0), ("valueOf", 0, |v, a| v.to_obj(a.this).map(Obj), 0),
            ("__defineGetter__", 2, legacy_define, 0), ("__defineSetter__", 2, legacy_define, 1), ("__lookupGetter__", 1, legacy_lookup, 0), ("__lookupSetter__", 1, legacy_lookup, 1),
        ]);
        self.getter(object, "__proto__", |v, a| { let o = v.to_obj(a.this)?; v.proto_of(o).map(Val::from) }, Some(|v, a| { if a.this.nullish() { return Err(v.te("Object.prototype.__proto__ called on null or undefined")); } if let (Obj(o), p @ (Obj(_) | Null)) = (a.this, v.arg(a, 0)) { if !v.set_proto(o, p.obj().unwrap_or(NIL))? { return Err(v.te("Cannot set prototype: it would make a cycle or the object is fixed")); } } Ok(Undef) }), 0);

        self.ctor("Function", 1, make_function, function, 0);
        self.fns(function, &[("apply", 2, |v, a| { let f = a.this; if !v.callable(f) { return Err(v.te("Function.prototype.apply was called on a value that is not a function")); } let x = v.arg(a, 1); let list = if x.nullish() { vec![] } else { v.list(x)? }; let t = v.arg(a, 0); v.call(f, t, &list) }, 0),
            ("call", 1, |v, a| { if !v.callable(a.this) { return Err(v.te("Function.prototype.call was called on a value that is not a function")); } let mut l = v.args(a); let t = if l.is_empty() { Undef } else { l.remove(0) }; v.call(a.this, t, &l) }, 0), ("bind", 1, bind, 0), ("toString", 0, function_string, 0)]);
        let hi = self.native_fn("[Symbol.hasInstance]", 1, |v, a| { let x = v.arg(a, 0); match a.this { Obj(o) => v.ordinary_instance(o, x).map(Bool), _ => Ok(Bool(false)) } }, 0, vec![]);
        self.h.add(function, k::hasInstance, Obj(hi), 0);
        self.default_has = Obj(hi);
        let thrower = self.native_fn("", 0, |v, _| Err(v.te("'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them")), 0, vec![]);
        for key in [k::length, k::name] { if let Some((i, _)) = self.h.find(thrower, key) { self.h.set_flags(thrower, i, 0); } }
        self.h.m(thrower).ext = false;
        self.p.thrower = thrower;
        for key in [k::arguments, k::caller] { let p = self.h.obj(NIL, Kind::Pair(Obj(thrower), Obj(thrower))); self.h.add(function, key, Obj(p), ACC | CF); }

        // Errors
        let error = self.plain();
        self.p.error = error;
        let ec = self.ctor("Error", 1, error_ctor, error, -1);
        self.fns(ec, &[("captureStackTrace", 2, |v, a| { let Obj(o) = v.arg(a, 0) else { return Err(v.te("Invalid object passed to captureStackTrace")) }; let e = v.error(ErrT::Type, ""); let s = match e { Obj(e) => v.get(e, k::stack)?, _ => Undef }; let s = v.to_string(s)?; let head = { let n = v.get(o, k::name)?; let m = v.get(o, k::message)?; let (n, m) = (v.show(n, 0), v.show(m, 0)); if m == "undefined" || m.is_empty() { n } else { format!("{n}: {m}") } }; let rest = s.split_once('\n').map_or("", |x| x.1); let t = v.h.str(&format!("{head}\n{rest}")); v.define(o, k::stack, Desc::data(t, HID))?; Ok(Undef) }, 0), ("isError", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Obj(o) if matches!(v.h.o(o).kind, Kind::Error)))), 0)]);
        let sl = self.h.atom("stackTraceLimit");
        self.h.add(ec, sl, Num(10.0), ALL);
        let (n, m) = (self.h.str("Error"), self.h.str(""));
        self.h.add(error, k::name, n, HID);
        self.h.add(error, k::message, m, HID);
        self.fns(error, &[("toString", 0, |v, a| { let Obj(o) = a.this else { return Err(v.te("Error.prototype.toString requires that 'this' be an Object")) }; let n = v.get(o, k::name)?; let n = if n == Undef { "Error".into() } else { v.to_string(n)? }; let m = v.get(o, k::message)?; let m = if m == Undef { String::new() } else { v.to_string(m)? }; Ok(v.h.str(&if n.is_empty() { m } else if m.is_empty() { n } else { format!("{n}: {m}") })) }, 0)]);
        for (i, name) in ["TypeError", "RangeError", "SyntaxError", "ReferenceError", "EvalError", "URIError", "AggregateError"].iter().enumerate() {
            let p = self.h.obj(error, Kind::Plain);
            self.p.errors[i] = p;
            let c = self.ctor(name, if i == 6 { 2 } else { 1 }, error_ctor, p, i as i32);
            self.h.reproto(c, ec);
            let n = self.h.str(name);
            self.h.add(p, k::name, n, HID);
            self.h.add(p, k::message, m, HID);
        }

        // Iterators
        let iterator = self.plain();
        self.p.iterator = iterator;
        self.fns(iterator, &[("@@iterator", 0, |_, a| Ok(a.this), 0)]);
        self.p.async_iterator = self.plain();
        let ai = self.p.async_iterator;
        self.fns(ai, &[("@@asyncIterator", 0, |_, a| Ok(a.this), 0)]);
        for (i, name) in ["Array Iterator", "Map Iterator", "Set Iterator", "String Iterator", "RegExp String Iterator"].iter().enumerate() {
            let p = self.h.obj(iterator, Kind::Plain);
            self.fns(p, &[("next", 0, iter_next, FAST_NEXT)]);
            self.tag(p, name);
            match i { 0 => { self.p.array_iter = p; self.p.array_next = self.h.find(p, k::next).and_then(|x| self.h.o(p).slots[x.0 as usize].obj()).unwrap_or(NIL); } 1 => self.p.map_iter = p, 2 => self.p.set_iter = p, 3 => self.p.str_iter = p, _ => self.p.re_iter = p }
        }

        // Generators and async functions
        let gen = self.h.obj(iterator, Kind::Plain);
        self.p.gen = gen;
        self.fns(gen, &[("next", 1, gen_step, 0), ("return", 1, gen_step, 2), ("throw", 1, gen_step, 1)]);
        self.tag(gen, "Generator");
        let agen = self.h.obj(ai, Kind::Plain);
        self.p.async_gen = agen;
        self.fns(agen, &[("next", 1, |v, a| v.async_gen_step(a, 0), 0), ("return", 1, |v, a| v.async_gen_step(a, 2), 0), ("throw", 1, |v, a| v.async_gen_step(a, 1), 0)]);
        self.tag(agen, "AsyncGenerator");
        for (i, name) in ["GeneratorFunction", "AsyncFunction", "AsyncGeneratorFunction"].iter().enumerate() {
            let p = self.h.obj(function, Kind::Plain);
            let c = self.native_fn(name, 1, make_function, i as i32 + 1, vec![]);
            if let Kind::Native(n) = &mut self.h.m(c).kind { n.ctor = true; }
            let fc = self.h.find(function, k::constructor).and_then(|x| self.h.o(function).slots[x.0 as usize].obj()).unwrap_or(NIL);
            self.h.reproto(c, fc);
            self.h.add(c, k::prototype, Obj(p), 0);
            self.h.add(p, k::constructor, Obj(c), CF);
            self.tag(p, name);
            let inst = match i { 0 => { self.p.gen_fn = p; gen } 1 => { self.p.async_fn = p; NIL } _ => { self.p.async_gen_fn = p; agen } };
            if inst != NIL { self.h.add(p, k::prototype, Obj(inst), CF); self.h.add(inst, k::constructor, Obj(p), CF); }
        }

        // Array
        let array = self.h.obj(object, Kind::Array(vec![]));
        self.p.array = array;
        let c = self.ctor("Array", 1, array_ctor, array, 0);
        self.p.array_ctor = c;
        self.fns(c, &[("isArray", 1, |v, a| { let x = v.arg(a, 0); Ok(Bool(v.is_array(x)?)) }, 0), ("of", 0, |v, a| { let l = v.args(a); let o = if v.is_ctor(a.this) { let r = v.construct(a.this, &[Num(l.len() as f64)], a.this)?; v.to_obj(r)? } else { return Ok(v.array(l)); }; for (i, x) in l.iter().enumerate() { v.create(o, Key::int(i as u32), *x)?; } v.put(o, k::length, Num(l.len() as f64))?; Ok(Obj(o)) }, 0), ("from", 1, array_from, 0)]);
        self.getter(c, "@@species", |_, a| Ok(a.this), None, 0);
        self.fns(array, ARRAY);
        let vals = self.h.atom("values");
        let v = self.h.find(array, vals).and_then(|x| self.h.o(array).slots[x.0 as usize].obj()).unwrap_or(NIL);
        self.p.values = v;
        self.h.add(array, k::iterator, Obj(v), HID);
        let un = self.h.obj(NIL, Kind::Plain);
        for n in ["at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap", "includes", "keys", "toReversed", "toSorted", "toSpliced", "values"] { let key = self.h.atom(n); self.h.add(un, key, Bool(true), ALL); }
        self.h.add(array, k::unscopables, Obj(un), CF);

        // Number, Boolean, Symbol, BigInt
        let p = self.h.obj(object, Kind::Prim(Num(0.0)));
        self.p.number = p;
        let c = self.ctor("Number", 1, |v, a| { let n = if a.n == 0 { 0.0 } else { let x = v.arg(a, 0); match v.numeric(x)? { Big(b) => v.h.get_big(b).to_f64(), Num(n) => n, _ => 0.0 } }; if a.nt == Undef { return Ok(Num(n)); } let p = v.proto_from(a.nt, v.p.number)?; Ok(Obj(v.h.obj(p, Kind::Prim(Num(n))))) }, p, 0);
        for (n, x) in [("MAX_SAFE_INTEGER", 9007199254740991.0), ("MIN_SAFE_INTEGER", -9007199254740991.0), ("MAX_VALUE", f64::MAX), ("MIN_VALUE", 5e-324), ("EPSILON", f64::EPSILON), ("POSITIVE_INFINITY", f64::INFINITY), ("NEGATIVE_INFINITY", f64::NEG_INFINITY), ("NaN", f64::NAN)] { let key = self.h.atom(n); self.h.add(c, key, Num(x), 0); }
        self.fns(c, &[("isFinite", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Num(n) if n.is_finite()))), 0), ("isNaN", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Num(n) if n.is_nan()))), 0), ("isInteger", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Num(n) if n.is_finite() && n.fract() == 0.0))), 0), ("isSafeInteger", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Num(n) if n.fract() == 0.0 && n.abs() <= 9007199254740991.0))), 0)]);
        self.fns(g, &[("parseInt", 2, parse_int, 0), ("parseFloat", 1, |v, a| { let x = v.arg(a, 0); let s = v.to_string(x)?; Ok(Num(num::prefix(s.trim_start_matches(num::blank)).map_or(f64::NAN, |x| x.0))) }, 0), ("isNaN", 1, |v, a| { let x = v.arg(a, 0); Ok(Bool(v.to_num(x)?.is_nan())) }, 0), ("isFinite", 1, |v, a| { let x = v.arg(a, 0); Ok(Bool(v.to_num(x)?.is_finite())) }, 0),
            ("eval", 1, |v, a| { let Str(s) = v.arg(a, 0) else { return Ok(v.arg(a, 0)) }; let t = v.h.flat(s).to_string(); v.script(&t, "eval", super::parse::Goal::Eval, false) }, 0)]);
        for n in ["parseInt", "parseFloat"] { let key = self.h.atom(n); let v = self.h.find(g, key).map_or(Undef, |x| self.h.o(g).slots[x.0 as usize]); self.h.add(c, key, v, HID); }
        self.eval = self.h.find(g, k::eval).map_or(Undef, |x| self.h.o(g).slots[x.0 as usize]);
        self.fns(p, &[("toString", 1, number_string, 0), ("toFixed", 1, number_string, 1), ("toExponential", 1, number_string, 2), ("toPrecision", 1, number_string, 3), ("valueOf", 0, |v, a| v.this_prim(a, k::number), 0)]);
        let p = self.h.obj(object, Kind::Prim(Bool(false)));
        self.p.boolean = p;
        self.ctor("Boolean", 1, |v, a| { let b = v.arg(a, 0); let b = Bool(v.truthy(b)); if a.nt == Undef { return Ok(b); } let p = v.proto_from(a.nt, v.p.boolean)?; Ok(Obj(v.h.obj(p, Kind::Prim(b)))) }, p, 0);
        self.fns(p, &[("toString", 0, |v, a| { let b = v.this_prim(a, k::boolean)?; v.to_str(b).map(Str) }, 0), ("valueOf", 0, |v, a| v.this_prim(a, k::boolean), 0)]);
        let p = self.plain();
        self.p.symbol = p;
        let c = self.ctor("Symbol", 0, |v, a| { if a.nt != Undef { return Err(v.te("Symbol is not a constructor")); } let d = v.arg(a, 0); let d = if d == Undef { None } else { Some(v.to_flat(d)?) }; Ok(Sym(v.h.symbol(d, SYM))) }, p, 0);
        for (n, key) in [("iterator", k::iterator), ("asyncIterator", k::asyncIterator), ("hasInstance", k::hasInstance), ("toPrimitive", k::toPrimitive), ("toStringTag", k::toStringTag), ("species", k::species), ("isConcatSpreadable", k::isConcatSpreadable), ("unscopables", k::unscopables), ("match", k::match_), ("matchAll", k::matchAll), ("replace", k::replace), ("search", k::search), ("split", k::split), ("dispose", k::dispose), ("asyncDispose", k::asyncDispose)] { let n = self.h.atom(n); self.h.add(c, n, Sym(key), 0); }
        self.fns(c, &[("for", 1, |v, a| { let x = v.arg(a, 0); let f = v.to_flat(x)?; if let Some(&s) = v.symbols.get(&f) { return Ok(Sym(s)); } let s = v.h.symbol(Some(f.clone()), SHARED); v.symbols.insert(f, s); Ok(Sym(s)) }, 0), ("keyFor", 1, |v, a| { let Sym(s) = v.arg(a, 0) else { return Err(v.te("not a symbol")) }; let at = &v.h.atoms[s.0 as usize]; Ok(if at.sym == SHARED { Str(at.s) } else { Undef }) }, 0)]);
        self.fns(p, &[("toString", 0, |v, a| { let s = v.this_prim(a, k::symbol)?; let t = v.show(s, 0); Ok(v.h.str(&t)) }, 0), ("valueOf", 0, |v, a| v.this_prim(a, k::symbol), 0)]);
        self.getter(p, "description", |v, a| { let Sym(s) = v.this_prim(a, k::symbol)? else { return Ok(Undef) }; let at = &v.h.atoms[s.0 as usize]; Ok(if at.sym == NAMELESS { Undef } else { Str(at.s) }) }, None, 0);
        let tp = self.native_fn("[Symbol.toPrimitive]", 1, |v, a| v.this_prim(a, k::symbol), 0, vec![]);
        self.h.add(p, k::toPrimitive, Obj(tp), CF);
        self.tag(p, "Symbol");
        let p = self.plain();
        self.p.bigint = p;
        let c = self.ctor("BigInt", 1, |v, a| { if a.nt != Undef { return Err(v.te("BigInt is not a constructor")); } let x = v.arg(a, 0); let x = v.to_prim(x, k::number)?; if let Num(n) = x { if !n.is_finite() || n.fract() != 0.0 { let t = num::text(n); return Err(v.re(&format!("The number {t} cannot be converted to a BigInt because it is not an integer"))); } return Ok(v.h.big(super::big::Big::from_f64(n))); } v.to_big(x).map(Big) }, p, 0);
        self.fns(c, &[("asIntN", 2, big_n, 1), ("asUintN", 2, big_n, 0)]);
        self.fns(p, &[("toString", 0, |v, a| { let Big(b) = v.this_prim(a, k::bigint)? else { return Ok(Undef) }; let r = v.arg(a, 0); let r = if r == Undef { 10.0 } else { v.to_int(r)? }; if !(2.0..=36.0).contains(&r) { return Err(v.re("toString() radix must be between 2 and 36")); } let t = v.h.get_big(b).text(r as u32); Ok(v.h.str(&t)) }, 0), ("valueOf", 0, |v, a| v.this_prim(a, k::bigint), 0)]);
        self.tag(p, "BigInt");

        // Math
        let m = self.plain();
        let key = self.h.atom("Math");
        self.h.add(g, key, Obj(m), HID);
        self.tag(m, "Math");
        use std::f64::consts::*;
        for (n, x) in [("PI", PI), ("E", E), ("LN2", LN_2), ("LN10", LN_10), ("LOG2E", LOG2_E), ("LOG10E", LOG10_E), ("SQRT2", SQRT_2), ("SQRT1_2", FRAC_1_SQRT_2)] { let key = self.h.atom(n); self.h.add(m, key, Num(x), 0); }
        for (i, (n, _)) in MATH.iter().enumerate() { self.fns(m, &[(n, 1, |v, a| { let x = v.arg(a, 0); let x = if let Num(n) = x { n } else { v.to_num(x)? }; Ok(Num(MATH[v.magic(a) as usize].1(x))) }, i as i32)]); }
        self.fns(m, &[
            ("max", 2, |v, a| { let mut r = f64::NEG_INFINITY; for i in 0..a.n { let x = v.arg(a, i); let x = v.to_num(x)?; if x.is_nan() || r.is_nan() { r = f64::NAN; } else if x > r || (x == 0.0 && r == 0.0 && r.is_sign_negative()) { r = x; } } Ok(Num(r)) }, 0),
            ("min", 2, |v, a| { let mut r = f64::INFINITY; for i in 0..a.n { let x = v.arg(a, i); let x = v.to_num(x)?; if x.is_nan() || r.is_nan() { r = f64::NAN; } else if x < r || (x == 0.0 && r == 0.0 && x.is_sign_negative()) { r = x; } } Ok(Num(r)) }, 0),
            ("pow", 2, |v, a| { let (x, y) = (v.arg(a, 0), v.arg(a, 1)); let x = v.to_num(x)?; let y = v.to_num(y)?; Ok(Num(super::convert::pow(x, y))) }, 0),
            ("atan2", 2, |v, a| { let (x, y) = (v.arg(a, 0), v.arg(a, 1)); let x = v.to_num(x)?; let y = v.to_num(y)?; Ok(Num(x.atan2(y))) }, 0),
            ("imul", 2, |v, a| { let (x, y) = (v.arg(a, 0), v.arg(a, 1)); let x = v.to_i32(x)?; let y = v.to_i32(y)?; Ok(Num(x.wrapping_mul(y) as f64)) }, 0),
            ("hypot", 2, |v, a| { let mut l = vec![]; for i in 0..a.n { let x = v.arg(a, i); l.push(v.to_num(x)?.abs()); } if l.iter().any(|x| x.is_infinite()) { return Ok(Num(f64::INFINITY)); } let m = l.iter().fold(0.0, |a: f64, &b| if b > a || b.is_nan() { b } else { a }); Ok(Num(if m == 0.0 || m.is_nan() { m } else if l.len() == 2 { l[0].hypot(l[1]) } else { l.iter().map(|x| (x / m) * (x / m)).sum::<f64>().sqrt() * m })) }, 0),
            ("random", 0, |v, _| { let mut x = v.random; x ^= x << 13; x ^= x >> 7; x ^= x << 17; v.random = x; Ok(Num((x.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64)) }, 0),
        ]);

        // Map, Set and their weak forms
        for (i, name) in ["Map", "Set", "WeakMap", "WeakSet"].iter().enumerate() {
            let p = self.plain();
            match i { 0 => self.p.map = p, 1 => self.p.set = p, 2 => self.p.weak_map = p, _ => self.p.weak_set = p }
            let c = self.ctor(name, 0, collection, p, i as i32);
            let i = i as i32;
            if i < 2 { self.getter(c, "@@species", |_, a| Ok(a.this), None, 0); self.getter(p, "size", |v, a| Ok(Num(v.omap(a)?.live as f64)), None, i); }
            if i % 2 == 0 { self.fns(p, &[("get", 1, map_get, i), ("set", 2, map_set, i)]); } else { self.fns(p, &[("add", 1, map_set, i)]); }
            self.fns(p, &[("has", 1, map_has, i), ("delete", 1, map_delete, i)]);
            if i < 2 { self.fns(p, &[("clear", 0, |v, a| { let m = v.omap(a)?; m.items.iter_mut().for_each(|x| *x = None); m.at.clear(); m.live = 0; Ok(Undef) }, i), ("forEach", 1, map_each, i), ("entries", 0, map_iter, i * 4 + 2), ("values", 0, map_iter, i * 4 + 1)]); if i == 0 { self.fns(p, &[("keys", 0, map_iter, 0)]); } let n = self.h.atom(if i == 0 { "entries" } else { "values" }); let f = self.h.find(p, n).map_or(Undef, |x| self.h.o(p).slots[x.0 as usize]); if i == 1 { self.h.add(p, k::keys, f, HID); } self.h.add(p, k::iterator, f, HID); }
            self.tag(p, name);
        }
        let p = self.plain();
        self.p.weak_ref = p;
        self.ctor("WeakRef", 1, |v, a| { if a.nt == Undef { return Err(v.te("Constructor WeakRef requires 'new'")); } let x = v.arg(a, 0); if !v.can_weak(x) { return Err(v.te("WeakRef: target must be an object")); } let p = v.proto_from(a.nt, v.p.weak_ref)?; Ok(Obj(v.h.obj(p, Kind::WeakRef(x)))) }, p, 0);
        self.fns(p, &[("deref", 0, |v, a| match a.this { Obj(o) => match v.h.o(o).kind { Kind::WeakRef(x) => Ok(x), _ => Err(v.te("not a WeakRef")) }, _ => Err(v.te("not a WeakRef")) }, 0)]);
        self.tag(p, "WeakRef");
        let p = self.plain();
        self.p.registry = p;
        self.ctor("FinalizationRegistry", 1, |v, a| { if a.nt == Undef { return Err(v.te("Constructor FinalizationRegistry requires 'new'")); } let f = v.arg(a, 0); if !v.callable(f) { return Err(v.te("FinalizationRegistry: cleanup must be callable")); } let p = v.proto_from(a.nt, v.p.registry)?; Ok(Obj(v.h.obj(p, Kind::Registry(Box::new((f, vec![])))))) }, p, 0);
        self.fns(p, &[("register", 2, registry, 0), ("unregister", 1, registry, 1)]);
        self.tag(p, "FinalizationRegistry");

        // Promise
        let p = self.plain();
        self.p.promise = p;
        let c = self.ctor("Promise", 1, |v, a| {
            if a.nt == Undef { return Err(v.te("Promise constructor cannot be invoked without 'new'")); }
            let f = v.arg(a, 0);
            if !v.callable(f) { let s = v.show(f, 0); return Err(v.te(&format!("Promise resolver {s} is not a function"))); }
            let p = v.proto_from(a.nt, v.p.promise)?;
            let p = v.new_promise(p);
            let (x, y) = v.resolvers(p);
            match v.call(f, Undef, &[x, y]) { Err(Empty) => return Err(Empty), Err(e) => { v.call(y, Undef, &[e])?; } Ok(_) => {} }
            Ok(Obj(p))
        }, p, 0);
        self.p.promise_ctor = c;
        self.getter(c, "@@species", |_, a| Ok(a.this), None, 0);
        self.fns(c, &[("resolve", 1, |v, a| { if !matches!(a.this, Obj(_)) { return Err(v.te("PromiseResolve called on non-object")); } let x = v.arg(a, 0); v.promise_resolve(a.this, x).map(Obj) }, 0), ("reject", 1, |v, a| { if a.this == Obj(v.p.promise_ctor) { let p = v.promise(); let x = v.arg(a, 0); v.reject(p, x); return Ok(Obj(p)); } let (p, _, r) = v.capability(a.this)?; let x = v.arg(a, 0); v.call(r, Undef, &[x])?; Ok(p) }, 0)]);
        self.fns(p, &[("then", 2, |v, a| {
            let Obj(p) = a.this else { return Err(v.te("Promise.prototype.then called on a non-promise")) };
            if !matches!(v.h.o(p).kind, Kind::Promise(_)) { return Err(v.te("Promise.prototype.then called on a non-promise")); }
            let c = v.species(p, Obj(v.p.promise_ctor))?;
            let cap = if c == Obj(v.p.promise_ctor) { v.promise() } else { let (q, x, y) = v.capability(c)?; let pair = v.h.obj(NIL, Kind::Pair(x, y)); let (f, g) = (v.arg(a, 0), v.arg(a, 1)); v.then(p, f, g, pair); return Ok(q); };
            let (f, g) = (v.arg(a, 0), v.arg(a, 1));
            v.then(p, f, g, cap);
            Ok(Obj(cap))
        }, 0)]);
        self.tag(p, "Promise");

        // Proxy and Reflect
        let c = self.native_fn("Proxy", 2, |v, a| { if a.nt == Undef { return Err(v.te("Constructor Proxy requires 'new'")); } let (Obj(t), Obj(h)) = (v.arg(a, 0), v.arg(a, 1)) else { return Err(v.te("Cannot create proxy with a non-object as target or handler")) }; let f = v.callable(Obj(t)); Ok(Obj(v.h.obj(NIL, Kind::Proxy(t, h, f)))) }, 0, vec![]);
        if let Kind::Native(n) = &mut self.h.m(c).kind { n.ctor = true; }
        let key = self.h.atom("Proxy");
        self.h.add(g, key, Obj(c), HID);
        self.fns(c, &[("revocable", 2, |v, a| { let (Obj(t), Obj(h)) = (v.arg(a, 0), v.arg(a, 1)) else { return Err(v.te("Cannot create proxy with a non-object as target or handler")) }; let f = v.callable(Obj(t)); let p = v.h.obj(NIL, Kind::Proxy(t, h, f)); let r = v.native_fn("", 0, |v, a| { if let Obj(p) = v.data(a, 0) { if let Kind::Proxy(t, h, _) = &mut v.h.m(p).kind { *t = NIL; *h = NIL; } } Ok(Undef) }, 0, vec![Obj(p)]); let o = v.new_obj(); let (x, y) = (v.h.atom("proxy"), v.h.atom("revoke")); v.h.add(o, x, Obj(p), ALL); v.h.add(o, y, Obj(r), ALL); Ok(Obj(o)) }, 0)]);
        let r = self.plain();
        let key = self.h.atom("Reflect");
        self.h.add(g, key, Obj(r), HID);
        self.tag(r, "Reflect");
        for (i, (n, l)) in [("apply", 3), ("construct", 2), ("defineProperty", 3), ("deleteProperty", 2), ("get", 2), ("getOwnPropertyDescriptor", 2), ("getPrototypeOf", 1), ("has", 2), ("isExtensible", 1), ("ownKeys", 1), ("preventExtensions", 1), ("set", 3), ("setPrototypeOf", 2)].iter().enumerate() { self.fns(r, &[(n, *l, reflect, i as i32)]); }

        let j = self.plain();
        let key = self.h.atom("JSON");
        self.h.add(g, key, Obj(j), HID);
        self.tag(j, "JSON");
        self.fns(j, &[("parse", 2, json_parse, 0), ("stringify", 3, json_stringify, 0)]);

        self.setup_text();
        self.setup_time();
        self.setup_typed();
        // What reads best in the language itself is written in it.
        let make = self.script(include_str!("prelude.js"), "native", super::parse::Goal::Script, true);
        match make { Ok(f) => { let h = self.new_obj(); self.fns(h, &[("proto", 1, |v, a| Ok(match v.arg(a, 0) { Str(s) => match v.h.flat(s).to_string().as_str() { "iterator" => Obj(v.p.iterator), "typed" => Obj(v.p.typed), "asyncIterator" => Obj(v.p.async_iterator), _ => Undef }, _ => Undef }), 0), ("isObject", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Obj(_)))), 0), ("isCtor", 1, |v, a| Ok(Bool(v.is_ctor(v.arg(a, 0)))), 0), ("hidden", 2, |v, a| { let Obj(o) = v.arg(a, 0) else { return Ok(Undef) }; let src = v.arg(a, 1); let Obj(s) = src else { return Ok(Undef) }; for key in v.keys(s)? { if let Some((x, f)) = v.own(s, key)? { v.h.remove(o, key); v.h.add(o, key, x, (f & ACC) | CF | if f & ACC == 0 { WR } else { 0 }); } } Ok(Undef) }, 0)]); if let Err(e) = self.call(f, Undef, &[Obj(h)]) { let t = self.describe(e); panic!("prelude: {t}"); } } Err(e) => { let t = self.describe(e); panic!("prelude: {t}") } }
    }

    pub fn species(&mut self, o: O, or: Val) -> R<Val> {
        let c = self.get(o, k::constructor)?;
        if c == Undef { return Ok(or); }
        let Obj(c) = c else { return Err(self.te("object.constructor is not an object")) };
        let s = self.get(c, k::species)?;
        if s.nullish() { return Ok(or); }
        if !self.is_ctor(s) { return Err(self.te("object.constructor[Symbol.species] is not a constructor")); }
        Ok(s)
    }
    /// The primitive `this`, or the one inside a wrapper object.
    pub fn this_prim(&mut self, a: A, want: Key) -> R<Val> {
        let v = match a.this { Obj(o) => match self.h.o(o).kind { Kind::Prim(v) => v, _ => Undef }, v => v };
        let ok = match v { Num(_) => want == k::number, Bool(_) => want == k::boolean, Sym(_) => want == k::symbol, Big(_) => want == k::bigint, Str(_) => want == k::string, _ => false };
        if ok { Ok(v) } else { let n = self.h.key_text(want); Err(self.te(&format!("this value is not a {n}"))) }
    }
    pub fn is_array(&mut self, v: Val) -> R<bool> {
        let Obj(o) = v else { return Ok(false) };
        match self.h.o(o).kind { Kind::Array(_) | Kind::Slow(..) => Ok(true), Kind::Proxy(t, h, _) => if h == NIL { Err(self.te("Cannot perform 'IsArray' on a proxy that has been revoked")) } else { self.is_array(Obj(t)) }, _ => Ok(false) }
    }
    fn define_all(&mut self, o: O, d: Val) -> R<()> {
        let d = self.to_obj(d)?;
        let mut all = vec![];
        for key in self.keys(d)? { if self.own(d, key)?.is_some_and(|x| x.1 & EN != 0) { let v = self.get(d, key)?; all.push((key, self.to_desc(v)?)); } }
        for (key, d) in all { if !self.define(o, key, d)? { let n = self.h.key_text(key); return Err(self.te(&format!("Cannot redefine property: {n}"))); } }
        Ok(())
    }
    fn omap(&mut self, a: A) -> R<&mut OMap> {
        let set = self.magic(a) % 4 == 1;
        let o = a.this.obj().unwrap_or(NIL);
        let ok = match self.h.o(o).kind { Kind::Map(_) => !set, Kind::Set(_) => set, _ => false };
        if !ok { return Err(self.te(if set { "Method called on incompatible receiver: not a Set" } else { "Method called on incompatible receiver: not a Map" })); }
        match &mut self.h.m(o).kind { Kind::Map(m) | Kind::Set(m) => Ok(m), _ => unreachable!() }
    }
    pub fn can_weak(&self, v: Val) -> bool { match v { Obj(_) => true, Sym(s) => self.h.atoms[s.0 as usize].sym != SHARED, _ => false } }
    /// One step of a built-in iterator. `None` when `o` isn't one.
    pub fn advance(&mut self, o: O) -> R<Option<Option<Val>>> {
        Ok(Some(match &mut self.h.m(o).kind {
            Kind::ArrayIter(v, i, it) => {
                let (v, at, it) = (*v, *i, *it);
                let Obj(a) = v else { return Ok(Some(None)) };
                let n = if let Kind::Typed { .. } = self.h.o(a).kind { match self.typed(a) { Some(t) => t.3 as f64, None => return Err(self.te("Cannot iterate a detached buffer")) } } else { self.len(a)? };
                if at as f64 >= n { if let Kind::ArrayIter(v, ..) = &mut self.h.m(o).kind { *v = Undef; } None } else {
                    if let Kind::ArrayIter(_, i, _) = &mut self.h.m(o).kind { *i += 1; }
                    let key = Num(at as f64);
                    if it == It::Keys { Some(key) } else { let x = self.get(a, Key::int(at))?; Some(if it == It::Vals { x } else { self.array(vec![key, x]) }) }
                }
            }
            Kind::MapIter(m, i, it) => {
                let (m, it, mut at) = (*m, *it, *i as usize);
                if m == NIL { return Ok(Some(None)); }
                let (Kind::Map(x) | Kind::Set(x)) = &self.h.o(m).kind else { return Ok(Some(None)) };
                while at < x.items.len() && x.items[at].is_none() { at += 1; }
                let got = x.items.get(at).copied().flatten();
                if let Kind::MapIter(m, i, _) = &mut self.h.m(o).kind { *i = at as u32 + 1; if got.is_none() { *m = NIL; } }
                match got { None => None, Some((a, b)) => Some(match it { It::Keys => a, It::Vals => b, It::Both => self.array(vec![a, b]) }) }
            }
            Kind::StrIter(s, i) => {
                let (s, at) = (*s, *i as usize);
                let f = self.h.flat(s);
                if at >= f.len() { None } else { let (_, n) = f.point(at); if let Kind::StrIter(_, i) = &mut self.h.m(o).kind { *i += n as u32; } Some(if n == 1 { self.char_at(s, at) } else { Str(self.h.str_flat(f.slice(at, at + n))) }) }
            }
            Kind::ReIter(..) => self.next_match(o)?,
            _ => return Ok(None),
        }))
    }
    /// A new array for the result of `map`, `slice` and friends.
    fn array_like(&mut self, o: O, n: f64) -> R<O> {
        let plain = |s: &mut Self| { if n > 4294967295.0 { return Err(s.re("Invalid array length")); } let a = s.h.obj(s.p.array, Kind::Array(vec![])); if n > 0.0 { s.put(a, k::length, Num(n))?; } Ok(a) };
        if !self.is_array(Obj(o))? { return plain(self); }
        let mut c = self.get(o, k::constructor)?;
        if c == Obj(self.p.array_ctor) { let s = self.get(self.p.array_ctor, k::species)?; if s == c { return plain(self); } }
        if let Obj(x) = c { c = self.get(x, k::species)?; if c == Null { c = Undef; } }
        if c == Undef { return plain(self); }
        if !self.is_ctor(c) { return Err(self.te("object.constructor[Symbol.species] is not a constructor")); }
        let r = self.construct(c, &[Num(n)], c)?;
        self.to_obj(r)
    }
    /// Sort with the script's comparison, keeping equal items in order.
    pub fn sort(&mut self, v: Vec<Val>, f: Val) -> R<Vec<Val>> {
        if f == Undef {
            if v.iter().all(|x| matches!(x, Str(_))) { let mut v: Vec<(Flat, Val)> = v.into_iter().map(|x| (if let Str(s) = x { self.h.flat(s) } else { Flat::new("") }, x)).collect(); v.sort_by(|a, b| match (&a.0, &b.0) { (Flat::L(a), Flat::L(b)) => a.cmp(b), (a, b) => a.iter().cmp(b.iter()) }); return Ok(v.into_iter().map(|x| x.1).collect()); }
            let mut t = vec![];
            for x in v { t.push((self.to_flat(x)?, x)); }
            t.sort_by(|a, b| a.0.iter().cmp(b.0.iter()));
            return Ok(t.into_iter().map(|x| x.1).collect());
        }
        let n = v.len();
        let (mut a, mut b) = (v, vec![Undef; n]);
        let mut w = 1;
        // Short runs by insertion first, then merges.
        const RUN: usize = 8;
        for s in (0..n).step_by(RUN) { for i in s + 1..(s + RUN).min(n) { let x = a[i]; let mut j = i; while j > s && self.order(f, a[j - 1], x)? > 0.0 { a[j] = a[j - 1]; j -= 1; } a[j] = x; } }
        w *= RUN;
        while w < n {
            for s in (0..n).step_by(2 * w) {
                let (m, e) = ((s + w).min(n), (s + 2 * w).min(n));
                let (mut i, mut j) = (s, m);
                for x in b.iter_mut().take(e).skip(s) { if i < m && (j >= e || self.order(f, a[i], a[j])? <= 0.0) { *x = a[i]; i += 1; } else { *x = a[j]; j += 1; } }
            }
            std::mem::swap(&mut a, &mut b);
            w *= 2;
        }
        Ok(a)
    }
    fn order(&mut self, f: Val, a: Val, b: Val) -> R<f64> { let r = self.call(f, Undef, &[a, b])?; let n = if let Num(n) = r { n } else { self.to_num(r)? }; Ok(if n.is_nan() { 0.0 } else { n }) }
}

const MATH: &[(&str, fn(f64) -> f64)] = &[
    ("abs", f64::abs), ("floor", f64::floor), ("ceil", f64::ceil), ("round", |x| if x.fract() == 0.0 || !x.is_finite() { x } else { let r = (x + 0.5).floor(); let r = if r - x > 0.5 { r - 1.0 } else { r }; if r == 0.0 && x < 0.0 { -0.0 } else { r } }), ("trunc", f64::trunc), ("sign", |x| if x == 0.0 || x.is_nan() { x } else { x.signum() }), ("sqrt", f64::sqrt), ("cbrt", f64::cbrt), ("exp", f64::exp), ("expm1", f64::exp_m1),
    ("log", f64::ln), ("log2", |x| { let r = x.log2(); let n = r.round(); if n.abs() < 1023.0 && 2f64.powi(n as i32) == x { n } else { r } }), ("log10", f64::log10), ("log1p", f64::ln_1p), ("sin", f64::sin), ("cos", f64::cos), ("tan", f64::tan), ("asin", f64::asin), ("acos", f64::acos), ("atan", f64::atan), ("sinh", f64::sinh), ("cosh", f64::cosh), ("tanh", f64::tanh), ("asinh", |x| if x == 0.0 || x.is_infinite() { x } else { x.asinh() }), ("acosh", f64::acosh), ("atanh", |x| if x == 0.0 { x } else { x.atanh() }),
    ("fround", |x| x as f32 as f64), ("clz32", |x| (num::to_i32(x) as u32).leading_zeros() as f64),
];

fn object_ctor(v: &mut Vm, a: A) -> R<Val> {
    if a.nt != Undef && a.nt != Obj(a.f) { let p = v.proto_from(a.nt, v.p.object)?; return Ok(Obj(v.h.obj(p, Kind::Plain))); }
    let x = v.arg(a, 0);
    if x.nullish() { return Ok(Obj(v.new_obj())); }
    v.to_obj(x).map(Obj)
}
fn assign(v: &mut Vm, a: A) -> R<Val> {
    let x = v.arg(a, 0);
    let to = v.to_obj(x)?;
    for i in 1..a.n {
        let s = v.arg(a, i);
        if s.nullish() { continue; }
        let s = v.to_obj(s)?;
        for key in v.keys(s)? { if v.own(s, key)?.is_some_and(|x| x.1 & EN != 0) { let x = v.get(s, key)?; v.put(to, key, x)?; } }
    }
    Ok(Obj(to))
}
fn create(v: &mut Vm, a: A) -> R<Val> {
    let p = match v.arg(a, 0) { Obj(p) => p, Null => NIL, _ => return Err(v.te("Object prototype may only be an Object or null")) };
    let o = v.h.obj(p, Kind::Plain);
    let d = v.arg(a, 1);
    if d != Undef { v.define_all(o, d)?; }
    Ok(Obj(o))
}
fn define_property(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = v.arg(a, 0) else { return Err(v.te("Object.defineProperty called on non-object")) };
    let key = v.arg(a, 1);
    let key = v.to_key(key)?;
    let d = v.arg(a, 2);
    let d = v.to_desc(d)?;
    if !v.define(o, key, d)? { let n = v.h.key_text(key); return Err(v.te(&format!("Cannot redefine property: {n}"))); }
    Ok(Obj(o))
}
fn entries(v: &mut Vm, a: A) -> R<Val> {
    let x = v.arg(a, 0);
    let o = v.to_obj(x)?;
    let m = v.magic(a);
    let mut out = vec![];
    for key in v.keys(o)? {
        if v.h.is_sym(key) || v.own(o, key)?.is_none_or(|x| x.1 & EN == 0) { continue; }
        let kv = v.h.key_val(key);
        out.push(if m == 0 { kv } else { let x = v.get(o, key)?; if m == 1 { x } else { v.array(vec![kv, x]) } });
    }
    Ok(v.array(out))
}
fn is_frozen(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = v.arg(a, 0) else { return Ok(Bool(true)) };
    if v.extensible(o)? { return Ok(Bool(false)); }
    let hard = v.magic(a) == 1;
    for key in v.keys(o)? { if let Some((_, f)) = v.own(o, key)? { if f & CF != 0 || (hard && f & (ACC | WR) == WR) { return Ok(Bool(false)); } } }
    Ok(Bool(true))
}
fn from_entries(v: &mut Vm, a: A) -> R<Val> {
    let x = v.arg(a, 0);
    if x.nullish() { return Err(v.te("undefined is not iterable")); }
    let o = v.new_obj();
    let (it, next) = v.get_iter(x, false)?;
    while let Some(e) = v.step_iter(it, next)? {
        let r = (|| { let Obj(e) = e else { return Err(v.te("Iterator value is not an entry object")) }; let key = v.get(e, Key::int(0))?; let x = v.get(e, Key::int(1))?; let key = v.to_key(key)?; v.create(o, key, x) })();
        if let Err(e) = r { return Err(v.close_iter(it, e)); }
    }
    Ok(Obj(o))
}
fn own_names(v: &mut Vm, a: A) -> R<Val> { let x = v.arg(a, 0); let o = v.to_obj(x)?; let want = v.magic(a) == 1; let ks = v.keys(o)?; let l = ks.into_iter().filter(|x| v.h.is_sym(*x) == want).collect::<Vec<_>>(); let l = l.into_iter().map(|x| v.h.key_val(x)).collect(); Ok(v.array(l)) }
fn object_string(v: &mut Vm, a: A) -> R<Val> {
    let t = match a.this {
        Undef => "Undefined".to_string(), Null => "Null".to_string(),
        x => {
            let o = v.to_obj(x)?;
            let base = if v.is_array(Obj(o))? { "Array" } else if v.callable(Obj(o)) { "Function" } else { match &v.h.o(o).kind { Kind::Error => "Error", Kind::Prim(Bool(_)) => "Boolean", Kind::Prim(Num(_)) => "Number", Kind::Prim(Str(_)) => "String", Kind::Date(_) => "Date", Kind::RegExp(_) => "RegExp", Kind::Args(_) => "Arguments", _ => if v.h.find(o, k::callee).is_some() && v.h.find(o, k::length).is_some_and(|x| x.1 == HID) { "Arguments" } else { "Object" } } };
            match v.get(o, k::toStringTag)? { Str(s) => v.h.flat(s).to_string(), _ => base.to_string() }
        }
    };
    Ok(v.h.str(&format!("[object {t}]")))
}
fn legacy_define(v: &mut Vm, a: A) -> R<Val> { let o = v.to_obj(a.this)?; let f = v.arg(a, 1); if !v.callable(f) { return Err(v.te("Expecting function")); } let key = v.arg(a, 0); let key = v.to_key(key)?; let mut d = Desc { e: Some(true), c: Some(true), ..Default::default() }; if v.magic(a) == 0 { d.get = Some(f) } else { d.set = Some(f) } if !v.define(o, key, d)? { return Err(v.te("Cannot redefine property")); } Ok(Undef) }
fn legacy_lookup(v: &mut Vm, a: A) -> R<Val> { let mut o = v.to_obj(a.this)?; let key = v.arg(a, 0); let key = v.to_key(key)?; while o != NIL { if let Some((x, f)) = v.own(o, key)? { if f & ACC == 0 { return Ok(Undef); } let p = v.pair(x); return Ok(if v.magic(a) == 0 { p.0 } else { p.1 }); } o = v.proto_of(o)?; } Ok(Undef) }

fn make_function(v: &mut Vm, a: A) -> R<Val> {
    let l = v.args(a);
    let mut parts = vec![];
    for x in &l { parts.push(v.to_string(*x)?); }
    let body = parts.pop().unwrap_or_default();
    let m = v.magic(a);
    let head = ["function", "function*", "async function", "async function*"][m as usize];
    let ps = parts.join(",");
    // Each part must stand on its own, so a stray bracket can't smuggle code out of the body.
    let ctx = || super::parse::Ctx { strict: false, scope: 0, can: (false, false, false), in_init: false, trusted: false };
    for t in [format!("({head} anonymous(\n) {{\n{body}\n}})"), format!("({head} anonymous({ps}\n) {{\n}})")] { super::parse::program(&mut v.h, &t, super::parse::Goal::Script, vec![], ctx()).map_err(|e| v.syntax(e, "Function", &t))?; }
    let f = v.script(&format!("({head} anonymous({ps}\n) {{\n{body}\n}})"), "Function", super::parse::Goal::Script, false)?;
    if let (Obj(o), true) = (f, a.nt != Undef && a.nt != Obj(a.f)) { let d = v.h.o(o).proto; let p = v.proto_from(a.nt, d)?; v.h.reproto(o, p); }
    Ok(f)
}
fn bind(v: &mut Vm, a: A) -> R<Val> {
    let Obj(t) = a.this else { return Err(v.te("Bind must be called on a function")) };
    if !v.callable(a.this) { return Err(v.te("Bind must be called on a function")); }
    let mut l = v.args(a);
    let this = if l.is_empty() { Undef } else { l.remove(0) };
    let n = l.len() as f64;
    let mut len = 0.0;
    if v.own(t, k::length)?.is_some() { if let Num(x) = v.get(t, k::length)? { len = if x == f64::INFINITY { x } else if x == f64::NEG_INFINITY { 0.0 } else { (x.trunc() - n).max(0.0) }; } }
    let name = v.get(t, k::name)?;
    let name = if let Str(s) = name { v.h.flat(s).to_string() } else { String::new() };
    let p = v.proto_of(t)?;
    let o = v.h.obj(p, Kind::Bound(Box::new((a.this, this, l))));
    v.h.add(o, k::length, Num(len), CF);
    let s = v.h.str(&format!("bound {name}"));
    v.h.add(o, k::name, s, CF);
    Ok(Obj(o))
}
fn function_string(v: &mut Vm, a: A) -> R<Val> {
    if !v.callable(a.this) { return Err(v.te("Function.prototype.toString requires that 'this' be a Function")); }
    let Obj(o) = a.this else { return Ok(Undef) };
    if let Kind::Func(c) = &v.h.o(o).kind { if !c.code.unit.native { let t = c.code.unit.src.get(c.src.0 as usize..c.src.1 as usize).unwrap_or("").to_string(); return Ok(v.h.str(&t)); } }
    let n = match v.own(o, k::name)? { Some((Str(s), _)) => v.h.flat(s).to_string(), _ => String::new() };
    let n = if n.starts_with('[') || n.chars().all(|c| super::lex::id_part(c)) || n.starts_with("get ") || n.starts_with("set ") { n } else { String::new() };
    Ok(v.h.str(&format!("function {n}() {{ [native code] }}")))
}
fn error_ctor(v: &mut Vm, a: A) -> R<Val> {
    let m = v.magic(a);
    let or = if m < 0 { v.p.error } else { v.p.errors[m as usize] };
    let p = v.proto_from(a.nt, or)?;
    let o = v.h.obj(p, Kind::Error);
    v.h.add(o, k::stack, Undef, HID);
    let skip = (m == 6) as u32;
    let msg = v.arg(a, skip);
    if msg != Undef { let s = v.to_str(msg)?; v.h.add(o, k::message, Str(s), HID); }
    if let Obj(x) = v.arg(a, 1 + skip) { if v.has(x, k::cause)? { let c = v.get(x, k::cause)?; v.h.add(o, k::cause, c, HID); } }
    if m == 6 { let e = v.arg(a, 0); let l = v.iterate(e)?; let l = v.array(l); v.h.add(o, k::errors, l, HID); }
    v.trace(o);
    Ok(Obj(o))
}
fn iter_next(v: &mut Vm, a: A) -> R<Val> {
    if let Obj(o) = a.this { if let Some(r) = v.advance(o)? { return Ok(match r { Some(x) => v.iter_result(x, false), None => v.iter_result(Undef, true) }); } }
    Err(v.te("next method called on incompatible receiver"))
}
fn gen_step(v: &mut Vm, a: A) -> R<Val> {
    if let Obj(o) = a.this { if matches!(v.h.o(o).kind, Kind::Gen(_)) && !v.in_chain(o, v.p.async_gen) { let (m, x) = (v.magic(a), v.arg(a, 0)); return v.gen_step(o, m as u8, x); } }
    Err(v.te("next method called on incompatible receiver"))
}

// ---- arrays ----
fn array_ctor(v: &mut Vm, a: A) -> R<Val> {
    let p = v.proto_from(a.nt, v.p.array)?;
    let l = v.args(a);
    let o = v.h.obj(p, Kind::Array(vec![]));
    if let [Num(n)] = l[..] { if n < 0.0 || n as u32 as f64 != n { return Err(v.re("Invalid array length")); } v.put(o, k::length, Num(n))?; } else if let Kind::Array(x) = &mut v.h.m(o).kind { *x = l; }
    Ok(Obj(o))
}
fn array_from(v: &mut Vm, a: A) -> R<Val> {
    let (src, f, this) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
    if f != Undef && !v.callable(f) { let s = v.show(f, 0); return Err(v.te(&format!("{s} is not a function"))); }
    let own = a.this == Obj(v.p.array_ctor) || !v.is_ctor(a.this);
    let m = v.method(src, k::iterator)?;
    if m != Undef {
        let o = if own { v.h.obj(v.p.array, Kind::Array(vec![])) } else { let r = v.construct(a.this, &[], a.this)?; v.to_obj(r)? };
        let (it, next) = v.get_iter(src, false)?;
        let mut i = 0u32;
        while let Some(mut x) = v.step_iter(it, next)? {
            if f != Undef { x = match v.call(f, this, &[x, Num(i as f64)]) { Ok(x) => x, Err(e) => return Err(v.close_iter(it, e)) }; }
            if let Err(e) = v.create(o, Key::int(i), x) { return Err(v.close_iter(it, e)); }
            i += 1;
        }
        v.put(o, k::length, Num(i as f64))?;
        return Ok(Obj(o));
    }
    let s = v.to_obj(src)?;
    let n = v.len(s)?;
    let o = if own { v.h.obj(v.p.array, Kind::Array(vec![])) } else { let r = v.construct(a.this, &[Num(n)], a.this)?; v.to_obj(r)? };
    let mut i = 0.0;
    while i < n { let key = v.num_key(i); let mut x = v.get(s, key)?; if f != Undef { x = v.call(f, this, &[x, Num(i)])?; } v.create(o, key, x)?; i += 1.0; }
    v.put(o, k::length, Num(n))?;
    Ok(Obj(o))
}
/// The list behind an ordinary array, when nothing unusual can happen while we use it.
fn dense(v: &mut Vm, o: O) -> Option<&mut Vec<Val>> { if v.h.o(o).proto != v.p.array { return None; } if let Kind::Array(a) = &mut v.h.m(o).kind { Some(a) } else { None } }
pub fn this_len(v: &mut Vm, a: A) -> R<(O, f64)> {
    if v.magic(a) & 64 != 0 { if let Obj(o) = a.this { if let Kind::Typed { .. } = v.h.o(o).kind { return match v.typed(o) { Some(t) => Ok((o, t.3 as f64)), None => Err(v.te("Cannot perform this on a detached ArrayBuffer")) }; } } return Err(v.te("this is not a typed array.")); }
    let o = v.to_obj(a.this)?;
    let n = v.len(o)?;
    Ok((o, n))
}
/// forEach, map, filter, some, every, find, findIndex, findLast, findLastIndex
pub fn each(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let m = v.magic(a);
    let typed = m & 64 != 0;
    let m = m & 63;
    let (f, this) = (v.arg(a, 0), v.arg(a, 1));
    if !v.callable(f) { let s = v.show(f, 0); return Err(v.te(&format!("{s} is not a function"))); }
    let out = match m { 1 if typed => v.typed_like(o, n)?, 1 => v.array_like(o, n)?, 2 if !typed => v.array_like(o, 0.0)?, _ => NIL };
    let mut kept = vec![];
    let mut to = 0u32;
    let back = m >= 7;
    let mut i = if back { n - 1.0 } else { 0.0 };
    while if back { i >= 0.0 } else { i < n } {
        let at = Num(i);
        let key = v.num_key(i);
        let quick = if let Kind::Array(x) = &v.h.o(o).kind { x.get(i as usize).copied().filter(|x| *x != Empty) } else { None };
        i += if back { -1.0 } else { 1.0 };
        let x = match quick { Some(x) => x, None => { if m < 5 && !typed && !v.has(o, key)? { continue; } v.get(o, key)? } };
        let r = v.call(f, this, &[x, at, Obj(o)])?;
        match m {
            0 => {}
            1 => if typed { v.put(out, key, r)? } else { v.create(out, key, r)? },
            2 => if v.truthy(r) { if typed { kept.push(x); v.h.temps.push(x); } else { v.create(out, Key::int(to), x)?; to += 1; } },
            3 => if v.truthy(r) { return Ok(Bool(true)); },
            4 => if !v.truthy(r) { return Ok(Bool(false)); },
            5 | 7 => if v.truthy(r) { return Ok(x); },
            _ => if v.truthy(r) { return Ok(at); },
        }
    }
    if typed && m == 2 { let out = v.typed_like(o, kept.len() as f64)?; for (i, x) in kept.into_iter().enumerate() { v.put(out, Key::int(i as u32), x)?; } return Ok(Obj(out)); }
    Ok(match m { 1 | 2 => Obj(out), 3 => Bool(false), 4 => Bool(true), 6 | 8 => Num(-1.0), _ => Undef })
}
pub fn reduce(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let back = v.magic(a) & 1 == 1;
    let f = v.arg(a, 0);
    if !v.callable(f) { let s = v.show(f, 0); return Err(v.te(&format!("{s} is not a function"))); }
    let mut acc = if a.n > 1 { Some(v.arg(a, 1)) } else { None };
    let mut i = 0.0;
    while i < n {
        let at = if back { n - 1.0 - i } else { i };
        i += 1.0;
        let key = v.num_key(at);
        if !v.has(o, key)? { continue; }
        let x = v.get(o, key)?;
        acc = Some(match acc { None => x, Some(p) => v.call(f, Undef, &[p, x, Num(at), Obj(o)])? });
    }
    acc.ok_or_else(|| v.te("Reduce of empty array with no initial value"))
}
/// indexOf, lastIndexOf, includes
pub fn index_of(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let m = v.magic(a) & 63;
    let miss = if m == 2 { Bool(false) } else { Num(-1.0) };
    if n == 0.0 { return Ok(miss); }
    let x = v.arg(a, 0);
    let from = v.arg(a, 1);
    if m == 1 {
        let from = if a.n > 1 { v.to_int(from)? } else { n - 1.0 };
        let mut i = if from >= 0.0 { from.min(n - 1.0) } else { n + from };
        while i >= 0.0 { let key = v.num_key(i); if v.has(o, key)? { let y = v.get(o, key)?; if v.strict_eq(x, y) { return Ok(Num(i)); } } i -= 1.0; }
        return Ok(miss);
    }
    let mut i = v.rel(from, n, 0.0)?;
    if let Some(l) = dense(v, o) {
        let l = if matches!(x, Str(_) | Big(_)) { l.clone() } else { let s = i as usize; let got = l.iter().skip(s).position(|y| match (x, *y) { (Num(a), Num(b)) => a == b || (m == 2 && a.is_nan() && b.is_nan()), (Undef, Empty) => m == 2, (a, b) => a == b }); return Ok(match got { Some(j) => if m == 2 { Bool(true) } else { Num((j + s) as f64) }, None => miss }); };
        for (j, y) in l.iter().enumerate().skip(i as usize) { if v.strict_eq(x, *y) { return Ok(if m == 2 { Bool(true) } else { Num(j as f64) }); } }
        return Ok(miss);
    }
    while i < n {
        let key = v.num_key(i);
        if m == 2 { let y = v.get(o, key)?; if v.same_zero(x, y) { return Ok(Bool(true)); } } else if v.has(o, key)? { let y = v.get(o, key)?; if v.strict_eq(x, y) { return Ok(Num(i)); } }
        i += 1.0;
    }
    Ok(miss)
}
pub fn join(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let local = v.magic(a) & 1 == 1;
    let sep = v.arg(a, 0);
    let sep = if sep == Undef || local { Flat::new(",") } else { v.to_flat(sep)? };
    if v.joining.contains(&o) { return Ok(Str(v.h.atoms[0].s)); }
    v.joining.push(o);
    let r = (|| {
        let mut out: Vec<Flat> = vec![];
        let mut size = 0;
        let mut i = 0.0;
        while i < n {
            let key = v.num_key(i);
            let x = v.get(o, key)?;
            let t = if x.nullish() { Flat::L([].into()) } else if local { let s = v.invoke(x, v.locale_key, &[])?; v.to_flat(s)? } else { v.to_flat(x)? };
            size += t.len() + sep.len();
            if size > 1 << 29 { return Err(v.re("Invalid string length")); }
            out.push(t);
            i += 1.0;
        }
        Ok(join_flat(&out, &sep))
    })();
    v.joining.pop();
    let f = r?;
    Ok(Str(v.h.str_flat(f)))
}
pub fn join_flat(l: &[Flat], sep: &Flat) -> Flat {
    if l.len() == 1 { return l[0].clone(); }
    if l.iter().chain([sep]).all(|f| matches!(f, Flat::L(_))) { let mut o = vec![]; for (i, f) in l.iter().enumerate() { if i > 0 { if let Flat::L(s) = sep { o.extend_from_slice(s); } } if let Flat::L(s) = f { o.extend_from_slice(s); } } return Flat::L(o.into()); }
    let mut o: Vec<u16> = vec![];
    for (i, f) in l.iter().enumerate() { if i > 0 { o.extend(sep.iter()); } o.extend(f.iter()); }
    Flat::units(&o)
}
fn push(v: &mut Vm, a: A) -> R<Val> {
    let l = v.args(a);
    if let Obj(o) = a.this { v.h.spent += l.len() * 16; if let Some(d) = dense(v, o) { d.extend(l); return Ok(Num(d.len() as f64)); } }
    let (o, mut n) = this_len(v, a)?;
    if n + l.len() as f64 > 9007199254740991.0 { return Err(v.te("Pushing elements past the maximum array length")); }
    for x in l { let key = v.num_key(n); v.put(o, key, x)?; n += 1.0; }
    v.put(o, k::length, Num(n))?;
    Ok(Num(n))
}
fn pop(v: &mut Vm, a: A) -> R<Val> {
    if let Obj(o) = a.this { if let Some(d) = dense(v, o) { if d.last() != Some(&Empty) { return Ok(d.pop().unwrap_or(Undef)); } } }
    let (o, n) = this_len(v, a)?;
    if n == 0.0 { v.put(o, k::length, Num(0.0))?; return Ok(Undef); }
    let key = v.num_key(n - 1.0);
    let x = v.get(o, key)?;
    if !v.delete(o, key)? { return Err(v.te("Cannot delete property")); }
    v.put(o, k::length, Num(n - 1.0))?;
    Ok(x)
}
/// Move one item, or its absence.
fn shift_item(v: &mut Vm, o: O, from: f64, to: f64) -> R<()> { let (f, t) = (v.num_key(from), v.num_key(to)); if v.has(o, f)? { let x = v.get(o, f)?; v.put(o, t, x) } else if v.delete(o, t)? { Ok(()) } else { Err(v.te("Cannot delete property")) } }
fn shift(v: &mut Vm, a: A) -> R<Val> {
    if let Obj(o) = a.this { if let Some(d) = dense(v, o) { if d.is_empty() { return Ok(Undef); } if d[0] != Empty { return Ok(d.remove(0)); } } }
    let (o, n) = this_len(v, a)?;
    if n == 0.0 { v.put(o, k::length, Num(0.0))?; return Ok(Undef); }
    let x = v.get(o, Key::int(0))?;
    let mut i = 1.0;
    while i < n { shift_item(v, o, i, i - 1.0)?; i += 1.0; }
    let key = v.num_key(n - 1.0);
    if !v.delete(o, key)? { return Err(v.te("Cannot delete property")); }
    v.put(o, k::length, Num(n - 1.0))?;
    Ok(x)
}
fn unshift(v: &mut Vm, a: A) -> R<Val> {
    let l = v.args(a);
    if let Obj(o) = a.this { if let Some(d) = dense(v, o) { d.splice(0..0, l); return Ok(Num(d.len() as f64)); } }
    let (o, n) = this_len(v, a)?;
    let c = l.len() as f64;
    if c > 0.0 {
        if n + c > 9007199254740991.0 { return Err(v.te("Array too long")); }
        let mut i = n;
        while i > 0.0 { shift_item(v, o, i - 1.0, i + c - 1.0)?; i -= 1.0; }
        for (i, x) in l.into_iter().enumerate() { v.put(o, Key::int(i as u32), x)?; }
    }
    v.put(o, k::length, Num(n + c))?;
    Ok(Num(n + c))
}
fn slice(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let (s, e) = (v.arg(a, 0), v.arg(a, 1));
    let s = v.rel(s, n, 0.0)?;
    let e = v.rel(e, n, n)?;
    let out = v.array_like(o, (e - s).max(0.0))?;
    if out.0 as usize >= v.h.objs.len() { return Ok(Undef); }
    if let (Some(d), true) = (dense(v, o).filter(|d| !d.contains(&Empty)).map(|d| d.get(s as usize..(e as usize).min(d.len()).max(s as usize)).unwrap_or(&[]).to_vec()), v.h.o(out).proto == v.p.array) { v.h.spent += d.len() * 16; if let Kind::Array(x) = &mut v.h.m(out).kind { *x = d; return Ok(Obj(out)); } }
    let (mut i, mut t) = (s, 0.0);
    while i < e { let key = v.num_key(i); if v.has(o, key)? { let x = v.get(o, key)?; let t = v.num_key(t); v.create(out, t, x)?; } i += 1.0; t += 1.0; }
    v.put(out, k::length, Num(t))?;
    Ok(Obj(out))
}
fn splice(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let mut l = v.args(a);
    let s = v.arg(a, 0);
    let s = v.rel(s, n, 0.0)?;
    let d = v.arg(a, 1);
    let del = if a.n == 0 { 0.0 } else if a.n == 1 { n - s } else { v.to_int(d)?.clamp(0.0, n - s) };
    l.drain(..l.len().min(2));
    let c = l.len() as f64;
    if n + c - del > 9007199254740991.0 { return Err(v.te("Array too long")); }
    let out = v.array_like(o, del)?;
    if v.h.o(out).proto == v.p.array { if let Some(d) = dense(v, o) { if !d.contains(&Empty) && d.len() as f64 == n { let gone: Vec<Val> = d.splice(s as usize..(s + del) as usize, l).collect(); if let Kind::Array(x) = &mut v.h.m(out).kind { *x = gone; } return Ok(Obj(out)); } } }
    let mut i = 0.0;
    while i < del { let key = v.num_key(s + i); if v.has(o, key)? { let x = v.get(o, key)?; let t = v.num_key(i); v.create(out, t, x)?; } i += 1.0; }
    v.put(out, k::length, Num(del))?;
    if c < del { let mut i = s; while i < n - del { shift_item(v, o, i + del, i + c)?; i += 1.0; } let mut i = n; while i > n - del + c { let key = v.num_key(i - 1.0); if !v.delete(o, key)? { return Err(v.te("Cannot delete property")); } i -= 1.0; } }
    else if c > del { let mut i = n - del; while i > s { shift_item(v, o, i + del - 1.0, i + c - 1.0)?; i -= 1.0; } }
    for (i, x) in l.into_iter().enumerate() { let key = v.num_key(s + i as f64); v.put(o, key, x)?; }
    v.put(o, k::length, Num(n - del + c))?;
    Ok(Obj(out))
}
fn concat(v: &mut Vm, a: A) -> R<Val> {
    let o = v.to_obj(a.this)?;
    let out = v.array_like(o, 0.0)?;
    let mut n = 0.0;
    let mut items = vec![Obj(o)];
    items.extend(v.args(a));
    for x in items {
        let spread = if let Obj(e) = x { match v.get(e, k::isConcatSpreadable)? { Undef => v.is_array(x)?, s => v.truthy(s) } } else { false };
        if let (Obj(e), true) = (x, spread) {
            let m = v.len(e)?;
            if n + m > 9007199254740991.0 { return Err(v.te("Array too long")); }
            let quick = dense(v, e).map(|d| d.clone());
            if let (Some(q), true) = (quick, v.h.o(out).proto == v.p.array) { v.h.spent += q.len() * 16; if let Kind::Array(d) = &mut v.h.m(out).kind { if d.len() as f64 == n { d.extend(q); n += m; continue; } } }
            let mut i = 0.0;
            while i < m { let key = v.num_key(i); if v.has(e, key)? { let y = v.get(e, key)?; let t = v.num_key(n); v.create(out, t, y)?; } i += 1.0; n += 1.0; }
        } else { let t = v.num_key(n); v.create(out, t, x)?; n += 1.0; }
    }
    v.put(out, k::length, Num(n))?;
    Ok(Obj(out))
}
pub fn reverse(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    if let Some(d) = dense(v, o) { d.reverse(); return Ok(Obj(o)); }
    let mut i = 0.0;
    while i < (n / 2.0).floor() {
        let (x, y) = (v.num_key(i), v.num_key(n - 1.0 - i));
        let hx = v.has(o, x)?;
        let a = if hx { v.get(o, x)? } else { Undef };
        let hy = v.has(o, y)?;
        let b = if hy { v.get(o, y)? } else { Undef };
        if hy { v.put(o, x, b)?; } else if hx && !v.delete(o, x)? { return Err(v.te("Cannot delete property")); }
        if hx { v.put(o, y, a)?; } else if hy && !v.delete(o, y)? { return Err(v.te("Cannot delete property")); }
        i += 1.0;
    }
    Ok(Obj(o))
}
fn sort(v: &mut Vm, a: A) -> R<Val> {
    let f = v.arg(a, 0);
    if f != Undef && !v.callable(f) { return Err(v.te("The comparison function must be either a function or undefined")); }
    let (o, n) = this_len(v, a)?;
    let new = v.magic(a) & 1 == 1;
    if new && n > 4294967295.0 { return Err(v.re("Invalid array length")); }
    let (mut items, mut undefs) = (vec![], 0);
    let mut i = 0.0;
    while i < n { let key = v.num_key(i); if new || v.has(o, key)? { let x = v.get(o, key)?; if x == Undef { undefs += 1 } else { items.push(x); v.h.temps.push(x); } } i += 1.0; }
    let mut items = v.sort(items, f)?;
    items.extend(std::iter::repeat_n(Undef, undefs));
    if new { return Ok(v.array(items)); }
    let k = items.len() as f64;
    if let Some(d) = dense(v, o) { if d.len() == items.len() { *d = items; return Ok(Obj(o)); } }
    for (i, x) in items.into_iter().enumerate() { v.put(o, Key::int(i as u32), x)?; }
    let mut i = k;
    while i < n { let key = v.num_key(i); if v.has(o, key)? && !v.delete(o, key)? { return Err(v.te("Cannot delete property")); } i += 1.0; }
    Ok(Obj(o))
}
pub fn fill(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let mut x = v.arg(a, 0);
    if v.magic(a) & 64 != 0 { let ty = v.typed(o).map_or(Ty::U8, |t| t.0); x = if matches!(ty, Ty::I64 | Ty::U64) { Big(v.to_big(x)?) } else { Num(v.to_num(x)?) }; }
    let (s, e) = (v.arg(a, 1), v.arg(a, 2));
    let s = v.rel(s, n, 0.0)?;
    let e = v.rel(e, n, n)?;
    if v.magic(a) & 64 != 0 && v.typed(o).is_none() { return Err(v.te("Cannot fill a detached ArrayBuffer")); }
    if let Some(d) = dense(v, o) { let e = (e as usize).min(d.len()); if (s as usize) < e { d[s as usize..e].fill(x); } return Ok(Obj(o)); }
    let mut i = s;
    while i < e { let key = v.num_key(i); v.put(o, key, x)?; i += 1.0; }
    Ok(Obj(o))
}
pub fn copy_within(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let (t, s, e) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
    let mut t = v.rel(t, n, 0.0)?;
    let mut s = v.rel(s, n, 0.0)?;
    let e = v.rel(e, n, n)?;
    let mut c = (e - s).min(n - t);
    let mut d = 1.0;
    if s < t && t < s + c { d = -1.0; s += c - 1.0; t += c - 1.0; }
    while c > 0.0 { shift_item(v, o, s, t)?; s += d; t += d; c -= 1.0; }
    Ok(Obj(o))
}
pub fn array_iter(v: &mut Vm, a: A) -> R<Val> {
    let m = v.magic(a);
    let o = if m & 64 != 0 { this_len(v, a)?.0 } else { v.to_obj(a.this)? };
    Ok(Obj(v.h.obj(v.p.array_iter, Kind::ArrayIter(Obj(o), 0, match m & 3 { 0 => It::Keys, 1 => It::Vals, _ => It::Both }))))
}
pub fn at(v: &mut Vm, a: A) -> R<Val> { let (o, n) = this_len(v, a)?; let i = v.arg(a, 0); let i = v.to_int(i)?; let i = if i < 0.0 { n + i } else { i }; if i < 0.0 || i >= n { return Ok(Undef); } let key = v.num_key(i); v.get(o, key) }
fn flat(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let map = v.magic(a) == 1;
    let (f, this) = (v.arg(a, 0), v.arg(a, 1));
    let depth = if map { if !v.callable(f) { return Err(v.te("flatMap mapper function is not callable")); } 1.0 } else if f == Undef { 1.0 } else { v.to_int(f)? };
    let out = v.array_like(o, 0.0)?;
    fn go(v: &mut Vm, o: O, n: f64, depth: f64, f: Option<(Val, Val)>, out: O, to: &mut f64) -> R<()> {
        v.guard()?;
        let mut i = 0.0;
        while i < n {
            let key = v.num_key(i);
            if v.has(o, key)? {
                let mut x = v.get(o, key)?;
                if let Some((f, t)) = f { x = v.call(f, t, &[x, Num(i), Obj(o)])?; }
                if let (Obj(e), true) = (x, depth > 0.0 && v.is_array(x)?) { let m = v.len(e)?; v.natives += 1; let r = go(v, e, m, depth - 1.0, None, out, to); v.natives -= 1; r?; } else { let key = v.num_key(*to); v.create(out, key, x)?; *to += 1.0; }
            }
            i += 1.0;
        }
        Ok(())
    }
    go(v, o, n, depth, if map { Some((f, this)) } else { None }, out, &mut 0.0)?;
    Ok(Obj(out))
}
/// toReversed, with, toSpliced
fn copied(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let m = v.magic(a);
    let mut l = v.args(a);
    let (x, y) = (v.arg(a, 0), v.arg(a, 1));
    let mut at = 0.0;
    let mut del = 0.0;
    if m == 1 { at = v.to_int(x)?; if at < 0.0 { at += n; } if at < 0.0 || at >= n { return Err(v.re("Invalid index")); } }
    if m == 2 { at = v.rel(x, n, 0.0)?; del = if a.n == 0 { 0.0 } else if a.n == 1 { n - at } else { v.to_int(y)?.clamp(0.0, n - at) }; if n - del + (a.n as f64 - 2.0).max(0.0) > 9007199254740991.0 { return Err(v.te("Array too long")); } }
    if n > 4294967295.0 { return Err(v.re("Invalid array length")); }
    let mut out = vec![];
    for i in 0..n as u32 { let i = if m == 0 { n as u32 - 1 - i } else { i }; if m == 1 && i as f64 == at { out.push(y); continue; } if m == 2 && i as f64 >= at && (i as f64) < at + del { out.push(Undef); continue; } let x = v.get(o, Key::int(i))?; out.push(x); v.h.temps.push(x); }
    if m == 2 { l.drain(..l.len().min(2)); out.splice(at as usize..(at + del) as usize, l); }
    Ok(v.array(out))
}
fn array_string(v: &mut Vm, a: A) -> R<Val> { let o = v.to_obj(a.this)?; let f = v.get(o, k::join)?; if v.callable(f) { return v.call(f, Obj(o), &[]); } object_string(v, A { this: Obj(o), ..a }) }
const ARRAY: &[(&str, u32, F, i32)] = &[
    ("at", 1, at, 0), ("concat", 1, concat, 0), ("copyWithin", 2, copy_within, 0), ("fill", 1, fill, 0), ("find", 1, each, 5), ("findIndex", 1, each, 6), ("findLast", 1, each, 7), ("findLastIndex", 1, each, 8), ("lastIndexOf", 1, index_of, 1), ("pop", 0, pop, 0), ("push", 1, push, 0), ("reverse", 0, reverse, 0), ("shift", 0, shift, 0), ("unshift", 1, unshift, 0),
    ("slice", 2, slice, 0), ("sort", 1, sort, 0), ("splice", 2, splice, 0), ("includes", 1, index_of, 2), ("indexOf", 1, index_of, 0), ("join", 1, join, 0), ("keys", 0, array_iter, 0), ("entries", 0, array_iter, 2), ("values", 0, array_iter, 1), ("forEach", 1, each, 0), ("filter", 1, each, 2), ("flat", 0, flat, 0), ("flatMap", 1, flat, 1), ("map", 1, each, 1), ("every", 1, each, 4), ("some", 1, each, 3), ("reduce", 1, reduce, 0),
    ("reduceRight", 1, reduce, 1), ("toReversed", 0, copied, 0), ("toSorted", 1, sort, 1), ("toSpliced", 2, copied, 2), ("with", 2, copied, 1), ("toLocaleString", 0, join, 1), ("toString", 0, array_string, 0),
];

// ---- numbers ----
fn parse_int(v: &mut Vm, a: A) -> R<Val> {
    if let (Num(n), true) = (v.arg(a, 0), a.n == 1) { if n.fract() == 0.0 && n.abs() < 1e15 && n != 0.0 { return Ok(Num(n)); } }
    let x = v.arg(a, 0);
    let s = v.to_string(x)?;
    let r = v.arg(a, 1);
    let mut r = v.to_i32(r)?;
    let mut t = s.trim_start_matches(num::blank);
    let neg = t.starts_with('-');
    t = t.strip_prefix(['-', '+']).unwrap_or(t);
    if (r == 0 || r == 16) && (t.starts_with("0x") || t.starts_with("0X")) { t = &t[2..]; r = 16; }
    if r == 0 { r = 10; }
    if !(2..=36).contains(&r) { return Ok(Num(f64::NAN)); }
    let end = t.find(|c: char| !c.is_digit(r as u32)).unwrap_or(t.len());
    if end == 0 { return Ok(Num(f64::NAN)); }
    let n = if r == 10 { t[..end].parse().unwrap_or(f64::NAN) } else { super::big::Big::digits(&t[..end], r as u32).map_or(f64::NAN, |b| b.to_f64()) };
    Ok(Num(if neg { -n } else { n }))
}
fn number_string(v: &mut Vm, a: A) -> R<Val> {
    let Num(n) = v.this_prim(a, k::number)? else { return Ok(Undef) };
    let m = v.magic(a);
    let x = v.arg(a, 0);
    if m == 0 { let r = if x == Undef { 10.0 } else { v.to_int(x)? }; if !(2.0..=36.0).contains(&r) { return Err(v.re("toString() radix must be between 2 and 36")); } if r == 10.0 { return v.to_str(Num(n)).map(Str); } return Ok(v.h.str(&num::radix(n, r as u32))); }
    let d = v.to_int(x)?;
    if m == 1 { if !(0.0..=100.0).contains(&d) { return Err(v.re("toFixed() digits argument must be between 0 and 100")); } if !n.is_finite() { return Ok(v.h.str(&num::text(n))); } return Ok(v.h.str(&num::fixed(n, d as usize))); }
    if (m == 3 && x == Undef) || !n.is_finite() { return Ok(v.h.str(&num::text(n))); }
    if m == 2 { if !(0.0..=100.0).contains(&d) { return Err(v.re("toExponential() argument must be between 0 and 100")); } return Ok(v.h.str(&num::exponential(n, if x == Undef { None } else { Some(d as usize) }))); }
    if !(1.0..=100.0).contains(&d) { return Err(v.re("toPrecision() argument must be between 1 and 100")); }
    Ok(v.h.str(&num::precision(n, d as usize)))
}
fn big_n(v: &mut Vm, a: A) -> R<Val> { let n = v.arg(a, 0); let n = v.to_index(n)?; let b = v.arg(a, 1); let b = v.to_big(b)?; let r = v.h.get_big(b).as_n(n.min(1 << 30), v.magic(a) == 1); Ok(v.h.big(r)) }

// ---- Map and Set ----
fn collection(v: &mut Vm, a: A) -> R<Val> {
    let m = v.magic(a);
    if a.nt == Undef { return Err(v.te("Constructor requires 'new'")); }
    let or = [v.p.map, v.p.set, v.p.weak_map, v.p.weak_set][m as usize];
    let p = v.proto_from(a.nt, or)?;
    let o = v.h.obj(p, match m { 0 => Kind::Map(Box::default()), 1 => Kind::Set(Box::default()), 2 => Kind::WeakMap(Box::default()), _ => Kind::WeakSet(Box::default()) });
    let src = v.arg(a, 0);
    if src.nullish() { return Ok(Obj(o)); }
    let add = v.get(o, if m % 2 == 0 { k::set } else { k::add })?;
    if !v.callable(add) { return Err(v.te("'add' or 'set' is not a function")); }
    let (it, next) = v.get_iter(src, false)?;
    while let Some(x) = v.step_iter(it, next)? {
        let r = if m % 2 == 1 { v.call(add, Obj(o), &[x]) } else if let Obj(e) = x { v.get(e, Key::int(0)).and_then(|a| { let b = v.get(e, Key::int(1))?; v.call(add, Obj(o), &[a, b]) }) } else { let s = v.show(x, 0); Err(v.te(&format!("Iterator value {s} is not an entry object"))) };
        if let Err(e) = r { return Err(v.close_iter(it, e)); }
    }
    Ok(Obj(o))
}
fn weak(v: &mut Vm, a: A) -> R<&mut Map<u32, Val>> {
    let set = v.magic(a) == 3;
    let o = a.this.obj().unwrap_or(NIL);
    let ok = match v.h.o(o).kind { Kind::WeakMap(_) => !set, Kind::WeakSet(_) => set, _ => false };
    if !ok { return Err(v.te("Method called on incompatible receiver: not a weak collection")); }
    match &mut v.h.m(o).kind { Kind::WeakMap(m) | Kind::WeakSet(m) => Ok(m), _ => unreachable!() }
}
fn weak_key(x: Val) -> Option<u32> { match x { Obj(o) => Some(o.0), Sym(s) => Some(s.0 | 1 << 31), _ => None } }
fn map_get(v: &mut Vm, a: A) -> R<Val> { let x = v.arg(a, 0); if v.magic(a) == 2 { let m = weak(v, a)?; return Ok(weak_key(x).and_then(|x| m.get(&x).copied()).unwrap_or(Undef)); } v.omap(a)?; let key = v.h.map_key(x); let m = v.omap(a)?; Ok(m.at.get(&key).and_then(|&i| m.items[i as usize]).map_or(Undef, |x| x.1)) }
fn map_has(v: &mut Vm, a: A) -> R<Val> { let x = v.arg(a, 0); if v.magic(a) > 1 { let m = weak(v, a)?; return Ok(Bool(weak_key(x).is_some_and(|x| m.contains_key(&x)))); } v.omap(a)?; let key = v.h.map_key(x); Ok(Bool(v.omap(a)?.at.contains_key(&key))) }
fn map_set(v: &mut Vm, a: A) -> R<Val> {
    let (mut x, y, m) = (v.arg(a, 0), v.arg(a, 1), v.magic(a));
    if m > 1 { weak(v, a)?; if !v.can_weak(x) { let s = v.show(x, 0); return Err(v.te(&format!("Invalid value used as weak map key: {s}"))); } let key = weak_key(x).unwrap_or(0); weak(v, a)?.insert(key, y); return Ok(a.this); }
    let y = if m == 1 { x } else { y };
    v.omap(a)?;
    if x == Num(0.0) { x = Num(0.0); }
    let y = if m == 1 && x == Num(0.0) { x } else { y };
    let key = v.h.map_key(x);
    v.h.spent += 80;
    let map = v.omap(a)?;
    match map.at.get(&key) { Some(&i) => { if let Some(e) = &mut map.items[i as usize] { e.1 = if m == 1 { e.0 } else { y }; } } None => { map.at.insert(key, map.items.len() as u32); map.items.push(Some((x, y))); map.live += 1; } }
    Ok(a.this)
}
fn map_delete(v: &mut Vm, a: A) -> R<Val> {
    let x = v.arg(a, 0);
    if v.magic(a) > 1 { let m = weak(v, a)?; return Ok(Bool(weak_key(x).is_some_and(|x| m.remove(&x).is_some()))); }
    v.omap(a)?;
    let key = v.h.map_key(x);
    let m = v.omap(a)?;
    Ok(Bool(match m.at.remove(&key) { Some(i) => { m.items[i as usize] = None; m.live -= 1; if m.live == 0 && m.items.len() > 64 { /* running iterators only move forward, so gaps stay */ } true } None => false }))
}
fn map_each(v: &mut Vm, a: A) -> R<Val> {
    v.omap(a)?;
    let (f, t) = (v.arg(a, 0), v.arg(a, 1));
    if !v.callable(f) { let s = v.show(f, 0); return Err(v.te(&format!("{s} is not a function"))); }
    let mut i = 0;
    loop { let m = v.omap(a)?; if i >= m.items.len() { return Ok(Undef); } if let Some((x, y)) = m.items[i] { v.call(f, t, &[y, x, a.this])?; } i += 1; }
}
fn map_iter(v: &mut Vm, a: A) -> R<Val> {
    let m = v.magic(a);
    let set = m >= 4;
    let Obj(o) = a.this else { return Err(v.te("Method called on incompatible receiver")) };
    if !(if set { matches!(v.h.o(o).kind, Kind::Set(_)) } else { matches!(v.h.o(o).kind, Kind::Map(_)) }) { return Err(v.te("Method called on incompatible receiver")); }
    let p = if set { v.p.set_iter } else { v.p.map_iter };
    Ok(Obj(v.h.obj(p, Kind::MapIter(o, 0, match m % 4 { 0 => It::Keys, 1 => It::Vals, _ => It::Both }))))
}
fn registry(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("not a FinalizationRegistry")) };
    if !matches!(v.h.o(o).kind, Kind::Registry(_)) { return Err(v.te("not a FinalizationRegistry")); }
    let (t, h, u) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
    if !v.can_weak(t) { return Err(v.te("FinalizationRegistry: target must be an object")); }
    if v.magic(a) == 1 { let Kind::Registry(r) = &mut v.h.m(o).kind else { return Ok(Undef) }; let n = r.1.len(); r.1.retain(|x| x.2 != t); return Ok(Bool(r.1.len() < n)); }
    if t == h { return Err(v.te("FinalizationRegistry: target and held value must not be the same")); }
    if u != Undef && !v.can_weak(u) { return Err(v.te("FinalizationRegistry: invalid unregister token")); }
    if let Kind::Registry(r) = &mut v.h.m(o).kind { r.1.push((t, h, u)); }
    Ok(Undef)
}

fn reflect(v: &mut Vm, a: A) -> R<Val> {
    let m = v.magic(a);
    let (t, x, y) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
    if m == 0 { if !v.callable(t) { return Err(v.te("Function.prototype.apply was called on a value that is not a function")); } let l = v.list(y)?; return v.call(t, x, &l); }
    if m == 1 { let nt = if a.n > 2 { y } else { t }; if !v.is_ctor(t) || !v.is_ctor(nt) { return Err(v.te("target is not a constructor")); } let l = v.list(x)?; return v.construct(t, &l, nt); }
    let Obj(o) = t else { return Err(v.te("Reflect method called on non-object")) };
    if matches!(m, 6 | 8 | 9 | 10 | 12) {
        return Ok(match m { 6 => v.proto_of(o)?.into(), 8 => Bool(v.extensible(o)?), 9 => { let ks = v.keys(o)?; let l = ks.into_iter().map(|x| v.h.key_val(x)).collect(); v.array(l) } 10 => Bool(v.prevent_ext(o)?), _ => { let p = match x { Obj(p) => p, Null => NIL, _ => return Err(v.te("Object prototype may only be an Object or null")) }; Bool(v.set_proto(o, p)?) } });
    }
    let key = v.to_key(x)?;
    Ok(match m {
        2 => { let d = v.to_desc(y)?; Bool(v.define(o, key, d)?) }
        3 => Bool(v.delete(o, key)?),
        4 => { let r = if a.n > 2 { y } else { t }; v.get_from(o, key, r)? }
        5 => v.own_desc(o, key)?,
        7 => Bool(v.has(o, key)?),
        _ => { let r = if a.n > 3 { v.arg(a, 3) } else { t }; Bool(v.set(o, key, y, r)?) }
    })
}

// ---- JSON ----
struct Json<'a> { b: &'a Flat, i: usize, depth: u32 }
impl Json<'_> {
    fn at(&self) -> u16 { if self.i < self.b.len() { self.b.at(self.i) } else { 0 } }
    fn ws(&mut self) { while self.i < self.b.len() && matches!(self.at(), 32 | 9 | 10 | 13) { self.i += 1; } }
    fn bad(&self, v: &mut Vm) -> Val {
        if self.i >= self.b.len() { return v.se("Unexpected end of JSON input"); }
        let c = String::from_utf16_lossy(&[self.at()]);
        let t = self.b.to_string();
        let t = if t.chars().count() > 40 { format!("{}...", t.chars().take(40).collect::<String>()) } else { t };
        v.se(&format!("Unexpected token '{c}', \"{t}\" is not valid JSON"))
    }
    fn word(&mut self, v: &mut Vm, w: &str, x: Val) -> R<Val> { for c in w.bytes() { if self.i >= self.b.len() || self.at() != c as u16 { return Err(self.bad(v)); } self.i += 1; } Ok(x) }
    fn value(&mut self, v: &mut Vm) -> R<Val> {
        self.ws();
        self.depth += 1;
        if self.depth > 4000 { return Err(v.re("Maximum call stack size exceeded")); }
        let r = match self.at() as u8 {
            b'{' if self.at() < 256 => {
                self.i += 1;
                let o = v.new_obj();
                self.ws();
                if self.at() == 125 { self.i += 1; } else {
                    loop {
                        self.ws();
                        if self.at() != 34 { return Err(self.bad(v)); }
                        let f = self.string(v)?;
                        let key = v.h.atom_flat(&f);
                        self.ws();
                        if self.at() != 58 { return Err(self.bad(v)); }
                        self.i += 1;
                        let x = self.value(v)?;
                        match v.h.find(o, key) { Some((s, _)) => v.h.m(o).slots[s as usize] = x, None => v.h.add(o, key, x, ALL) }
                        self.ws();
                        match self.at() { 44 => self.i += 1, 125 => { self.i += 1; break; } _ => return Err(self.bad(v)) }
                    }
                }
                Obj(o)
            }
            b'[' if self.at() < 256 => {
                self.i += 1;
                let mut l = vec![];
                self.ws();
                if self.at() == 93 { self.i += 1; } else { loop { l.push(self.value(v)?); self.ws(); match self.at() { 44 => self.i += 1, 93 => { self.i += 1; break; } _ => return Err(self.bad(v)) } } }
                v.array(l)
            }
            b'"' if self.at() < 256 => { let f = self.string(v)?; Str(v.h.str_flat(f)) }
            b't' if self.at() < 256 => self.word(v, "true", Bool(true))?,
            b'f' if self.at() < 256 => self.word(v, "false", Bool(false))?,
            b'n' if self.at() < 256 => self.word(v, "null", Null)?,
            _ => {
                let s = self.i;
                let digits = |j: &mut Self| { let s = j.i; while (48..58).contains(&j.at()) { j.i += 1; } j.i > s };
                if self.at() == 45 { self.i += 1; }
                if self.at() == 48 { self.i += 1; } else if !digits(self) { return Err(self.bad(v)); }
                if self.at() == 46 { self.i += 1; if !digits(self) { return Err(self.bad(v)); } }
                if matches!(self.at(), 101 | 69) { self.i += 1; if matches!(self.at(), 43 | 45) { self.i += 1; } if !digits(self) { return Err(self.bad(v)); } }
                Num(self.b.slice(s, self.i).to_string().parse().unwrap_or(f64::NAN))
            }
        };
        self.depth -= 1;
        Ok(r)
    }
    fn string(&mut self, v: &mut Vm) -> R<Flat> {
        self.i += 1;
        let s = self.i;
        while self.i < self.b.len() && !matches!(self.at(), 34 | 92) && self.at() >= 32 { self.i += 1; }
        if self.i < self.b.len() && self.at() == 34 { self.i += 1; return Ok(self.b.slice(s, self.i - 1)); }
        let mut o: Vec<u16> = self.b.slice(s, self.i).to_units();
        loop {
            if self.i >= self.b.len() { return Err(v.se("Unterminated string in JSON")); }
            let c = self.at();
            if c < 32 { return Err(self.bad(v)); }
            self.i += 1;
            if c == 34 { return Ok(Flat::units(&o)); }
            if c != 92 { o.push(c); continue; }
            let e = self.at();
            self.i += 1;
            o.push(match e as u8 { b'"' | b'\\' | b'/' => e, b'b' => 8, b'f' => 12, b'n' => 10, b'r' => 13, b't' => 9, b'u' => { let mut n = 0u32; for _ in 0..4 { let Some(d) = char::from_u32(self.at() as u32).and_then(|c| c.to_digit(16)) else { return Err(self.bad(v)) }; n = n * 16 + d; self.i += 1; } n as u16 } _ => { self.i -= 1; return Err(self.bad(v)); } });
        }
    }
}
fn json_parse(v: &mut Vm, a: A) -> R<Val> {
    let x = v.arg(a, 0);
    let t = v.to_flat(x)?;
    let mut j = Json { b: &t, i: 0, depth: 0 };
    let r = j.value(v)?;
    j.ws();
    if j.i < t.len() { return Err(j.bad(v)); }
    let f = v.arg(a, 1);
    if !v.callable(f) { return Ok(r); }
    fn walk(v: &mut Vm, holder: O, key: Key, f: Val) -> R<Val> {
        v.guard()?;
        let x = v.get(holder, key)?;
        if let Obj(o) = x {
            let ks: Vec<Key> = if v.is_array(x)? { (0..v.len(o)? as u32).map(Key::int).collect() } else { let ks = v.keys(o)?; let mut out = vec![]; for x in ks { if !v.h.is_sym(x) && v.own(o, x)?.is_some_and(|y| y.1 & EN != 0) { out.push(x); } } out };
            for x in ks { v.natives += 1; let r = walk(v, o, x, f); v.natives -= 1; let r = r?; if r == Undef { v.delete(o, x)?; } else { v.define(o, x, Desc::data(r, ALL))?; } }
        }
        let kv = v.h.key_val(key);
        v.call(f, Obj(holder), &[kv, x])
    }
    let root = v.new_obj();
    v.h.add(root, k::empty, r, ALL);
    walk(v, root, k::empty, f)
}
pub fn quote(f: &Flat, out: &mut Vec<u16>) {
    out.push(34);
    let n = f.len();
    for i in 0..n {
        let c = f.at(i);
        match c {
            34 | 92 => out.extend([92, c]), 8 => out.extend([92, 98]), 12 => out.extend([92, 102]), 10 => out.extend([92, 110]), 13 => out.extend([92, 114]), 9 => out.extend([92, 116]),
            c if c < 32 || ((0xD800..0xDC00).contains(&c) && !(i + 1 < n && (0xDC00..0xE000).contains(&f.at(i + 1)))) || ((0xDC00..0xE000).contains(&c) && !(i > 0 && (0xD800..0xDC00).contains(&f.at(i - 1)))) => out.extend(format!("\\u{c:04x}").encode_utf16()),
            c => out.push(c),
        }
    }
    out.push(34);
}
struct Out { f: Val, only: Option<Vec<Key>>, gap: Vec<u16>, pad: Vec<u16>, out: Vec<u16>, seen: Vec<O> }
fn json_stringify(v: &mut Vm, a: A) -> R<Val> {
    let (x, f, g) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
    let mut s = Out { f: if v.callable(f) { f } else { Undef }, only: None, gap: vec![], pad: vec![], out: vec![], seen: vec![] };
    if s.f == Undef && v.is_array(f)? {
        let mut l = vec![];
        for x in v.list(f)? { let ok = match x { Str(_) | Num(_) => true, Obj(o) => matches!(v.h.o(o).kind, Kind::Prim(Str(_) | Num(_))), _ => false }; if ok { let t = v.to_str(x)?; let key = v.h.str_key(t); if !l.contains(&key) { l.push(key); } } }
        s.only = Some(l);
    }
    let g = if let Obj(o) = g { match v.h.o(o).kind { Kind::Prim(Num(_)) => Num(v.to_num(g)?), Kind::Prim(Str(_)) => Str(v.to_str(g)?), _ => g } } else { g };
    match g { Num(_) => s.gap = vec![32; v.to_int(g)?.clamp(0.0, 10.0) as usize], Str(t) => { let f = v.h.flat(t); s.gap = f.iter().take(10).collect(); } _ => {} }
    let root = v.new_obj();
    v.h.add(root, k::empty, x, ALL);
    if !write(v, &mut s, root, k::empty, x)? { return Ok(Undef); }
    let f = Flat::units(&s.out);
    Ok(Str(v.h.str_flat(f)))
}
fn write(v: &mut Vm, s: &mut Out, holder: O, key: Key, mut x: Val) -> R<bool> {
    if matches!(x, Obj(_) | Big(_)) { let f = v.get_v(x, k::toJSON)?; if v.callable(f) { let kv = v.h.key_val(key); x = v.call(f, x, &[kv])?; } }
    if s.f != Undef { let kv = v.h.key_val(key); x = v.call(s.f, Obj(holder), &[kv, x])?; }
    if let Obj(o) = x { match v.h.o(o).kind { Kind::Prim(Num(_)) => x = Num(v.to_num(x)?), Kind::Prim(Str(_)) => x = Str(v.to_str(x)?), Kind::Prim(b @ (Bool(_) | Big(_))) => x = b, _ => {} } }
    match x {
        Null => s.out.extend("null".encode_utf16()), Bool(b) => s.out.extend(if b { "true" } else { "false" }.encode_utf16()),
        Num(n) => s.out.extend(if n.is_finite() { num::text(n) } else { "null".into() }.encode_utf16()),
        Str(t) => { let f = v.h.flat(t); quote(&f, &mut s.out); }
        Big(_) => return Err(v.te("Do not know how to serialize a BigInt")),
        Obj(o) if !v.callable(x) => {
            if s.seen.contains(&o) { return Err(v.te("Converting circular structure to JSON")); }
            v.guard()?;
            if s.out.len() > 1 << 28 { return Err(v.re("Invalid string length")); }
            s.seen.push(o);
            let old = s.pad.len();
            let gap = s.gap.clone();
            s.pad.extend(&gap);
            let array = v.is_array(x)?;
            s.out.push(if array { 91 } else { 123 });
            let mut any = false;
            let sep = |s: &mut Out, any: bool| { if any { s.out.push(44); } if !s.gap.is_empty() { s.out.push(10); let p = s.pad.clone(); s.out.extend(p); } };
            v.natives += 1;
            let r = (|| {
                if array { for i in 0..v.len(o)? as u32 { sep(s, any); any = true; let y = v.get(o, Key::int(i))?; if !write(v, s, o, Key::int(i), y)? { s.out.extend("null".encode_utf16()); } } } else {
                    let ks = match &s.only { Some(l) => l.clone(), None => { let mut out = vec![]; for x in v.keys(o)? { if !v.h.is_sym(x) && (matches!(v.h.o(o).kind, Kind::Plain) && v.h.o(o).shape != DICT && v.h.find(o, x).is_some_and(|f| f.1 & EN != 0) || v.own(o, x)?.is_some_and(|f| f.1 & EN != 0)) { out.push(x); } } out } };
                    for key in ks {
                        let y = v.get(o, key)?;
                        let at = s.out.len();
                        sep(s, any);
                        let kv = v.h.key_val(key);
                        if let Str(t) = kv { let f = v.h.flat(t); quote(&f, &mut s.out); }
                        s.out.push(58);
                        if !s.gap.is_empty() { s.out.push(32); }
                        if write(v, s, o, key, y)? { any = true; } else { s.out.truncate(at); }
                    }
                }
                Ok::<(), Val>(())
            })();
            v.natives -= 1;
            r?;
            s.pad.truncate(old);
            if any && !s.gap.is_empty() { s.out.push(10); let p = s.pad.clone(); s.out.extend(p); }
            s.out.push(if array { 93 } else { 125 });
            s.seen.pop();
        }
        _ => return Ok(false),
    }
    Ok(true)
}
