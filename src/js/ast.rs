//! The shape of a parsed script.

use super::heap::{Key, Map};
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

pub type P = Box<Node>;
#[derive(Debug, Clone)]
pub struct Node { pub pos: u32, pub k: K }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bin { Add, Sub, Mul, Div, Mod, Exp, Shl, Shr, Ushr, And, Or, Xor, Eq, Ne, Seq, Sne, Lt, Gt, Le, Ge, In, Inst }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Un { Neg, Plus, Not, BitNot, Typeof, Void, Delete }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lg { And, Or, Nullish }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AsOp { Set, Bin(Bin), Lg(Lg) }

#[derive(Debug, Clone)]
pub enum K {
    Num(f64), Str(Key), Big(Key), Regex(Key, Key), Null, True, False, This, Super, NewTarget, ImportMeta, Hole, Empty,
    Tpl(Vec<Key>, Vec<Node>), Tagged(P, Rc<(Vec<Option<Key>>, Vec<Key>)>, Vec<Node>),
    Ident(Key), Array(Vec<Node>), Spread(P), Object(Vec<Prop>), Func(Rc<Func>), Class(Box<Class>),
    Unary(Un, P), Update(bool, bool, P), Bin(Bin, P, P), Logic(Lg, P, P), Assign(AsOp, P, P), Cond(P, P, P),
    /// callee, arguments, `?.`
    Call(P, Vec<Node>, bool), New(P, Vec<Node>), Member(P, Key, bool), Index(P, P, bool), Priv(P, Key, bool), PrivIn(Key, P), Chain(P), Paren(P),
    Seq(Vec<Node>), Yield(Option<P>, bool), Await(P), Import(P, Option<P>),
    Var(VK, Vec<(Node, Option<Node>)>), FuncDecl(Rc<Func>), ClassDecl(Box<Class>), Return(Option<P>), If(P, P, Option<P>),
    /// scope, init, test, step, body
    For(u32, Option<P>, Option<P>, Option<P>, P), ForIn(u32, P, P, P), ForOf(u32, P, P, P, bool), While(P, P), Do(P, P),
    Break(Option<Key>), Continue(Option<Key>), Throw(P), Try(P, Option<(u32, Option<P>, P)>, Option<P>), Switch(P, u32, Vec<(Option<Node>, Vec<Node>)>),
    Label(Key, P), Block(u32, Vec<Node>), Expr(P), With(P, u32, P), Debugger,
    /// A class field: key, computed-key variable, value.
    Field(PKey, Option<P>),
    ExportDefault(P),
}
#[derive(Debug, Clone)]
pub enum PKey { Name(Key), Computed(P), Priv(Key), Hidden(Key) }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PT { Init, Short, Get, Set, Method, Spread }
#[derive(Debug, Clone)]
pub struct Prop { pub key: PKey, pub val: Node, pub t: PT }
#[derive(Debug, Clone)]
pub struct Member { pub key: PKey, pub is_static: bool, pub t: PT, pub f: Rc<Func> }
#[derive(Debug, Clone)]
pub struct Class { pub name: Option<Key>, pub scope: u32, pub base: Option<Node>, pub ctor: Option<Rc<Func>>, pub members: Vec<Member>, pub hidden: Vec<(usize, Key, Node)>, pub init: Option<Rc<Func>>, pub sinit: Option<Rc<Func>>, pub privs: Vec<Key>, pub start: u32, pub end: u32 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FK { Normal, Arrow, Method, Get, Set, Ctor, Derived, Init, Module, Script }
pub struct Func {
    pub name: Key, pub params: Vec<Node>, pub body: Vec<Node>, pub scope: u32, pub kind: FK, pub is_async: bool, pub is_gen: bool, pub strict: bool,
    pub len: u32, pub start: u32, pub end: u32, pub simple: bool, pub code: OnceCell<Rc<super::compile::Code>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VK { Var, Let, Const, Func, Class, Param, Catch, FnName, Args, This, Import, Hidden }
#[derive(Debug, Clone)]
pub struct V { pub name: Key, pub kind: VK, pub captured: bool, pub at: u32 }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SK { Global, Module, Func(FK), Block, With, Eval }
#[derive(Debug, Clone)]
pub struct Scope { pub up: u32, pub kind: SK, pub vars: Vec<V>, pub map: Map<Key, u32>, pub refs: Map<Key, bool>, pub hoisted: Vec<Key>, pub nenv: u32, pub eval: bool }
impl Scope {
    pub fn var_scope(&self) -> bool { matches!(self.kind, SK::Global | SK::Module | SK::Func(_) | SK::Eval) }
    pub fn has_env(&self) -> bool { self.nenv > 0 }
}
#[derive(Default, Debug)]
pub struct ModInfo { pub requests: Vec<Key>, pub imports: Vec<(u32, Option<Key>, Key)>, pub exports: Vec<(Key, Key)>, pub again: Vec<(Key, u32, Option<Key>)>, pub stars: Vec<u32> }
impl std::fmt::Debug for Func { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "fn@{}", self.start) } }
/// One script file, shared by every function in it.
pub struct Unit { pub src: Rc<str>, pub url: Rc<str>, pub scopes: RefCell<Vec<Scope>>, pub module: Option<u32>, pub native: bool, lines: OnceCell<Vec<u32>> }
impl Unit {
    pub fn new(src: Rc<str>, url: Rc<str>, scopes: Vec<Scope>, module: Option<u32>, native: bool) -> Unit { Unit { src, url, scopes: RefCell::new(scopes), module, native, lines: OnceCell::new() } }
    pub fn place(&self, pos: u32) -> (usize, usize) {
        let l = self.lines.get_or_init(|| std::iter::once(0).chain(self.src.bytes().enumerate().filter(|x| x.1 == b'\n').map(|x| x.0 as u32 + 1)).collect());
        let i = l.partition_point(|&x| x <= pos).max(1);
        (i, (pos - l[i - 1]) as usize + 1)
    }
}
