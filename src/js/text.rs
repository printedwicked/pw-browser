//! String and RegExp.

use super::builtins::{join_flat, F};
use super::heap::{Val::*, *};
use super::{num, regex, Vm, R};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

/// Apply a change to the well-formed parts of a string.
fn map_text(f: &Flat, g: impl Fn(&str) -> String) -> Flat {
    if let Flat::L(b) = f { if b.is_ascii() { return Flat::new(&g(std::str::from_utf8(b).unwrap_or(""))); } }
    let mut out: Vec<u16> = vec![];
    let mut run = String::new();
    for c in char::decode_utf16(f.iter()) { match c { Ok(c) => run.push(c), Err(e) => { out.extend(g(&run).encode_utf16()); run.clear(); out.push(e.unpaired_surrogate()); } } }
    out.extend(g(&run).encode_utf16());
    Flat::units(&out)
}
struct Norm { full: HashMap<u32, (bool, Vec<u32>)>, ccc: HashMap<u32, u8>, pairs: HashMap<(u32, u32), u32> }
fn norm() -> &'static Norm {
    static T: OnceLock<Norm> = OnceLock::new();
    T.get_or_init(|| {
        let mut l = include_str!("normal.txt").lines();
        let h = |s: &str| u32::from_str_radix(s, 16).unwrap_or(0);
        let full: HashMap<u32, (bool, Vec<u32>)> = l.next().unwrap_or("").split(';').filter_map(|e| { let i = e.find(['=', '~'])?; Some((h(&e[..i]), (&e[i..=i] == "~", e[i + 1..].split(' ').map(h).collect()))) }).collect();
        let ccc = l.next().unwrap_or("").split(';').filter_map(|e| e.split_once(':')).map(|(a, b)| (h(a), b.parse().unwrap_or(0))).collect();
        let skip: std::collections::HashSet<u32> = l.next().unwrap_or("").split(';').map(h).collect();
        let pairs = full.iter().filter(|(c, (k, v))| !k && v.len() == 2 && !skip.contains(c)).map(|(c, (_, v))| ((v[0], v[1]), *c)).collect();
        Norm { full, ccc, pairs }
    })
}
fn normalize(s: &str, compat: bool, compose: bool) -> String {
    let t = norm();
    fn split(t: &Norm, c: u32, compat: bool, out: &mut Vec<u32>) {
        if (0xAC00..0xD7A4).contains(&c) { let s = c - 0xAC00; out.extend([0x1100 + s / 588, 0x1161 + s % 588 / 28]); if s % 28 > 0 { out.push(0x11A7 + s % 28); } return; }
        match t.full.get(&c) { Some((k, v)) if compat || !k => v.iter().for_each(|&x| split(t, x, compat, out)), _ => out.push(c) }
    }
    let mut d = vec![];
    for c in s.chars() { split(t, c as u32, compat, &mut d); }
    let cc = |c: u32| *t.ccc.get(&c).unwrap_or(&0);
    let mut i = 0;
    while i < d.len() { if cc(d[i]) == 0 { i += 1; continue; } let s = i; while i < d.len() && cc(d[i]) != 0 { i += 1; } d[s..i].sort_by_key(|&c| cc(c)); }
    if compose {
        let mut out: Vec<u32> = vec![];
        let (mut start, mut last) = (usize::MAX, 0);
        for c in d {
            let k = cc(c);
            if start != usize::MAX && (last < k || (last == 0 && start + 1 == out.len())) {
                let s = out[start];
                let j = if (0x1100..0x1113).contains(&s) && (0x1161..0x1176).contains(&c) { Some(0xAC00 + ((s - 0x1100) * 21 + c - 0x1161) * 28) } else if (0xAC00..0xD7A4).contains(&s) && (s - 0xAC00) % 28 == 0 && (0x11A8..0x11C3).contains(&c) { Some(s + c - 0x11A7) } else { t.pairs.get(&(s, c)).copied() };
                if let Some(j) = j { out[start] = j; continue; }
            }
            if k == 0 { start = out.len(); }
            last = k;
            out.push(c);
        }
        d = out;
    }
    d.into_iter().filter_map(char::from_u32).collect()
}

impl Vm {
    fn this_text(&mut self, a: A) -> R<S> { if let Str(s) = a.this { return Ok(s); } if a.this.nullish() { return Err(self.te("String.prototype method called on null or undefined")); } self.to_str(a.this) }
    fn new_text(&mut self, f: Flat) -> Val { Str(self.h.str_flat(f)) }
    fn cut(&mut self, s: S, f: &Flat, a: usize, b: usize) -> Val { if a == 0 && b == f.len() { return Str(s); } if a >= b { return Str(self.h.atoms[0].s); } let x = f.slice(a, b); self.new_text(x) }

