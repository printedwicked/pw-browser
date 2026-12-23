//! How properties behave: reading, writing, defining and listing them, for ordinary objects and all the odd ones.

use super::heap::{Val::*, *};
use super::{num, Vm, R};

#[derive(Clone, Copy, Default, Debug)]
pub struct Desc { pub value: Option<Val>, pub get: Option<Val>, pub set: Option<Val>, pub w: Option<bool>, pub e: Option<bool>, pub c: Option<bool> }
impl Desc {
    pub fn data(v: Val, flags: u8) -> Desc { Desc { value: Some(v), get: None, set: None, w: Some(flags & WR != 0), e: Some(flags & EN != 0), c: Some(flags & CF != 0) } }
    fn accessor(&self) -> bool { self.get.is_some() || self.set.is_some() }
}
impl Default for Val { fn default() -> Val { Undef } }

impl Vm {
    // ---- typed arrays ----
    /// Bytes behind a buffer view: where it starts and how many items it has now, or `None` if the buffer went away.
    pub fn typed(&self, o: O) -> Option<(Ty, O, usize, usize)> {
        let Kind::Typed { ty, buf, off, len } = &self.h.o(o).kind else { return None };
        let Kind::Buffer(b, _, false) = &self.h.o(*buf).kind else { return None };
        let off = *off as usize;
        let n = match len { Some(n) => { if off + *n as usize * ty.size() > b.len() { return None; } *n as usize } None => { if off > b.len() { return None; } (b.len() - off) / ty.size() } };
        Some((*ty, *buf, off, n))
    }
    pub fn read_raw(&mut self, buf: O, at: usize, ty: Ty, little: bool) -> Val {
        let Kind::Buffer(b, ..) = &self.h.o(buf).kind else { return Undef };
        let mut x = [0u8; 8];
        let n = ty.size();
        x[..n].copy_from_slice(&b[at..at + n]);
        if !little { x[..n].reverse(); }
        let u = u64::from_le_bytes(x);
        Num(match ty {
            Ty::I8 => u as u8 as i8 as f64, Ty::U8 | Ty::C8 => u as f64, Ty::I16 => u as u16 as i16 as f64, Ty::U16 | Ty::U32 => u as f64, Ty::I32 => u as u32 as i32 as f64,
            Ty::F32 => f32::from_bits(u as u32) as f64, Ty::F64 => f64::from_bits(u),
            Ty::I64 => return self.h.big(super::big::Big::from_i64(u as i64)), Ty::U64 => return self.h.big(super::big::Big::from_u64(u)),
        })
    }
    /// A value as the bytes it takes in an array of this type.
    pub fn to_raw(&mut self, v: Val, ty: Ty) -> R<u64> {
        if matches!(ty, Ty::I64 | Ty::U64) { let b = self.to_big(v)?; return Ok(self.h.get_big(b).to_u64()); }
        let n = self.to_num(v)?;
        Ok(match ty { Ty::F64 => n.to_bits(), Ty::F32 => (n as f32).to_bits() as u64, Ty::C8 => { let r = n.clamp(0.0, 255.0); (if r.is_nan() { 0.0 } else { r.round_ties_even() }) as u64 } _ => num::to_i32(n) as u32 as u64 })
    }
    pub fn write_raw(&mut self, buf: O, at: usize, ty: Ty, raw: u64, little: bool) {
        if let Kind::Buffer(b, ..) = &mut self.h.m(buf).kind {
            let n = ty.size();
            let mut x = raw.to_le_bytes();
            if !little { x[..n].reverse(); }
            if let Some(d) = b.get_mut(at..at + n) { d.copy_from_slice(&x[..n]); }
        }
    }
    /// For a typed array: does this key name an item, real or not? `"-0"` and `"1.5"` do.
    fn numeric_key(&self, key: Key) -> Option<Option<u32>> {
        if let Some(i) = key.idx() { return Some(Some(i)); }
        let a = &self.h.atoms[key.0 as usize];
        if a.sym != 0 { return None; }
        let Flat::L(b) = &a.text else { return None };
        if !matches!(b.first(), Some(b'-' | b'0'..=b'9' | b'I' | b'N')) { return None; }
        let t = a.text.to_string();
        (t == "-0" || num::text(num::parse(&t)) == t).then_some(None)
    }

