//! Values and where they live: strings, objects, hidden classes and the garbage collector.
//!
//! Everything a script can touch is an index into an arena, never a pointer, so a bug here can produce
//! a wrong answer but cannot corrupt memory. There is no `unsafe` anywhere in the engine.

use super::{big::Big, compile::Code, regex};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::rc::Rc;

#[derive(Default, Clone, Copy)]
pub struct Fx(u64);
impl Hasher for Fx {
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            let mut x = [0; 8];
            x[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(x));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64)
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64)
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64)
    }
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
}
pub type Map<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

macro_rules! handle { ($($n:ident),*) => { $(#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)] pub struct $n(pub u32);)* } }
handle!(S, O, B, E, Key);
pub const NIL: O = O(0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Val {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(S),
    Sym(Key),
    Big(B),
    Obj(O),
    /// A hole in an array, or a `let` that hasn't run yet. Scripts never see it.
    Empty,
}
use Val::*;

impl Val {
    pub fn nullish(self) -> bool {
        matches!(self, Undef | Null)
    }
    pub fn obj(self) -> Option<O> {
        if let Obj(o) = self { Some(o) } else { None }
    }
}
impl From<f64> for Val { fn from(n: f64) -> Val { Num(n) } }
impl From<usize> for Val { fn from(n: usize) -> Val { Num(n as f64) } }
impl From<u32> for Val { fn from(n: u32) -> Val { Num(n as f64) } }
impl From<bool> for Val { fn from(b: bool) -> Val { Bool(b) } }
impl From<O> for Val { fn from(o: O) -> Val { if o == NIL { Null } else { Obj(o) } } }

/// Flat text: one byte a character when every character fits, two otherwise.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Flat {
    L(Rc<[u8]>),
    W(Rc<[u16]>),
}
impl Flat {
    pub fn new(s: &str) -> Flat {
        if s.is_ascii() { Flat::L(s.as_bytes().into()) } else { Flat::units(&s.encode_utf16().collect::<Vec<_>>()) }
    }
    pub fn units(u: &[u16]) -> Flat {
        if u.iter().all(|&c| c < 256) { Flat::L(u.iter().map(|&c| c as u8).collect()) } else { Flat::W(u.into()) }
    }
    pub fn len(&self) -> usize {
        match self { Flat::L(b) => b.len(), Flat::W(b) => b.len() }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    #[inline]
    pub fn at(&self, i: usize) -> u16 {
        match self { Flat::L(b) => b[i] as u16, Flat::W(b) => b[i] }
    }
    pub fn slice(&self, a: usize, b: usize) -> Flat {
        match self { Flat::L(s) => Flat::L(s[a..b].into()), Flat::W(s) => Flat::units(&s[a..b]) }
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = u16> + '_ {
        (0..self.len()).map(move |i| self.at(i))
    }
    pub fn to_units(&self) -> Vec<u16> {
        self.iter().collect()
    }
    /// Code point at `i`, and how many units it takes.
    pub fn point(&self, i: usize) -> (u32, usize) {
        let c = self.at(i) as u32;
        if (0xD800..0xDC00).contains(&c) && i + 1 < self.len() {
            let d = self.at(i + 1) as u32;
            if (0xDC00..0xE000).contains(&d) {
                return (0x10000 + ((c - 0xD800) << 10) + (d - 0xDC00), 2);
            }
        }
        (c, 1)
    }
    pub fn find(&self, n: &Flat, from: usize) -> Option<usize> {
        let (l, m) = (self.len(), n.len());
        if m > l { return None; }
        if m == 0 { return (from <= l).then_some(from); }
        if let (Flat::L(h), Flat::L(p)) = (self, n) {
            let first = p[0];
            let mut i = from;
            while i + m <= l {
                match h[i..=l - m].iter().position(|&c| c == first) {
                    None => return None,
                    Some(j) => { i += j; if h[i..i + m] == p[..] { return Some(i); } i += 1; }
                }
            }
            return None;
        }
        (from..=l - m).find(|&i| (0..m).all(|j| self.at(i + j) == n.at(j)))
    }
    pub fn rfind(&self, n: &Flat, from: usize) -> Option<usize> {
        let (l, m) = (self.len(), n.len());
        if m > l { return None; }
        (0..=from.min(l - m)).rev().find(|&i| (0..m).all(|j| self.at(i + j) == n.at(j)))
    }
    /// `"0"`, `"17"`: text that names an array slot.
    pub fn index(&self) -> Option<u32> {
        let Flat::L(b) = self else { return None };
        if b.is_empty() || b.len() > 10 || (b[0] == b'0' && b.len() > 1) || !b.iter().all(u8::is_ascii_digit) { return None; }
        b.iter().fold(0u64, |a, c| a * 10 + (c - b'0') as u64).try_into().ok()
    }
}
impl std::fmt::Display for Flat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Flat::L(b) if b.is_ascii() => f.write_str(std::str::from_utf8(b).unwrap_or("")),
            Flat::L(b) => b.iter().try_for_each(|&c| write!(f, "{}", c as char)),
            Flat::W(b) => f.write_str(&String::from_utf16_lossy(b)),
        }
    }
}

pub enum Text {
    Flat(Flat),
    /// Two strings joined but not copied yet, so building text piece by piece stays cheap.
    Rope(S, S, u32),
    Free,
}
pub struct Str { pub t: Text, pub key: u32, mark: bool }
pub struct Atom { pub text: Flat, pub s: S, pub sym: u8 }
pub const SYM: u8 = 1;
pub const PRIVATE: u8 = 2;
pub const SHARED: u8 = 3;
pub const NAMELESS: u8 = 4;

const INT: u32 = 1 << 31;
pub const NOKEY: Key = Key(INT - 1);
impl Key {
    #[inline]
    pub fn int(n: u32) -> Key { Key(n | INT) }
    #[inline]
    pub fn idx(self) -> Option<u32> { if self.0 & INT != 0 { Some(self.0 & !INT) } else { None } }
}

pub const WR: u8 = 1;
pub const EN: u8 = 2;
pub const CF: u8 = 4;
pub const ACC: u8 = 8;
pub const ALL: u8 = 7;
pub const HID: u8 = 5;

/// A hidden class: which property sits in which slot. Objects built the same way share one,
/// which is what lets a property read skip the lookup the second time.
pub struct Shape {
    pub proto: O,
    props: Rc<std::cell::RefCell<Vec<(Key, u8)>>>,
    pub n: u32,
    map: Option<Map<Key, u32>>,
    next: Map<(Key, u8), u32>,
}
pub const DICT: u32 = u32::MAX;
#[derive(Default)]
pub struct Dict { pub keys: Vec<(Key, u8)>, pub map: Map<Key, u32>, dead: u32 }

pub struct Closure { pub code: Rc<Code>, pub env: E, pub home: O, pub init: O, pub this: Val, pub nt: Val, pub func: O, pub name: Val, pub src: (u32, u32) }
pub type NativeFn = fn(&mut super::Vm, A) -> super::R<Val>;
/// What a built-in function is called with; the arguments themselves stay on the stack.
#[derive(Clone, Copy)]
pub struct A { pub base: u32, pub n: u32, pub this: Val, pub nt: Val, pub f: O }
pub struct Native { pub f: NativeFn, pub ctor: bool, pub data: Vec<Val>, pub magic: i32 }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ty { I8, U8, C8, I16, U16, I32, U32, F32, F64, I64, U64 }
impl Ty {
    pub fn size(self) -> usize {
        match self { Ty::I8 | Ty::U8 | Ty::C8 => 1, Ty::I16 | Ty::U16 => 2, Ty::I32 | Ty::U32 | Ty::F32 => 4, _ => 8 }
    }
}
/// A `Map` or `Set`: insertion order kept, removals leave a gap so running iterators don't slip.
#[derive(Default)]
pub struct OMap { pub items: Vec<Option<(Val, Val)>>, pub at: Map<MapKey, u32>, pub live: usize }
#[derive(PartialEq, Eq, Hash, Clone)]
pub enum MapKey { N(u64), T(Flat), O(u32), Y(u32), B(Big), K(u8) }
pub struct Saved { pub frame: super::vm::Frame, pub stack: Vec<Val>, pub tries: Vec<super::vm::Try> }
pub struct Gen { pub saved: Option<Box<Saved>>, pub running: bool, pub done: bool, pub promise: O, pub queue: std::collections::VecDeque<(u8, Val, O)>, pub started: bool }
#[derive(Clone, Copy, PartialEq)]
pub enum Pst { Pending, Done, Failed }
pub struct Prom { pub st: Pst, pub val: Val, pub then: Vec<(Val, Val, O)>, pub handled: bool }
#[derive(Clone, Copy, PartialEq)]
pub enum It { Keys, Vals, Both }

pub enum Kind {
    Plain,
    Free,
    Array(Vec<Val>),
    /// An array with gaps too big or rules too odd to store densely: its items are ordinary properties.
    Slow(u32, bool),
    Args(Vec<Val>),
    Func(Box<Closure>),
    Native(Box<Native>),
    Bound(Box<(Val, Val, Vec<Val>)>),
    Error,
    Prim(Val),
    Date(f64),
    RegExp(Box<(Flat, Flat, Rc<regex::Prog>)>),
    Map(Box<OMap>),
    Set(Box<OMap>),
    WeakMap(Box<Map<u32, Val>>),
    WeakSet(Box<Map<u32, Val>>),
    WeakRef(Val),
    Registry(Box<(Val, Vec<(Val, Val, Val)>)>),
    Promise(Box<Prom>),
    Proxy(O, O, bool),
    Buffer(Vec<u8>, Option<u32>, bool),
    Typed { ty: Ty, buf: O, off: u32, len: Option<u32> },
    View { buf: O, off: u32, len: Option<u32> },
    Gen(Box<Gen>),
    ArrayIter(Val, u32, It),
    MapIter(O, u32, It),
    StrIter(S, u32),
    ReIter(O, S, bool, bool),
    ForIn(Box<(Vec<Key>, usize, O)>),
    Pair(Val, Val),
    Module(u32),
    /// Something the page owns: a document node and the like.
    Host(u32),
}
pub struct Obj { pub proto: O, pub shape: u32, pub ext: bool, pub lazy: bool, pub is_proto: bool, mark: bool, pub slots: Vec<Val>, pub dict: Option<Box<Dict>>, pub kind: Kind }
pub struct Env { pub up: E, pub vars: Vec<Val>, mark: bool }

pub struct Heap {
    pub strs: Vec<Str>, pub objs: Vec<Obj>, pub bigs: Vec<Option<Big>>, pub envs: Vec<Env>, pub shapes: Vec<Shape>, pub atoms: Vec<Atom>,
    names: Map<Flat, u32>, roots: Map<O, u32>, pub epoch: u32, big_marks: Vec<bool>,
    free_s: Vec<u32>, free_o: Vec<u32>, free_b: Vec<u32>, free_e: Vec<u32>,
    pub temps: Vec<Val>, pub spent: usize, pub limit: usize,
    chars: Vec<S>,
}

impl Heap {
    pub fn new() -> Heap {
        let mut h = Heap {
            strs: vec![], objs: vec![], bigs: vec![], envs: vec![Env { up: E(0), vars: vec![], mark: false }], shapes: vec![], atoms: vec![], names: Map::default(), roots: Map::default(), epoch: 0, big_marks: vec![],
            free_s: vec![], free_o: vec![], free_b: vec![], free_e: vec![], temps: vec![], spent: 0, limit: 48 << 20, chars: vec![],
        };
        h.shapes.push(Shape { proto: NIL, props: Rc::default(), n: 0, map: None, next: Map::default() });
        h.objs.push(Obj { proto: NIL, shape: 0, ext: false, lazy: false, is_proto: false, mark: false, slots: vec![], dict: None, kind: Kind::Plain });
        for n in k::NAMES { h.atom(n); }
        for n in k::SYMS { h.symbol(Some(Flat::new(n)), SYM); }
        for c in 0..256u32 {
            let key = h.atom_flat(&Flat::L(Rc::from([c as u8])));
            let s = match key.idx() { Some(_) => { let s = h.str_flat(Flat::L(Rc::from([c as u8]))); h.strs[s.0 as usize].key = key.0; s } None => h.atoms[key.0 as usize].s };
            h.chars.push(s);
        }
        h.temps.clear();
        h
    }
    // ---- text ----
    pub fn str_flat(&mut self, f: Flat) -> S {
        if f.len() == 1 { if let (Flat::L(b), 256) = (&f, self.chars.len()) { return self.chars[b[0] as usize]; } }
        self.spent += 40 + f.len();
        self.new_str(Text::Flat(f))
    }
    fn new_str(&mut self, t: Text) -> S {
        let s = Str { t, key: NOKEY.0, mark: false };
        let i = match self.free_s.pop() { Some(i) => { self.strs[i as usize] = s; i } None => { self.strs.push(s); self.strs.len() as u32 - 1 } };
        self.temps.push(Str(S(i)));
        S(i)
    }
    pub fn str(&mut self, s: &str) -> Val { Str(self.str_flat(Flat::new(s))) }
    pub fn slen(&self, s: S) -> usize {
        match &self.strs[s.0 as usize].t { Text::Flat(f) => f.len(), Text::Rope(_, _, n) => *n as usize, Text::Free => 0 }
    }
    pub fn flat(&mut self, s: S) -> Flat {
        match &self.strs[s.0 as usize].t { Text::Flat(f) => return f.clone(), Text::Free => return Flat::L(Rc::from([])), _ => {} }
        let mut parts = vec![];
        let (mut stack, mut wide) = (vec![s], false);
        while let Some(x) = stack.pop() {
            match &self.strs[x.0 as usize].t {
                Text::Flat(f) => { wide |= matches!(f, Flat::W(_)); parts.push(f.clone()) }
                Text::Rope(a, b, _) => { stack.push(*b); stack.push(*a) }
                Text::Free => {}
            }
        }
        let n = self.slen(s);
        let f = if wide {
            let mut v = Vec::with_capacity(n);
            for p in &parts { match p { Flat::L(b) => v.extend(b.iter().map(|&c| c as u16)), Flat::W(b) => v.extend_from_slice(b) } }
            Flat::W(v.into())
        } else {
            let mut v = Vec::with_capacity(n);
            for p in &parts { if let Flat::L(b) = p { v.extend_from_slice(b) } }
            Flat::L(v.into())
        };
        self.strs[s.0 as usize].t = Text::Flat(f.clone());
        f
    }
    pub fn concat(&mut self, a: S, b: S) -> Option<S> {
        let (x, y) = (self.slen(a), self.slen(b));
        if x == 0 { return Some(b); }
        if y == 0 { return Some(a); }
        if x + y > 1 << 29 { return None; }
        if x + y < 24 {
            let (p, q) = (self.flat(a), self.flat(b));
            let f = match (&p, &q) { (Flat::L(p), Flat::L(q)) => { let mut v = Vec::with_capacity(x + y); v.extend_from_slice(p); v.extend_from_slice(q); Flat::L(v.into()) } _ => Flat::W(p.iter().chain(q.iter()).collect()) };
            return Some(self.str_flat(f));
        }
        self.spent += 48;
        Some(self.new_str(Text::Rope(a, b, (x + y) as u32)))
    }
    pub fn atom(&mut self, s: &str) -> Key { self.atom_flat(&Flat::new(s)) }
    pub fn atom_flat(&mut self, f: &Flat) -> Key {
        if let Some(i) = f.index().filter(|&i| i < INT - 1) { return Key::int(i); }
        if let Some(&i) = self.names.get(f) { return Key(i); }
        let i = self.atoms.len() as u32;
        let s = self.new_str(Text::Flat(f.clone()));
        self.strs[s.0 as usize].key = i;
        self.atoms.push(Atom { text: f.clone(), s, sym: 0 });
        self.names.insert(f.clone(), i);
        Key(i)
    }
    pub fn symbol(&mut self, d: Option<Flat>, sym: u8) -> Key {
        let sym = if d.is_none() { NAMELESS } else { sym };
        let s = self.new_str(Text::Flat(d.clone().unwrap_or(Flat::L(Rc::from([])))));
        self.atoms.push(Atom { text: d.unwrap_or(Flat::L(Rc::from([]))), s, sym });
        Key(self.atoms.len() as u32 - 1)
    }
    pub fn is_sym(&self, key: Key) -> bool { key.idx().is_none() && self.atoms[key.0 as usize].sym != 0 }
    pub fn is_private(&self, key: Key) -> bool { key.idx().is_none() && self.atoms[key.0 as usize].sym == PRIVATE }
    #[inline]
    pub fn str_key(&mut self, s: S) -> Key {
        let c = self.strs[s.0 as usize].key;
        if c != NOKEY.0 { return Key(c); }
        let f = self.flat(s);
        let key = self.atom_flat(&f);
        self.strs[s.0 as usize].key = key.0;
        key
    }
    pub fn key_val(&mut self, key: Key) -> Val {
        match key.idx() {
            Some(i) if i < 10 => Str(self.chars[48 + i as usize]),
            Some(i) => self.str(&i.to_string()),
            None if self.atoms[key.0 as usize].sym != 0 => Sym(key),
            None => Str(self.atoms[key.0 as usize].s),
        }
    }
    pub fn key_text(&self, key: Key) -> String {
        match key.idx() { Some(i) => i.to_string(), None => self.atoms[key.0 as usize].text.to_string() }
    }
    pub fn char(&self, c: u8) -> S { self.chars[c as usize] }

    // ---- objects ----
    pub fn obj(&mut self, proto: O, kind: Kind) -> O {
        self.spent += 96 + match &kind { Kind::Array(v) | Kind::Args(v) => v.len() * 16, Kind::Buffer(b, ..) => b.len(), Kind::Plain => 32, _ => 64 };
        let shape = self.root_shape(proto);
        let o = Obj { proto, shape, ext: true, lazy: false, is_proto: false, mark: false, slots: vec![], dict: None, kind };
        let i = match self.free_o.pop() { Some(i) => { self.objs[i as usize] = o; i } None => { self.objs.push(o); self.objs.len() as u32 - 1 } };
        self.temps.push(Obj(O(i)));
        O(i)
    }
    #[inline]
    fn root_shape(&mut self, proto: O) -> u32 {
        if proto == NIL { return 0; }
        if self.o(proto).is_proto { if let Some(&s) = self.roots.get(&proto) { return s; } }
        self.m(proto).is_proto = true;
        self.epoch += 1;
        if let Some(&s) = self.roots.get(&proto) { return s; }
        let id = self.shapes.len() as u32;
        self.shapes.push(Shape { proto, props: Rc::default(), n: 0, map: None, next: Map::default() });
        self.roots.insert(proto, id);
        id
    }
    /// Change what an object inherits from.
    pub fn reproto(&mut self, o: O, proto: O) {
        let shape = self.root_shape(proto);
        let keys = if self.o(o).shape == DICT { vec![] } else { self.named_keys(o) };
        let mut s = shape;
        for (key, f) in keys { s = self.shape_add(s, key, f); }
        let x = self.m(o);
        x.proto = proto;
        if x.shape != DICT { x.shape = s; }
        if x.is_proto { self.epoch += 1; }
    }
    pub fn env(&mut self, up: E, n: usize) -> E {
        self.spent += 48 + n * 16;
        let e = Env { up, vars: vec![Empty; n], mark: false };
        let i = match self.free_e.pop() { Some(i) => { self.envs[i as usize] = e; i } None => { self.envs.push(e); self.envs.len() as u32 - 1 } };
        E(i)
    }
    pub fn big(&mut self, b: Big) -> Val {
        self.spent += 48;
        let i = match self.free_b.pop() { Some(i) => { self.bigs[i as usize] = Some(b); i } None => { self.bigs.push(Some(b)); self.bigs.len() as u32 - 1 } };
        self.temps.push(Big(B(i)));
        Big(B(i))
    }
    pub fn get_big(&self, b: B) -> &Big { self.bigs[b.0 as usize].as_ref().expect("live bigint") }
    #[inline]
    pub fn o(&self, o: O) -> &Obj { &self.objs[o.0 as usize] }
    #[inline]
    pub fn m(&mut self, o: O) -> &mut Obj { &mut self.objs[o.0 as usize] }

    pub fn shape_find(&mut self, shape: u32, key: Key) -> Option<(u32, u8)> {
        let s = &mut self.shapes[shape as usize];
        let n = s.n as usize;
        if n <= 8 {
            let p = s.props.borrow();
            return p[..n].iter().position(|x| x.0 == key).map(|i| (i as u32, p[i].1));
        }
        if s.map.is_none() { s.map = Some(s.props.borrow()[..n].iter().enumerate().map(|(i, x)| (x.0, i as u32)).collect()); }
        let i = *s.map.as_ref()?.get(&key)?;
        let f = s.props.borrow()[i as usize].1;
        Some((i, f))
    }
    /// The slot and rules of an object's own named property.
    #[inline]
    pub fn find(&mut self, o: O, key: Key) -> Option<(u32, u8)> {
        let x = &self.objs[o.0 as usize];
        if x.shape == DICT {
            let d = x.dict.as_ref()?;
            let i = *d.map.get(&key)?;
            return Some((i, d.keys[i as usize].1));
        }
        let s = x.shape;
        self.shape_find(s, key)
    }
    /// Add a property that isn't there yet.
    pub fn add(&mut self, o: O, key: Key, v: Val, flags: u8) {
        let sh = self.o(o).shape;
        if self.o(o).is_proto { self.epoch += 1; }
        if sh != DICT && (key.idx().is_some() || self.shapes[sh as usize].n >= 128) { self.to_dict(o); }
        self.spent += 16;
        if self.o(o).shape == DICT {
            let x = self.m(o);
            x.slots.push(v);
            let d = x.dict.as_mut().expect("dict");
            d.map.insert(key, d.keys.len() as u32);
            d.keys.push((key, flags));
            return;
        }
        let next = self.shape_add(sh, key, flags);
        let x = self.m(o);
        x.shape = next;
        x.slots.push(v);
    }
    pub fn shape_add(&mut self, sh: u32, key: Key, flags: u8) -> u32 {
        if let Some(&n) = self.shapes[sh as usize].next.get(&(key, flags)) { return n; }
        let s = &self.shapes[sh as usize];
        let n = s.n as usize;
        let props = if s.props.borrow().len() == n { s.props.clone() } else { Rc::new(std::cell::RefCell::new(s.props.borrow()[..n].to_vec())) };
        props.borrow_mut().push((key, flags));
        let id = self.shapes.len() as u32;
        let proto = self.shapes[sh as usize].proto;
        self.shapes.push(Shape { proto, props, n: n as u32 + 1, map: None, next: Map::default() });
        self.shapes[sh as usize].next.insert((key, flags), id);
        id
    }
    pub fn to_dict(&mut self, o: O) {
        let sh = self.o(o).shape;
        if sh == DICT { return; }
        if self.o(o).is_proto { self.epoch += 1; }
        let s = &self.shapes[sh as usize];
        let keys: Vec<_> = s.props.borrow()[..s.n as usize].to_vec();
        let map = keys.iter().enumerate().map(|(i, x)| (x.0, i as u32)).collect();
        let x = self.m(o);
        x.dict = Some(Box::new(Dict { keys, map, dead: 0 }));
        x.shape = DICT;
    }
    pub fn set_flags(&mut self, o: O, slot: u32, flags: u8) {
        self.to_dict(o);
        if self.o(o).is_proto { self.epoch += 1; }
        if let Some(d) = self.m(o).dict.as_mut() { d.keys[slot as usize].1 = flags; }
    }
    pub fn remove(&mut self, o: O, key: Key) {
        self.to_dict(o);
        if self.o(o).is_proto { self.epoch += 1; }
        let x = self.m(o);
        let d = x.dict.as_mut().expect("dict");
        if let Some(i) = d.map.remove(&key) {
            d.keys[i as usize].0 = NOKEY;
            x.slots[i as usize] = Undef;
            d.dead += 1;
            if d.dead > 16 && d.dead as usize > d.keys.len() / 2 {
                let mut keep = d.keys.iter().map(|x| x.0 != NOKEY);
                x.slots.retain(|_| keep.next().unwrap_or(true));
                d.keys.retain(|x| x.0 != NOKEY);
                d.map = d.keys.iter().enumerate().map(|(i, x)| (x.0, i as u32)).collect();
                d.dead = 0;
            }
        }
    }
    pub fn named_keys(&self, o: O) -> Vec<(Key, u8)> {
        let x = self.o(o);
        match &x.dict {
            Some(d) => d.keys.iter().copied().filter(|x| x.0 != NOKEY).collect(),
            None => { let s = &self.shapes[x.shape as usize]; s.props.borrow()[..s.n as usize].to_vec() }
        }
    }
    pub fn map_key(&mut self, v: Val) -> MapKey {
        match v {
            Num(n) => MapKey::N(if n == 0.0 { 0 } else if n.is_nan() { u64::MAX } else { n.to_bits() }),
            Str(s) => MapKey::T(self.flat(s)),
            Obj(o) => MapKey::O(o.0),
            Sym(s) => MapKey::Y(s.0),
            Big(b) => MapKey::B(self.get_big(b).clone()),
            Null => MapKey::K(0),
            Bool(b) => MapKey::K(1 + b as u8),
            _ => MapKey::K(3),
        }
    }

    // ---- garbage collection ----
    /// Mark everything reachable from `roots`, sweep the rest. Returns callbacks due for a FinalizationRegistry.
    pub fn collect(&mut self, roots: impl Iterator<Item = Val>, envs: impl Iterator<Item = E>) -> Vec<(Val, Val)> {
        self.big_marks.clear();
        self.big_marks.resize(self.bigs.len(), false);
        let mut work: Vec<Val> = roots.collect();
        let mut ework: Vec<E> = envs.collect();
        for a in &self.atoms { self.strs[a.s.0 as usize].mark = true; }
        for c in &self.chars { self.strs[c.0 as usize].mark = true; }
        let mut weak: Vec<O> = vec![];
        loop {
            loop {
                while let Some(e) = ework.pop() {
                    let x = &mut self.envs[e.0 as usize];
                    if x.mark { continue; }
                    x.mark = true;
                    work.extend_from_slice(&x.vars);
                    ework.push(x.up);
                }
                let Some(v) = work.pop() else { break };
                match v {
                    Str(s) => {
                        let x = &mut self.strs[s.0 as usize];
                        if !x.mark { x.mark = true; if let Text::Rope(a, b, _) = x.t { work.push(Str(a)); work.push(Str(b)); } }
                    }
                    Big(b) => self.big_marks[b.0 as usize] = true,
                    Obj(o) => {
                        let x = &mut self.objs[o.0 as usize];
                        if x.mark { continue; }
                        x.mark = true;
                        work.push(x.proto.into());
                        work.extend_from_slice(&x.slots);
                        trace(&x.kind, o, &mut work, &mut ework, &mut weak);
                    }
                    _ => {}
                }
            }
            // A weak map keeps a value only while its key is alive some other way.
            for &w in &weak {
                if let Kind::WeakMap(m) = &self.objs[w.0 as usize].kind {
                    for (k, v) in m.iter() { if self.alive(*k) && !self.marked(*v) { work.push(*v); } }
                }
            }
            if work.is_empty() { break; }
        }
        let mut due = vec![];
        for w in weak {
            let mut kind = std::mem::replace(&mut self.objs[w.0 as usize].kind, Kind::Plain);
            match &mut kind {
                Kind::WeakMap(m) | Kind::WeakSet(m) => m.retain(|k, _| self.alive(*k)),
                Kind::WeakRef(v) => if !self.marked(*v) { *v = Undef },
                Kind::Registry(r) => { let f = r.0; r.1.retain(|(t, held, _)| { let live = self.marked(*t); if !live { due.push((f, *held)); } live }) }
                _ => {}
            }
            self.objs[w.0 as usize].kind = kind;
        }
        let mut live = 0;
        for (i, x) in self.objs.iter_mut().enumerate().skip(1) {
            if x.mark { x.mark = false; live += 128 + x.slots.capacity() * 16 + match &x.kind { Kind::Array(v) | Kind::Args(v) => v.capacity() * 16, Kind::Buffer(b, ..) => b.len(), _ => 0 }; }
            else if !matches!(x.kind, Kind::Free) { *x = Obj { proto: NIL, shape: 0, ext: false, lazy: false, is_proto: false, mark: false, slots: vec![], dict: None, kind: Kind::Free }; self.free_o.push(i as u32); }
        }
        for (i, x) in self.strs.iter_mut().enumerate() {
            if x.mark { x.mark = false; live += 40 + if let Text::Flat(f) = &x.t { f.len() } else { 0 }; }
            else if !matches!(x.t, Text::Free) { x.t = Text::Free; x.key = NOKEY.0; self.free_s.push(i as u32); }
        }
        for (i, m) in self.big_marks.iter().enumerate() { if !m && self.bigs[i].take().is_some() { self.free_b.push(i as u32); } }
        for (i, x) in self.envs.iter_mut().enumerate().skip(1) {
            if x.mark { x.mark = false; live += 48 + x.vars.len() * 16; } else if x.up != E(u32::MAX) { x.up = E(u32::MAX); x.vars = vec![]; self.free_e.push(i as u32); }
        }
        self.envs[0].mark = false;
        self.spent = 0;
        self.limit = live.max(48 << 20);
        due
    }
    fn alive(&self, k: u32) -> bool { k & INT != 0 || self.objs[k as usize].mark }
    fn marked(&self, v: Val) -> bool {
        match v { Obj(o) => self.objs[o.0 as usize].mark, Str(s) => self.strs[s.0 as usize].mark, Big(b) => self.big_marks[b.0 as usize], _ => true }
    }
}

fn trace(k: &Kind, me: O, work: &mut Vec<Val>, ework: &mut Vec<E>, weak: &mut Vec<O>) {
    match k {
        Kind::Array(v) | Kind::Args(v) => work.extend_from_slice(v),
        Kind::Func(c) => { ework.push(c.env); work.extend([c.home.into(), c.init.into(), c.this, c.nt, c.func.into(), c.name]) }
        Kind::Native(n) => work.extend_from_slice(&n.data),
        Kind::Bound(b) => { work.extend([b.0, b.1]); work.extend_from_slice(&b.2) }
        Kind::Prim(v) => work.push(*v),
        Kind::Map(m) | Kind::Set(m) => m.items.iter().flatten().for_each(|x| work.extend([x.0, x.1])),
        Kind::WeakMap(_) | Kind::WeakSet(_) | Kind::WeakRef(_) => weak.push(me),
        Kind::Registry(r) => { work.push(r.0); r.1.iter().for_each(|x| work.push(x.1)); weak.push(me) }
        Kind::Promise(p) => { work.push(p.val); p.then.iter().for_each(|t| work.extend([t.0, t.1, t.2.into()])) }
        Kind::Proxy(t, h, _) => work.extend::<[Val; 2]>([(*t).into(), (*h).into()]),
        Kind::Typed { buf, .. } | Kind::View { buf, .. } => work.push((*buf).into()),
        Kind::Gen(g) => {
            work.push(g.promise.into());
            g.queue.iter().for_each(|q| work.extend([q.1, q.2.into()]));
            if let Some(s) = &g.saved { work.extend_from_slice(&s.stack); ework.push(s.frame.env); work.extend([s.frame.this, s.frame.nt, s.frame.func.into()]); s.tries.iter().for_each(|t| ework.push(t.env)) }
        }
        Kind::ArrayIter(v, ..) => work.push(*v),
        Kind::MapIter(o, ..) => work.push((*o).into()),
        Kind::StrIter(s, _) => work.push(Str(*s)),
        Kind::ReIter(o, s, ..) => work.extend([(*o).into(), Str(*s)]),
        Kind::ForIn(f) => work.push(f.2.into()),
        Kind::Pair(a, b) => work.extend([*a, *b]),
        _ => {}
    }
}

/// Names the engine itself uses.
#[allow(non_upper_case_globals, non_camel_case_types, dead_code)]
pub mod k {
    use super::Key;
    macro_rules! names { ($($n:ident $s:literal),* ; $($y:ident $d:literal),*) => {
        enum N { $($n,)* $($y,)* }
        $(pub const $n: Key = Key(N::$n as u32);)* $(pub const $y: Key = Key(N::$y as u32);)*
        pub const NAMES: &[&str] = &[$($s),*]; pub const SYMS: &[&str] = &[$($d),*];
    } }
    names!(empty "", length "length", prototype "prototype", constructor "constructor", name "name", message "message", stack "stack", cause "cause", errors "errors",
        value "value", done "done", next "next", return_ "return", throw "throw", get "get", set "set", enumerable "enumerable", configurable "configurable", writable "writable",
        toString "toString", valueOf "valueOf", toJSON "toJSON", arguments "arguments", callee "callee", caller "caller", this "this", new_target "new.target", func "%fn", eval "eval",
        proto "__proto__", default "default", star "*default*", index "index", input "input", groups "groups", indices "indices", lastIndex "lastIndex", raw "raw", then "then",
        exec "exec", flags "flags", source "source", join "join", async_ "async", undefined "undefined", as_ "as", from "from", of "of", let_ "let", static_ "static", yield_ "yield", await_ "await",
        has "has", deleteProperty "deleteProperty", getOwnPropertyDescriptor "getOwnPropertyDescriptor", defineProperty "defineProperty", ownKeys "ownKeys", getPrototypeOf "getPrototypeOf",
        setPrototypeOf "setPrototypeOf", isExtensible "isExtensible", preventExtensions "preventExtensions", apply "apply", construct "construct", url "url", ctor_priv "#constructor",
        number "number", string "string", boolean "boolean", object "object", function "function", symbol "symbol", bigint "bigint", true_ "true", false_ "false", null "null", size "size", keys "keys",
        promise "promise", resolve "resolve", reject "reject", with "%with", global "globalThis", anonymous "anonymous", description "description", star2 "*", add "add", byteLength "byteLength", buffer "buffer", byteOffset "byteOffset", unicode "unicode", global_ "global", unicodeSets "unicodeSets", strict "use strict", error "error", suppressed "suppressed", reason "reason", status "status", fulfilled "fulfilled", rejected "rejected";
        iterator "Symbol.iterator", asyncIterator "Symbol.asyncIterator", hasInstance "Symbol.hasInstance", toPrimitive "Symbol.toPrimitive", toStringTag "Symbol.toStringTag", species "Symbol.species",
        isConcatSpreadable "Symbol.isConcatSpreadable", unscopables "Symbol.unscopables", match_ "Symbol.match", matchAll "Symbol.matchAll", replace "Symbol.replace", search "Symbol.search", split "Symbol.split", dispose "Symbol.dispose", asyncDispose "Symbol.asyncDispose");
}