    pub fn setup_text(&mut self) {
        let e = Str(self.h.atoms[0].s);
        let p = self.h.obj(self.p.object, Kind::Prim(e));
        self.p.string = p;
        let c = self.ctor("String", 1, |v, a| { let x = v.arg(a, 0); let s = if a.n == 0 { v.h.atoms[0].s } else if let (Sym(_), Undef) = (x, a.nt) { let t = v.show(x, 0); v.h.str_flat(Flat::new(&t)) } else { v.to_str(x)? }; if a.nt == Undef { return Ok(Str(s)); } let p = v.proto_from(a.nt, v.p.string)?; Ok(Obj(v.h.obj(p, Kind::Prim(Str(s))))) }, p, 0);
        self.fns(c, &[
            ("fromCharCode", 1, |v, a| { let mut u = vec![]; for i in 0..a.n { let x = v.arg(a, i); u.push(v.to_i32(x)? as u16); } Ok(v.new_text(Flat::units(&u))) }, 0),
            ("fromCodePoint", 1, |v, a| { let mut u = vec![]; for i in 0..a.n { let x = v.arg(a, i); let n = v.to_num(x)?; if n.fract() != 0.0 || !(0.0..=1114111.0).contains(&n) { let t = num::text(n); return Err(v.re(&format!("Invalid code point {t}"))); } let n = n as u32; if n > 0xFFFF { u.extend([(0xD800 + ((n - 0x10000) >> 10)) as u16, (0xDC00 + ((n - 0x10000) & 0x3FF)) as u16]); } else { u.push(n as u16); } } Ok(v.new_text(Flat::units(&u))) }, 0),
            ("raw", 1, |v, a| { let x = v.arg(a, 0); let o = v.to_obj(x)?; let r = v.get(o, k::raw)?; let r = v.to_obj(r)?; let n = v.len(r)?; let mut l = vec![]; let mut i = 0.0; while i < n { let key = v.num_key(i); let x = v.get(r, key)?; l.push(v.to_flat(x)?); if i + 1.0 < n && i + 1.0 < a.n as f64 { let x = v.arg(a, i as u32 + 1); l.push(v.to_flat(x)?); } i += 1.0; } Ok(v.new_text(if l.is_empty() { Flat::new("") } else { join_flat(&l, &Flat::new("")) })) }, 0),
        ]);
        self.fns(p, STRING);
        for (new, old) in [("trimLeft", "trimStart"), ("trimRight", "trimEnd")] { let (n, o) = (self.h.atom(new), self.h.atom(old)); let v = self.h.find(p, o).map_or(Undef, |x| self.h.o(p).slots[x.0 as usize]); self.h.add(p, n, v, HID); }

        let p = self.h.obj(self.p.object, Kind::Plain);
        self.p.regexp = p;
        let c = self.ctor("RegExp", 2, regexp_ctor, p, 0);
        self.p.regexp_ctor = c;
        self.getter(c, "@@species", |_, a| Ok(a.this), None, 0);
        self.fns(p, &[("exec", 1, |v, a| { let x = v.arg(a, 0); let o = v.this_regex(a)?; let s = v.to_str(x)?; v.exec_builtin(o, s) }, 0), ("test", 1, |v, a| { let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.test requires a RegExp")) }; let x = v.arg(a, 0); let s = v.to_str(x)?; if v.pristine(o) { return Ok(Bool(v.raw_exec(o, s)?.is_some())); } Ok(Bool(v.exec(o, s)? != Null)) }, 0),
            ("toString", 0, |v, a| { let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.toString requires an object")) }; let s = v.get(o, k::source)?; let s = v.to_string(s)?; let f = v.get(o, k::flags)?; let f = v.to_string(f)?; Ok(v.h.str(&format!("/{s}/{f}"))) }, 0),
            ("compile", 2, |v, a| { let o = v.this_regex(a)?; let (p, f) = (v.arg(a, 0), v.arg(a, 1)); let (p, f) = if let Obj(x) = p { if let Kind::RegExp(r) = &v.h.o(x).kind { if f != Undef { return Err(v.te("Invalid flags")); } (r.0.clone(), r.1.clone()) } else { (v.to_flat(p)?, if f == Undef { Flat::new("") } else { v.to_flat(f)? }) } } else { (if p == Undef { Flat::new("") } else { v.to_flat(p)? }, if f == Undef { Flat::new("") } else { v.to_flat(f)? }) }; let g = v.prog(&p, &f)?; v.h.m(o).kind = Kind::RegExp(Box::new((p, f, g))); v.put(o, k::lastIndex, Num(0.0))?; Ok(a.this) }, 0),
            ("@@match", 1, re_match, 0), ("@@matchAll", 1, re_match_all, 0), ("@@replace", 2, re_replace, 0), ("@@search", 1, re_search, 0), ("@@split", 2, re_split, 0)]);
        let ex = self.h.find(p, k::exec).and_then(|x| self.h.o(p).slots[x.0 as usize].obj()).unwrap_or(NIL);
        self.p.exec = ex;
        for (n, c) in FLAGS { self.getter(p, n, |v, a| { let c = v.magic(a) as u8 as char; let Obj(o) = a.this else { return Err(v.te("RegExp flag getter called on a non-object")) }; if let Kind::RegExp(r) = &v.h.o(o).kind { return Ok(Bool(r.1.to_string().contains(c))); } if o == v.p.regexp { return Ok(Undef); } Err(v.te("RegExp flag getter called on a non-RegExp")) }, None, *c as i32); }
        self.getter(p, "flags", |v, a| { let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.flags getter called on a non-object")) }; let mut s = String::new(); for (n, c) in FLAGS { let key = v.h.atom(n); let x = v.get(o, key)?; if v.truthy(x) { s.push(*c); } } Ok(v.h.str(&s)) }, None, 0);
        self.getter(p, "source", |v, a| { let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.source getter called on a non-object")) }; if let Kind::RegExp(r) = &v.h.o(o).kind { let s = r.0.clone(); return Ok(if s.is_empty() { v.h.str("(?:)") } else { let mut u = vec![]; let (mut class, mut esc) = (false, false); for c in s.iter() { match c { 10 => { if !esc { u.push(92); } u.push(110); esc = false; continue; } 13 => { if !esc { u.push(92); } u.push(114); esc = false; continue; } 0x2028 | 0x2029 => { if !esc { u.push(92); } u.extend(if c == 0x2028 { "u2028" } else { "u2029" }.encode_utf16()); esc = false; continue; } 47 if !class && !esc => u.push(92), 91 if !esc => class = true, 93 if !esc => class = false, _ => {} } esc = c == 92 && !esc; u.push(c); } v.new_text(Flat::units(&u)) }); } if o == v.p.regexp { return Ok(v.h.str("(?:)")); } Err(v.te("RegExp.prototype.source getter called on a non-RegExp")) }, None, 0);
        let g = self.global;
        self.fns(g, &[("encodeURIComponent", 1, uri, 0), ("encodeURI", 1, uri, 1), ("decodeURIComponent", 1, uri, 2), ("decodeURI", 1, uri, 3),
            ("escape", 1, |v, a| { let x = v.arg(a, 0); let f = v.to_flat(x)?; let mut s = String::new(); for c in f.iter() { if c < 128 && ((c as u8).is_ascii_alphanumeric() || b"@*_+-./".contains(&(c as u8))) { s.push(c as u8 as char); } else if c < 256 { s += &format!("%{c:02X}"); } else { s += &format!("%u{c:04X}"); } } Ok(v.h.str(&s)) }, 0),
            ("unescape", 1, |v, a| { let x = v.arg(a, 0); let u = v.to_flat(x)?.to_units(); let hex = |i: usize, n: usize| -> Option<u16> { let mut r = 0; for c in u.get(i..i + n)? { r = r * 16 + char::from_u32(*c as u32)?.to_digit(16)? as u16; } Some(r) }; let (mut o, mut i) = (vec![], 0); while i < u.len() { if u[i] == 37 { if u.get(i + 1) == Some(&117) { if let Some(c) = hex(i + 2, 4) { o.push(c); i += 6; continue; } } if let Some(c) = hex(i + 1, 2) { o.push(c); i += 3; continue; } } o.push(u[i]); i += 1; } Ok(v.new_text(Flat::units(&o))) }, 0)]);
    }

    // ---- regular expressions ----
    fn prog(&mut self, p: &Flat, f: &Flat) -> R<Rc<regex::Prog>> {
        let key = (self.h.atom_flat(p), self.h.atom_flat(f));
        if let Some(r) = self.regexes.get(&key) { return Ok(r.clone()); }
        let r = regex::Prog::new(p, &f.to_string()).map_err(|e| self.se(&format!("Invalid regular expression: /{p}/{f}: {e}")))?;
        let r = Rc::new(r);
        self.regexes.insert(key, r.clone());
        Ok(r)
    }
    pub fn new_regex(&mut self, p: Flat, f: Flat, proto: O) -> R<Val> {
        let g = self.prog(&p, &f)?;
        let o = self.h.obj(proto, Kind::RegExp(Box::new((p, f, g))));
        self.h.add(o, k::lastIndex, Num(0.0), WR);
        Ok(Obj(o))
    }
    fn this_regex(&mut self, a: A) -> R<O> { match a.this { Obj(o) if matches!(self.h.o(o).kind, Kind::RegExp(_)) => Ok(o), _ => Err(self.te("receiver is not a RegExp")) } }
    /// Is this a regular expression whose `exec` nobody has replaced?
    fn pristine(&mut self, o: O) -> bool { matches!(self.h.o(o).kind, Kind::RegExp(_)) && self.h.o(o).proto == self.p.regexp && self.h.o(o).slots.len() == 1 && self.h.find(self.p.regexp, k::exec).is_some_and(|x| self.h.o(self.p.regexp).slots[x.0 as usize] == Obj(self.p.exec)) }
    fn search_from(&mut self, g: &regex::Prog, f: &Flat, at: usize, sticky: bool) -> R<Option<Vec<u32>>> {
        let mut left = 200_000_000u64;
        g.run(f, at, sticky, &mut left).map_err(|_| self.re("This regular expression takes too long on this text"))
    }
    fn raw_exec(&mut self, o: O, s: S) -> R<Option<Vec<u32>>> {
        let Kind::RegExp(r) = &self.h.o(o).kind else { return Ok(None) };
        let (g, fl) = (r.2.clone(), r.1.to_string());
        let (global, sticky) = (fl.contains('g'), fl.contains('y'));
        let li = self.get(o, k::lastIndex)?;
        let li = if let Num(n) = li { if n >= 0.0 && n.fract() == 0.0 { n } else { self.to_len(li)? } } else { self.to_len(li)? };
        let li = if global || sticky { li } else { 0.0 };
        let f = self.h.flat(s);
        let m = if li > f.len() as f64 { None } else {
            let mut at = li as usize;
            if (fl.contains('u') || fl.contains('v')) && at > 0 && at < f.len() && (0xDC00..0xE000).contains(&f.at(at)) && (0xD800..0xDC00).contains(&f.at(at - 1)) { at -= 1; }
            self.search_from(&g, &f, at, sticky)?
        };
        match &m { None => if global || sticky { self.put(o, k::lastIndex, Num(0.0))?; }, Some(m) => if global || sticky { self.put(o, k::lastIndex, Num(m[1] as f64))?; } }
        Ok(m)
    }
    fn exec_builtin(&mut self, o: O, s: S) -> R<Val> {
        let Some(m) = self.raw_exec(o, s)? else { return Ok(Null) };
        self.match_array(o, s, &m)
    }
    fn match_array(&mut self, o: O, s: S, m: &[u32]) -> R<Val> {
        let f = self.h.flat(s);
        let Kind::RegExp(r) = &self.h.o(o).kind else { return Ok(Null) };
        let (g, ind) = (r.2.clone(), r.1.to_string().contains('d'));
        let caps: Vec<Val> = m.chunks(2).map(|c| if c[0] == u32::MAX || c[1] == u32::MAX { Undef } else { let x = f.slice(c[0] as usize, c[1] as usize); self.new_text(x) }).collect();
        let named = |v: &mut Vm, vals: &[Val]| { if g.names.is_empty() { return Undef; } let o = v.h.obj(NIL, Kind::Plain); for (n, i) in &g.names { let key = v.h.atom(n); let x = vals[*i as usize]; match v.h.find(o, key) { Some((s, _)) => if x != Undef { v.h.m(o).slots[s as usize] = x }, None => v.h.add(o, key, x, ALL) } } Obj(o) };
        let groups = named(self, &caps);
        let a = self.array(caps);
        let Obj(ao) = a else { return Ok(a) };
        self.h.add(ao, k::index, Num(m[0] as f64), ALL);
        self.h.add(ao, k::input, Str(s), ALL);
        self.h.add(ao, k::groups, groups, ALL);
        if ind { let l: Vec<Val> = m.chunks(2).map(|c| if c[0] == u32::MAX || c[1] == u32::MAX { Undef } else { self.array(vec![Num(c[0] as f64), Num(c[1] as f64)]) }).collect(); let gr = named(self, &l); let i = self.array(l); if let Obj(i) = i { self.h.add(i, k::groups, gr, ALL); } self.h.add(ao, k::indices, i, ALL); }
        Ok(a)
    }
    /// `exec`, whoever wrote it.
    fn exec(&mut self, o: O, s: S) -> R<Val> {
        if self.pristine(o) { return self.exec_builtin(o, s); }
        let f = self.get(o, k::exec)?;
        if self.callable(f) { let r = self.call(f, Obj(o), &[Str(s)])?; if !matches!(r, Obj(_) | Null) { return Err(self.te("object null is not a function")); } return Ok(r); }
        if !matches!(self.h.o(o).kind, Kind::RegExp(_)) { return Err(self.te("receiver is not a RegExp")); }
        self.exec_builtin(o, s)
    }
    fn bump_index(&mut self, o: O, s: S, wide: bool) -> R<()> { let li = self.get(o, k::lastIndex)?; let li = self.to_len(li)?; let f = self.h.flat(s); let n = if wide && li < f.len() as f64 { f.point(li as usize).1 as f64 } else { 1.0 }; self.put(o, k::lastIndex, Num(li + n)) }
    pub fn next_match(&mut self, it: O) -> R<Option<Val>> {
        let Kind::ReIter(o, s, global, wide) = self.h.o(it).kind else { return Ok(None) };
        if o == NIL { return Ok(None); }
        let r = self.exec(o, s)?;
        let Obj(m) = r else { if let Kind::ReIter(o, ..) = &mut self.h.m(it).kind { *o = NIL; } return Ok(None) };
        if !global { if let Kind::ReIter(o, ..) = &mut self.h.m(it).kind { *o = NIL; } return Ok(Some(r)); }
        let t = self.get(m, Key::int(0))?;
        if self.to_flat(t)?.is_empty() { self.bump_index(o, s, wide)?; }
        Ok(Some(r))
    }
    /// `$1`, `$&` and friends in a replacement.
    #[allow(clippy::too_many_arguments)]
    fn expand(&mut self, out: &mut Vec<u16>, t: &Flat, f: &Flat, at: usize, end: usize, caps: &[Option<Flat>], groups: Val) -> R<()> {
        let n = t.len();
        let mut i = 0;
        while i < n {
            let c = t.at(i);
            if c != 36 || i + 1 >= n { out.push(c); i += 1; continue; }
            let d = t.at(i + 1);
            i += 2;
            match d {
                36 => out.push(36), 38 => out.extend((at..end).map(|j| f.at(j))), 96 => out.extend((0..at).map(|j| f.at(j))), 39 => out.extend((end.min(f.len())..f.len()).map(|j| f.at(j))),
                48..=57 => {
                    let mut k = d as usize - 48;
                    let mut used = 0;
                    if i < n && (48..58).contains(&t.at(i)) { let two = k * 10 + t.at(i) as usize - 48; if two >= 1 && two <= caps.len() { k = two; used = 1; } }
                    if k == 0 || k > caps.len() { out.extend([36, d]); } else { i += used; if let Some(c) = &caps[k - 1] { out.extend(c.iter()); } }
                }
                60 if groups != Undef => match (i..n).find(|&j| t.at(j) == 62) { None => out.extend([36, 60]), Some(e) => { let key = self.h.atom_flat(&t.slice(i, e)); let g = self.to_obj(groups)?; let x = self.get(g, key)?; if x != Undef { out.extend(self.to_flat(x)?.iter()); } i = e + 1; } },
                _ => { out.push(36); i -= 1; }
            }
        }
        Ok(())
    }
}
const FLAGS: &[(&str, char)] = &[("hasIndices", 'd'), ("global", 'g'), ("ignoreCase", 'i'), ("multiline", 'm'), ("dotAll", 's'), ("unicode", 'u'), ("unicodeSets", 'v'), ("sticky", 'y')];

fn is_regexp(v: &mut Vm, x: Val) -> R<bool> { let Obj(o) = x else { return Ok(false) }; let m = v.get(o, k::match_)?; if m != Undef { return Ok(v.truthy(m)); } Ok(matches!(v.h.o(o).kind, Kind::RegExp(_))) }
fn regexp_ctor(v: &mut Vm, a: A) -> R<Val> {
    let (p, f) = (v.arg(a, 0), v.arg(a, 1));
    let re = is_regexp(v, p)?;
    let mut nt = a.nt;
    if nt == Undef { nt = Obj(a.f); if let (true, Undef, Obj(o)) = (re, f, p) { if v.get(o, k::constructor)? == nt { return Ok(p); } } }
    let mut src = p;
    let mut fl = f;
    if let Obj(o) = p { if let Kind::RegExp(r) = &v.h.o(o).kind { let (s, g) = (r.0.clone(), r.1.clone()); src = v.new_text(s); if f == Undef { fl = v.new_text(g); } } else if re { src = v.get(o, k::source)?; if f == Undef { fl = v.get(o, k::flags)?; } } }
    let proto = v.proto_from(nt, v.p.regexp)?;
    let s = if src == Undef { Flat::new("") } else { v.to_flat(src)? };
    let g = if fl == Undef { Flat::new("") } else { v.to_flat(fl)? };
    v.new_regex(s, g, proto)
}
fn flags_of(v: &mut Vm, o: O) -> R<String> { if v.pristine(o) { if let Kind::RegExp(r) = &v.h.o(o).kind { return Ok(r.1.to_string()); } } let f = v.get(o, k::flags)?; v.to_string(f) }
fn re_match(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.@@match requires an object")) };
    let x = v.arg(a, 0);
    let s = v.to_str(x)?;
    let fl = flags_of(v, o)?;
    if !fl.contains('g') { return v.exec(o, s); }
    let wide = fl.contains('u') || fl.contains('v');
    v.put(o, k::lastIndex, Num(0.0))?;
    let mut out = vec![];
    let quick = v.pristine(o);
    let f = v.h.flat(s);
    loop {
        let t = if quick { match v.raw_exec(o, s)? { None => break, Some(m) => { let x = f.slice(m[0] as usize, m[1] as usize); v.new_text(x) } } } else { let Obj(m) = v.exec(o, s)? else { break }; let t = v.get(m, Key::int(0))?; Str(v.to_str(t)?) };
        out.push(t);
        if let Str(t) = t { if v.h.slen(t) == 0 { v.bump_index(o, s, wide)?; } }
    }
    Ok(if out.is_empty() { Null } else { v.array(out) })
}
fn re_match_all(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.@@matchAll requires an object")) };
    let x = v.arg(a, 0);
    let s = v.to_str(x)?;
    let c = v.species(o, Obj(v.p.regexp_ctor))?;
    let f = v.get(o, k::flags)?;
    let f = Str(v.to_str(f)?);
    let m = v.construct(c, &[Obj(o), f], c)?;
    let Obj(m) = m else { return Ok(Undef) };
    let li = v.get(o, k::lastIndex)?;
    let li = v.to_len(li)?;
    v.put(m, k::lastIndex, Num(li))?;
    let fl = v.to_string(f)?;
    Ok(Obj(v.h.obj(v.p.re_iter, Kind::ReIter(m, s, fl.contains('g'), fl.contains('u') || fl.contains('v')))))
}
fn re_search(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.@@search requires an object")) };
    let x = v.arg(a, 0);
    let s = v.to_str(x)?;
    let old = v.get(o, k::lastIndex)?;
    if !v.same(old, Num(0.0)) { v.put(o, k::lastIndex, Num(0.0))?; }
    let r = v.exec(o, s)?;
    let now = v.get(o, k::lastIndex)?;
    if !v.same(now, old) { v.put(o, k::lastIndex, old)?; }
    match r { Obj(m) => v.get(m, k::index), _ => Ok(Num(-1.0)) }
}
fn re_replace(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.@@replace requires an object")) };
    let (x, mut r) = (v.arg(a, 0), v.arg(a, 1));
    let s = v.to_str(x)?;
    let f = v.h.flat(s);
    let func = v.callable(r);
    if !func { r = Str(v.to_str(r)?); }
    let fl = flags_of(v, o)?;
    let (global, wide) = (fl.contains('g'), fl.contains('u') || fl.contains('v'));
    if global { v.put(o, k::lastIndex, Num(0.0))?; }
    let tpl = if let Str(t) = r { v.h.flat(t) } else { Flat::new("") };
    let plain = !func && !tpl.iter().any(|c| c == 36);
    let mut out: Vec<u16> = vec![];
    let mut last = 0;
    if v.pristine(o) {
        let Kind::RegExp(re) = &v.h.o(o).kind else { return Ok(Undef) };
        let g = re.2.clone();
        let sticky = fl.contains('y');
        let mut found = vec![];
        if global && !sticky {
            let mut at = 0;
            while at <= f.len() { let Some(m) = v.search_from(&g, &f, at, false)? else { break }; at = if m[1] == m[0] { m[1] as usize + if wide && (m[1] as usize) < f.len() { f.point(m[1] as usize).1 } else { 1 } } else { m[1] as usize }; found.push(m); }
        } else if global { while let Some(m) = v.raw_exec(o, s)? { if m[0] == m[1] { v.bump_index(o, s, wide)?; } found.push(m); } } else if let Some(m) = v.raw_exec(o, s)? { found.push(m); }
        if found.is_empty() { return Ok(Str(s)); }
        for m in found {
            let (b, e) = (m[0] as usize, m[1] as usize);
            out.extend((last..b).map(|i| f.at(i)));
            last = e;
            if plain { out.extend(tpl.iter()); continue; }
            if func {
                let arr = v.match_array(o, s, &m)?;
                let Obj(ao) = arr else { continue };
                let mut args = v.list(arr)?;
                args.extend([Num(b as f64), Str(s)]);
                let gr = v.get(ao, k::groups)?;
                if gr != Undef { args.push(gr); }
                let x = v.call(r, Undef, &args)?;
                out.extend(v.to_flat(x)?.iter());
            } else {
                let caps: Vec<Option<Flat>> = m[2..].chunks(2).map(|c| (c[0] != u32::MAX && c[1] != u32::MAX).then(|| f.slice(c[0] as usize, c[1] as usize))).collect();
                let gr = if g.names.is_empty() { Undef } else { match v.match_array(o, s, &m)? { Obj(x) => v.get(x, k::groups)?, _ => Undef } };
                v.expand(&mut out, &tpl, &f, b, e, &caps, gr)?;
            }
        }
        out.extend((last..f.len()).map(|i| f.at(i)));
        return Ok(v.new_text(Flat::units(&out)));
    }
    let mut results = vec![];
    while let Obj(m) = v.exec(o, s)? {
        results.push(m);
        v.h.temps.push(Obj(m));
        if !global { break; }
        let t = v.get(m, Key::int(0))?;
        if v.to_flat(t)?.is_empty() { v.bump_index(o, s, wide)?; }
    }
    for m in results {
        let n = v.len(m)?.max(1.0) as u32;
        let t = v.get(m, Key::int(0))?;
        let t = v.to_flat(t)?;
        let b = v.get(m, k::index)?;
        let b = v.to_int(b)?.clamp(0.0, f.len() as f64) as usize;
        let mut caps = vec![];
        for i in 1..n { let x = v.get(m, Key::int(i))?; caps.push(if x == Undef { None } else { Some(v.to_flat(x)?) }); }
        let gr = v.get(m, k::groups)?;
        let mut piece = vec![];
        if func {
            let mut args = vec![v.new_text(t.clone())];
            for c in &caps { let x = match c { Some(c) => v.new_text(c.clone()), None => Undef }; args.push(x); }
            args.extend([Num(b as f64), Str(s)]);
            if gr != Undef { args.push(gr); }
            let x = v.call(r, Undef, &args)?;
            piece.extend(v.to_flat(x)?.iter());
        } else {
            let gr = if gr == Undef { Undef } else { Obj(v.to_obj(gr)?) };
            // `$&` is what exec said it matched, which need not be what is really there.
            let whole = join_flat(&[f.slice(0, b), t.clone(), f.slice((b + t.len()).min(f.len()), f.len())], &Flat::new(""));
            v.expand(&mut piece, &tpl, &whole, b, b + t.len(), &caps, gr)?;
        }
        if b >= last { out.extend((last..b).map(|i| f.at(i))); out.extend(piece); last = b + t.len(); }
    }
    if last < f.len() { out.extend((last..f.len()).map(|i| f.at(i))); }
    Ok(v.new_text(Flat::units(&out)))
}
fn re_split(v: &mut Vm, a: A) -> R<Val> {
    let Obj(o) = a.this else { return Err(v.te("RegExp.prototype.@@split requires an object")) };
    let (x, lim) = (v.arg(a, 0), v.arg(a, 1));
    let s = v.to_str(x)?;
    let f = v.h.flat(s);
    let quick = v.pristine(o);
    let c = v.species(o, Obj(v.p.regexp_ctor))?;
    let fl = flags_of(v, o)?;
    let wide = fl.contains('u') || fl.contains('v');
    let mut out = vec![];
    if quick && c == Obj(v.p.regexp_ctor) {
        let lim = if lim == Undef { u32::MAX } else { v.to_i32(lim)? as u32 };
        if lim == 0 { return Ok(v.array(out)); }
        let Kind::RegExp(re) = &v.h.o(o).kind else { return Ok(Undef) };
        let g = re.2.clone();
        if f.is_empty() { return Ok(if v.search_from(&g, &f, 0, true)?.is_some() { v.array(vec![]) } else { v.array(vec![Str(s)]) }); }
        let (mut p, mut q) = (0, 0);
        while q < f.len() {
            let Some(m) = v.search_from(&g, &f, q, fl.contains('y') && false)? else { break };
            let (b, e) = (m[0] as usize, m[1] as usize);
            if b >= f.len() { break; }
            if e == p || (e == b && b == p) { q = b.max(q) + if wide { f.point(b.max(q)).1 } else { 1 }; continue; }
            let t = v.cut(s, &f, p, b);
            out.push(t);
            if out.len() as u32 == lim { return Ok(v.array(out)); }
            for c in m[2..].chunks(2) { let x = if c[0] == u32::MAX || c[1] == u32::MAX { Undef } else { let x = f.slice(c[0] as usize, c[1] as usize); v.new_text(x) }; out.push(x); if out.len() as u32 == lim { return Ok(v.array(out)); } }
            p = e;
            q = if e == b { e + 1 } else { e };
        }
        let t = v.cut(s, &f, p, f.len());
        out.push(t);
        return Ok(v.array(out));
    }
    let nf = v.h.str(&if fl.contains('y') { fl.clone() } else { format!("{fl}y") });
    let r = v.construct(c, &[Obj(o), nf], c)?;
    let Obj(r) = r else { return Ok(Undef) };
    let lim = if lim == Undef { u32::MAX } else { v.to_i32(lim)? as u32 };
    if lim == 0 { return Ok(v.array(out)); }
    if f.is_empty() { return Ok(if v.exec(r, s)? == Null { v.array(vec![Str(s)]) } else { v.array(vec![]) }); }
    let (mut p, mut q) = (0, 0);
    while q < f.len() {
        v.put(r, k::lastIndex, Num(q as f64))?;
        let z = v.exec(r, s)?;
        let e = if z == Null { p } else { let e = v.get(r, k::lastIndex)?; (v.to_len(e)? as usize).min(f.len()) };
        let Obj(m) = z else { q += if wide { f.point(q).1 } else { 1 }; continue };
        if e == p { q += if wide { f.point(q).1 } else { 1 }; continue; }
        let t = v.cut(s, &f, p, q);
        out.push(t);
        if out.len() as u32 == lim { return Ok(v.array(out)); }
        p = e;
        for i in 1..v.len(m)? as u32 { let x = v.get(m, Key::int(i))?; out.push(x); if out.len() as u32 == lim { return Ok(v.array(out)); } }
        q = p;
    }
    let t = v.cut(s, &f, p, f.len());
    out.push(t);
    Ok(v.array(out))
}

// ---- strings ----
fn position(v: &mut Vm, a: A) -> R<Val> {
    let s = v.this_text(a)?;
    let m = v.magic(a);
    let x = v.arg(a, 0);
    let i = if let Num(n) = x { if n.is_nan() { 0.0 } else { n.trunc() } } else { v.to_int(x)? };
    let n = v.h.slen(s) as f64;
    let i = if m == 3 && i < 0.0 { n + i } else { i };
    if i < 0.0 || i >= n { return Ok(match m { 0 => Str(v.h.atoms[0].s), 1 => Num(f64::NAN), _ => Undef }); }
    let f = v.h.flat(s);
    Ok(match m { 0 | 3 => v.char_at(s, i as usize), 1 => Num(f.at(i as usize) as f64), _ => Num(f.point(i as usize).0 as f64) })
}
/// includes, startsWith, endsWith, indexOf, lastIndexOf
fn search(v: &mut Vm, a: A) -> R<Val> {
    let s = v.this_text(a)?;
    let m = v.magic(a);
    let (x, p) = (v.arg(a, 0), v.arg(a, 1));
    if m < 3 && is_regexp(v, x)? { return Err(v.te("First argument must not be a regular expression")); }
    let t = v.to_flat(x)?;
    let f = v.h.flat(s);
    let n = f.len() as f64;
    if m == 4 { let p = v.to_num(p)?; let p = if p.is_nan() { n } else { p.trunc().clamp(0.0, n) }; return Ok(Num(f.rfind(&t, p as usize).map_or(-1.0, |x| x as f64))); }
    let p = if m == 2 && p == Undef { n } else { v.to_int(p)?.clamp(0.0, n) } as usize;
    Ok(match m { 0 => Bool(f.find(&t, p).is_some()), 1 => Bool(p + t.len() <= f.len() && (0..t.len()).all(|i| f.at(p + i) == t.at(i))), 2 => Bool(t.len() <= p && (0..t.len()).all(|i| f.at(p - t.len() + i) == t.at(i))), _ => Num(f.find(&t, p).map_or(-1.0, |x| x as f64)) })
}
fn part(v: &mut Vm, a: A) -> R<Val> {
    let s = v.this_text(a)?;
    let f = v.h.flat(s);
    let n = f.len() as f64;
    let (x, y) = (v.arg(a, 0), v.arg(a, 1));
    let (b, e) = match v.magic(a) {
        0 => { let b = v.rel(x, n, 0.0)?; (b, v.rel(y, n, n)?) }
        1 => { let b = v.to_int(x)?.clamp(0.0, n); let e = if y == Undef { n } else { v.to_int(y)?.clamp(0.0, n) }; (b.min(e), b.max(e)) }
        _ => { let b = v.rel(x, n, 0.0)?; let l = if y == Undef { n - b } else { v.to_int(y)? }; (b, (b + l.max(0.0)).min(n)) }
    };
    Ok(v.cut(s, &f, b as usize, e as usize))
}
fn case(v: &mut Vm, a: A) -> R<Val> {
    let s = v.this_text(a)?;
    let f = v.h.flat(s);
    let low = v.magic(a) == 0;
    if let Flat::L(b) = &f { if b.is_ascii() { if !b.iter().any(|c| if low { c.is_ascii_uppercase() } else { c.is_ascii_lowercase() }) { return Ok(Str(s)); } let r: Vec<u8> = if low { b.to_ascii_lowercase() } else { b.to_ascii_uppercase() }; return Ok(v.new_text(Flat::L(r.into()))); } }
    Ok(v.new_text(map_text(&f, |t| if low { t.to_lowercase() } else { t.to_uppercase() })))
}
fn trim(v: &mut Vm, a: A) -> R<Val> {
    let s = v.this_text(a)?;
    let f = v.h.flat(s);
    let m = v.magic(a);
    let w = |i: usize| char::from_u32(f.at(i) as u32).is_some_and(num::blank);
    let (mut b, mut e) = (0, f.len());
    if m != 2 { while b < e && w(b) { b += 1; } }
    if m != 1 { while e > b && w(e - 1) { e -= 1; } }
    Ok(v.cut(s, &f, b, e))
}
fn pad(v: &mut Vm, a: A) -> R<Val> {
    let s = v.this_text(a)?;
    let (n, p) = (v.arg(a, 0), v.arg(a, 1));
    let n = v.to_len(n)?;
    let f = v.h.flat(s);
    if n <= f.len() as f64 { return Ok(Str(s)); }
    let p = if p == Undef { Flat::new(" ") } else { v.to_flat(p)? };
    if p.is_empty() { return Ok(Str(s)); }
    if n > (1 << 29) as f64 { return Err(v.re("Invalid string length")); }
    let fill = p.iter().collect::<Vec<_>>().into_iter().cycle().take(n as usize - f.len());
    Ok(v.new_text(Flat::units(&if v.magic(a) == 0 { fill.chain(f.iter()).collect::<Vec<_>>() } else { f.iter().chain(fill).collect() })))
}
/// Hand over to the argument's own method (`Symbol.replace` and so on) if it has one.
fn hand_over(v: &mut Vm, a: A, key: Key, args: &[Val]) -> R<Option<Val>> {
    if a.this.nullish() { return Err(v.te("String.prototype method called on null or undefined")); }
    let x = v.arg(a, 0);
    if !matches!(x, Obj(_)) { return Ok(None); }
    let f = v.method(x, key)?;
    if f == Undef { return Ok(None); }
    v.call(f, x, args).map(Some)
}
fn matcher(v: &mut Vm, a: A) -> R<Val> {
    let m = v.magic(a);
    let key = [k::match_, k::matchAll, k::search][m as usize];
    let x = v.arg(a, 0);
    if m == 1 && is_regexp(v, x)? && !a.this.nullish() { if let Obj(o) = x { let f = v.get(o, k::flags)?; if f.nullish() { return Err(v.te("flags is null")); } if !v.to_string(f)?.contains('g') { return Err(v.te("String.prototype.matchAll called with a non-global RegExp argument")); } } }
    if let Some(r) = hand_over(v, a, key, &[a.this])? { return Ok(r); }
    let s = Str(v.to_str(a.this)?);
    let p = if x == Undef { Flat::new("") } else { v.to_flat(x)? };
    let r = v.new_regex(p, Flat::new(if m == 1 { "g" } else { "" }), v.p.regexp)?;
    v.invoke(r, key, &[s])
}
fn replace(v: &mut Vm, a: A) -> R<Val> {
    let all = v.magic(a) == 1;
    let (x, mut r) = (v.arg(a, 0), v.arg(a, 1));
    if all && !a.this.nullish() && is_regexp(v, x)? { if let Obj(o) = x { let f = v.get(o, k::flags)?; if f.nullish() || !v.to_string(f)?.contains('g') { return Err(v.te("replaceAll must be called with a global RegExp")); } } }
    if let Some(r) = hand_over(v, a, k::replace, &[a.this, r])? { return Ok(r); }
    let s = v.to_str(a.this)?;
    let f = v.h.flat(s);
    let t = v.to_flat(x)?;
    let func = v.callable(r);
    if !func { r = Str(v.to_str(r)?); }
    let tpl = if let Str(t) = r { v.h.flat(t) } else { Flat::new("") };
    let mut found = vec![];
    let mut at = 0;
    while let Some(i) = f.find(&t, at) { found.push(i); at = i + t.len().max(1); if !all || at > f.len() { break; } }
    if found.is_empty() { return Ok(Str(s)); }
    let mut out = vec![];
    let mut last = 0;
    for i in found {
        out.extend((last..i).map(|j| f.at(j)));
        if func { let m = v.new_text(t.clone()); let x = v.call(r, Undef, &[m, Num(i as f64), Str(s)])?; out.extend(v.to_flat(x)?.iter()); } else { v.expand(&mut out, &tpl, &f, i, i + t.len(), &[], Undef)?; }
        last = i + t.len();
    }
    out.extend((last..f.len()).map(|j| f.at(j)));
    Ok(v.new_text(Flat::units(&out)))
}
fn split(v: &mut Vm, a: A) -> R<Val> {
    let (x, lim) = (v.arg(a, 0), v.arg(a, 1));
    if let Some(r) = hand_over(v, a, k::split, &[a.this, lim])? { return Ok(r); }
    let s = v.to_str(a.this)?;
    let f = v.h.flat(s);
    let lim = if lim == Undef { u32::MAX } else { v.to_i32(lim)? as u32 } as usize;
    let t = v.to_flat(x)?;
    if lim == 0 { return Ok(v.array(vec![])); }
    if x == Undef { return Ok(v.array(vec![Str(s)])); }
    let mut out = vec![];
    if t.is_empty() { for i in 0..f.len().min(lim) { let c = v.char_at(s, i); out.push(c); } return Ok(v.array(out)); }
    let mut at = 0;
    while let Some(i) = f.find(&t, at) { let p = v.cut(s, &f, at, i); out.push(p); if out.len() >= lim { return Ok(v.array(out)); } at = i + t.len(); }
    let p = v.cut(s, &f, at, f.len());
    out.push(p);
    Ok(v.array(out))
}
fn uri(v: &mut Vm, a: A) -> R<Val> {
    let x = v.arg(a, 0);
    let f = v.to_flat(x)?;
    let m = v.magic(a);
    let bad = |v: &mut Vm| Err(v.error(super::ErrT::Uri, "URI malformed"));
    if m < 2 {
        let keep: &[u8] = if m == 0 { b"-_.!~*'()" } else { b"-_.!~*'();/?:@&=+$,#" };
        let mut s = String::new();
        for c in char::decode_utf16(f.iter()) { let Ok(c) = c else { return bad(v) }; if c.is_ascii_alphanumeric() || (c.is_ascii() && keep.contains(&(c as u8))) { s.push(c); } else { for b in c.encode_utf8(&mut [0; 4]).bytes() { s += &format!("%{b:02X}"); } } }
        return Ok(v.h.str(&s));
    }
    let u = f.to_units();
    let byte = |i: usize| -> Option<u8> { if *u.get(i)? != 37 { return None; } let h = |j: usize| char::from_u32(*u.get(j)? as u32)?.to_digit(16); Some((h(i + 1)? * 16 + h(i + 2)?) as u8) };
    let (mut out, mut i): (Vec<u16>, usize) = (vec![], 0);
    while i < u.len() {
        if u[i] != 37 { out.push(u[i]); i += 1; continue; }
        let start = i;
        let Some(b) = byte(i) else { return bad(v) };
        i += 3;
        if b < 128 { if m == 3 && b";/?:@&=+$,#".contains(&b) { out.extend_from_slice(&u[start..i]); } else { out.push(b as u16); } continue; }
        let n = match b { 0xC2..=0xDF => 1, 0xE0..=0xEF => 2, 0xF0..=0xF4 => 3, _ => return bad(v) };
        let mut l = vec![b];
        for _ in 0..n { let Some(b) = byte(i) else { return bad(v) }; l.push(b); i += 3; }
        let Ok(s) = std::str::from_utf8(&l) else { return bad(v) };
        out.extend(s.encode_utf16());
    }
    Ok(v.new_text(Flat::units(&out)))
}
const STRING: &[(&str, u32, F, i32)] = &[
    ("charAt", 1, position, 0), ("charCodeAt", 1, position, 1), ("codePointAt", 1, position, 2), ("at", 1, position, 3),
    ("includes", 1, search, 0), ("startsWith", 1, search, 1), ("endsWith", 1, search, 2), ("indexOf", 1, search, 3), ("lastIndexOf", 1, search, 4),
    ("slice", 2, part, 0), ("substring", 2, part, 1), ("substr", 2, part, 2), ("toLowerCase", 0, case, 0), ("toUpperCase", 0, case, 1), ("toLocaleLowerCase", 0, case, 0), ("toLocaleUpperCase", 0, case, 1),
    ("trim", 0, trim, 0), ("trimStart", 0, trim, 1), ("trimEnd", 0, trim, 2), ("padStart", 1, pad, 0), ("padEnd", 1, pad, 1),
    ("match", 1, matcher, 0), ("matchAll", 1, matcher, 1), ("search", 1, matcher, 2), ("replace", 2, replace, 0), ("replaceAll", 2, replace, 1), ("split", 2, split, 0),
    ("concat", 1, |v, a| { let mut s = v.this_text(a)?; for i in 0..a.n { let x = v.arg(a, i); let t = v.to_str(x)?; match v.h.concat(s, t) { Some(x) => s = x, None => return Err(v.re("Invalid string length")) } } Ok(Str(s)) }, 0),
    ("repeat", 1, |v, a| { let s = v.this_text(a)?; let n = v.arg(a, 0); let n = v.to_int(n)?; if n < 0.0 || n.is_infinite() { let t = num::text(n); return Err(v.re(&format!("Invalid count value: {t}"))); } let f = v.h.flat(s); if n * f.len() as f64 > (1 << 29) as f64 { return Err(v.re("Invalid string length")); } let r = match &f { Flat::L(b) => Flat::L(b.repeat(if b.is_empty() { 0 } else { n as usize }).into()), Flat::W(b) => Flat::W(b.repeat(n as usize).into()) }; Ok(v.new_text(r)) }, 0),
    ("localeCompare", 1, |v, a| { let s = v.this_text(a)?; let x = v.arg(a, 0); let t = v.to_flat(x)?; let f = v.h.flat(s); let key = |f: &Flat| { let n = normalize(&f.to_string(), false, false); let base: String = n.chars().filter(|c| !super::regex::category(*c as u32, "Mn")).collect(); let class = |c: char| if c.is_alphabetic() { 3 } else if c.is_numeric() { 2 } else if c.is_whitespace() { 0 } else { 1 }; (base.to_lowercase().chars().map(|c| (class(c), c)).collect::<Vec<_>>(), n.clone().to_lowercase(), n.chars().map(|c| c.is_uppercase()).collect::<Vec<_>>()) }; Ok(Num(match key(&f).cmp(&key(&t)) { std::cmp::Ordering::Less => -1.0, std::cmp::Ordering::Equal => 0.0, _ => 1.0 })) }, 0),
    ("normalize", 0, |v, a| { let s = v.this_text(a)?; let x = v.arg(a, 0); let m = if x == Undef { "NFC".into() } else { v.to_string(x)? }; let (c, j) = match m.as_str() { "NFC" => (false, true), "NFD" => (false, false), "NFKC" => (true, true), "NFKD" => (true, false), _ => return Err(v.re("The normalization form should be one of NFC, NFD, NFKC, NFKD.")) }; let f = v.h.flat(s); if matches!(&f, Flat::L(b) if b.is_ascii()) { return Ok(Str(s)); } Ok(v.new_text(map_text(&f, |t| normalize(t, c, j)))) }, 0),
    ("isWellFormed", 0, |v, a| { let s = v.this_text(a)?; let f = v.h.flat(s); let ok = char::decode_utf16(f.iter()).all(|c| c.is_ok()); Ok(Bool(ok)) }, 0),
    ("toWellFormed", 0, |v, a| { let s = v.this_text(a)?; let f = v.h.flat(s); let u: Vec<u16> = char::decode_utf16(f.iter()).flat_map(|c| c.unwrap_or('\u{FFFD}').encode_utf16(&mut [0; 2]).to_vec()).collect(); Ok(v.new_text(Flat::units(&u))) }, 0),
    ("toString", 0, |v, a| v.this_prim(a, k::string), 0), ("valueOf", 0, |v, a| v.this_prim(a, k::string), 0),
    ("@@iterator", 0, |v, a| { let s = v.this_text(a)?; Ok(Obj(v.h.obj(v.p.str_iter, Kind::StrIter(s, 0)))) }, 0),
];