    // ---- own properties ----
    /// Functions get `name`, `length` and `prototype` only when something looks.
    pub fn thaw(&mut self, o: O) {
        if !self.h.o(o).lazy { return; }
        self.h.m(o).lazy = false;
        let Kind::Func(c) = &self.h.o(o).kind else { return };
        let f = c.code.f.clone();
        let (len, name) = (f.len, c.name);
        self.h.add(o, k::length, Num(len as f64), CF);
        self.h.add(o, k::name, name, CF);
        if f.kind == super::ast::FK::Normal && !(f.is_async && !f.is_gen) {
            let p = if f.is_gen { let up = if f.is_async { self.p.async_gen } else { self.p.gen }; self.h.obj(up, Kind::Plain) } else { let p = self.new_obj(); self.h.add(p, k::constructor, Obj(o), HID); p };
            self.h.add(o, k::prototype, Obj(p), WR);
        }
    }
    /// How a function named by this key is called: `[desc]` for symbols.
    pub fn key_name(&mut self, key: Key, prefix: &str) -> Val {
        if key.idx().is_none() {
            let a = &self.h.atoms[key.0 as usize];
            if a.sym == 0 && prefix.is_empty() { return Str(a.s); }
            let t = match a.sym { 0 | PRIVATE => a.text.to_string(), NAMELESS => String::new(), _ => format!("[{}]", a.text) };
            return self.h.str(&format!("{prefix}{t}"));
        }
        let t = self.h.key_text(key);
        self.h.str(&format!("{prefix}{t}"))
    }
    /// An own property: its value (a `Pair` of getter and setter when flagged `ACC`) and its rules.
    pub fn own(&mut self, o: O, key: Key) -> R<Option<(Val, u8)>> {
        if let Some(v) = self.own_odd(o, key)? { return Ok(v); }
        Ok(self.h.find(o, key).map(|(i, f)| (self.h.o(o).slots[i as usize], f)))
    }
    /// The unusual half of [`own`]. `Some` settles it.
    fn own_odd(&mut self, o: O, key: Key) -> R<Option<Option<(Val, u8)>>> {
        if self.h.o(o).lazy && matches!(key, k::name | k::length | k::prototype) { self.thaw(o); }
        Ok(match &self.h.o(o).kind {
            Kind::Array(v) => match key.idx() { Some(i) => Some(v.get(i as usize).filter(|v| **v != Empty).map(|v| (*v, ALL))), None if key == k::length => Some(Some((Num(v.len() as f64), WR))), _ => None },
            Kind::Slow(n, w) if key == k::length => Some(Some((Num(*n as f64), *w as u8))),
            Kind::Args(v) => match key.idx() { Some(i) => v.get(i as usize).filter(|v| **v != Empty).map(|v| Some((*v, ALL))), None => None },
            Kind::Prim(Str(s)) => { let s = *s; if key == k::length { return Ok(Some(Some((Num(self.h.slen(s) as f64), 0)))); } match key.idx() { Some(i) if (i as usize) < self.h.slen(s) => { let c = self.char_at(s, i as usize); Some(Some((c, EN))) } _ => None } }
            Kind::Typed { .. } => match self.numeric_key(key) { None => None, Some(i) => Some(match (i, self.typed(o)) { (Some(i), Some((ty, b, off, n))) if (i as usize) < n => Some((self.read_raw(b, off + i as usize * ty.size(), ty, true), ALL)), _ => None }) },
            Kind::Module(m) => { let m = *m; if key.idx().is_none() && self.h.is_sym(key) { None } else { match self.export(m, key) { Some(v) => { if v == Empty { return Err(self.re("Cannot access a module's export before it runs")); } Some(Some((v, WR | EN))) } None => Some(None) } } }
            Kind::Proxy(..) => return self.proxy_own(o, key).map(Some),
            _ => None,
        })
    }
    pub fn char_at(&mut self, s: S, i: usize) -> Val { let f = self.h.flat(s); let c = f.at(i); if c < 256 { Str(self.h.char(c as u8)) } else { Str(self.h.str_flat(Flat::units(&[c]))) } }

