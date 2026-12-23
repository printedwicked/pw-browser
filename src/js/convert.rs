//! Turning values into other kinds of value, and the operators that depend on it.

use super::compile::Op;
use super::heap::{Val::*, *};
use super::{big, num, Vm, R};
use std::cmp::Ordering;

impl Vm {
    pub fn arg(&self, a: A, i: u32) -> Val { if i < a.n { self.stack[(a.base + i) as usize] } else { Undef } }
    pub fn args(&self, a: A) -> Vec<Val> { self.stack[a.base as usize..(a.base + a.n) as usize].to_vec() }
    pub fn magic(&self, a: A) -> i32 { if let Kind::Native(n) = &self.h.o(a.f).kind { n.magic } else { 0 } }
    pub fn data(&self, a: A, i: usize) -> Val { if let Kind::Native(n) = &self.h.o(a.f).kind { n.data.get(i).copied().unwrap_or(Undef) } else { Undef } }

    #[inline]
    pub fn truthy(&self, v: Val) -> bool {
        match v { Bool(b) => b, Undef | Null | Empty => false, Num(n) => !(n == 0.0 || n.is_nan()), Str(s) => self.h.slen(s) > 0, Big(b) => !self.h.get_big(b).is_zero(), Obj(_) | Sym(_) => true }
    }
    pub fn callable(&self, v: Val) -> bool { matches!(v, Obj(o) if matches!(self.h.o(o).kind, Kind::Func(_) | Kind::Native(_) | Kind::Bound(_) | Kind::Proxy(_, _, true))) }
    /// A property that must be callable or missing.
    pub fn method(&mut self, v: Val, key: Key) -> R<Val> {
        let f = self.get_v(v, key)?;
        if f.nullish() { return Ok(Undef); }
        if !self.callable(f) { let n = self.h.key_text(key); let s = self.show(f, 0); return Err(self.te(&format!("{s} returned for property '{n}' is not a function"))); }
        Ok(f)
    }
    pub fn invoke(&mut self, v: Val, key: Key, args: &[Val]) -> R<Val> {
        let f = self.get_v(v, key)?;
        if !self.callable(f) { let n = self.h.key_text(key); return Err(self.te(&format!("{n} is not a function"))); }
        self.call(f, v, args)
    }
    pub fn to_prim(&mut self, v: Val, hint: Key) -> R<Val> {
        let Obj(o) = v else { return Ok(v) };
        let f = self.method(v, k::toPrimitive)?;
        if f != Undef {
            let h = self.h.key_val(hint);
            let r = self.call(f, v, &[h])?;
            if matches!(r, Obj(_)) { return Err(self.te("Cannot convert object to primitive value")); }
            return Ok(r);
        }
        for key in if hint == k::string { [k::toString, k::valueOf] } else { [k::valueOf, k::toString] } {
            let f = self.get(o, key)?;
            if self.callable(f) { let r = self.call(f, v, &[])?; if !matches!(r, Obj(_)) { return Ok(r); } }
        }
        Err(self.te("Cannot convert object to primitive value"))
    }
    pub fn numeric(&mut self, v: Val) -> R<Val> {
        match self.to_prim(v, k::number)? { v @ (Num(_) | Big(_)) => Ok(v), v => self.to_num(v).map(Num) }
    }
    pub fn to_num(&mut self, v: Val) -> R<f64> {
        Ok(match v {
            Num(n) => n, Undef | Empty => f64::NAN, Null => 0.0, Bool(b) => b as u8 as f64,
            Str(s) => { let f = self.h.flat(s); num::parse(&f.to_string()) }
            Sym(_) => return Err(self.te("Cannot convert a Symbol value to a number")),
            Big(_) => return Err(self.te("Cannot convert a BigInt value to a number")),
            Obj(_) => { let p = self.to_prim(v, k::number)?; return self.to_num(p); }
        })
    }
    /// Whole number, with NaN as zero.
    pub fn to_int(&mut self, v: Val) -> R<f64> { let n = self.to_num(v)?; Ok(if n.is_nan() { 0.0 } else { n.trunc() + 0.0 }) }
    pub fn to_i32(&mut self, v: Val) -> R<i32> { self.to_num(v).map(num::to_i32) }
    pub fn to_len(&mut self, v: Val) -> R<f64> { Ok(self.to_int(v)?.clamp(0.0, 9007199254740991.0)) }
    /// A whole number that can be an offset or size.
    pub fn to_index(&mut self, v: Val) -> R<usize> { let n = self.to_int(v)?; if !(0.0..=9007199254740991.0).contains(&n) { return Err(self.re("Invalid index")); } Ok(n as usize) }
    /// A position counted from the end when negative, kept inside `0..=len`.
    pub fn rel(&mut self, v: Val, len: f64, or: f64) -> R<f64> { if v == Undef { return Ok(or); } let n = self.to_int(v)?; Ok(if n < 0.0 { (len + n).max(0.0) } else { n.min(len) }) }
    pub fn to_big(&mut self, v: Val) -> R<B> {
        let v = self.to_prim(v, k::number)?;
        let r = match v {
            Big(b) => return Ok(b),
            Bool(b) => big::Big::from_u64(b as u64),
            Str(s) => { let t = self.h.flat(s).to_string(); match big::Big::parse(&t) { Some(b) => b, None => return Err(self.se(&format!("Cannot convert {t} to a BigInt"))) } }
            _ => { let s = self.show(v, 0); return Err(self.te(&format!("Cannot convert {s} to a BigInt"))); }
        };
        match self.h.big(r) { Big(b) => Ok(b), _ => Ok(B(0)) }
    }
    pub fn to_str(&mut self, v: Val) -> R<S> {
        let t = match v {
            Str(s) => return Ok(s),
            Num(n) => { if n >= 0.0 && n < 10.0 && n.fract() == 0.0 { return Ok(self.h.char(48 + n as u8)); } num::text(n) }
            Undef | Empty => return Ok(self.h.atoms[k::undefined.0 as usize].s), Null => return Ok(self.h.atoms[k::null.0 as usize].s),
            Bool(b) => return Ok(self.h.atoms[if b { k::true_ } else { k::false_ }.0 as usize].s),
            Big(b) => self.h.get_big(b).text(10),
            Sym(_) => return Err(self.te("Cannot convert a Symbol value to a string")),
            Obj(_) => { let p = self.to_prim(v, k::string)?; return self.to_str(p); }
        };
        Ok(self.h.str_flat(Flat::new(&t)))
    }
    pub fn to_flat(&mut self, v: Val) -> R<Flat> { let s = self.to_str(v)?; Ok(self.h.flat(s)) }
    pub fn to_string(&mut self, v: Val) -> R<String> { Ok(self.to_flat(v)?.to_string()) }
    pub fn to_key(&mut self, v: Val) -> R<Key> {
        match v {
            Num(n) if n >= 0.0 && n < 2147483647.0 && n as u32 as f64 == n => Ok(Key::int(n as u32)),
            Str(s) => Ok(self.h.str_key(s)),
            Sym(s) => Ok(s),
            Obj(_) => { let p = self.to_prim(v, k::string)?; self.to_key(p) }
            _ => { let s = self.to_str(v)?; Ok(self.h.str_key(s)) }
        }
    }
    pub fn num_key(&mut self, n: f64) -> Key { if n < 2147483647.0 { Key::int(n as u32) } else { self.h.atom(&num::text(n)) } }
    pub fn to_obj(&mut self, v: Val) -> R<O> {
        match v { Obj(o) => Ok(o), Undef | Null | Empty => Err(self.te("Cannot convert undefined or null to object")), _ => { let p = self.proto_for(v); Ok(self.h.obj(p, Kind::Prim(v))) } }
    }
    pub fn len(&mut self, o: O) -> R<f64> {
        if let Kind::Array(v) = &self.h.o(o).kind { return Ok(v.len() as f64); }
        let n = self.get(o, k::length)?;
        self.to_len(n)
    }
    /// The items of an array-like.
    pub fn list(&mut self, v: Val) -> R<Vec<Val>> {
        let Obj(o) = v else { return Err(self.te("CreateListFromArrayLike called on non-object")) };
        if let Kind::Array(v) = &self.h.o(o).kind { if !v.contains(&Empty) { return Ok(v.clone()); } }
        let n = self.len(o)?;
        if n > 1e7 { return Err(self.re("Invalid array length")); }
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n as u32 { let x = self.get(o, Key::int(i))?; out.push(x); self.h.temps.push(x); }
        Ok(out)
    }

