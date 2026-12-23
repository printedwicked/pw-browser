//! ArrayBuffer, typed arrays and DataView.

use super::builtins::{array_iter, at, copy_within, each, fill, index_of, join, reduce, reverse, this_len, F};
use super::heap::{Val::*, *};
use super::{Vm, R};

const TYPES: [(&str, Ty); 11] = [("Int8", Ty::I8), ("Uint8", Ty::U8), ("Uint8Clamped", Ty::C8), ("Int16", Ty::I16), ("Uint16", Ty::U16), ("Int32", Ty::I32), ("Uint32", Ty::U32), ("Float32", Ty::F32), ("Float64", Ty::F64), ("BigInt64", Ty::I64), ("BigUint64", Ty::U64)];
const T: i32 = 64;

impl Vm {
    pub fn buffer(&mut self, b: Vec<u8>) -> O { self.h.obj(self.p.buffer, Kind::Buffer(b, None, false)) }
    fn new_typed(&mut self, ty: Ty, buf: O, off: u32, len: Option<u32>) -> O { let i = TYPES.iter().position(|t| t.1 == ty).unwrap_or(0); self.h.obj(self.p.typeds[i], Kind::Typed { ty, buf, off, len }) }
    pub fn bytes_array(&mut self, b: Vec<u8>) -> Val { let n = b.len() as u32; let b = self.buffer(b); Obj(self.new_typed(Ty::U8, b, 0, Some(n))) }
    /// Write over the start of a buffer or a view of one.
    pub fn fill_bytes(&mut self, v: Val, b: &[u8]) {
        let Obj(o) = v else { return };
        let (buf, off, len) = match &self.h.o(o).kind {
            Kind::Buffer(b, _, false) => (o, 0, b.len()),
            Kind::Typed { .. } => { let Some((ty, buf, off, n)) = self.typed(o) else { return }; (buf, off, n * ty.size()) }
            Kind::View { buf, off, len } => (*buf, *off as usize, len.map_or(usize::MAX, |n| n as usize)),
            _ => return,
        };
        let n = b.len().min(len);
        if let Kind::Buffer(d, ..) = &mut self.h.m(buf).kind { if let Some(d) = d.get_mut(off..off + n) { d.copy_from_slice(&b[..n]); } }
    }
    /// The bytes behind a buffer or a view of one.
    pub fn bytes_of(&self, v: Val) -> Option<Vec<u8>> {
        let Obj(o) = v else { return None };
        match &self.h.o(o).kind {
            Kind::Buffer(b, _, false) => Some(b.clone()),
            Kind::Typed { .. } => { let (ty, b, off, n) = self.typed(o)?; if let Kind::Buffer(b, ..) = &self.h.o(b).kind { Some(b[off..off + n * ty.size()].to_vec()) } else { None } }
            Kind::View { buf, off, len } => if let Kind::Buffer(b, _, false) = &self.h.o(*buf).kind { Some(b.get(*off as usize..len.map_or(b.len(), |n| (off + n) as usize))?.to_vec()) } else { None },
            _ => None,
        }
    }
    fn ty(&self, o: O) -> Ty { if let Kind::Typed { ty, .. } = self.h.o(o).kind { ty } else { Ty::U8 } }
    /// A new typed array of the same sort as `o`.
    pub fn typed_like(&mut self, o: O, n: f64) -> R<O> { self.typed_by(o, &[Num(n)], Some(n)) }
    fn typed_by(&mut self, o: O, args: &[Val], n: Option<f64>) -> R<O> {
        let ty = self.ty(o);
        let i = TYPES.iter().position(|t| t.1 == ty).unwrap_or(0);
        let c = self.get(self.p.typeds[i], k::constructor)?;
        let c = self.species(o, c)?;
        let r = self.construct(c, args, c)?;
        let bad = |t: Ty| matches!(t, Ty::I64 | Ty::U64);
        if let Obj(r) = r { if let Some(t) = self.typed(r) { if n.is_some_and(|n| (t.3 as f64) < n) { return Err(self.te("Derived TypedArray constructor created an array which was too small")); } if bad(t.0) != bad(ty) { return Err(self.te("Content type of source and derived typed arrays differ")); } return Ok(r); } }
        Err(self.te("this is not a typed array."))
    }
    fn alloc(&mut self, proto: O, n: f64) -> R<O> { if n > 2e9 { return Err(self.re("Array buffer allocation failed")); } Ok(self.h.obj(proto, Kind::Buffer(vec![0; n as usize], None, false))) }

