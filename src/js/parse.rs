//! Tokens into a tree, working out on the way which variables each function shares with the functions inside it.

use super::ast::*;
use super::heap::{k, Heap, Key};
use super::lex::{self, Err, Lexer, Tok, L, T};
use std::rc::Rc;

pub struct Parser<'a> {
    pub h: &'a mut Heap, lx: Lexer<'a>, tok: Tok, prev_end: u32,
    pub scopes: Vec<Scope>, cur: u32,
    pub strict: bool, is_async: bool, is_gen: bool, no_in: bool, module: bool, in_static: bool, in_init: bool,
    /// What is legal here: new.target, super.x, super().
    can: (bool, bool, bool),
    labels: Vec<(Key, bool)>, breaks: u32, loops: u32, depth: u32,
    /// `{a = 1}` or a repeated `__proto__`: fine in a pattern, wrong in an expression.
    cover: Option<(u32, &'static str)>,
    not_arrow: super::heap::Map<u32, ()>, params_ctx: bool, self_named: bool, leaky: bool,
    pub info: ModInfo, pub trusted: bool,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Goal { Script, Module, Eval }

type R<X> = L<X>;
const LOWEST: u8 = 1;

pub struct Ctx { pub strict: bool, pub scope: u32, pub can: (bool, bool, bool), pub in_init: bool, pub trusted: bool }

pub fn program(h: &mut Heap, src: &str, goal: Goal, scopes: Vec<Scope>, ctx: Ctx) -> L<(Func, Vec<Scope>, ModInfo)> {
    let blank = Tok { t: T::Eof, s: "", a: k::empty, n: 0.0, nl: false, start: 0, end: 0, esc: false };
    let mut p = Parser {
        h, lx: Lexer::new(src), tok: blank, prev_end: 0, scopes, cur: ctx.scope, strict: ctx.strict || goal == Goal::Module, is_async: goal == Goal::Module, is_gen: false, no_in: false, module: goal == Goal::Module, in_static: false, in_init: ctx.in_init,
        can: ctx.can, labels: vec![], breaks: 0, loops: 0, depth: 0, cover: None, not_arrow: Default::default(), params_ctx: false, self_named: false, leaky: false, info: ModInfo::default(), trusted: ctx.trusted,
    };
    p.lx.html = goal != Goal::Module;
    let direct = p.scopes.len() > 1;
    let scope = match goal {
        Goal::Script => { if p.scopes.is_empty() { p.scopes.push(new_scope(u32::MAX, SK::Global)); } p.cur = 0; 0 }
        Goal::Module => { p.scopes.push(new_scope(u32::MAX, SK::Module)); p.cur = 0; 0 }
        Goal::Eval => { if p.scopes.is_empty() { p.scopes.push(new_scope(u32::MAX, SK::Global)); p.cur = 0; } p.cur }
    };
    p.bump()?;
    let scope = if goal == Goal::Eval {
        p.directives()?;
        // A strict eval, or one inside a function, keeps its variables to itself.
        p.leaky = !p.strict;
        let _ = direct;
        p.open(SK::Eval);
        p.cur
    } else { p.directives()?; scope };
    let mut body = vec![];
    while p.tok.t != T::Eof { body.push(p.item()?); }
    if goal == Goal::Module {
        let ex: Vec<Key> = p.info.exports.iter().map(|x| x.1).collect();
        for e in ex { match p.scopes[0].map.get(&e).copied() { Some(i) => p.scopes[0].vars[i as usize].captured = true, None => return p.fail(&format!("Export '{}' is not defined in module", p.h.key_text(e))) } }
        let mut seen: Vec<Key> = p.info.exports.iter().map(|x| x.0).chain(p.info.again.iter().map(|x| x.0)).collect();
        seen.sort();
        if let Some(w) = seen.windows(2).find(|w| w[0] == w[1]) { let m = format!("Duplicate export of '{}'", p.h.key_text(w[0])); return p.fail(&m); }
    }
    let end = p.tok.end;
    p.close()?;
    let kind = if goal == Goal::Module { FK::Module } else { FK::Script };
    let f = Func { name: k::empty, params: vec![], body, scope, kind, is_async: goal == Goal::Module, is_gen: false, strict: p.strict, len: 0, start: 0, end, simple: true };
    Ok((f, p.scopes, p.info))
}
fn new_scope(up: u32, kind: SK) -> Scope { Scope { up, kind, vars: vec![], map: Default::default(), refs: Default::default(), hoisted: vec![], nenv: 0, eval: false } }

impl<'a> Parser<'a> {
    fn fail<X>(&self, m: &str) -> R<X> { Err(Err { msg: m.into(), pos: self.tok.start }) }
    fn fail_at<X>(&self, pos: u32, m: &str) -> R<X> { Err(Err { msg: m.into(), pos }) }
    fn unexpected<X>(&self) -> R<X> {
        let s = &self.lx.src[self.tok.start as usize..self.tok.end as usize];
        self.fail(&match self.tok.t { T::Eof => "Unexpected end of input".into(), T::Num | T::Big => "Unexpected number".into(), T::Str => "Unexpected string".into(), T::Name if self.tok.s.is_empty() => format!("Unexpected identifier '{s}'"), _ => format!("Unexpected token '{s}'") })
    }
    fn bump(&mut self) -> R<Tok> {
        let t = self.tok;
        self.prev_end = t.end;
        self.tok = self.lx.next(self.h)?;
        Ok(t)
    }
    fn is(&self, s: &str) -> bool { self.tok.s == s && !self.tok.esc }
    fn eat(&mut self, s: &str) -> R<bool> { if self.is(s) { self.bump()?; Ok(true) } else { Ok(false) } }
    fn want(&mut self, s: &str) -> R<Tok> { if self.is(s) { self.bump() } else { self.unexpected() } }
    fn semi(&mut self) -> R<()> { if self.eat(";")? || self.is("}") || self.tok.nl || self.tok.t == T::Eof { Ok(()) } else { self.unexpected() } }
    fn peek(&mut self) -> R<Tok> { let p = self.lx.pos; let t = self.lx.next(self.h); self.lx.pos = p; t }
    fn node(&self, pos: u32, k: K) -> Node { Node { pos, k } }
    fn deeper(&mut self) -> R<()> { self.depth += 1; if self.depth > 1500 { self.fail("Too much nesting") } else { Ok(()) } }

    // ---- scopes ----
    fn open(&mut self, kind: SK) -> u32 { self.scopes.push(new_scope(self.cur, kind)); self.cur = self.scopes.len() as u32 - 1; self.cur }
    fn sc(&mut self) -> &mut Scope { &mut self.scopes[self.cur as usize] }
    fn func_scope(&self) -> u32 { let mut s = self.cur; while !self.scopes[s as usize].var_scope() { s = self.scopes[s as usize].up; } s }
    fn refer(&mut self, name: Key) { self.sc().refs.entry(name).or_insert(false); }
    /// Leave a scope: names it declares are settled, the rest are the parent's business.
    fn close(&mut self) -> R<()> {
        let i = self.cur as usize;
        let kind = self.scopes[i].kind;
        let up = self.scopes[i].up;
        let eval = self.scopes[i].eval;
        if let SK::Func(fk) = kind {
            // Old-style eval can add variables here while running; they live on a hidden object.
            if eval && !self.strict && fk != FK::Init { self.add(i, k::with, VK::Hidden); }
            if fk != FK::Arrow {
                if (eval || self.scopes[i].refs.contains_key(&k::arguments)) && fk != FK::Init && self.scopes[i].map.get(&k::arguments).is_none_or(|&v| self.scopes[i].vars[v as usize].kind == VK::Var) {
                    match self.scopes[i].map.get(&k::arguments) { Some(&v) => self.scopes[i].vars[v as usize].kind = VK::Args, None => self.add(i, k::arguments, VK::Args) }
                }
                if fk == FK::Derived { self.add(i, k::this, VK::This); } else { self.scopes[i].refs.remove(&k::this); }
            }
        }
        let s = &mut self.scopes[i];
        let refs = std::mem::take(&mut s.refs);
        let func = matches!(kind, SK::Func(_));
        let mut out = vec![];
        for (n, crossed) in refs {
            match s.map.get(&n) { Some(&v) => s.vars[v as usize].captured |= crossed, None => out.push((n, crossed || func)) }
        }
        if s.eval || kind == SK::With { for v in &mut s.vars { v.captured = true; } }
        if kind != SK::Global { for v in &mut s.vars { if v.captured && v.kind != VK::Import { v.at = s.nenv; s.nenv += 1; } } }
        if up != u32::MAX {
            let direct = matches!(kind, SK::Eval);
            for (n, c) in out {
                let p = &mut self.scopes[up as usize];
                if direct { continue; }
                *p.refs.entry(n).or_insert(false) |= c;
            }
            self.scopes[up as usize].eval |= eval;
            self.cur = up;
        } else if let Some((n, _)) = out.iter().find(|x| self.h.key_text(x.0).starts_with('#')) {
            let m = format!("Private field '{}' must be declared in an enclosing class", self.h.key_text(*n));
            return self.fail(&m);
        }
        Ok(())
    }
    fn add(&mut self, s: usize, name: Key, kind: VK) { let s = &mut self.scopes[s]; s.map.insert(name, s.vars.len() as u32); s.vars.push(V { name, kind, captured: false, at: 0 }); }
    fn declare(&mut self, name: Key, kind: VK) -> R<()> {
        let dup = |p: &Self| { let m = format!("Identifier '{}' has already been declared", p.h.key_text(name)); p.fail(&m) };
        let lexical = |k: VK| matches!(k, VK::Let | VK::Const | VK::Class | VK::Import);
        match kind {
            VK::Var => {
                let mut s = self.cur as usize;
                loop {
                    let sc = &self.scopes[s];
                    let old = sc.map.get(&name).map(|&v| sc.vars[v as usize].kind);
                    if sc.kind == SK::Eval && self.leaky { if old.is_some_and(lexical) { return dup(self); } self.scopes[s].hoisted.push(name); if !self.info.leaks.contains(&name) { self.info.leaks.push(name); } break; }
                    if sc.var_scope() { match old { Some(o) if lexical(o) => return dup(self), Some(_) => {} None => self.add(s, name, VK::Var) } break; }
                    if old.is_some_and(|o| lexical(o) || o == VK::Func) { return dup(self); }
                    self.scopes[s].hoisted.push(name);
                    s = self.scopes[s].up as usize;
                }
            }
            VK::Func if self.scopes[self.cur as usize].kind == SK::Eval && self.leaky => { let c = self.cur as usize; if self.scopes[c].map.contains_key(&name) { return dup(self); } self.scopes[c].hoisted.push(name); if !self.info.leaks.contains(&name) { self.info.leaks.push(name); } }
            VK::Func if self.scopes[self.cur as usize].var_scope() && self.scopes[self.cur as usize].kind != SK::Module => {
                let c = self.cur as usize;
                match self.scopes[c].map.get(&name).copied() { Some(v) if lexical(self.scopes[c].vars[v as usize].kind) => return dup(self), Some(v) => if self.scopes[c].vars[v as usize].kind == VK::Var { self.scopes[c].vars[v as usize].kind = VK::Func }, None => self.add(c, name, VK::Func) }
            }
            _ => {
                let c = self.cur as usize;
                if lexical(kind) && name == k::let_ { return self.fail("let is disallowed as a lexically bound name"); }
                if let Some(&v) = self.scopes[c].map.get(&name) {
                    let o = self.scopes[c].vars[v as usize].kind;
                    if kind == VK::Param || (kind == VK::Func && o == VK::Func && !self.strict) { return Ok(()); }
                    return dup(self);
                }
                if self.scopes[c].hoisted.contains(&name) && kind != VK::Hidden { return dup(self); }
                self.add(c, name, kind);
                // Old-style scripts can also see a block's function from the function around it.
                if kind == VK::Func && !self.strict && self.scopes[c].kind == SK::Block {
                    let mut s = self.scopes[c].up as usize;
                    loop {
                        let sc = &self.scopes[s];
                        let old = sc.map.get(&name).map(|&v| sc.vars[v as usize].kind);
                        if sc.kind == SK::Eval && self.leaky { if old.is_none() && !self.info.leaks.contains(&name) { self.info.leaks.push(name); } break; }
                        if sc.var_scope() { if old.is_none() { self.add(s, name, VK::Var); self.scopes[s].refs.entry(name).or_insert(false); } break; }
                        if old.is_some_and(|o| o != VK::Func && o != VK::Catch) { break; }
                        s = sc.up as usize;
                    }
                }
            }
        }
        Ok(())
    }

    // ---- statements ----
    /// Read the string statements at the top. True if one of them is "use strict".
    fn directives(&mut self) -> R<bool> {
        let mut found = false;
        let (lx, tok, prev) = (self.lx.pos, self.tok, self.prev_end);
        let mut old = None;
        while self.tok.t == T::Str {
            let t = self.bump()?;
            if t.esc { old = Some(t.start); }
            if !(self.is(";") || self.is("}") || self.tok.nl || self.tok.t == T::Eof) { break; }
            if ["(", "[", ".", "`", "+", "-", "*", "/", ",", "?", "?.", "==", "===", "&&", "||", "in", "instanceof", "="].iter().any(|s| self.is(s)) || self.tok.t == T::Tpl { break; }
            if t.a == k::strict && t.n == 0.0 { self.strict = true; found = true; }
            if self.is(";") { self.bump()?; }
        }
        if let (true, Some(p)) = (self.strict, old) { return self.fail_at(p, "Octal escape sequences are not allowed in strict mode"); }
        self.lx.pos = lx;
        self.tok = tok;
        self.prev_end = prev;
        Ok(found)
    }
    fn item(&mut self) -> R<Node> {
        let pos = self.tok.start;
        if self.tok.t == T::Name && !self.tok.esc {
            match self.tok.s {
                "function" => return self.func_decl(),
                "async" => { let p = self.peek()?; if p.s == "function" && !p.nl && !p.esc { return self.func_decl(); } }
                "class" => {
                    let c = self.class(true)?;
                    if let Some(n) = c.name { self.declare(n, VK::Class)?; }
                    return Ok(self.node(pos, K::ClassDecl(Box::new(c))));
                }
                "const" => { self.bump()?; let v = self.vars(VK::Const, false)?; self.semi()?; return Ok(self.node(pos, v)); }
                "let" => { let p = self.peek()?; if (p.t == T::Name && !(lex::reserved(p.s) || p.s == "in" || p.s == "instanceof")) || p.s == "[" || p.s == "{" { self.bump()?; let v = self.vars(VK::Let, false)?; self.semi()?; return Ok(self.node(pos, v)); } }
                "import" => { let p = self.peek()?; if p.s != "(" && p.s != "." { return self.import(); } }
                "export" => return self.export(),
                _ => {}
            }
        }
        self.stmt()
    }
    fn at_top(&self) -> bool { self.module && self.cur == 0 }
    fn module_name(&mut self) -> R<Key> { if self.tok.t == T::Str || self.tok.t == T::Name { Ok(self.bump()?.a) } else { self.unexpected() } }
    fn request(&mut self) -> R<u32> {
        if self.tok.t != T::Str { return self.unexpected(); }
        let a = self.bump()?.a;
        if self.is("with") { self.bump()?; self.want("{")?; while !self.is("}") { self.module_name()?; self.want(":")?; if self.tok.t != T::Str { return self.unexpected(); } self.bump()?; if !self.eat(",")? { break; } } self.want("}")?; }
        Ok(match self.info.requests.iter().position(|&r| r == a) { Some(i) => i, None => { self.info.requests.push(a); self.info.requests.len() - 1 } } as u32)
    }
    fn import(&mut self) -> R<Node> {
        if !self.at_top() { return self.fail("Cannot use import statement outside a module"); }
        let pos = self.bump()?.start;
        let mut names: Vec<(Option<Key>, Key)> = vec![];
        if self.tok.t != T::Str {
            let mut more = true;
            if self.tok.t == T::Name && !self.is("{") { let n = self.binding_name()?; names.push((Some(k::default), n)); more = self.eat(",")?; }
            if more && self.eat("*")? { self.want("as")?; let n = self.binding_name()?; names.push((None, n)); }
            else if more {
                self.want("{")?;
                while !self.is("}") {
                    let t = self.tok;
                    let from = self.module_name()?;
                    let to = if self.is("as") { self.bump()?; self.binding_name()? } else { if t.t == T::Str || lex::reserved(t.s) { return self.unexpected(); } self.check_binding(&t)?; from };
                    names.push((Some(from), to));
                    if !self.eat(",")? { break; }
                }
                self.want("}")?;
            }
            self.want("from")?;
        }
        let r = self.request()?;
        for (from, to) in names { self.declare(to, VK::Import)?; self.info.imports.push((r, from, to)); }
        self.semi()?;
        Ok(self.node(pos, K::Empty))
    }
    fn export(&mut self) -> R<Node> {
        if !self.at_top() { return self.unexpected(); }
        let pos = self.bump()?.start;
        if self.eat("*")? {
            let name = if self.is("as") { self.bump()?; Some(self.module_name()?) } else { None };
            self.want("from")?;
            let r = self.request()?;
            match name { Some(n) => self.info.again.push((n, r, None)), None => self.info.stars.push(r) }
            self.semi()?;
            return Ok(self.node(pos, K::Empty));
        }
        if self.eat("{")? {
            let mut names = vec![];
            while !self.is("}") {
                let t = self.tok;
                let a = self.module_name()?;
                let b = if self.is("as") { self.bump()?; self.module_name()? } else { a };
                names.push((t, a, b));
                if !self.eat(",")? { break; }
            }
            self.want("}")?;
            if self.is("from") { self.bump()?; let r = self.request()?; for (_, a, b) in names { self.info.again.push((b, r, Some(a))); } }
            else { for (t, a, b) in names { if t.t == T::Str || lex::reserved(t.s) { return self.unexpected(); } self.info.exports.push((b, a)); self.refer(a); } }
            self.semi()?;
            return Ok(self.node(pos, K::Empty));
        }
        if self.eat("default")? {
            self.info.exports.push((k::default, k::star));
            let p = self.peek()?;
            if self.is("function") || (self.is("async") && p.s == "function" && !p.nl) {
                let f = self.function(true, true)?;
                if f.name != k::empty && f.name != k::default { if let Some(x) = self.info.exports.last_mut() { x.1 = f.name; } self.declare(f.name, VK::Func)?; } else { self.declare(k::star, VK::Func)?; }
                return Ok(self.node(pos, K::FuncDecl(Rc::new(f))));
            }
            if self.is("class") {
                let mut c = self.class(false)?;
                let n = c.name.unwrap_or(k::star);
                if let Some(x) = self.info.exports.last_mut() { x.1 = n; }
                self.declare(n, VK::Class)?;
                c.name = Some(n);
                return Ok(self.node(pos, K::ClassDecl(Box::new(c))));
            }
            self.declare(k::star, VK::Const)?;
            let e = self.assign()?;
            self.semi()?;
            return Ok(self.node(pos, K::ExportDefault(Box::new(e))));
        }
        let before = self.scopes[0].vars.len();
        let n = self.item()?;
        let mut names = vec![];
        match &n.k {
            K::Var(_, d) => d.iter().for_each(|x| bound(&x.0, &mut names)),
            K::FuncDecl(f) => names.push(f.name),
            K::ClassDecl(c) => names.extend(c.name),
            _ => return self.fail("Unexpected token 'export'"),
        }
        let _ = before;
        self.info.exports.extend(names.into_iter().map(|n| (n, n)));
        Ok(n)
    }
    fn vars(&mut self, kind: VK, for_head: bool) -> R<K> {
        let mut out = vec![];
        loop {
            let pos = self.tok.start;
            let t = self.binding(kind)?;
            let init = if self.eat("=")? { Some(self.named_value(&t)?) } else { None };
            if init.is_none() && !(for_head && (self.is("in") || self.is("of"))) && (kind == VK::Const || !matches!(t.k, K::Ident(_))) { return self.fail_at(pos, "Missing initializer in declaration"); }
            out.push((t, init));
            if !self.eat(",")? { return Ok(K::Var(kind, out)); }
        }
    }
    fn named_value(&mut self, _t: &Node) -> R<Node> { self.assign() }
    fn check_binding(&self, t: &Tok) -> R<()> {
        if self.strict && (t.a == k::eval || t.a == k::arguments) { return self.fail_at(t.start, "Unexpected eval or arguments in strict mode"); }
        self.check_ident(t)
    }
    fn check_ident(&self, t: &Tok) -> R<()> {
        let s = if t.esc { self.h.key_text(t.a) } else { t.s.to_string() };
        if t.t != T::Name { return self.unexpected(); }
        if s.is_empty() { return Ok(()); }
        if lex::reserved(&s) || (self.strict && lex::strict_reserved(&s)) || (s == "yield" && (self.is_gen || self.strict)) || (s == "await" && (self.is_async || self.module || self.in_static)) || (s == "arguments" && (self.in_init || self.in_static)) {
            return self.fail_at(t.start, &format!("Unexpected token '{s}'"));
        }
        Ok(())
    }
    fn binding_name(&mut self) -> R<Key> { let t = self.tok; self.check_binding(&t)?; self.bump()?; Ok(t.a) }
    /// A name, `[pattern]` or `{pattern}` being declared.
    fn binding(&mut self, kind: VK) -> R<Node> {
        let pos = self.tok.start;
        if self.is("[") {
            self.bump()?;
            let mut v = vec![];
            while !self.is("]") {
                if self.is(",") { let p = self.bump()?.start; v.push(self.node(p, K::Hole)); continue; }
                if self.is("...") { let p = self.bump()?.start; let t = self.binding(kind)?; v.push(self.node(p, K::Spread(Box::new(t)))); break; }
                let e = self.binding_default(kind)?;
                v.push(e);
                if !self.is("]") { self.want(",")?; }
            }
            self.want("]")?;
            return Ok(self.node(pos, K::Array(v)));
        }
        if self.is("{") {
            self.bump()?;
            let mut v = vec![];
            while !self.is("}") {
                if self.eat("...")? { let p = self.tok.start; let n = self.binding_name()?; self.declare(n, kind)?; self.refer(n); v.push(Prop { key: PKey::Name(n), val: self.node(p, K::Ident(n)), t: PT::Spread }); break; }
                let t = self.tok;
                let key = self.prop_key()?;
                if self.eat(":")? { let val = self.binding_default(kind)?; v.push(Prop { key, val, t: PT::Init }); } else {
                    let PKey::Name(n) = key else { return self.unexpected() };
                    self.check_binding(&t)?;
                    self.declare(n, kind)?;
                    self.refer(n);
                    let mut val = self.node(t.start, K::Ident(n));
                    if self.eat("=")? { let old = std::mem::take(&mut self.no_in); let d = self.assign(); self.no_in = old; val = self.node(t.start, K::Assign(AsOp::Set, Box::new(val), Box::new(d?))); }
                    v.push(Prop { key, val, t: PT::Short });
                }
                if !self.is("}") { self.want(",")?; }
            }
            self.want("}")?;
            return Ok(self.node(pos, K::Object(v)));
        }
        let n = self.binding_name()?;
        if self.params_ctx && kind == VK::Param && self.scopes[self.cur as usize].map.contains_key(&n) { self.cover = self.cover.or(Some((pos, "Duplicate parameter name not allowed in this context"))); }
        self.declare(n, kind)?;
        self.refer(n);
        Ok(self.node(pos, K::Ident(n)))
    }
    fn binding_default(&mut self, kind: VK) -> R<Node> {
        let pos = self.tok.start;
        let t = self.binding(kind)?;
        if self.eat("=")? { let old = std::mem::take(&mut self.no_in); let d = self.assign(); self.no_in = old; return Ok(self.node(pos, K::Assign(AsOp::Set, Box::new(t), Box::new(d?)))); }
        Ok(t)
    }
    fn block(&mut self) -> R<Node> {
        let pos = self.want("{")?.start;
        let s = self.open(SK::Block);
        let mut v = vec![];
        while !self.is("}") { if self.tok.t == T::Eof { return self.unexpected(); } v.push(self.item()?); }
        self.close()?;
        self.bump()?;
        Ok(self.node(pos, K::Block(s, v)))
    }
    fn paren(&mut self) -> R<P> { self.want("(")?; let e = self.expr()?; self.want(")")?; Ok(Box::new(e)) }
    fn body(&mut self) -> R<P> { self.breaks += 1; self.loops += 1; let b = self.sub(); self.breaks -= 1; self.loops -= 1; b }
    /// A statement where a declaration isn't allowed.
    fn sub(&mut self) -> R<P> {
        if self.is("class") || self.is("const") || self.is("function") { return self.unexpected(); }
        if self.is("let") { let p = self.peek()?; if p.s == "[" || (!p.nl && (p.s == "{" || (p.t == T::Name && !lex::reserved(p.s)))) { return self.fail("Lexical declaration cannot appear in a single-statement context"); } }
        Ok(Box::new(self.stmt()?))
    }
    fn stmt(&mut self) -> R<Node> {
        self.deeper()?;
        let r = self.stmt_in();
        self.depth -= 1;
        r
    }
    fn stmt_in(&mut self) -> R<Node> {
        let pos = self.tok.start;
        let s = if self.tok.esc { "" } else { self.tok.s };
        let k = match s {
            "{" => return self.block(),
            ";" => { self.bump()?; K::Empty }
            "var" => { self.bump()?; let v = self.vars(VK::Var, false)?; self.semi()?; v }
            "if" => {
                self.bump()?;
                let c = self.paren()?;
                let a = self.if_body()?;
                let b = if self.eat("else")? { Some(self.if_body()?) } else { None };
                K::If(c, a, b)
            }
            "for" => return self.for_stmt(),
            "while" => { self.bump()?; let c = self.paren()?; K::While(c, self.body()?) }
            "do" => { self.bump()?; let b = self.body()?; self.want("while")?; let c = self.paren()?; self.eat(";")?; K::Do(b, c) }
            "return" => {
                let f = self.func_scope() as usize;
                if !matches!(self.scopes[f].kind, SK::Func(x) if x != FK::Init) { return self.fail("Illegal return statement"); }
                self.bump()?;
                let e = if self.is(";") || self.is("}") || self.tok.nl || self.tok.t == T::Eof { None } else { Some(Box::new(self.expr()?)) };
                self.semi()?;
                K::Return(e)
            }
            "break" | "continue" => {
                self.bump()?;
                let l = if self.tok.t == T::Name && !self.tok.nl && !lex::reserved(self.tok.s) { Some(self.bump()?.a) } else { None };
                self.semi()?;
                let ok = match l { None => if s == "break" { self.breaks > 0 } else { self.loops > 0 }, Some(l) => self.labels.iter().any(|x| x.0 == l && (s == "break" || x.1)) };
                if !ok { return self.fail_at(pos, &format!("Illegal {s} statement")); }
                if s == "break" { K::Break(l) } else { K::Continue(l) }
            }
            "throw" => { self.bump()?; if self.tok.nl { return self.fail("Illegal newline after throw"); } let e = self.expr()?; self.semi()?; K::Throw(Box::new(e)) }
            "try" => {
                self.bump()?;
                let b = Box::new(self.block()?);
                let mut c = None;
                if self.eat("catch")? {
                    let s = self.open(SK::Block);
                    let mut p = None;
                    if self.eat("(")? {
                        let simple = self.tok.t == T::Name;
                        p = Some(Box::new(self.binding(if simple { VK::Catch } else { VK::Let })?));
                        self.want(")")?;
                    }
                    let body = self.block()?;
                    if let K::Block(b, _) = &body.k { let clash = self.scopes[s as usize].vars.iter().find(|v| self.scopes[*b as usize].map.contains_key(&v.name)).map(|v| v.name); if let Some(n) = clash { return self.fail_at(pos, &format!("Identifier '{}' has already been declared", self.h.key_text(n))); } }
                    self.close()?;
                    c = Some((s, p, Box::new(body)));
                }
                let f = if self.eat("finally")? { Some(Box::new(self.block()?)) } else { None };
                if c.is_none() && f.is_none() { return self.fail("Missing catch or finally after try"); }
                K::Try(b, c, f)
            }
            "switch" => {
                self.bump()?;
                let d = self.paren()?;
                self.want("{")?;
                let sc = self.open(SK::Block);
                self.breaks += 1;
                let mut cases: Vec<(Option<Node>, Vec<Node>)> = vec![];
                while !self.is("}") {
                    let t = if self.eat("default")? { if cases.iter().any(|c| c.0.is_none()) { return self.fail("More than one default clause in switch statement"); } None } else { self.want("case")?; Some(self.expr()?) };
                    self.want(":")?;
                    let mut v = vec![];
                    while !(self.is("case") || self.is("default") || self.is("}")) { if self.tok.t == T::Eof { return self.unexpected(); } v.push(self.item()?); }
                    cases.push((t, v));
                }
                self.breaks -= 1;
                self.close()?;
                self.bump()?;
                K::Switch(d, sc, cases)
            }
            "with" => {
                if self.strict { return self.fail("Strict mode code may not include a with statement"); }
                self.bump()?;
                let o = self.paren()?;
                let sc = self.open(SK::With);
                self.add(sc as usize, k::with, VK::Hidden);
                let b = self.sub()?;
                self.close()?;
                K::With(o, sc, b)
            }
            "debugger" => { self.bump()?; self.semi()?; K::Debugger }
            "class" | "const" | "import" | "export" | "function" if !(s == "import" && matches!(self.peek()?.s, "(" | ".")) => return self.unexpected(),
            _ => {
                if self.is("let") && self.peek()?.s == "[" { return self.unexpected(); }
                if self.is("async") { let p = self.peek()?; if p.s == "function" && !p.nl { return self.unexpected(); } }
                if self.tok.t == T::Name && self.peek()?.s == ":" && !lex::reserved(self.tok.s) {
                    let t = self.tok;
                    self.check_ident(&t)?;
                    self.bump()?;
                    self.bump()?;
                    if self.labels.iter().any(|l| l.0 == t.a) { return self.fail_at(pos, "Label has already been declared"); }
                    let mut look = self.tok;
                    let save = (self.lx.pos, self.tok, self.prev_end);
                    while look.t == T::Name && self.peek()?.s == ":" { self.bump()?; self.bump()?; look = self.tok; }
                    (self.lx.pos, self.tok, self.prev_end) = save;
                    self.labels.push((t.a, matches!(look.s, "for" | "while" | "do")));
                    let b = if self.is("function") && !self.strict { let f = self.func_decl()?; if matches!(&f.k, K::FuncDecl(f) if f.is_gen) { return self.fail("Generators can only be declared in a block"); } Box::new(f) } else { self.sub()? };
                    self.labels.pop();
                    return Ok(self.node(pos, K::Label(t.a, b)));
                }
                let e = self.expr()?;
                self.semi()?;
                K::Expr(Box::new(e))
            }
        };
        Ok(self.node(pos, k))
    }
    fn if_body(&mut self) -> R<P> {
        if self.is("function") && !self.strict {
            let pos = self.tok.start;
            let s = self.open(SK::Block);
            let f = self.func_decl()?;
            if matches!(&f.k, K::FuncDecl(f) if f.is_gen || f.is_async) { return self.fail("Unexpected token"); }
            self.close()?;
            return Ok(Box::new(self.node(pos, K::Block(s, vec![f]))));
        }
        self.sub()
    }
    fn for_stmt(&mut self) -> R<Node> {
        let pos = self.bump()?.start;
        let is_await = self.is("await") && self.is_async && { self.bump()?; true };
        self.want("(")?;
        let sc = self.open(SK::Block);
        self.no_in = true;
        let start = self.tok;
        let p = self.peek()?;
        let let_of = self.is("let") && p.s == "of" && { let sv = (self.lx.pos, self.tok, self.prev_end); self.bump()?; self.bump()?; let y = self.is("=") || self.is(";") || self.is("of") || self.is(",") || self.is("in"); (self.lx.pos, self.tok, self.prev_end) = sv; y };
        let decl = match self.tok.s {
            _ if self.tok.esc => None,
            "var" => Some(VK::Var),
            "const" => Some(VK::Const),
            "let" if (p.t == T::Name && p.s != "in" && p.s != "of" && !lex::reserved(p.s)) || p.s == "[" || p.s == "{" || let_of => Some(VK::Let),
            _ => None,
        };
        let mut init = None;
        if let Some(kind) = decl {
            self.bump()?;
            let v = self.vars(kind, true);
            self.no_in = false;
            init = Some(Box::new(self.node(start.start, v?)));
        } else if !self.is(";") {
            self.cover = None;
            let had = self.scopes.len();
            let first = self.lhs();
            let ok = first.is_ok();
            if !ok { self.cur = sc; self.scopes.truncate(had); }
            let mut e = first.unwrap_or(Node { pos: start.start, k: K::Empty });
            if ok && (self.is("of") || self.is("in")) {
                if self.is("of") && (matches!(e.k, K::Ident(k::let_)) || (!is_await && start.s == "async" && !start.esc && matches!(e.k, K::Ident(_)))) { return self.unexpected(); }
                self.no_in = false;
                self.target(&e, true)?;
                self.cover = None;
            } else {
                // Not a for-in or for-of after all: read the whole expression again.
                self.lx.pos = start.start as usize;
                self.cover = None;
                self.tok = self.lx.next(self.h)?;
                let r = self.expr();
                self.no_in = false;
                e = r?;
            }
            init = Some(Box::new(e));
        }
        self.no_in = false;
        if let (true, Some(i)) = (self.is("of") || self.is("in"), &init) {
            let of = self.is("of");
            if let K::Var(kind, d) = &i.k {
                if d.len() != 1 || (d[0].1.is_some() && (of || self.strict || *kind != VK::Var || !matches!(d[0].0.k, K::Ident(_)))) { return self.fail("Invalid left-hand side in for-loop"); }
            }
            if is_await && !of { return self.unexpected(); }
            self.bump()?;
            let e = Box::new(if of { self.assign()? } else { self.expr()? });
            self.want(")")?;
            let b = self.body()?;
            self.loop_clash(sc, &b)?;
            self.close()?;
            let i = init.expect("init");
            return Ok(self.node(pos, if of { K::ForOf(sc, i, e, b, is_await) } else { K::ForIn(sc, i, e, b) }));
        }
        if is_await { return self.unexpected(); }
        if let Some(K::Var(..)) = init.as_ref().map(|i| &i.k) {} else if let Some((p, m)) = self.cover.take() { return self.fail_at(p, m); }
        self.want(";")?;
        let c = if self.is(";") { None } else { Some(Box::new(self.expr()?)) };
        self.want(";")?;
        let u = if self.is(")") { None } else { Some(Box::new(self.expr()?)) };
        self.want(")")?;
        let b = self.body()?;
        self.close()?;
        Ok(self.node(pos, K::For(sc, init, c, u, b)))
    }
    fn loop_clash(&self, _sc: u32, _b: &Node) -> R<()> { Ok(()) }
    fn func_decl(&mut self) -> R<Node> {
        let pos = self.tok.start;
        let f = self.function(true, false)?;
        let kind = VK::Func;
        self.declare(f.name, kind)?;
        self.refer(f.name);
        Ok(self.node(pos, K::FuncDecl(Rc::new(f))))
    }

    // ---- functions and classes ----
    fn function(&mut self, decl: bool, nameless: bool) -> R<Func> {
        let start = self.tok.start;
        let is_async = self.eat("async")?;
        self.want("function")?;
        let is_gen = self.eat("*")?;
        let mut name = if nameless { k::default } else { k::empty };
        let t = self.tok;
        if !self.is("(") {
            if decl { self.check_binding(&t)?; } else {
                let old = (self.is_async, self.is_gen);
                (self.is_async, self.is_gen) = (is_async, is_gen);
                let r = self.check_binding(&t);
                (self.is_async, self.is_gen) = old;
                r?;
            }
            name = self.bump()?.a;
        } else if decl && !nameless { return self.unexpected(); }
        self.self_named = !decl;
        let f = self.func_rest(FK::Normal, is_async, is_gen, start, name)?;
        if f.strict && !self.strict && (name == k::eval || name == k::arguments || lex::strict_reserved(&self.h.key_text(name))) { return self.fail_at(t.start, "Unexpected eval or arguments in strict mode"); }
        Ok(f)
    }
    /// Parameters and body, from `(`.
    fn func_rest(&mut self, kind: FK, is_async: bool, is_gen: bool, start: u32, name: Key) -> R<Func> {
        let old = (self.strict, self.is_async, self.is_gen, self.can, self.no_in, self.in_static, self.in_init);
        let (labels, breaks, loops, cover) = (std::mem::take(&mut self.labels), std::mem::take(&mut self.breaks), std::mem::take(&mut self.loops), self.cover.take());
        let self_named = std::mem::take(&mut self.self_named) && name != k::empty;
        self.is_async = is_async;
        self.is_gen = is_gen;
        self.no_in = false;
        self.in_static = false;
        self.in_init = false;
        self.can = (true, !matches!(kind, FK::Normal), kind == FK::Derived);
        let scope = self.open(SK::Func(kind));
        self.want("(")?;
        let params = self.params(")")?;
        let r = self.func_body(kind, params, scope, start, name, self_named);
        (self.strict, self.is_async, self.is_gen, self.can, self.no_in, self.in_static, self.in_init) = old;
        (self.labels, self.breaks, self.loops, self.cover) = (labels, breaks, loops, cover);
        let f = r?;
        // Only now is the token after `}` read with the outer rules.
        Ok(f)
    }
    fn params(&mut self, end: &str) -> R<Vec<Node>> {
        let old = std::mem::replace(&mut self.params_ctx, true);
        let mut v = vec![];
        while !self.is(end) {
            if self.is("...") { let p = self.bump()?.start; let t = self.binding(VK::Param)?; v.push(self.node(p, K::Spread(Box::new(t)))); break; }
            let e = self.binding_default(VK::Param)?;
            v.push(e);
            if !self.is(end) { self.want(",")?; }
        }
        self.want(end)?;
        self.params_ctx = old;
        Ok(v)
    }
    fn func_body(&mut self, kind: FK, params: Vec<Node>, scope: u32, start: u32, name: Key, self_named: bool) -> R<Func> {
        let simple = params.iter().all(|p| matches!(p.k, K::Ident(_)));
        let dup = self.cover.take();
        let len = params.iter().take_while(|p| !matches!(p.k, K::Assign(..) | K::Spread(_))).count() as u32;
        let mut body = vec![];
        let was = self.strict;
        let end;
        self.params_ctx = false;
        if kind == FK::Arrow && !self.is("{") {
            let pos = self.tok.start;
            let e = self.assign()?;
            end = self.prev_end;
            body.push(self.node(pos, K::Return(Some(Box::new(e)))));
        } else {
            self.want("{")?;
            let found = self.directives()?;
            if found && !simple { return self.fail("Illegal 'use strict' directive in function with non-simple parameter list"); }
            if self.strict && !was {
                if !simple { return self.fail("Illegal 'use strict' directive in function with non-simple parameter list"); }
                for p in &params { if let K::Ident(n) = p.k { if n == k::eval || n == k::arguments || lex::strict_reserved(&self.h.key_text(n)) || n == k::yield_ { return self.fail_at(p.pos, "Unexpected eval or arguments in strict mode"); } } }
            }
            while !self.is("}") { if self.tok.t == T::Eof { return self.unexpected(); } body.push(self.item()?); }
            end = self.tok.end;
        }
        if let (Some((p, m)), true) = (dup, self.strict || !simple || !matches!(kind, FK::Normal)) { return self.fail_at(p, m); }
        if self_named && !self.scopes[scope as usize].map.contains_key(&name) && (self.scopes[scope as usize].refs.contains_key(&name) || self.scopes[scope as usize].eval) { self.add(scope as usize, name, VK::FnName); }
        if !simple { for v in &mut self.scopes[scope as usize].vars { if v.kind == VK::Param { v.kind = VK::Late; } } }
        self.close()?;
        let f = Func { name, params, body, scope, kind, is_async: self.is_async, is_gen: self.is_gen, strict: self.strict, len, start, end, simple };
        if !(kind == FK::Arrow && end == self.prev_end) { self.strict = was; self.bump()?; }
        Ok(f)
    }
    fn arrow(&mut self, is_async: bool, start: u32) -> R<Option<Node>> {
        let save = (self.lx.pos, self.tok, self.prev_end, self.scopes.len(), self.cur, self.params_ctx, self.cover, self.no_in);
        let key = self.tok.start * 2 + is_async as u32;
        if self.not_arrow.contains_key(&key) { return Ok(None); }
        let old = (self.strict, self.is_async, self.is_gen, self.in_static);
        let (labels, breaks, loops) = (std::mem::take(&mut self.labels), std::mem::take(&mut self.breaks), std::mem::take(&mut self.loops));
        let scope = self.open(SK::Func(FK::Arrow));
        self.cover = None;
        self.is_async |= is_async;
        let head = (|p: &mut Self| -> R<Vec<Node>> {
            let params = if p.is("(") { p.bump()?; p.no_in = false; p.params(")")? } else { vec![p.binding(VK::Param)?] };
            if !p.is("=>") || p.tok.nl { return p.unexpected(); }
            Ok(params)
        })(self);
        let out = match head {
            Ok(params) => {
                self.no_in = save.7;
                self.is_async = is_async;
                self.is_gen = false;
                self.in_static = false;
                self.bump()?;
                let f = self.func_body(FK::Arrow, params, scope, start, k::empty, false)?;
                self.cover = save.6;
                Some(self.node(start, K::Func(Rc::new(f))))
            }
            Err(_) => {
                (self.lx.pos, self.tok, self.prev_end) = (save.0, save.1, save.2);
                self.scopes.truncate(save.3);
                (self.cur, self.params_ctx, self.cover) = (save.4, save.5, save.6);
                self.not_arrow.insert(key, ());
                None
            }
        };
        self.no_in = save.7;
        self.params_ctx = save.5;
        (self.strict, self.is_async, self.is_gen, self.in_static) = old;
        (self.labels, self.breaks, self.loops) = (labels, breaks, loops);
        Ok(out)
    }
    fn method(&mut self, kind: FK, is_async: bool, is_gen: bool, start: u32, name: Key) -> R<Rc<Func>> {
        let pos = self.tok.start;
        let f = self.func_rest(kind, is_async, is_gen, start, name)?;
        if kind == FK::Get && !f.params.is_empty() { return self.fail_at(pos, "Getter must not have any formal parameters."); }
        if kind == FK::Set && (f.params.len() != 1 || matches!(f.params[0].k, K::Spread(_))) { return self.fail_at(pos, "Setter must have exactly one formal parameter."); }
        Ok(Rc::new(f))
    }
    fn prop_key(&mut self) -> R<PKey> {
        let t = self.tok;
        match t.t {
            T::Name | T::Str => { self.octal(&t)?; self.bump()?; Ok(PKey::Name(t.a)) }
            T::Num => { self.octal(&t)?; self.bump()?; let s = super::num::text(t.n); Ok(PKey::Name(self.h.atom(&s))) }
            T::Big => { self.bump()?; let s = big_text(&self.h.key_text(t.a)); Ok(PKey::Name(self.h.atom(&s))) }
            T::Priv => { self.bump()?; Ok(PKey::Priv(t.a)) }
            _ if self.is("[") => { self.bump()?; let old = std::mem::take(&mut self.no_in); let e = self.assign()?; self.no_in = old; self.want("]")?; Ok(PKey::Computed(Box::new(e))) }
            _ => self.unexpected(),
        }
    }
    fn octal(&self, t: &Tok) -> R<()> { if t.esc && self.strict && t.t != T::Name { self.fail_at(t.start, "Octal literals are not allowed in strict mode.") } else { Ok(()) } }
    /// `get`, `set`, `async` and `*` before a name. Returns what kind of thing is being defined.
    fn modifiers(&mut self) -> R<(PT, bool, bool)> {
        let mut r = (PT::Init, false, false);
        if self.tok.t == T::Name && !self.tok.esc && matches!(self.tok.s, "get" | "set" | "async") {
            let p = self.peek()?;
            if !(matches!(p.s, "(" | "," | "}" | ":" | "=" | ";") && p.t == T::Punct) && p.t != T::Eof && !(self.tok.s == "async" && p.nl) && !(p.nl && p.s == "*") {
                match self.bump()?.s { "get" => r.0 = PT::Get, "set" => r.0 = PT::Set, _ => r.1 = true }
            }
        }
        if r.0 == PT::Init && self.eat("*")? { r.2 = true; }
        Ok(r)
    }
    fn object(&mut self) -> R<Node> {
        let pos = self.want("{")?.start;
        let mut v = vec![];
        let mut protos = 0;
        while !self.is("}") {
            let start = self.tok.start;
            if self.eat("...")? { let e = self.assign()?; v.push(Prop { key: PKey::Name(k::empty), val: e, t: PT::Spread }); } else {
                let (t, a, g) = self.modifiers()?;
                let tok = self.tok;
                let key = self.prop_key()?;
                if matches!(key, PKey::Priv(_)) { return self.unexpected(); }
                let name = if let PKey::Name(n) = key { n } else { k::empty };
                if t != PT::Init { let f = self.method(if t == PT::Get { FK::Get } else { FK::Set }, false, false, start, name)?; v.push(Prop { key, val: self.node(start, K::Func(f)), t }); }
                else if self.is("(") { let f = self.method(FK::Method, a, g, start, name)?; v.push(Prop { key, val: self.node(start, K::Func(f)), t: PT::Method }); }
                else if a || g { return self.unexpected(); }
                else if self.eat(":")? {
                    let val = self.assign()?;
                    if name == k::proto { protos += 1; if protos > 1 { self.cover = self.cover.or(Some((start, "Duplicate __proto__ fields are not allowed in object literals"))); } }
                    v.push(Prop { key, val, t: PT::Init });
                } else {
                    if tok.t != T::Name { return self.unexpected(); }
                    self.check_ident(&tok)?;
                    self.refer(tok.a);
                    let mut val = self.node(start, K::Ident(tok.a));
                    if self.is("=") {
                        self.cover = self.cover.or(Some((self.tok.start, "Invalid shorthand property initializer")));
                        let c = self.cover;
                        self.bump()?;
                        let d = self.assign()?;
                        self.cover = c;
                        val = self.node(start, K::Assign(AsOp::Set, Box::new(val), Box::new(d)));
                    }
                    v.push(Prop { key, val, t: PT::Short });
                }
            }
            if !self.is("}") { self.want(",")?; }
        }
        self.bump()?;
        Ok(self.node(pos, K::Object(v)))
    }
    fn class(&mut self, need: bool) -> R<Class> {
        let start = self.want("class")?.start;
        let was = std::mem::replace(&mut self.strict, true);
        let mut name = None;
        if self.tok.t == T::Name && !self.is("extends") { name = Some(self.binding_name()?); } else if need { return self.unexpected(); }
        let scope = self.open(SK::Block);
        if let Some(n) = name { self.add(scope as usize, n, VK::Const); }
        let base = if self.eat("extends")? { let c = self.cover.take(); let e = self.lhs()?; if let Some((p, m)) = self.cover { return self.fail_at(p, m); } self.cover = c; Some(e) } else { None };
        self.want("{")?;
        let mut c = Class { name, scope, base, ctor: None, members: vec![], hidden: vec![], init: None, sinit: None, privs: vec![], start, end: 0 };
        // Field values run later as the body of one hidden method; its scope stays open across the class.
        let init_scope = self.open(SK::Func(FK::Init));
        self.cur = scope;
        let sinit_scope = self.open(SK::Func(FK::Init));
        self.cur = scope;
        let (mut init, mut sinit): (Vec<Node>, Vec<Node>) = (vec![], vec![]);
        let mut privs: Vec<(Key, PT, bool)> = vec![];
        while !self.is("}") {
            if self.eat(";")? { continue; }
            let mstart = self.tok.start;
            let mut is_static = false;
            if self.is("static") {
                let p = self.peek()?;
                if !(matches!(p.s, "(" | "=" | ";" | "}") && p.t == T::Punct) { is_static = true; self.bump()?; }
            }
            if is_static && self.is("{") {
                let old = (self.can, self.is_async, self.is_gen, self.in_static, self.cur, self.no_in);
                let (labels, breaks, loops) = (std::mem::take(&mut self.labels), std::mem::take(&mut self.breaks), std::mem::take(&mut self.loops));
                (self.can, self.is_async, self.is_gen, self.in_static, self.no_in) = ((true, true, false), false, false, true, false);
                self.cur = sinit_scope;
                let b = self.block()?;
                sinit.push(b);
                (self.can, self.is_async, self.is_gen, self.in_static, self.cur, self.no_in) = old;
                (self.labels, self.breaks, self.loops) = (labels, breaks, loops);
                continue;
            }
            let (mut t, a, g) = self.modifiers()?;
            let tok = self.tok;
            let mut key = self.prop_key()?;
            let kname = if let PKey::Name(n) | PKey::Priv(n) = key { n } else { k::empty };
            if let PKey::Priv(n) = key {
                if n == k::ctor_priv { return self.fail_at(tok.start, "Classes may not have a private field named '#constructor'"); }
                let clash = privs.iter().any(|x| x.0 == n && !(x.2 == is_static && matches!((x.1, t), (PT::Get, PT::Set) | (PT::Set, PT::Get))));
                if clash || privs.iter().filter(|x| x.0 == n).count() > 1 { let m = format!("Identifier '{}' has already been declared", self.h.key_text(n)); return self.fail_at(tok.start, &m); }
                if !privs.iter().any(|x| x.0 == n) { self.scopes[scope as usize].map.contains_key(&n).then_some(()); self.add(scope as usize, n, VK::Hidden); c.privs.push(n); }
                privs.push((n, t, is_static));
            }
            let is_ctor = !is_static && kname == k::constructor && matches!(key, PKey::Name(_));
            if self.is("(") || t != PT::Init || a || g {
                if t == PT::Init { t = PT::Method; }
                if is_static && kname == k::prototype && matches!(key, PKey::Name(_)) { return self.fail_at(tok.start, "Classes may not have a static property named 'prototype'"); }
                if is_ctor {
                    if t != PT::Method || a || g { return self.fail_at(tok.start, "Class constructor may not be an accessor, generator or async"); }
                    if c.ctor.is_some() { return self.fail_at(tok.start, "A class may only have one constructor"); }
                    c.ctor = Some(self.method(if c.base.is_some() { FK::Derived } else { FK::Ctor }, false, false, mstart, name.unwrap_or(k::empty))?);
                    continue;
                }
                let f = self.method(match t { PT::Get => FK::Get, PT::Set => FK::Set, _ => FK::Method }, a, g, mstart, kname)?;
                c.members.push(Member { key, is_static, t, f });
                continue;
            }
            if matches!(key, PKey::Name(_)) && (kname == k::constructor || (is_static && kname == k::prototype)) { return self.fail_at(tok.start, "Classes may not have a field named 'constructor'"); }
            if let PKey::Computed(e) = key {
                let h = self.h.atom(&format!("%key{}", c.hidden.len()));
                self.add(scope as usize, h, VK::Hidden);
                c.hidden.push((c.members.len(), h, *e));
                key = PKey::Hidden(h);
            }
            let old = (self.can, self.is_async, self.is_gen, self.in_init, self.in_static, self.cur, self.no_in);
            (self.can, self.is_async, self.is_gen, self.in_init, self.in_static, self.no_in) = ((true, true, false), false, false, true, false, false);
            self.cur = if is_static { sinit_scope } else { init_scope };
            if let PKey::Hidden(h) = key { self.refer(h); }
            if let PKey::Priv(h) = key { self.refer(h); }
            let val = if self.eat("=")? { Some(self.assign()?) } else { None };
            (self.can, self.is_async, self.is_gen, self.in_init, self.in_static, self.cur, self.no_in) = old;
            self.semi()?;
            let n = self.node(tok.start, K::Field(key, val.map(Box::new)));
            if is_static { sinit.push(n) } else { init.push(n) }
        }
        c.end = self.tok.end;
        for (s, body, is_static) in [(init_scope, init, false), (sinit_scope, sinit, true)] {
            self.cur = s;
            // Instance private methods are attached by the hidden initialiser too.
            if !is_static { for m in &c.members { if let (PKey::Priv(n), false) = (&m.key, m.is_static) { let n = *n; let sc = self.cur as usize; self.scopes[sc].refs.insert(n, true); } } }
            self.close()?;
            if body.is_empty() { continue; }
            let f = Some(Rc::new(Func { name: k::empty, params: vec![], body, scope: s, kind: FK::Init, is_async: false, is_gen: false, strict: true, len: 0, start: c.start, end: c.end, simple: true }));
            if is_static { c.sinit = f } else { c.init = f }
        }
        self.cur = scope;
        self.close()?;
        self.strict = was;
        self.bump()?;
        Ok(c)
    }

    // ---- expressions ----
    fn expr(&mut self) -> R<Node> {
        let pos = self.tok.start;
        let old = self.cover.take();
        let mut e = self.assign()?;
        if self.is(",") {
            let mut v = vec![e];
            while self.eat(",")? { v.push(self.assign()?); }
            e = self.node(pos, K::Seq(v));
        }
        if let Some((p, m)) = self.cover { return self.fail_at(p, m); }
        self.cover = old;
        Ok(e)
    }
    /// One expression with no comma. Leaves `cover` set if it only makes sense as a pattern.
    fn assign(&mut self) -> R<Node> {
        self.deeper()?;
        let old = self.cover.take();
        let r = self.assign_in();
        self.depth -= 1;
        self.cover = old.or(self.cover);
        r
    }
    fn assign_in(&mut self) -> R<Node> {
        let t = self.tok;
        let pos = t.start;
        if t.t == T::Name {
            if self.is("yield") && self.is_gen {
                if self.params_ctx { return self.fail("Yield expression not allowed in formal parameter"); }
                self.bump()?;
                if self.tok.nl || matches!(self.tok.s, ")" | "]" | "}" | "," | ";" | ":" | "in" | "of") && self.tok.t != T::Str || self.tok.t == T::Eof { return Ok(self.node(pos, K::Yield(None, false))); }
                let d = self.eat("*")?;
                let e = self.assign_strictly()?;
                return Ok(self.node(pos, K::Yield(Some(Box::new(e)), d)));
            }
            let p = self.peek()?;
            if self.is("async") && !p.nl && (p.t == T::Name && p.s != "function" && !lex::reserved(p.s) || p.s == "(") && p.s != "in" && p.s != "instanceof" && p.s != "of" {
                let save = (self.lx.pos, self.tok, self.prev_end);
                self.bump()?;
                if let Some(n) = self.arrow(true, pos)? { return Ok(n); }
                (self.lx.pos, self.tok, self.prev_end) = save;
            }
            if p.s == "=>" && !lex::reserved(t.s) { if let Some(n) = self.arrow(false, pos)? { return Ok(n); } }
        } else if self.is("(") { if let Some(n) = self.arrow(false, pos)? { return Ok(n); } }
        let left = self.cond()?;
        let op = if self.tok.t == T::Punct { self.tok.s } else { "" };
        let op = match op {
            "=" => AsOp::Set,
            "+=" => AsOp::Bin(Bin::Add), "-=" => AsOp::Bin(Bin::Sub), "*=" => AsOp::Bin(Bin::Mul), "/=" => AsOp::Bin(Bin::Div), "%=" => AsOp::Bin(Bin::Mod), "**=" => AsOp::Bin(Bin::Exp),
            "<<=" => AsOp::Bin(Bin::Shl), ">>=" => AsOp::Bin(Bin::Shr), ">>>=" => AsOp::Bin(Bin::Ushr), "&=" => AsOp::Bin(Bin::And), "|=" => AsOp::Bin(Bin::Or), "^=" => AsOp::Bin(Bin::Xor),
            "&&=" => AsOp::Lg(Lg::And), "||=" => AsOp::Lg(Lg::Or), "??=" => AsOp::Lg(Lg::Nullish),
            _ => return Ok(left),
        };
        self.target(&left, op == AsOp::Set)?;
        if op == AsOp::Set { if matches!(left.k, K::Object(_) | K::Array(_)) { self.cover = None; } }
        self.bump()?;
        let right = self.assign_strictly()?;
        Ok(self.node(pos, K::Assign(op, Box::new(left), Box::new(right))))
    }
    fn assign_strictly(&mut self) -> R<Node> {
        let old = self.cover.take();
        let e = self.assign()?;
        if let Some((p, m)) = self.cover { return self.fail_at(p, m); }
        self.cover = old;
        Ok(e)
    }
    /// Can this be assigned to?
    fn target(&self, n: &Node, pattern: bool) -> R<()> {
        let bad = || self.fail_at(n.pos, "Invalid left-hand side in assignment");
        match &n.k {
            K::Ident(a) => if self.strict && (*a == k::eval || *a == k::arguments) { self.fail_at(n.pos, "Unexpected eval or arguments in strict mode") } else { Ok(()) },
            K::Member(_, _, false) | K::Index(_, _, false) | K::Priv(_, _, false) => Ok(()),
            K::Paren(e) if !matches!(e.k, K::Array(_) | K::Object(_)) => self.target(e, false),
            K::Array(v) if pattern => {
                for (i, e) in v.iter().enumerate() {
                    match &e.k { K::Hole => {} K::Spread(s) => { if i + 1 != v.len() || matches!(s.k, K::Assign(..)) { return self.fail_at(e.pos, "Rest element must be last element"); } self.target(s, true)? } K::Assign(AsOp::Set, t, _) => self.target(t, true)?, _ => self.target(e, true)? }
                }
                Ok(())
            }
            K::Object(v) if pattern => {
                for (i, p) in v.iter().enumerate() {
                    match p.t {
                        PT::Spread => { if i + 1 != v.len() || matches!(p.val.k, K::Array(_) | K::Object(_)) { return self.fail_at(p.val.pos, "`...` must be followed by an assignable reference in assignment contexts"); } self.target(&p.val, false)? }
                        PT::Init | PT::Short => match &p.val.k { K::Assign(AsOp::Set, t, _) => self.target(t, true)?, _ => self.target(&p.val, true)? },
                        _ => return bad(),
                    }
                }
                Ok(())
            }
            _ => bad(),
        }
    }
    fn cond(&mut self) -> R<Node> {
        let pos = self.tok.start;
        let c = self.binary(LOWEST)?;
        if !self.is("?") { return Ok(c); }
        self.bump()?;
        let old = std::mem::take(&mut self.no_in);
        let a = self.assign_strictly()?;
        self.no_in = old;
        self.want(":")?;
        let b = self.assign_strictly()?;
        Ok(self.node(pos, K::Cond(Box::new(c), Box::new(a), Box::new(b))))
    }
    fn prec(&self) -> u8 {
        if self.tok.esc || !(self.tok.t == T::Punct || self.tok.t == T::Name) { return 0; }
        match self.tok.s {
            "??" => 1, "||" => 2, "&&" => 3, "|" => 4, "^" => 5, "&" => 6, "==" | "!=" | "===" | "!==" => 7, "<" | ">" | "<=" | ">=" | "instanceof" => 8, "in" if !self.no_in => 8, "<<" | ">>" | ">>>" => 9, "+" | "-" => 10, "*" | "/" | "%" => 11, "**" => 12, _ => 0,
        }
    }
    fn binary(&mut self, min: u8) -> R<Node> {
        let pos = self.tok.start;
        let mut left = if self.tok.t == T::Priv {
            let t = self.bump()?;
            self.refer(t.a);
            if !self.is("in") || min > 8 || self.no_in { return self.unexpected(); }
            self.bump()?;
            let r = self.binary(9)?;
            self.node(pos, K::PrivIn(t.a, Box::new(r)))
        } else { self.unary()? };
        loop {
            let p = self.prec();
            if p == 0 || p < min { return Ok(left); }
            let op = self.bump()?;
            if p == 12 {
                if matches!(left.k, K::Unary(..) | K::Await(_)) { return self.fail_at(op.start, "Unary operator used immediately before exponentiation expression. Parenthesis must be used to disambiguate operator precedence"); }
                let r = self.binary(12)?;
                left = self.node(pos, K::Bin(Bin::Exp, Box::new(left), Box::new(r)));
                continue;
            }
            let r = self.binary(p + 1)?;
            let mixes = |n: &Node| matches!(n.k, K::Logic(Lg::And | Lg::Or, ..));
            let nul = |n: &Node| matches!(n.k, K::Logic(Lg::Nullish, ..));
            if (op.s == "??" && (mixes(&left) || mixes(&r))) || (matches!(op.s, "||" | "&&") && (nul(&left) || nul(&r))) { return self.fail_at(op.start, "Unexpected token '??'"); }
            let (l, r) = (Box::new(left), Box::new(r));
            let b = match op.s {
                "??" => { left = self.node(pos, K::Logic(Lg::Nullish, l, r)); continue }
                "||" => { left = self.node(pos, K::Logic(Lg::Or, l, r)); continue }
                "&&" => { left = self.node(pos, K::Logic(Lg::And, l, r)); continue }
                "|" => Bin::Or, "^" => Bin::Xor, "&" => Bin::And, "==" => Bin::Eq, "!=" => Bin::Ne, "===" => Bin::Seq, "!==" => Bin::Sne, "<" => Bin::Lt, ">" => Bin::Gt, "<=" => Bin::Le, ">=" => Bin::Ge,
                "instanceof" => Bin::Inst, "in" => Bin::In, "<<" => Bin::Shl, ">>" => Bin::Shr, ">>>" => Bin::Ushr, "+" => Bin::Add, "-" => Bin::Sub, "*" => Bin::Mul, "/" => Bin::Div, _ => Bin::Mod,
            };
            left = self.node(op.start, K::Bin(b, l, r));
        }
    }
    fn unary(&mut self) -> R<Node> {
        let pos = self.tok.start;
        let s = if self.tok.esc { "" } else { self.tok.s };
        let u = match s {
            "!" => Un::Not, "-" => Un::Neg, "+" => Un::Plus, "~" => Un::BitNot, "typeof" => Un::Typeof, "void" => Un::Void, "delete" => Un::Delete,
            "++" | "--" => {
                self.bump()?;
                let e = self.unary()?;
                self.target(&e, false)?;
                return Ok(self.node(pos, K::Update(s == "++", true, Box::new(e))));
            }
            "await" if self.is_async || (self.module && self.func_scope() == 0) => {
                if self.params_ctx || self.in_static { return self.fail("Illegal await-expression in formal parameters of async function"); }
                self.deeper()?;
                self.bump()?;
                let e = self.unary()?;
                self.depth -= 1;
                return Ok(self.node(pos, K::Await(Box::new(e))));
            }
            _ => {
                let e = self.lhs()?;
                if matches!(self.tok.s, "++" | "--") && self.tok.t == T::Punct && !self.tok.nl {
                    self.target(&e, false)?;
                    let inc = self.bump()?.s == "++";
                    return Ok(self.node(pos, K::Update(inc, false, Box::new(e))));
                }
                return Ok(e);
            }
        };
        self.deeper()?;
        self.bump()?;
        let e = self.unary()?;
        self.depth -= 1;
        if u == Un::Delete {
            let mut x = &e;
            while let K::Paren(i) = &x.k { x = i; }
            if self.strict && matches!(x.k, K::Ident(_)) { return self.fail_at(pos, "Delete of an unqualified identifier in strict mode."); }
            fn private(n: &Node) -> bool { match &n.k { K::Priv(..) => true, K::Chain(i) | K::Paren(i) => private(i), _ => false } }
            if private(x) { return self.fail_at(pos, "Private fields can not be deleted"); }
        }
        Ok(self.node(pos, K::Unary(u, Box::new(e))))
    }
    fn args(&mut self) -> R<Vec<Node>> {
        self.want("(")?;
        let old = std::mem::take(&mut self.no_in);
        let mut v = vec![];
        while !self.is(")") {
            if self.is("...") { let p = self.bump()?.start; let e = self.assign_strictly()?; v.push(self.node(p, K::Spread(Box::new(e)))); } else { v.push(self.assign_strictly()?); }
            if !self.is(")") { self.want(",")?; }
        }
        self.bump()?;
        self.no_in = old;
        Ok(v)
    }
    fn lhs(&mut self) -> R<Node> {
        let pos = self.tok.start;
        let mut e = if self.is("new") { self.new_expr()? } else { self.primary()? };
        let mut chain = false;
        loop {
            let at = self.tok.start;
            if self.tok.t == T::Tpl {
                if chain { return self.fail("Invalid tagged template on optional chain"); }
                e = self.tagged(e, pos)?;
                continue;
            }
            if self.tok.t != T::Punct { break; }
            match self.tok.s {
                "." => { self.bump()?; e = self.dot(e, at, false)?; }
                "?." => {
                    if matches!(e.k, K::Super) { return self.unexpected(); }
                    self.bump()?;
                    chain = true;
                    if self.is("(") { let a = self.args()?; e = self.node(at, K::Call(Box::new(e), a, true)); }
                    else if self.is("[") { self.bump()?; let old = std::mem::take(&mut self.no_in); let i = self.expr()?; self.no_in = old; self.want("]")?; e = self.node(at, K::Index(Box::new(e), Box::new(i), true)); }
                    else if self.tok.t == T::Tpl { return self.fail("Invalid tagged template on optional chain"); }
                    else { e = self.dot(e, at, true)?; }
                }
                "[" => { self.bump()?; let old = std::mem::take(&mut self.no_in); let i = self.expr()?; self.no_in = old; self.want("]")?; e = self.node(at, K::Index(Box::new(e), Box::new(i), false)); }
                "(" => {
                    if matches!(e.k, K::Super) && !self.can.2 { return self.fail("'super' keyword unexpected here"); }
                    if matches!(e.k, K::Ident(k::eval)) { let mut s = self.cur; loop { self.scopes[s as usize].eval = true; s = self.scopes[s as usize].up; if s == u32::MAX { break; } } }
                    let a = self.args()?;
                    e = self.node(at, K::Call(Box::new(e), a, false));
                }
                _ => break,
            }
        }
        if matches!(e.k, K::Super) { return self.fail_at(pos, "'super' keyword unexpected here"); }
        if chain { e = self.node(pos, K::Chain(Box::new(e))); }
        Ok(e)
    }
    fn dot(&mut self, e: Node, at: u32, opt: bool) -> R<Node> {
        let t = self.tok;
        if t.t == T::Priv { if matches!(e.k, K::Super) { return self.unexpected(); } self.bump()?; self.refer(t.a); return Ok(self.node(at, K::Priv(Box::new(e), t.a, opt))); }
        if t.t != T::Name { return self.unexpected(); }
        self.bump()?;
        Ok(self.node(at, K::Member(Box::new(e), t.a, opt)))
    }
    fn tagged(&mut self, tag: Node, pos: u32) -> R<Node> {
        let (c, r, e) = self.tpl_parts()?;
        Ok(self.node(pos, K::Tagged(Box::new(tag), Rc::new((c, r)), e)))
    }
    fn tpl_parts(&mut self) -> R<(Vec<Option<Key>>, Vec<Key>, Vec<Node>)> {
        let (mut c, mut r, mut e) = (vec![], vec![], vec![]);
        loop {
            let (cooked, raw, end) = self.lx.template(self.h)?;
            c.push(cooked);
            r.push(raw);
            if end { self.tok.end = self.lx.pos as u32; self.bump()?; return Ok((c, r, e)); }
            self.bump()?;
            let old = std::mem::take(&mut self.no_in);
            e.push(self.expr()?);
            self.no_in = old;
            if !self.is("}") { return self.unexpected(); }
        }
    }
    fn new_expr(&mut self) -> R<Node> {
        let pos = self.bump()?.start;
        if self.eat(".")? {
            if !self.is("target") || !self.can.0 { return self.unexpected(); }
            self.bump()?;
            return Ok(self.node(pos, K::NewTarget));
        }
        if self.is("import") && self.peek()?.s == "(" { return self.fail("Cannot use new with import"); }
        self.deeper()?;
        let mut e = if self.is("new") { self.new_expr()? } else { self.primary()? };
        self.depth -= 1;
        loop {
            let at = self.tok.start;
            if self.tok.t == T::Tpl { e = self.tagged(e, pos)?; }
            else if self.is(".") { self.bump()?; e = self.dot(e, at, false)?; }
            else if self.is("[") { self.bump()?; let old = std::mem::take(&mut self.no_in); let i = self.expr()?; self.no_in = old; self.want("]")?; e = self.node(at, K::Index(Box::new(e), Box::new(i), false)); }
            else if self.is("?.") { return self.fail("Invalid optional chain from new expression"); }
            else { break; }
        }
        if matches!(e.k, K::Super) { return self.fail_at(pos, "'super' keyword unexpected here"); }
        let a = if self.is("(") { self.args()? } else { vec![] };
        Ok(self.node(pos, K::New(Box::new(e), a)))
    }
    fn primary(&mut self) -> R<Node> {
        let t = self.tok;
        let pos = t.start;
        let k = match t.t {
            T::Num => { self.octal(&t)?; self.bump()?; K::Num(t.n) }
            T::Str => { self.octal(&t)?; self.bump()?; K::Str(t.a) }
            T::Big => { self.bump()?; K::Big(t.a) }
            T::Tpl => {
                let (c, _, e) = self.tpl_parts()?;
                let Some(c) = c.into_iter().collect::<Option<Vec<_>>>() else { return self.fail_at(pos, "Invalid escape sequence in template") };
                K::Tpl(c, e)
            }
            T::Name if t.esc => { self.check_ident(&t)?; self.bump()?; self.refer(t.a); K::Ident(t.a) }
            T::Name | T::Punct => match t.s {
                "(" => { self.bump()?; let old = std::mem::take(&mut self.no_in); let e = self.expr()?; self.no_in = old; self.want(")")?; K::Paren(Box::new(e)) }
                "[" => {
                    self.bump()?;
                    let old = std::mem::take(&mut self.no_in);
                    let mut v = vec![];
                    while !self.is("]") {
                        let p = self.tok.start;
                        if self.is(",") { self.bump()?; v.push(self.node(p, K::Hole)); continue; }
                        if self.eat("...")? { let e = self.assign()?; v.push(self.node(p, K::Spread(Box::new(e)))); if self.is(",") { self.bump()?; if self.is("]") { self.cover = self.cover.or(None); v.push(self.node(p, K::Empty)); } continue; } } else { v.push(self.assign()?); }
                        if !self.is("]") { self.want(",")?; }
                    }
                    self.bump()?;
                    self.no_in = old;
                    K::Array(v)
                }
                "{" => return self.object(),
                "function" => { let f = self.function(false, false)?; K::Func(Rc::new(f)) }
                "async" if { let p = self.peek()?; p.s == "function" && !p.nl && !p.esc } => { let f = self.function(false, false)?; K::Func(Rc::new(f)) }
                "class" => K::Class(Box::new(self.class(false)?)),
                "this" => { self.bump()?; self.refer(k::this); K::This }
                "null" => { self.bump()?; K::Null }
                "true" => { self.bump()?; K::True }
                "false" => { self.bump()?; K::False }
                "super" => {
                    self.bump()?;
                    if !(self.is("(") && self.can.2 || (self.is(".") || self.is("[")) && self.can.1) { return self.fail_at(pos, "'super' keyword unexpected here"); }
                    self.refer(k::this);
                    K::Super
                }
                "/" | "/=" => {
                    self.lx.pos = pos as usize + 1;
                    let (b, f) = self.lx.regex()?;
                    let end = self.lx.pos;
                    if let (false, Err(m)) = (self.trusted, if self.trusted { Err(String::new()) } else { super::regex::Prog::new(&super::heap::Flat::new(&b), &f).map(|_| ()) }) { return self.fail_at(pos, &format!("Invalid regular expression: /{b}/{f}: {m}")); }
                    let (b, f) = (self.h.atom(&b), self.h.atom(&f));
                    self.tok.end = end as u32;
                    self.bump()?;
                    K::Regex(b, f)
                }
                "import" => {
                    self.bump()?;
                    if self.eat(".")? { if !self.is("meta") || !self.module { return self.fail("Cannot use 'import.meta' outside a module"); } self.bump()?; K::ImportMeta } else {
                        self.want("(")?;
                        let old = std::mem::take(&mut self.no_in);
                        let e = self.assign_strictly()?;
                        let mut o = None;
                        if self.eat(",")? && !self.is(")") { o = Some(Box::new(self.assign_strictly()?)); self.eat(",")?; }
                        self.no_in = old;
                        self.want(")")?;
                        K::Import(Box::new(e), o)
                    }
                }
                _ if t.t == T::Name => { self.check_ident(&t)?; self.bump()?; self.refer(t.a); K::Ident(t.a) }
                _ => return self.unexpected(),
            },
            _ => return self.unexpected(),
        };
        Ok(self.node(pos, k))
    }
}
pub fn big_text(s: &str) -> String { super::big::Big::parse(s.strip_prefix("0d").unwrap_or(s)).map_or("0".into(), |b| b.text(10)) }

/// Every name a pattern declares.
pub fn bound(n: &Node, out: &mut Vec<Key>) {
    match &n.k {
        K::Ident(a) => out.push(*a),
        K::Array(v) => v.iter().for_each(|e| bound(e, out)),
        K::Object(v) => v.iter().for_each(|p| bound(&p.val, out)),
        K::Assign(_, t, _) => bound(t, out),
        K::Spread(t) => bound(t, out),
        _ => {}
    }
}