    // ---- equality and order ----
    #[inline]
    pub fn strict_eq(&mut self, a: Val, b: Val) -> bool {
        match (a, b) { (Num(x), Num(y)) => x == y, (Str(x), Str(y)) => x == y || (self.h.slen(x) == self.h.slen(y) && self.h.flat(x) == self.h.flat(y)), (Big(x), Big(y)) => self.h.get_big(x) == self.h.get_big(y), _ => a == b }
    }
    pub fn same(&mut self, a: Val, b: Val) -> bool { match (a, b) { (Num(x), Num(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()), _ => self.strict_eq(a, b) } }
    pub fn same_zero(&mut self, a: Val, b: Val) -> bool { match (a, b) { (Num(x), Num(y)) => x == y || (x.is_nan() && y.is_nan()), _ => self.strict_eq(a, b) } }
    pub fn loose(&mut self, a: Val, b: Val) -> R<bool> {
        Ok(match (a, b) {
            (Num(x), Num(y)) => x == y,
            (Undef | Null, Undef | Null) => true,
            (Undef | Null, Obj(o)) | (Obj(o), Undef | Null) => matches!(self.h.o(o).kind, Kind::Host(u32::MAX)),
            (Undef | Null, _) | (_, Undef | Null) => false,
            (Str(_), Str(_)) | (Obj(_), Obj(_)) | (Bool(_), Bool(_)) | (Big(_), Big(_)) | (Sym(_), Sym(_)) => self.strict_eq(a, b),
            (Num(x), Str(_)) => x == self.to_num(b)?,
            (Str(_), Num(y)) => self.to_num(a)? == y,
            (Big(x), Str(s)) | (Str(s), Big(x)) => { let t = self.h.flat(s).to_string(); big::Big::parse(&t).is_some_and(|b| b == *self.h.get_big(x)) }
            (Bool(x), _) => self.loose(Num(x as u8 as f64), b)?,
            (_, Bool(y)) => self.loose(a, Num(y as u8 as f64))?,
            (Obj(_), _) => { let p = self.to_prim(a, k::default)?; self.loose(p, b)? }
            (_, Obj(_)) => { let p = self.to_prim(b, k::default)?; self.loose(a, p)? }
            (Big(x), Num(y)) | (Num(y), Big(x)) => self.h.get_big(x).cmp_f64(y) == Some(Ordering::Equal),
            _ => false,
        })
    }
    pub fn cmp_text(&mut self, x: S, y: S) -> Ordering {
        match (self.h.flat(x), self.h.flat(y)) { (Flat::L(a), Flat::L(b)) => a.cmp(&b), (a, b) => a.iter().cmp(b.iter()) }
    }
    /// which: 0 `<`, 1 `>`, 2 `<=`, 3 `>=`
    pub fn compare(&mut self, a: Val, b: Val, which: u8) -> R<bool> {
        let a = self.to_prim(a, k::number)?;
        let b = self.to_prim(b, k::number)?;
        let o = match (a, b) {
            (Str(x), Str(y)) => Some(self.cmp_text(x, y)),
            (Big(x), Str(s)) => { let t = self.h.flat(s).to_string(); big::Big::parse(&t).map(|y| self.h.get_big(x).compare(&y)) }
            (Str(s), Big(y)) => { let t = self.h.flat(s).to_string(); big::Big::parse(&t).map(|x| x.compare(self.h.get_big(y))) }
            _ => match (self.numeric(a)?, self.numeric(b)?) {
                (Num(x), Num(y)) => x.partial_cmp(&y),
                (Big(x), Big(y)) => Some(self.h.get_big(x).compare(self.h.get_big(y))),
                (Big(x), Num(y)) => self.h.get_big(x).cmp_f64(y),
                (Num(x), Big(y)) => self.h.get_big(y).cmp_f64(x).map(Ordering::reverse),
                _ => None,
            },
        };
        Ok(o.is_some_and(|o| match which { 0 => o.is_lt(), 1 => o.is_gt(), 2 => o.is_le(), _ => o.is_ge() }))
    }
    pub fn add(&mut self, a: Val, b: Val) -> R<Val> {
        let a = self.to_prim(a, k::default)?;
        let b = self.to_prim(b, k::default)?;
        if matches!(a, Str(_)) || matches!(b, Str(_)) {
            let x = self.to_str(a)?;
            let y = self.to_str(b)?;
            return match self.h.concat(x, y) { Some(s) => Ok(Str(s)), None => Err(self.re("Invalid string length")) };
        }
        self.arith(Op::Add, a, b)
    }
    pub fn arith(&mut self, op: Op, a: Val, b: Val) -> R<Val> {
        let a = self.numeric(a)?;
        let b = self.numeric(b)?;
        let (x, y) = match (a, b) {
            (Num(x), Num(y)) => (x, y),
            (Big(x), Big(y)) => {
                let (x, y) = (self.h.get_big(x).clone(), self.h.get_big(y).clone());
                let size = |s: &mut Self, n: &big::Big| if n.d.len() > 1 { Err(s.re("Maximum BigInt size exceeded")) } else { Ok(n.to_u64().max(n.neg().to_u64().min(n.to_u64())) as usize) };
                let r = match op {
                    Op::Add => x.add(&y), Op::Sub => x.sub(&y), Op::Mul => { if x.d.len() + y.d.len() > 1 << 20 { return Err(self.re("Maximum BigInt size exceeded")); } x.mul(&y) }
                    Op::Div | Op::Mod => { if y.is_zero() { return Err(self.re("Division by zero")); } let (q, r) = x.divrem(&y); if op == Op::Div { q } else { r } }
                    Op::Exp => { if y.neg { return Err(self.re("Exponent must be non-negative")); } if x.d.len() == 1 && x.d[0] == 1 { if x.neg && y.d.first().is_some_and(|d| d & 1 == 1) { x } else { big::Big::from_u64(1) } } else if x.is_zero() { if y.is_zero() { big::Big::from_u64(1) } else { x } } else { let e = size(self, &y)?; if e * x.bit_len() > 1 << 25 { return Err(self.re("Maximum BigInt size exceeded")); } x.pow(e as u64) } }
                    Op::And => x.bits(&y, |a, b| a & b), Op::Or => x.bits(&y, |a, b| a | b), Op::Xor => x.bits(&y, |a, b| a ^ b),
                    Op::Shl | Op::Shr => {
                        let left = (op == Op::Shl) != y.neg;
                        let m = big::Big { neg: false, d: y.d.clone() };
                        if m.d.len() > 1 || (left && m.d.first().is_some_and(|&d| d > 1 << 25)) { if left && !x.is_zero() { return Err(self.re("Maximum BigInt size exceeded")); } if x.neg && !left { big::Big::from_i64(-1) } else { big::Big::default() } } else { let n = m.to_u64() as usize; if left { x.shl(n) } else { x.shr(n) } }
                    }
                    _ => return Err(self.te("BigInts have no unsigned right shift, use >> instead")),
                };
                return Ok(self.h.big(r));
            }
            _ => return Err(self.te("Cannot mix BigInt and other types, use explicit conversions")),
        };
        let i = num::to_i32;
        Ok(Num(match op {
            Op::Add => x + y, Op::Sub => x - y, Op::Mul => x * y, Op::Div => x / y, Op::Mod => x % y, Op::Exp => pow(x, y),
            Op::And => (i(x) & i(y)) as f64, Op::Or => (i(x) | i(y)) as f64, Op::Xor => (i(x) ^ i(y)) as f64,
            Op::Shl => i(x).wrapping_shl(i(y) as u32) as f64, Op::Shr => i(x).wrapping_shr(i(y) as u32) as f64, _ => (i(x) as u32).wrapping_shr(i(y) as u32) as f64,
        }))
    }
    pub fn step(&mut self, v: Val, by: i64) -> Val { match v { Num(n) => Num(n + by as f64), Big(b) => { let x = self.h.get_big(b).add(&big::Big::from_i64(by)); self.h.big(x) } v => v } }
    pub fn type_of(&self, v: Val) -> Val {
        let key = match v {
            Undef | Empty => k::undefined, Null => k::object, Bool(_) => k::boolean, Num(_) => k::number, Str(_) => k::string, Sym(_) => k::symbol, Big(_) => k::bigint,
            Obj(o) => if matches!(self.h.o(o).kind, Kind::Host(u32::MAX)) { k::undefined } else if self.callable(v) { k::function } else { k::object },
        };
        Str(self.h.atoms[key.0 as usize].s)
    }
    pub fn instance_of(&mut self, v: Val, c: Val) -> R<bool> {
        let Obj(co) = c else { return Err(self.te("Right-hand side of 'instanceof' is not callable")) };
        // Nearly everything uses the built-in check, so go straight to it.
        let f = self.method(c, k::hasInstance)?;
        if f != Undef && f != self.default_has { let r = self.call(f, c, &[v])?; return Ok(self.truthy(r)); }
        if !self.callable(c) { return Err(self.te("Right-hand side of 'instanceof' is not callable")); }
        self.ordinary_instance(co, v)
    }
    pub fn ordinary_instance(&mut self, c: O, v: Val) -> R<bool> {
        if !self.callable(Obj(c)) { return Ok(false); }
        if let Kind::Bound(b) = &self.h.o(c).kind { let t = b.0; return self.instance_of(v, t); }
        let Obj(o) = v else { return Ok(false) };
        let Obj(p) = self.get(c, k::prototype)? else { return Err(self.te("Function has non-object prototype in instanceof check")) };
        let mut x = self.proto_of(o)?;
        while x != NIL { if x == p { return Ok(true); } x = self.proto_of(x)?; }
        Ok(false)
    }
    pub fn freeze(&mut self, o: O, hard: bool) -> R<bool> {
        if !self.prevent_ext(o)? { return Ok(false); }
        if hard { if let (Kind::Typed { .. }, Some((.., n))) = (&self.h.o(o).kind, self.typed(o)) { if n > 0 { return Err(self.te("Cannot freeze array buffer views with elements")); } } }
        for key in self.keys(o)? {
            let mut d = super::Desc { c: Some(false), ..Default::default() };
            if hard { let Some((_, f)) = self.own(o, key)? else { continue }; if f & ACC == 0 { d.w = Some(false); } }
            if !self.define(o, key, d)? { return Err(self.te("Cannot redefine property")); }
        }
        Ok(true)
    }

    // ---- values in words ----
    /// How the console shows a value. Never runs the page's code except plain property reads.
    pub fn show(&mut self, v: Val, depth: u32) -> String {
        match v {
            Str(s) => { let t = self.h.flat(s).to_string(); if depth == 0 { t } else { format!("{t:?}") } }
            Num(n) => if n == 0.0 && n.is_sign_negative() { "-0".into() } else { num::text(n) },
            Big(b) => format!("{}n", self.h.get_big(b).text(10)),
            Sym(s) => format!("Symbol({})", self.h.key_text(s)),
            Undef | Empty => "undefined".into(), Null => "null".into(), Bool(b) => b.to_string(),
            Obj(o) => {
                if self.callable(v) { let n = match self.own(o, k::name) { Ok(Some((Str(s), _))) => self.h.flat(s).to_string(), _ => String::new() }; return if matches!(&self.h.o(o).kind, Kind::Func(c) if matches!(c.code.f.kind, super::ast::FK::Ctor | super::ast::FK::Derived)) { format!("class {n}") } else { format!("function {n}") }; }
                let (array, err) = (matches!(self.h.o(o).kind, Kind::Array(_)), matches!(self.h.o(o).kind, Kind::Error));
                if err { return match self.h.find(o, k::stack).map(|x| self.h.o(o).slots[x.0 as usize]) { Some(Str(s)) => { let t = self.h.flat(s).to_string(); if depth == 0 { t } else { t.lines().next().unwrap_or("").into() } } _ => "Error".into() }; }
                if matches!(self.h.o(o).kind, Kind::Proxy(..)) { return "Proxy {}".into(); }
                if let Kind::Prim(v) = self.h.o(o).kind { let s = self.show(v, 1); return format!("[{s}]"); }
                if let Kind::Date(t) = self.h.o(o).kind { return self.iso(t).unwrap_or("Invalid Date".into()); }
                if let Kind::RegExp(r) = &self.h.o(o).kind { return format!("/{}/{}", r.0, r.1); }
                if depth > 2 { return if array { "[…]".into() } else { "{…}".into() }; }
                if let Kind::Map(m) | Kind::Set(m) = &self.h.o(o).kind {
                    let map = matches!(self.h.o(o).kind, Kind::Map(_));
                    let items: Vec<_> = m.items.iter().flatten().take(20).copied().collect();
                    let n = m.live;
                    let t: Vec<String> = items.into_iter().map(|(a, b)| { let x = self.show(a, depth + 1); if map { let y = self.show(b, depth + 1); format!("{x} => {y}") } else { x } }).collect();
                    return format!("{}({n}) {{{}}}", if map { "Map" } else { "Set" }, t.join(", "));
                }
                let name = { let mut p = self.h.o(o).proto; let mut n = String::new(); while p != NIL { if let Some((i, _)) = self.h.find(p, k::constructor) { if let Obj(c) = self.h.o(p).slots[i as usize] { if let Ok(Some((Str(s), _))) = self.own(c, k::name) { n = self.h.flat(s).to_string(); } } break; } p = self.h.o(p).proto; } n };
                let Ok(keys) = self.keys(o) else { return "{}".into() };
                let mut parts = vec![];
                for key in keys.into_iter().take(30) {
                    let Ok(Some((v, f))) = self.own(o, key) else { continue };
                    if f & EN == 0 { continue; }
                    let t = if f & ACC != 0 { "(...)".into() } else { self.show(v, depth + 1) };
                    if array && key.idx().is_some() { parts.push(t); } else { let n = self.h.key_text(key); parts.push(format!("{n}: {t}")); }
                }
                if array { format!("[{}]", parts.join(", ")) } else { format!("{}{{{}}}", if name.is_empty() || name == "Object" { String::new() } else { name + " " }, parts.join(", ")) }
            }
        }
    }
}
pub fn pow(x: f64, y: f64) -> f64 { if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) { f64::NAN } else { x.powf(y) } }