    pub fn to_slow(&mut self, o: O) {
        if let Kind::Array(v) = &mut self.h.m(o).kind {
            let v = std::mem::take(v);
            self.h.m(o).kind = Kind::Slow(v.len() as u32, true);
            self.h.to_dict(o);
            for (i, x) in v.into_iter().enumerate() { if x != Empty { self.h.add(o, Key::int(i as u32), x, ALL); } }
        } else if let Kind::Args(v) = &mut self.h.m(o).kind {
            let v = std::mem::take(v);
            self.h.to_dict(o);
            for (i, x) in v.into_iter().enumerate() { if x != Empty { self.h.add(o, Key::int(i as u32), x, ALL); } }
        }
    }
    /// The [[DefineOwnProperty]] of every kind of object. `false` when the rules forbid it.
    pub fn define(&mut self, o: O, key: Key, d: Desc) -> R<bool> {
        self.thaw(o);
        if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_define(o, key, d); }
        if let Kind::Typed { .. } = self.h.o(o).kind {
            if let Some(i) = self.numeric_key(key) {
                let Some((ty, b, off, n)) = self.typed(o) else { return Ok(false) };
                let Some(i) = i.filter(|&i| (i as usize) < n) else { return Ok(false) };
                if d.c == Some(false) || d.e == Some(false) || d.w == Some(false) || d.accessor() { return Ok(false); }
                if let Some(v) = d.value { let raw = self.to_raw(v, ty)?; self.write_raw(b, off + i as usize * ty.size(), ty, raw, true); }
                return Ok(true);
            }
        }
        if let Kind::Module(_) = self.h.o(o).kind {
            let Some((v, f)) = self.own(o, key)? else { return Ok(false) };
            return Ok(!d.accessor() && d.c.unwrap_or(false) == (f & CF != 0) && d.e.unwrap_or(true) == (f & EN != 0) && d.w.unwrap_or(true) == (f & WR != 0) && d.value.is_none_or(|x| self.same(x, v)));
        }
        let plain = d.value.is_some() && !d.accessor() && d.w == Some(true) && d.e == Some(true) && d.c == Some(true);
        if let Kind::Array(v) = &self.h.o(o).kind {
            let n = v.len();
            if key == k::length { return self.set_length(o, d); }
            if let Some(i) = key.idx() {
                let i = i as usize;
                if plain && self.h.o(o).ext && i <= n + 1024 {
                    if let (Kind::Array(v), Some(x)) = (&mut self.h.m(o).kind, d.value) { if i >= v.len() { v.resize(i + 1, Empty); self.h.spent += (i + 1 - n) * 16; } if let Kind::Array(v) = &mut self.h.m(o).kind { v[i] = x; } }
                    return Ok(true);
                }
                self.to_slow(o);
            }
        }
        if let Kind::Slow(n, w) = self.h.o(o).kind {
            if key == k::length { return self.set_length(o, d); }
            if let Some(i) = key.idx() { if i >= n { if !w || !self.define_plain(o, key, d)? { return Ok(false); } self.h.m(o).kind = Kind::Slow(i + 1, w); return Ok(true); } }
        }
        if let Kind::Args(v) = &mut self.h.m(o).kind { if let Some(i) = key.idx() { if let (true, Some(x), Some(y)) = (plain, v.get_mut(i as usize), d.value) { if *x != Empty { *x = y; return Ok(true); } } self.to_slow(o); } }
        if let Kind::Prim(Str(_)) = self.h.o(o).kind { if let Some((v, f)) = self.own_odd(o, key)?.flatten() { return Ok(self.fits(&d, v, f)); } }
        self.define_plain(o, key, d)
    }
    /// Would this change be allowed on a property that can't be reconfigured?
    fn fits(&mut self, d: &Desc, v: Val, f: u8) -> bool {
        if f & CF != 0 { return true; }
        if d.c == Some(true) || d.e.is_some_and(|e| e != (f & EN != 0)) { return false; }
        if f & ACC != 0 {
            if d.value.is_some() || d.w.is_some() { return false; }
            let (g, s) = self.pair(v);
            return d.get.is_none_or(|x| x == g) && d.set.is_none_or(|x| x == s);
        }
        if d.accessor() { return false; }
        f & WR != 0 || (d.w != Some(true) && d.value.is_none_or(|x| self.same(x, v)))
    }
    pub fn pair(&self, v: Val) -> (Val, Val) { if let Obj(o) = v { if let Kind::Pair(a, b) = self.h.o(o).kind { return (a, b); } } (Undef, Undef) }
    fn define_plain(&mut self, o: O, key: Key, d: Desc) -> R<bool> {
        let Some((slot, f)) = self.h.find(o, key) else {
            if !self.h.o(o).ext { return Ok(false); }
            let mut nf = d.e.unwrap_or(false) as u8 * EN | d.c.unwrap_or(false) as u8 * CF;
            let v = if d.accessor() { nf |= ACC; let p = self.h.obj(NIL, Kind::Pair(d.get.unwrap_or(Undef), d.set.unwrap_or(Undef))); Obj(p) } else { nf |= d.w.unwrap_or(false) as u8 * WR; d.value.unwrap_or(Undef) };
            self.h.add(o, key, v, nf);
            return Ok(true);
        };
        let old = self.h.o(o).slots[slot as usize];
        if !self.fits(&d, old, f) { return Ok(false); }
        let bit = |x: Option<bool>, b: u8| match x { Some(true) => b, Some(false) => 0, None => f & b };
        let mut nf = bit(d.e, EN) | bit(d.c, CF);
        let v = if d.accessor() || (f & ACC != 0 && d.value.is_none() && d.w.is_none()) {
            nf |= ACC;
            let (g, s) = if f & ACC != 0 { self.pair(old) } else { (Undef, Undef) };
            Obj(self.h.obj(NIL, Kind::Pair(d.get.unwrap_or(g), d.set.unwrap_or(s))))
        } else { nf |= if f & ACC != 0 { d.w.unwrap_or(false) as u8 * WR } else { bit(d.w, WR) }; d.value.unwrap_or(if f & ACC != 0 { Undef } else { old }) };
        self.h.m(o).slots[slot as usize] = v;
        if nf != f { self.h.set_flags(o, slot, nf); }
        Ok(true)
    }
    fn set_length(&mut self, o: O, d: Desc) -> R<bool> {
        let mut to = None;
        if let Some(v) = d.value { let n = self.to_num(v)?; let u = self.to_num(v)?; if num::to_i32(n) as u32 as f64 != u { return Err(self.re("Invalid array length")); } to = Some(u as u32); }
        let (n, w) = match &self.h.o(o).kind { Kind::Array(v) => (v.len() as u32, true), Kind::Slow(n, w) => (*n, *w), _ => return Ok(false) };
        if d.accessor() || d.c == Some(true) || d.e == Some(true) || (!w && (d.w == Some(true) || to.is_some_and(|t| t != n))) { return Ok(false); }
        let mut ok = true;
        if let Some(t) = to {
            if let Kind::Array(v) = &mut self.h.m(o).kind { if t <= n || t - n < 1 << 20 { v.resize(t as usize, Empty); if t > n { self.h.spent += (t - n) as usize * 16; } } else { self.to_slow(o); } }
            if let Kind::Slow(..) = self.h.o(o).kind {
                let mut t = t;
                if t < n {
                    let mut gone: Vec<u32> = self.h.named_keys(o).into_iter().filter_map(|x| x.0.idx()).filter(|&i| i >= t).collect();
                    gone.sort_unstable();
                    for i in gone.into_iter().rev() { if self.h.find(o, Key::int(i)).is_some_and(|x| x.1 & CF == 0) { t = i + 1; ok = false; break; } self.h.remove(o, Key::int(i)); }
                }
                self.h.m(o).kind = Kind::Slow(t, w);
            }
        }
        if d.w == Some(false) { self.to_slow(o); if let Kind::Slow(_, w) = &mut self.h.m(o).kind { *w = false; } }
        Ok(ok)
    }
    pub fn delete(&mut self, o: O, key: Key) -> R<bool> {
        self.thaw(o);
        if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_delete(o, key); }
        match &mut self.h.m(o).kind { Kind::Array(v) | Kind::Args(v) => if let Some(x) = key.idx().and_then(|i| v.get_mut(i as usize)) { *x = Empty; return Ok(true); }, _ => {} }
        let Some((_, f)) = self.own(o, key)? else { return Ok(true) };
        if let Kind::Module(_) = self.h.o(o).kind { if !self.h.is_sym(key) { return Ok(false); } }
        if f & CF == 0 || matches!(self.h.o(o).kind, Kind::Typed { .. } if key.idx().is_some()) { return Ok(false); }
        self.h.remove(o, key);
        Ok(true)
    }
    /// Own keys in the language's order: numbers, then text, then symbols.
    pub fn keys(&mut self, o: O) -> R<Vec<Key>> {
        self.thaw(o);
        if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_keys(o); }
        let mut ints: Vec<u32> = vec![];
        let mut first = vec![];
        match &self.h.o(o).kind {
            Kind::Array(v) | Kind::Args(v) => { ints.extend(v.iter().enumerate().filter(|x| *x.1 != Empty).map(|x| x.0 as u32)); }
            Kind::Prim(Str(s)) => ints.extend(0..self.h.slen(*s) as u32),
            Kind::Typed { .. } => ints.extend(0..self.typed(o).map_or(0, |t| t.3 as u32)),
            _ => {}
        }
        if matches!(self.h.o(o).kind, Kind::Array(_) | Kind::Slow(..) | Kind::Prim(Str(_))) { first.push(k::length); }
        if let Kind::Module(m) = self.h.o(o).kind { first = self.export_names(m); }
        let (mut names, mut syms) = (first, vec![]);
        let fixed = ints.len();
        for (key, _) in self.h.named_keys(o) {
            match key.idx() { Some(i) => ints.push(i), None => match self.h.atoms[key.0 as usize].sym { 0 => names.push(key), PRIVATE => {} _ => syms.push(key) } }
        }
        if ints.len() > fixed { ints.sort_unstable(); }
        Ok(ints.into_iter().map(Key::int).chain(names).chain(syms).collect())
    }

    // ---- reading and writing through the prototype chain ----
    pub fn proto_of(&mut self, o: O) -> R<O> { if let Kind::Proxy(..) = self.h.o(o).kind { self.proxy_proto(o) } else { Ok(self.h.o(o).proto) } }
    pub fn set_proto(&mut self, o: O, p: O) -> R<bool> {
        if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_set_proto(o, p); }
        if self.h.o(o).proto == p { return Ok(true); }
        if !self.h.o(o).ext || matches!(self.h.o(o).kind, Kind::Module(_)) || o == self.p.object { return Ok(false); }
        let mut x = p;
        while x != NIL { if x == o { return Ok(false); } if let Kind::Proxy(..) = self.h.o(x).kind { break; } x = self.h.o(x).proto; }
        self.h.reproto(o, p);
        Ok(true)
    }
    pub fn extensible(&mut self, o: O) -> R<bool> { if let Kind::Proxy(..) = self.h.o(o).kind { self.proxy_ext(o) } else { Ok(self.h.o(o).ext) } }
    pub fn prevent_ext(&mut self, o: O) -> R<bool> {
        if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_prevent(o); }
        if let Kind::Typed { buf, len, .. } = self.h.o(o).kind { if len.is_none() || matches!(self.h.o(buf).kind, Kind::Buffer(_, Some(_), _)) { return Ok(false); } }
        self.thaw(o);
        self.h.to_dict(o);
        if matches!(self.h.o(o).kind, Kind::Array(_)) { self.to_slow(o); }
        self.h.m(o).ext = false;
        Ok(true)
    }
    pub fn proto_for(&self, v: Val) -> O {
        match v { Obj(o) => o, Str(_) => self.p.string, Num(_) => self.p.number, Bool(_) => self.p.boolean, Sym(_) => self.p.symbol, Big(_) => self.p.bigint, _ => NIL }
    }
    pub fn get(&mut self, o: O, key: Key) -> R<Val> { self.get_from(o, key, Obj(o)) }
    pub fn get_v(&mut self, v: Val, key: Key) -> R<Val> {
        match v {
            Obj(o) => self.get_from(o, key, v),
            Str(s) => { if key == k::length { return Ok(Num(self.h.slen(s) as f64)); } if let Some(i) = key.idx() { if (i as usize) < self.h.slen(s) { return Ok(self.char_at(s, i as usize)); } } self.get_from(self.p.string, key, v) }
            Undef | Null | Empty => { let n = self.h.key_text(key); let v = if v == Null { "null" } else { "undefined" }; Err(self.te(&format!("Cannot read properties of {v} (reading '{n}')"))) }
            _ => self.get_from(self.proto_for(v), key, v),
        }
    }
    pub fn get_from(&mut self, mut o: O, key: Key, recv: Val) -> R<Val> {
        while o != NIL {
            if !matches!(self.h.o(o).kind, Kind::Plain) {
                if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_get(o, key, recv); }
                if let Some(r) = self.own_odd(o, key)? { match r { Some((v, _)) => return Ok(v), None => { if matches!(self.h.o(o).kind, Kind::Typed { .. } | Kind::Module(_)) { return Ok(Undef); } o = self.h.o(o).proto; continue; } } }
            }
            if let Some((i, f)) = self.h.find(o, key) {
                let v = self.h.o(o).slots[i as usize];
                if f & ACC == 0 { return Ok(v); }
                let g = self.pair(v).0;
                return if g == Undef { Ok(Undef) } else { self.call(g, recv, &[]) };
            }
            o = self.h.o(o).proto;
        }
        Ok(Undef)
    }
    pub fn has(&mut self, mut o: O, key: Key) -> R<bool> {
        while o != NIL {
            if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_has(o, key); }
            if self.own(o, key)?.is_some() { return Ok(true); }
            if matches!(self.h.o(o).kind, Kind::Typed { .. }) && self.numeric_key(key).is_some() { return Ok(false); }
            o = self.h.o(o).proto;
        }
        Ok(false)
    }
    /// Set, throwing if it can't be.
    pub fn put(&mut self, o: O, key: Key, v: Val) -> R<()> {
        if self.set(o, key, v, Obj(o))? { return Ok(()); }
        let n = self.h.key_text(key);
        Err(self.te(&format!("Cannot assign to read only property '{n}' of object")))
    }
    pub fn set(&mut self, start: O, key: Key, v: Val, recv: Val) -> R<bool> {
        let mut o = start;
        while o != NIL {
            if let Kind::Proxy(..) = self.h.o(o).kind { return self.proxy_set(o, key, v, recv); }
            if let Kind::Typed { .. } = self.h.o(o).kind {
                if let Some(i) = self.numeric_key(key) {
                    if recv == Obj(o) {
                        let ty = if let Kind::Typed { ty, .. } = self.h.o(o).kind { ty } else { Ty::U8 };
                        let raw = self.to_raw(v, ty)?;
                        if let (Some(i), Some((ty, b, off, n))) = (i, self.typed(o)) { if (i as usize) < n { self.write_raw(b, off + i as usize * ty.size(), ty, raw, true); } }
                        return Ok(true);
                    }
                    if self.own(o, key)?.is_none() { return Ok(true); }
                }
            }
            if let Some((old, f)) = self.own(o, key)? {
                if f & ACC != 0 { let s = self.pair(old).1; if s == Undef { return Ok(false); } self.call(s, recv, &[v])?; return Ok(true); }
                if f & WR == 0 || matches!(self.h.o(o).kind, Kind::Module(_)) { return Ok(false); }
                if recv == Obj(o) {
                    if let Some((i, _)) = self.h.find(o, key) { self.h.m(o).slots[i as usize] = v; return Ok(true); }
                    return self.define(o, key, Desc { value: Some(v), ..Desc::default() }).map(|_| true).and_then(|_| match &mut self.h.m(o).kind { Kind::Array(a) | Kind::Args(a) => { if let Some(x) = key.idx().and_then(|i| a.get_mut(i as usize)) { *x = v; } Ok(true) } _ => Ok(true) });
                }
                break;
            }
            o = self.h.o(o).proto;
        }
        let Obj(r) = recv else { return Ok(false) };
        if o != NIL || r != start || matches!(self.h.o(r).kind, Kind::Proxy(..)) {
            if let Some((_, f)) = self.own(r, key)? { if f & ACC != 0 || f & WR == 0 { return Ok(false); } return self.define(r, key, Desc { value: Some(v), ..Desc::default() }); }
        }
        self.define(r, key, Desc::data(v, ALL))
    }
    /// Define an ordinary property, whatever setters are inherited.
    pub fn create(&mut self, o: O, key: Key, v: Val) -> R<()> { if self.define(o, key, Desc::data(v, ALL))? { Ok(()) } else { let n = self.h.key_text(key); Err(self.te(&format!("Cannot add property {n}, object is not extensible"))) } }

    // ---- proxies ----
    fn proxy(&mut self, o: O, trap: Key) -> R<(O, O, Val)> {
        let Kind::Proxy(t, h, _) = self.h.o(o).kind else { return Err(self.te("not a proxy")) };
        if h == NIL { let n = self.h.key_text(trap); return Err(self.te(&format!("Cannot perform '{n}' on a proxy that has been revoked"))); }
        self.guard()?;
        let f = self.method(Obj(h), trap)?;
        Ok((t, h, f))
    }
    fn lie<T>(&mut self, trap: &str) -> R<T> { Err(self.te(&format!("'{trap}' on proxy: trap result breaks a rule of the target object"))) }
    fn proxy_own(&mut self, o: O, key: Key) -> R<Option<(Val, u8)>> {
        let (t, h, f) = self.proxy(o, k::getOwnPropertyDescriptor)?;
        if f == Undef { return self.own(t, key); }
        let kv = self.h.key_val(key);
        let r = self.call(f, Obj(h), &[Obj(t), kv])?;
        let old = self.own(t, key)?;
        let Obj(r) = r else {
            if r != Undef { return self.lie("getOwnPropertyDescriptor"); }
            if let Some((_, f)) = old { if f & CF == 0 || !self.extensible(t)? { return self.lie("getOwnPropertyDescriptor"); } }
            return Ok(None);
        };
        let ext = self.extensible(t)?;
        let mut d = self.to_desc(Obj(r))?;
        if !d.accessor() { d.value = d.value.or(Some(Undef)); d.w = d.w.or(Some(false)); } else { d.get = d.get.or(Some(Undef)); d.set = d.set.or(Some(Undef)); }
        d.e = d.e.or(Some(false));
        d.c = d.c.or(Some(false));
        let ok = match old { None => ext, Some((v, f)) => self.fits(&d, v, f) };
        if !ok || (d.c == Some(false) && old.is_none_or(|x| x.1 & CF != 0 || (d.w == Some(false) && x.1 & WR != 0 && x.1 & ACC == 0))) { return self.lie("getOwnPropertyDescriptor"); }
        let mut f = d.e.unwrap_or(false) as u8 * EN | d.c.unwrap_or(false) as u8 * CF;
        if d.accessor() { f |= ACC; let p = self.h.obj(NIL, Kind::Pair(d.get.unwrap_or(Undef), d.set.unwrap_or(Undef))); return Ok(Some((Obj(p), f))); }
        f |= d.w.unwrap_or(false) as u8 * WR;
        Ok(Some((d.value.unwrap_or(Undef), f)))
    }
    fn proxy_define(&mut self, o: O, key: Key, d: Desc) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::defineProperty)?;
        if f == Undef { return self.define(t, key, d); }
        let (kv, dv) = (self.h.key_val(key), self.from_desc(d)?);
        let r = self.call(f, Obj(h), &[Obj(t), kv, dv])?;
        if !self.truthy(r) { return Ok(false); }
        let old = self.own(t, key)?;
        let ext = self.extensible(t)?;
        let bad = match old { None => !ext || d.c == Some(false), Some((v, f)) => !self.fits(&d, v, f) || (d.c == Some(false) && f & CF != 0) || (f & (ACC | CF | WR) == WR && d.w == Some(false)) };
        if bad { return self.lie("defineProperty"); }
        Ok(true)
    }
    fn proxy_delete(&mut self, o: O, key: Key) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::deleteProperty)?;
        if f == Undef { return self.delete(t, key); }
        let kv = self.h.key_val(key);
        let r = self.call(f, Obj(h), &[Obj(t), kv])?;
        if !self.truthy(r) { return Ok(false); }
        if let Some((_, f)) = self.own(t, key)? { if f & CF == 0 || !self.extensible(t)? { return self.lie("deleteProperty"); } }
        Ok(true)
    }
    fn proxy_keys(&mut self, o: O) -> R<Vec<Key>> {
        let (t, h, f) = self.proxy(o, k::ownKeys)?;
        if f == Undef { return self.keys(t); }
        let r = self.call(f, Obj(h), &[Obj(t)])?;
        if !matches!(r, Obj(_)) { return Err(self.te("CreateListFromArrayLike called on non-object")); }
        let mut out = vec![];
        for v in self.list(r)? { if !matches!(v, Str(_) | Sym(_)) { return self.lie("ownKeys"); } let key = self.to_key(v)?; if out.contains(&key) { return self.lie("ownKeys"); } out.push(key); }
        let ext = self.extensible(t)?;
        let have = self.keys(t)?;
        let mut left = out.clone();
        for key in have { let fixed = self.own(t, key)?.is_some_and(|x| x.1 & CF == 0); match left.iter().position(|x| *x == key) { Some(i) => { left.swap_remove(i); } None if fixed || !ext => return self.lie("ownKeys"), None => {} } }
        if !ext && !left.is_empty() { return self.lie("ownKeys"); }
        Ok(out)
    }
    fn proxy_proto(&mut self, o: O) -> R<O> {
        let (t, h, f) = self.proxy(o, k::getPrototypeOf)?;
        if f == Undef { return self.proto_of(t); }
        let p = match self.call(f, Obj(h), &[Obj(t)])? { Obj(p) => p, Null => NIL, _ => return self.lie("getPrototypeOf") };
        if !self.extensible(t)? && self.proto_of(t)? != p { return self.lie("getPrototypeOf"); }
        Ok(p)
    }
    fn proxy_set_proto(&mut self, o: O, p: O) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::setPrototypeOf)?;
        if f == Undef { return self.set_proto(t, p); }
        let r = self.call(f, Obj(h), &[Obj(t), p.into()])?;
        if !self.truthy(r) { return Ok(false); }
        if !self.extensible(t)? && self.proto_of(t)? != p { return self.lie("setPrototypeOf"); }
        Ok(true)
    }
    fn proxy_ext(&mut self, o: O) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::isExtensible)?;
        if f == Undef { return self.extensible(t); }
        let r = self.call(f, Obj(h), &[Obj(t)])?;
        let r = self.truthy(r);
        if r != self.extensible(t)? { return self.lie("isExtensible"); }
        Ok(r)
    }
    fn proxy_prevent(&mut self, o: O) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::preventExtensions)?;
        if f == Undef { return self.prevent_ext(t); }
        let r = self.call(f, Obj(h), &[Obj(t)])?;
        let r = self.truthy(r);
        if r && self.extensible(t)? { return self.lie("preventExtensions"); }
        Ok(r)
    }
    fn proxy_get(&mut self, o: O, key: Key, recv: Val) -> R<Val> {
        let (t, h, f) = self.proxy(o, k::get)?;
        if f == Undef { return self.get_from(t, key, recv); }
        let kv = self.h.key_val(key);
        let r = self.call(f, Obj(h), &[Obj(t), kv, recv])?;
        if let Some((v, f)) = self.own(t, key)? { if f & CF == 0 && ((f & (ACC | WR) == 0 && !self.same(v, r)) || (f & ACC != 0 && self.pair(v).0 == Undef && r != Undef)) { return self.lie("get"); } }
        Ok(r)
    }
    fn proxy_has(&mut self, o: O, key: Key) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::has)?;
        if f == Undef { return self.has(t, key); }
        let kv = self.h.key_val(key);
        let r = self.call(f, Obj(h), &[Obj(t), kv])?;
        let r = self.truthy(r);
        if !r { if let Some((_, f)) = self.own(t, key)? { if f & CF == 0 || !self.extensible(t)? { return self.lie("has"); } } }
        Ok(r)
    }
    fn proxy_set(&mut self, o: O, key: Key, v: Val, recv: Val) -> R<bool> {
        let (t, h, f) = self.proxy(o, k::set)?;
        if f == Undef { return self.set(t, key, v, recv); }
        let kv = self.h.key_val(key);
        let r = self.call(f, Obj(h), &[Obj(t), kv, v, recv])?;
        if !self.truthy(r) { return Ok(false); }
        if let Some((x, f)) = self.own(t, key)? { if f & CF == 0 && ((f & (ACC | WR) == 0 && !self.same(v, x)) || (f & ACC != 0 && self.pair(x).1 == Undef)) { return self.lie("set"); } }
        Ok(true)
    }

    // ---- descriptors as objects ----
    pub fn to_desc(&mut self, v: Val) -> R<Desc> {
        let Obj(o) = v else { return Err(self.te("Property description must be an object")) };
        let mut d = Desc::default();
        for (i, key) in [k::enumerable, k::configurable, k::value, k::writable, k::get, k::set].into_iter().enumerate() {
            if !self.has(o, key)? { continue; }
            let v = self.get(o, key)?;
            match i { 0 => d.e = Some(self.truthy(v)), 1 => d.c = Some(self.truthy(v)), 2 => d.value = Some(v), 3 => d.w = Some(self.truthy(v)), n => { if v != Undef && !self.callable(v) { return Err(self.te("Getter or setter must be a function")); } if n == 4 { d.get = Some(v) } else { d.set = Some(v) } } }
        }
        if d.accessor() && (d.value.is_some() || d.w.is_some()) { return Err(self.te("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute")); }
        Ok(d)
    }
    pub fn from_desc(&mut self, d: Desc) -> R<Val> {
        let o = self.new_obj();
        for (key, v) in [(k::value, d.value), (k::writable, d.w.map(Bool)), (k::get, d.get), (k::set, d.set), (k::enumerable, d.e.map(Bool)), (k::configurable, d.c.map(Bool))] { if let Some(v) = v { self.h.add(o, key, v, ALL); } }
        Ok(Obj(o))
    }
    pub fn own_desc(&mut self, o: O, key: Key) -> R<Val> {
        let Some((v, f)) = self.own(o, key)? else { return Ok(Undef) };
        let mut d = Desc { e: Some(f & EN != 0), c: Some(f & CF != 0), ..Desc::default() };
        if f & ACC != 0 { let (g, s) = self.pair(v); d.get = Some(g); d.set = Some(s); } else { d.value = Some(v); d.w = Some(f & WR != 0); }
        self.from_desc(d)
    }
}