    pub fn setup_typed(&mut self) {
        let g = self.global;
        // ArrayBuffer
        for shared in [false, true] {
            let p = self.h.obj(self.p.object, Kind::Plain);
            if shared { self.p.shared = p } else { self.p.buffer = p }
            let name = if shared { "SharedArrayBuffer" } else { "ArrayBuffer" };
            let c = self.ctor(name, 1, |v, a| {
                if a.nt == Undef { return Err(v.te("Constructor ArrayBuffer requires 'new'")); }
                let (n, o) = (v.arg(a, 0), v.arg(a, 1));
                let n = v.to_index(n)?;
                let mut max = None;
                if let Obj(o) = o { let key = v.h.atom("maxByteLength"); let m = v.get(o, key)?; if m != Undef { let m = v.to_index(m)?; if n > m { return Err(v.re("Invalid array buffer max length")); } max = Some(m.min(u32::MAX as usize) as u32); } }
                let or = if v.magic(a) == 1 { v.p.shared } else { v.p.buffer };
                let p = v.proto_from(a.nt, or)?;
                let b = v.alloc(p, n as f64)?;
                if let Kind::Buffer(_, m, _) = &mut v.h.m(b).kind { *m = max; }
                Ok(Obj(b))
            }, p, shared as i32);
            self.getter(c, "@@species", |_, a| Ok(a.this), None, 0);
            if !shared { self.p.buffer_ctor = c; self.fns(c, &[("isView", 1, |v, a| Ok(Bool(matches!(v.arg(a, 0), Obj(o) if matches!(v.h.o(o).kind, Kind::Typed { .. } | Kind::View { .. })))), 0)]); }
            self.getter(p, "byteLength", |v, a| { let (o, _) = v.this_buffer(a)?; Ok(if let Kind::Buffer(b, ..) = &v.h.o(o).kind { Num(b.len() as f64) } else { Undef }) }, None, shared as i32);
            self.getter(p, "maxByteLength", |v, a| { let (o, dead) = v.this_buffer(a)?; Ok(if let Kind::Buffer(b, m, _) = &v.h.o(o).kind { Num(if dead { 0.0 } else { m.map_or(b.len() as f64, |m| m as f64) }) } else { Undef }) }, None, shared as i32);
            self.getter(p, if shared { "growable" } else { "resizable" }, |v, a| { let (o, _) = v.this_buffer(a)?; Ok(Bool(matches!(v.h.o(o).kind, Kind::Buffer(_, Some(_), _)))) }, None, shared as i32);
            self.fns(p, &[("slice", 2, buffer_slice, shared as i32), (if shared { "grow" } else { "resize" }, 1, |v, a| { let (o, _) = v.this_buffer(a)?; let Kind::Buffer(_, Some(m), _) = v.h.o(o).kind else { return Err(v.te("this buffer can't be resized")) }; let n = v.arg(a, 0); let n = v.to_index(n)?; let dead = v.this_buffer(a)?.1; if dead { return Err(v.te("Cannot perform this on a detached ArrayBuffer")); } if n > m as usize { return Err(v.re("Invalid array buffer length")); } if let Kind::Buffer(b, ..) = &mut v.h.m(o).kind { if v.p.shared == NIL && n < b.len() {} b.resize(n, 0); } Ok(Undef) }, shared as i32)]);
            if !shared {
                self.getter(p, "detached", |v, a| { let (_, d) = v.this_buffer(a)?; Ok(Bool(d)) }, None, 0);
                self.fns(p, &[("transfer", 0, transfer, 0), ("transferToFixedLength", 0, transfer, 2)]);
            }
            self.tag(p, name);
        }
        // The shared parent of every typed array
        let p = self.h.obj(self.p.object, Kind::Plain);
        self.p.typed = p;
        let base = self.native_fn("TypedArray", 0, |v, _| Err(v.te("Abstract class TypedArray not directly constructable")), 0, vec![]);
        if let Kind::Native(n) = &mut self.h.m(base).kind { n.ctor = true; }
        self.h.add(base, k::prototype, Obj(p), 0);
        self.h.add(p, k::constructor, Obj(base), HID);
        self.getter(base, "@@species", |_, a| Ok(a.this), None, 0);
        self.fns(base, &[("of", 0, |v, a| { let l = v.args(a); if !v.is_ctor(a.this) { return Err(v.te("this is not a constructor")); } let o = v.make(a.this, l.len())?; for (i, x) in l.into_iter().enumerate() { v.put(o, Key::int(i as u32), x)?; } Ok(Obj(o)) }, 0), ("from", 1, typed_from, 0)]);
        for (i, n) in ["buffer", "byteLength", "byteOffset", "length"].iter().enumerate() {
            self.getter(p, n, |v, a| { let Obj(o) = a.this else { return Err(v.te("this is not a typed array.")) }; let Kind::Typed { buf, .. } = v.h.o(o).kind else { return Err(v.te("this is not a typed array.")) }; let t = v.typed(o); Ok(match v.magic(a) { 0 => Obj(buf), 1 => Num(t.map_or(0.0, |t| (t.3 * t.0.size()) as f64)), 2 => Num(t.map_or(0.0, |t| t.2 as f64)), _ => Num(t.map_or(0.0, |t| t.3 as f64)) }) }, None, i as i32);
        }
        self.getter(p, "@@toStringTag", |v, a| { if let Obj(o) = a.this { if let Kind::Typed { ty, .. } = v.h.o(o).kind { let n = TYPES.iter().find(|t| t.1 == ty).map_or("", |t| t.0); return Ok(v.h.str(&format!("{n}Array"))); } } Ok(Undef) }, None, 0);
        const LIST: &[(&str, u32, F, i32)] = &[
            ("at", 1, at, T), ("copyWithin", 2, copy_within, T), ("fill", 1, fill, T), ("find", 1, each, T + 5), ("findIndex", 1, each, T + 6), ("findLast", 1, each, T + 7), ("findLastIndex", 1, each, T + 8), ("forEach", 1, each, T), ("map", 1, each, T + 1), ("filter", 1, each, T + 2), ("some", 1, each, T + 3), ("every", 1, each, T + 4),
            ("includes", 1, index_of, T + 2), ("indexOf", 1, index_of, T), ("lastIndexOf", 1, index_of, T + 1), ("join", 1, join, T), ("keys", 0, array_iter, T), ("entries", 0, array_iter, T + 2), ("values", 0, array_iter, T + 1), ("reduce", 1, reduce, T), ("reduceRight", 1, reduce, T + 1), ("reverse", 0, reverse, T), ("toLocaleString", 0, join, T + 1),
            ("set", 1, typed_set, T), ("slice", 2, typed_slice, T), ("subarray", 2, subarray, T), ("sort", 1, typed_sort, T), ("toSorted", 1, typed_sort, T + 1), ("toReversed", 0, typed_copy, T), ("with", 2, typed_copy, T + 1),
        ];
        self.fns(p, LIST);
        let key = self.h.atom("values");
        let v = self.h.find(p, key).map_or(Undef, |x| self.h.o(p).slots[x.0 as usize]);
        self.h.add(p, k::iterator, v, HID);
        let v = self.h.find(self.p.array, k::toString).map_or(Undef, |x| self.h.o(self.p.array).slots[x.0 as usize]);
        self.h.add(p, k::toString, v, HID);
        let bpe = self.h.atom("BYTES_PER_ELEMENT");
        for (i, (n, ty)) in TYPES.iter().enumerate() {
            let q = self.h.obj(p, Kind::Plain);
            self.p.typeds[i] = q;
            let c = self.ctor(&format!("{n}Array"), 3, typed_ctor, q, i as i32);
            self.h.reproto(c, base);
            for o in [c, q] { self.h.add(o, bpe, Num(ty.size() as f64), 0); }
        }
        // DataView
        let p = self.h.obj(self.p.object, Kind::Plain);
        self.p.view = p;
        self.ctor("DataView", 1, |v, a| {
            if a.nt == Undef { return Err(v.te("Constructor DataView requires 'new'")); }
            let (b, off, n) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
            let Obj(b) = b else { return Err(v.te("First argument to DataView constructor must be an ArrayBuffer")) };
            if !matches!(v.h.o(b).kind, Kind::Buffer(..)) { return Err(v.te("First argument to DataView constructor must be an ArrayBuffer")); }
            let off = v.to_index(off)?;
            let check = |v: &mut Vm| -> R<(usize, bool)> { match &v.h.o(b).kind { Kind::Buffer(d, m, false) => Ok((d.len(), m.is_some())), _ => Err(v.te("Cannot perform DataView on a detached ArrayBuffer")) } };
            let (size, grow) = check(v)?;
            if off > size { return Err(v.re("Start offset is outside the bounds of the buffer")); }
            let len = if n == Undef { if grow { None } else { Some((size - off) as u32) } } else { let n = v.to_index(n)?; if off + n > size { return Err(v.re("Invalid DataView length")); } Some(n as u32) };
            let p = v.proto_from(a.nt, v.p.view)?;
            let (size, _) = check(v)?;
            if off > size || len.is_some_and(|n| off + n as usize > size) { return Err(v.re("Invalid DataView length")); }
            Ok(Obj(v.h.obj(p, Kind::View { buf: b, off: off as u32, len })))
        }, p, 0);
        for (i, n) in ["buffer", "byteLength", "byteOffset"].iter().enumerate() { self.getter(p, n, |v, a| { let (b, off, n) = v.this_view(a)?; if v.magic(a) == 0 { return Ok(Obj(b)); } let Some(n) = n else { return Err(v.te("Cannot perform DataView on a detached ArrayBuffer")) }; Ok(Num(if v.magic(a) == 1 { n as f64 } else { off as f64 })) }, None, i as i32); }
        for (i, (n, _)) in TYPES.iter().enumerate() { if i != 2 { self.fns(p, &[(&format!("get{n}"), 1, view_access, i as i32), (&format!("set{n}"), 2, view_access, i as i32 + 16)]); } }
        self.tag(p, "DataView");
        let _ = g;
    }
    fn this_buffer(&mut self, a: A) -> R<(O, bool)> {
        if let Obj(o) = a.this { if let Kind::Buffer(_, _, dead) = self.h.o(o).kind { let shared = o != self.p.shared && self.in_chain(o, self.p.shared); if shared == (self.magic(a) & 1 == 1) { return Ok((o, dead)); } } }
        Err(self.te("this is not an ArrayBuffer"))
    }
    fn this_view(&mut self, a: A) -> R<(O, usize, Option<usize>)> {
        if let Obj(o) = a.this { if let Kind::View { buf, off, len } = self.h.o(o).kind { let n = match &self.h.o(buf).kind { Kind::Buffer(b, _, false) => { let off = off as usize; match len { Some(n) if off + n as usize <= b.len() => Some(n as usize), None if off <= b.len() => Some(b.len() - off), _ => None } } _ => None }; return Ok((buf, off as usize, n)); } }
        Err(self.te("this is not a DataView"))
    }
    fn make(&mut self, c: Val, n: usize) -> R<O> { let r = self.construct(c, &[Num(n as f64)], c)?; if let Obj(o) = r { if let Some(t) = self.typed(o) { if t.3 < n { return Err(self.te("Derived TypedArray constructor created an array which was too small")); } return Ok(o); } } Err(self.te("this is not a typed array.")) }
}
fn buffer_slice(v: &mut Vm, a: A) -> R<Val> {
    let (o, dead) = v.this_buffer(a)?;
    if dead { return Err(v.te("Cannot perform ArrayBuffer.prototype.slice on a detached ArrayBuffer")); }
    let n = if let Kind::Buffer(b, ..) = &v.h.o(o).kind { b.len() as f64 } else { 0.0 };
    let (s, e) = (v.arg(a, 0), v.arg(a, 1));
    let s = v.rel(s, n, 0.0)?;
    let e = v.rel(e, n, n)?;
    let len = (e - s).max(0.0);
    let d = if v.magic(a) == 1 { v.get(v.p.shared, k::constructor)? } else { Obj(v.p.buffer_ctor) };
    let c = v.species(o, d)?;
    let r = v.construct(c, &[Num(len)], c)?;
    let Obj(r) = r else { return Ok(Undef) };
    let ok = matches!(&v.h.o(r).kind, Kind::Buffer(b, _, false) if b.len() as f64 >= len);
    if !ok || r == o { return Err(v.te("Species constructor did not return a usable ArrayBuffer")); }
    let part = match &v.h.o(o).kind { Kind::Buffer(b, _, false) => b.get(s as usize..((s + len) as usize).min(b.len())).unwrap_or(&[]).to_vec(), _ => return Err(v.te("Cannot perform this on a detached ArrayBuffer")) };
    if let Kind::Buffer(b, ..) = &mut v.h.m(r).kind { b[..part.len()].copy_from_slice(&part); }
    Ok(Obj(r))
}
fn transfer(v: &mut Vm, a: A) -> R<Val> {
    let (o, _) = v.this_buffer(a)?;
    let n = v.arg(a, 0);
    let n = if n == Undef { None } else { Some(v.to_index(n)?) };
    if v.this_buffer(a)?.1 { return Err(v.te("Cannot perform transfer on a detached ArrayBuffer")); }
    if n.is_some_and(|n| n > 2_000_000_000) { return Err(v.re("Array buffer allocation failed")); }
    let Kind::Buffer(b, m, dead) = &mut v.h.m(o).kind else { return Ok(Undef) };
    let mut d = std::mem::take(b);
    *dead = true;
    let m = *m;
    if let Some(n) = n { d.resize(n, 0); }
    let keep = if v.magic(a) == 2 { None } else { m };
    Ok(Obj(v.h.obj(v.p.buffer, Kind::Buffer(d, keep, false))))
}
fn typed_ctor(v: &mut Vm, a: A) -> R<Val> {
    if a.nt == Undef { return Err(v.te("Constructor TypedArray requires 'new'")); }
    let i = v.magic(a) as usize;
    let ty = TYPES[i].1;
    let x = v.arg(a, 0);
    let Obj(src) = x else {
        let n = v.to_index(x)?;
        let p = v.proto_from(a.nt, v.p.typeds[i])?;
        let b = v.alloc(v.p.buffer, n as f64 * ty.size() as f64)?;
        return Ok(Obj(v.h.obj(p, Kind::Typed { ty, buf: b, off: 0, len: Some(n as u32) })));
    };
    let p = v.proto_from(a.nt, v.p.typeds[i])?;
    if let Kind::Buffer(..) = v.h.o(src).kind {
        let (off, n) = (v.arg(a, 1), v.arg(a, 2));
        let off = v.to_index(off)?;
        if off % ty.size() != 0 { return Err(v.re(&format!("start offset of {}Array should be a multiple of {}", TYPES[i].0, ty.size()))); }
        let n = if n == Undef { None } else { Some(v.to_index(n)?) };
        let Kind::Buffer(b, m, dead) = &v.h.o(src).kind else { return Ok(Undef) };
        let (size, grow) = (b.len(), m.is_some());
        if *dead { return Err(v.te("Cannot perform Construct on a detached ArrayBuffer")); }
        let len = match n {
            None if grow => { if off > size { return Err(v.re("Start offset is outside the bounds of the buffer")); } None }
            None => { if size % ty.size() != 0 { return Err(v.re(&format!("byte length of {}Array should be a multiple of {}", TYPES[i].0, ty.size()))); } if off > size { return Err(v.re("Start offset is outside the bounds of the buffer")); } Some(((size - off) / ty.size()) as u32) }
            Some(n) => { if off + n * ty.size() > size { return Err(v.re("Invalid typed array length")); } Some(n as u32) }
        };
        return Ok(Obj(v.h.obj(p, Kind::Typed { ty, buf: src, off: off as u32, len })));
    }
    let items = if let Kind::Typed { ty: from, .. } = v.h.o(src).kind {
        if v.typed(src).is_none() { return Err(v.te("Cannot perform Construct on a detached ArrayBuffer")); }
        if matches!(from, Ty::I64 | Ty::U64) != matches!(ty, Ty::I64 | Ty::U64) { return Err(v.te("Cannot mix BigInt and other types, use explicit conversions")); }
        read_all(v, src)
    } else { let m = v.method(x, k::iterator)?; if m != Undef { v.iterate(x)? } else { v.list(x)? } };
    let b = v.alloc(v.p.buffer, items.len() as f64 * ty.size() as f64)?;
    let o = v.h.obj(p, Kind::Typed { ty, buf: b, off: 0, len: Some(items.len() as u32) });
    for (i, x) in items.into_iter().enumerate() { let raw = v.to_raw(x, ty)?; if v.typed(o).is_some() { v.write_raw(b, i * ty.size(), ty, raw, true); } }
    Ok(Obj(o))
}
fn read_all(v: &mut Vm, o: O) -> Vec<Val> { let Some((ty, b, off, n)) = v.typed(o) else { return vec![] }; (0..n).map(|i| v.read_raw(b, off + i * ty.size(), ty, true)).collect() }
fn typed_from(v: &mut Vm, a: A) -> R<Val> {
    if !v.is_ctor(a.this) { return Err(v.te("this is not a constructor")); }
    let (x, f, t) = (v.arg(a, 0), v.arg(a, 1), v.arg(a, 2));
    if f != Undef && !v.callable(f) { return Err(v.te("mapper is not a function")); }
    let m = v.method(x, k::iterator)?;
    let l = if m != Undef { v.iterate(x)? } else { let o = v.to_obj(x)?; let n = v.len(o)?; let r = v.make(a.this, n as usize)?; for i in 0..n as u32 { let mut y = v.get(o, Key::int(i))?; if f != Undef { y = v.call(f, t, &[y, Num(i as f64)])?; } v.put(r, Key::int(i), y)?; } return Ok(Obj(r)); };
    let o = v.make(a.this, l.len())?;
    for (i, mut x) in l.into_iter().enumerate() { if f != Undef { x = v.call(f, t, &[x, Num(i as f64)])?; } v.put(o, Key::int(i as u32), x)?; }
    Ok(Obj(o))
}
fn typed_set(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("this is not a typed array.")) };
    if !matches!(v.h.o(o).kind, Kind::Typed { .. }) { return Err(v.te("this is not a typed array.")); }
    let (x, off) = (v.arg(a, 0), v.arg(a, 1));
    let off = v.to_int(off)?;
    if off < 0.0 { return Err(v.re("offset is out of bounds")); }
    let Some((ty, ..)) = v.typed(o) else { return Err(v.te("Cannot perform set on a detached ArrayBuffer")) };
    let src = v.to_obj(x)?;
    if let Kind::Typed { ty: from, .. } = v.h.o(src).kind {
        let Some((_, sb, so, sn)) = v.typed(src) else { return Err(v.te("Cannot perform set on a detached ArrayBuffer")) };
        let Some((_, b, o0, n)) = v.typed(o) else { return Ok(Undef) };
        if sn as f64 + off > n as f64 { return Err(v.re("offset is out of bounds")); }
        if matches!(from, Ty::I64 | Ty::U64) != matches!(ty, Ty::I64 | Ty::U64) { return Err(v.te("Cannot mix BigInt and other types, use explicit conversions")); }
        if from == ty { let z = ty.size(); let part = if let Kind::Buffer(d, ..) = &v.h.o(sb).kind { d[so..so + sn * z].to_vec() } else { vec![] }; if let Kind::Buffer(d, ..) = &mut v.h.m(b).kind { let s = o0 + off as usize * z; d[s..s + part.len()].copy_from_slice(&part); } return Ok(Undef); }
        for (i, x) in read_all(v, src).into_iter().enumerate() { let raw = v.to_raw(x, ty)?; v.write_raw(b, o0 + (off as usize + i) * ty.size(), ty, raw, true); }
        return Ok(Undef);
    }
    let n = v.typed(o).map_or(0.0, |t| t.3 as f64);
    let m = v.len(src)?;
    if m + off > n { return Err(v.re("offset is out of bounds")); }
    for i in 0..m as u32 { let x = v.get(src, Key::int(i))?; let raw = v.to_raw(x, ty)?; if let Some((_, b, o0, n)) = v.typed(o) { let j = off as usize + i as usize; if j < n { v.write_raw(b, o0 + j * ty.size(), ty, raw, true); } } }
    Ok(Undef)
}
fn typed_slice(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let (s, e) = (v.arg(a, 0), v.arg(a, 1));
    let s = v.rel(s, n, 0.0)?;
    let e = v.rel(e, n, n)?;
    let c = (e - s).max(0.0);
    let r = v.typed_like(o, c)?;
    if c == 0.0 { return Ok(Obj(r)); }
    let Some((ty, sb, so, sn)) = v.typed(o) else { return Err(v.te("Cannot perform slice on a detached ArrayBuffer")) };
    let c = (e.min(sn as f64) - s).max(0.0) as usize;
    let Some((rt, rb, ro, rn)) = v.typed(r) else { return Ok(Obj(r)) };
    if rt == ty { for i in 0..c.min(rn) * ty.size() { let x = if let Kind::Buffer(d, ..) = &v.h.o(sb).kind { d[so + s as usize * ty.size() + i] } else { 0 }; if let Kind::Buffer(d, ..) = &mut v.h.m(rb).kind { d[ro + i] = x; } } return Ok(Obj(r)); }
    for i in 0..c { let x = v.get(o, Key::int(s as u32 + i as u32))?; v.put(r, Key::int(i as u32), x)?; }
    Ok(Obj(r))
}
fn subarray(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("this is not a typed array.")) };
    let Kind::Typed { ty, buf, off, len } = v.h.o(o).kind else { return Err(v.te("this is not a typed array.")) };
    let n = v.typed(o).map_or(0.0, |t| t.3 as f64);
    let (s, e) = (v.arg(a, 0), v.arg(a, 1));
    let auto = len.is_none() && e == Undef;
    let s = v.rel(s, n, 0.0)?;
    let e = v.rel(e, n, n)?;
    let at = Num(off as f64 + s * ty.size() as f64);
    let mut args = vec![Obj(buf), at];
    if !auto { args.push(Num((e - s).max(0.0))); }
    v.typed_by(o, &args, None).map(Obj)
}
fn typed_sort(v: &mut Vm, a: A) -> R<Val> {
    let f = v.arg(a, 0);
    if f != Undef && !v.callable(f) { return Err(v.te("The comparison function must be either a function or undefined")); }
    let (o, _) = this_len(v, a)?;
    let ty = v.ty(o);
    let mut l = read_all(v, o);
    if f != Undef { l = v.sort(l, f)?; } else if matches!(ty, Ty::I64 | Ty::U64) { l.sort_by(|a, b| match (a, b) { (Big(a), Big(b)) => v.h.get_big(*a).compare(v.h.get_big(*b)), _ => std::cmp::Ordering::Equal }); } else { l.sort_by(|a, b| match (a, b) { (Num(a), Num(b)) => if a.is_nan() || b.is_nan() { a.is_nan().cmp(&b.is_nan()) } else { a.total_cmp(b) }, _ => std::cmp::Ordering::Equal }); }
    let to = if v.magic(a) & 1 == 1 { let b = v.buffer(vec![0; l.len() * ty.size()]); v.new_typed(ty, b, 0, Some(l.len() as u32)) } else { o };
    for (i, x) in l.into_iter().enumerate() { v.put(to, Key::int(i as u32), x)?; }
    Ok(Obj(to))
}
fn typed_copy(v: &mut Vm, a: A) -> R<Val> {
    let (o, n) = this_len(v, a)?;
    let ty = v.ty(o);
    let with = v.magic(a) & 1 == 1;
    let (i, x) = (v.arg(a, 0), v.arg(a, 1));
    let mut at = 0.0;
    let mut y = Undef;
    if with { at = v.to_int(i)?; if at < 0.0 { at += n; } y = if matches!(ty, Ty::I64 | Ty::U64) { Big(v.to_big(x)?) } else { Num(v.to_num(x)?) }; if at < 0.0 || at >= v.typed(o).map_or(0.0, |t| t.3 as f64) { return Err(v.re("Invalid typed array index")); } }
    let mut l = read_all(v, o);
    l.resize(n as usize, Undef);
    if with { if let Some(e) = l.get_mut(at as usize) { *e = y; } } else { l.reverse(); }
    let b = v.buffer(vec![0; l.len() * ty.size()]);
    let r = v.new_typed(ty, b, 0, Some(l.len() as u32));
    for (i, x) in l.into_iter().enumerate() { v.put(r, Key::int(i as u32), x)?; }
    Ok(Obj(r))
}
fn view_access(v: &mut Vm, a: A) -> R<Val> {
    let (b, off, _) = v.this_view(a)?;
    let m = v.magic(a);
    let ty = TYPES[(m & 15) as usize].1;
    let set = m >= 16;
    let i = v.arg(a, 0);
    let i = v.to_index(i)?;
    let x = v.arg(a, 1);
    let raw = if set { v.to_raw(x, ty)? } else { 0 };
    let l = v.arg(a, if set { 2 } else { 1 });
    let little = v.truthy(l);
    let Some(n) = v.this_view(a)?.2 else { return Err(v.te("Cannot perform DataView access on a detached ArrayBuffer")) };
    if i + ty.size() > n { return Err(v.re("Offset is outside the bounds of the DataView")); }
    if set { v.write_raw(b, off + i, ty, raw, little); Ok(Undef) } else { Ok(v.read_raw(b, off + i, ty, little)) }
}
