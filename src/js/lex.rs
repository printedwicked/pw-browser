//! Script text into tokens, one at a time, because what `/` means depends on what came before it.

use super::heap::{k, Flat, Heap, Key};
use super::num;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum T { Eof, Name, Punct, Num, Big, Str, Tpl, Priv }
#[derive(Clone, Copy, Debug)]
pub struct Tok { pub t: T, pub s: &'static str, pub a: Key, pub n: f64, pub nl: bool, pub start: u32, pub end: u32, pub esc: bool }

pub struct Err { pub msg: String, pub pos: u32 }
pub type L<X> = Result<X, Err>;

pub struct Lexer<'a> { pub src: &'a str, b: &'a [u8], pub pos: usize, pub html: bool }

const WORDS: &[&str] = &[
    "await", "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof",
    "new", "null", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while", "with", "yield", "let", "static", "implements", "interface", "package", "private", "protected", "public",
    "async", "of", "get", "set", "as", "from", "eval", "arguments", "target", "meta", "accessor",
];
const PUNCTS: &[&str] = &[
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "{", "}",
    "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".", "@",
];
pub fn reserved(s: &str) -> bool { WORDS.iter().position(|w| *w == s).is_some_and(|i| (1..36).contains(&i)) }
pub fn strict_reserved(s: &str) -> bool { WORDS.iter().position(|w| *w == s).is_some_and(|i| (36..45).contains(&i)) }

pub fn id_start(c: char) -> bool { c == '$' || c == '_' || c.is_alphabetic() || matches!(c, '\u{2118}' | '\u{212e}' | '\u{309b}' | '\u{309c}' | '\u{1885}' | '\u{1886}') || (c > '\u{7f}' && c.is_alphanumeric() && !c.is_numeric()) }
pub fn id_part(c: char) -> bool {
    id_start(c) || c.is_ascii_digit() || c == '\u{200c}' || c == '\u{200d}' || (c > '\u{7f}' && (super::regex::category(c as u32, "ID_Continue")))
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self { Lexer { src, b: src.as_bytes(), pos: 0, html: true } }
    fn at(&self, i: usize) -> u8 { *self.b.get(self.pos + i).unwrap_or(&0) }
    fn ch(&self) -> Option<char> { self.src[self.pos..].chars().next() }
    pub fn err<X>(&self, m: &str) -> L<X> { Err(Err { msg: m.into(), pos: self.pos.min(self.src.len()) as u32 }) }

    fn blanks(&mut self) -> L<bool> {
        let mut nl = self.pos == 0;
        loop {
            match self.at(0) {
                b' ' | b'\t' | 11 | 12 => self.pos += 1,
                b'\n' | b'\r' => { nl = true; self.pos += 1 }
                b'/' if self.at(1) == b'/' => self.line(),
                b'/' if self.at(1) == b'*' => match self.src[self.pos + 2..].find("*/") {
                    Some(i) => { nl |= self.src[self.pos..self.pos + 2 + i].contains(['\n', '\r', '\u{2028}', '\u{2029}']); self.pos += i + 4 }
                    None => return self.err("Unterminated comment"),
                },
                b'#' if self.pos == 0 && self.at(1) == b'!' => self.line(),
                b'<' if self.html && self.src[self.pos..].starts_with("<!--") => self.line(),
                b'-' if self.html && nl && self.src[self.pos..].starts_with("-->") => self.line(),
                c if c >= 0x80 => match self.ch() {
                    Some('\u{2028}' | '\u{2029}') => { nl = true; self.pos += 3 }
                    Some(c) if num::blank(c) => self.pos += c.len_utf8(),
                    _ => return Ok(nl),
                },
                _ => return Ok(nl),
            }
        }
    }
    fn line(&mut self) { self.pos += self.src[self.pos..].find(['\n', '\r', '\u{2028}', '\u{2029}']).unwrap_or(self.src.len() - self.pos); }

    pub fn next(&mut self, h: &mut Heap) -> L<Tok> {
        let nl = self.blanks()?;
        let start = self.pos as u32;
        let mut tok = Tok { t: T::Punct, s: "", a: k::empty, n: 0.0, nl, start, end: 0, esc: false };
        let c = self.at(0);
        if self.pos >= self.b.len() { tok.t = T::Eof; tok.end = start; return Ok(tok); }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' || c == b'\\' || c >= 0x80 {
            tok.t = T::Name;
            self.name(h, &mut tok)?;
        } else if c.is_ascii_digit() || (c == b'.' && self.at(1).is_ascii_digit()) {
            self.number(h, &mut tok)?;
        } else if c == b'"' || c == b'\'' {
            tok.t = T::Str;
            self.string(h, &mut tok)?;
        } else if c == b'`' {
            self.pos += 1;
            tok.t = T::Tpl;
        } else if c == b'#' {
            self.pos += 1;
            tok.t = T::Priv;
            self.name(h, &mut tok)?;
            let n = format!("#{}", h.key_text(tok.a));
            tok.a = h.atom(&n);
            tok.s = "";
        } else {
            let rest = &self.b[self.pos..];
            match PUNCTS.iter().find(|p| rest.starts_with(p.as_bytes())) {
                Some(&"?.") if self.at(2).is_ascii_digit() => { tok.s = "?"; self.pos += 1 }
                Some(p) => { tok.s = p; self.pos += p.len() }
                None => return self.err("Invalid or unexpected token"),
            }
        }
        tok.end = self.pos as u32;
        Ok(tok)
    }
    fn name(&mut self, h: &mut Heap, tok: &mut Tok) -> L<()> {
        let start = self.pos;
        while self.at(0).is_ascii_alphanumeric() || self.at(0) == b'_' || self.at(0) == b'$' { self.pos += 1; }
        if self.at(0) < 0x80 && self.at(0) != b'\\' {
            let s = &self.src[start..self.pos];
            if s.is_empty() { return self.err("Invalid or unexpected token"); }
            if s.as_bytes()[0].is_ascii_lowercase() && s.len() < 11 { if let Some(w) = WORDS.iter().find(|w| **w == s) { tok.s = w; } }
            tok.a = h.atom(s);
            return Ok(());
        }
        self.pos = start;
        let mut s = String::new();
        while let Some(mut c) = self.ch() {
            if c == '\\' {
                tok.esc = true;
                self.pos += 1;
                if self.at(0) != b'u' { return self.err("Invalid Unicode escape sequence"); }
                self.pos += 1;
                match self.unicode().and_then(char::from_u32) { Some(x) => c = x, None => return self.err("Invalid Unicode escape sequence") }
                if !(if s.is_empty() { id_start(c) } else { id_part(c) }) { return self.err("Invalid Unicode escape sequence"); }
            } else if if s.is_empty() { id_start(c) } else { id_part(c) } { self.pos += c.len_utf8(); } else { break }
            s.push(c);
        }
        if s.is_empty() { return self.err("Invalid or unexpected token"); }
        if !tok.esc { if let Some(w) = WORDS.iter().find(|w| **w == s) { tok.s = w; } }
        tok.a = h.atom(&s);
        Ok(())
    }
    /// After `\u`: four digits or `{...}`.
    fn unicode(&mut self) -> Option<u32> {
        if self.at(0) == b'{' {
            let end = self.src[self.pos..].find('}')?;
            let n = &self.src[self.pos + 1..self.pos + end];
            if n.is_empty() || !n.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
            let v = u32::from_str_radix(n.trim_start_matches('0'), 16).or(if n.bytes().all(|c| c == b'0') { Ok(0) } else { Err(()) }).ok()?;
            self.pos += end + 1;
            return (v <= 0x10FFFF).then_some(v);
        }
        self.hex(4)
    }
    fn hex(&mut self, n: usize) -> Option<u32> {
        let s = self.b.get(self.pos..self.pos + n)?;
        if !s.iter().all(u8::is_ascii_hexdigit) { return None; }
        self.pos += n;
        u32::from_str_radix(std::str::from_utf8(s).ok()?, 16).ok()
    }
    fn number(&mut self, h: &mut Heap, tok: &mut Tok) -> L<()> {
        tok.t = T::Num;
        let start = self.pos;
        let radix = if self.at(0) == b'0' { match self.at(1) | 32 { b'x' => 16, b'o' => 8, b'b' => 2, _ => 0 } } else { 0 };
        if radix > 0 {
            self.pos += 2;
            let s = self.run(|c| (c as char).is_digit(radix))?;
            if s.is_empty() { return self.err("Invalid or unexpected token"); }
            if self.at(0) == b'n' { self.pos += 1; tok.t = T::Big; tok.a = h.atom(&self.src[start..self.pos - 1].replace('_', "")); } else { tok.n = super::big::Big::digits(&s, radix).map_or(0.0, |b| b.to_f64()); }
        } else if self.at(0) == b'0' && self.at(1).is_ascii_digit() {
            tok.esc = true; // an old-style octal, or a decimal with a leading zero
            let s = self.run(|c| c.is_ascii_digit())?;
            if self.src[start..self.pos].contains('_') { return self.err("Numeric separator can not be used after leading 0"); }
            if s.bytes().all(|c| c < b'8') { tok.n = super::big::Big::digits(&s, 8).map_or(0.0, |b| b.to_f64()); } else {
                if self.at(0) == b'.' { self.pos += 1; self.run(|c| c.is_ascii_digit())?; }
                tok.n = num::parse(self.src[start..self.pos].trim_start_matches('0'));
            }
        } else {
            let mut s = self.run(|c| c.is_ascii_digit())?;
            if self.at(0) == b'n' && !s.is_empty() { self.pos += 1; tok.t = T::Big; tok.a = h.atom(&format!("0d{s}")); } else {
                if self.at(0) == b'.' { self.pos += 1; if self.at(0) == b'_' { return self.err("Numeric separators are not allowed here"); } s.push('.'); s += &self.run(|c| c.is_ascii_digit())?; }
                if self.at(0) | 32 == b'e' {
                    self.pos += 1;
                    s.push('e');
                    if matches!(self.at(0), b'+' | b'-') { s.push(self.at(0) as char); self.pos += 1; }
                    let e = self.run(|c| c.is_ascii_digit())?;
                    if e.is_empty() { return self.err("Invalid or unexpected token"); }
                    s += &e;
                }
                tok.n = s.parse().unwrap_or(f64::NAN);
            }
        }
        if self.ch().is_some_and(|c| id_start(c) || c.is_ascii_digit() || c == '\\') { return self.err("Invalid or unexpected token"); }
        Ok(())
    }
    fn run(&mut self, f: impl Fn(u8) -> bool) -> L<String> {
        let mut s = String::new();
        loop {
            let c = self.at(0);
            if f(c) { s.push(c as char); self.pos += 1; }
            else if c == b'_' { if s.is_empty() || !f(self.at(1)) || self.b[self.pos - 1] == b'_' { return self.err("Only one underscore is allowed as numeric separator"); } self.pos += 1; }
            else { return Ok(s); }
        }
    }
    fn string(&mut self, h: &mut Heap, tok: &mut Tok) -> L<()> {
        let q = self.at(0);
        self.pos += 1;
        let start = self.pos;
        while self.at(0) != q && self.at(0) != b'\\' && self.at(0) != b'\n' && self.at(0) != b'\r' && self.pos < self.b.len() { self.pos += 1; }
        if self.at(0) == q { tok.a = str_atom(h, &Flat::new(&self.src[start..self.pos])); self.pos += 1; return Ok(()); }
        self.pos = start;
        let mut out: Vec<u16> = vec![];
        loop {
            let Some(c) = self.ch() else { return self.err("Invalid or unexpected token") };
            self.pos += c.len_utf8();
            match c {
                _ if c as u32 == q as u32 => break,
                '\n' | '\r' => return self.err("Invalid or unexpected token"),
                '\\' => { tok.n = 1.0; if self.escape(&mut out, false)? { tok.esc = true; } }
                _ => out.extend_from_slice(c.encode_utf16(&mut [0; 2])),
            }
        }
        tok.a = str_atom(h, &Flat::units(&out));
        Ok(())
    }
    /// Everything after a backslash. True when it was an old-style octal.
    fn escape(&mut self, out: &mut Vec<u16>, tpl: bool) -> L<bool> {
        let Some(c) = self.ch() else { return self.err("Invalid or unexpected token") };
        self.pos += c.len_utf8();
        let mut push = |n: u32| match char::from_u32(n) { Some(c) => out.extend_from_slice(c.encode_utf16(&mut [0; 2])), None => out.push(n as u16) };
        match c {
            'n' => push(10), 't' => push(9), 'r' => push(13), 'b' => push(8), 'v' => push(11), 'f' => push(12),
            '\r' => if self.at(0) == b'\n' { self.pos += 1 },
            '\n' | '\u{2028}' | '\u{2029}' => {}
            'x' => match self.hex(2) { Some(n) => push(n), None => return self.err("Invalid hexadecimal escape sequence") },
            'u' => match self.unicode() { Some(n) => push(n), None => return self.err("Invalid Unicode escape sequence") },
            '0' if !self.at(0).is_ascii_digit() => push(0),
            '0'..='9' if tpl => return self.err("Octal escape sequences are not allowed in template strings"),
            '0'..='7' => {
                let mut n = c as u32 - 48;
                for _ in 0..if n < 4 { 2 } else { 1 } { if (b'0'..=b'7').contains(&self.at(0)) { n = n * 8 + self.at(0) as u32 - 48; self.pos += 1; } }
                push(n);
                return Ok(true);
            }
            '8' | '9' => { push(c as u32); return Ok(true); }
            c => push(c as u32),
        }
        Ok(false)
    }
    /// One stretch of template text. True when it ended the template rather than opening `${`.
    pub fn template(&mut self, h: &mut Heap) -> L<(Option<Key>, Key, bool)> {
        let (mut out, mut raw, mut bad): (Vec<u16>, String, bool) = (vec![], String::new(), false);
        loop {
            let Some(c) = self.ch() else { return self.err("Unterminated template literal") };
            let from = self.pos;
            self.pos += c.len_utf8();
            match c {
                '`' => return Ok((if bad { None } else { Some(str_atom(h, &Flat::units(&out))) }, str_atom(h, &Flat::new(&raw)), true)),
                '$' if self.at(0) == b'{' => { self.pos += 1; return Ok((if bad { None } else { Some(str_atom(h, &Flat::units(&out))) }, str_atom(h, &Flat::new(&raw)), false)); }
                '\\' => { bad |= self.escape(&mut out, true).is_err(); raw += &self.src[from..self.pos].replace("\r\n", "\n").replace('\r', "\n"); }
                '\r' => { if self.at(0) == b'\n' { self.pos += 1; } out.push(10); raw.push('\n') }
                _ => { out.extend_from_slice(c.encode_utf16(&mut [0; 2])); raw.push(c) }
            }
        }
    }
    /// The rest of a regular expression; `self.pos` is just past the first slash.
    pub fn regex(&mut self) -> L<(String, String)> {
        let start = self.pos;
        let mut class = false;
        loop {
            match self.ch() {
                None | Some('\n' | '\r' | '\u{2028}' | '\u{2029}') => return self.err("Invalid regular expression: missing /"),
                Some('\\') => { self.pos += 1; match self.ch() { None | Some('\n' | '\r' | '\u{2028}' | '\u{2029}') => return self.err("Invalid regular expression: missing /"), Some(c) => self.pos += c.len_utf8() } continue; }
                Some('[') => class = true,
                Some(']') => class = false,
                Some('/') if !class => break,
                _ => {}
            }
            self.pos += self.ch().map_or(1, char::len_utf8);
        }
        let body = self.src[start..self.pos].to_string();
        self.pos += 1;
        let f = self.pos;
        while self.ch().is_some_and(id_part) { self.pos += self.ch().map_or(1, char::len_utf8); }
        if self.at(0) == b'\\' { return self.err("Invalid regular expression flags"); }
        Ok((body, self.src[f..self.pos].to_string()))
    }
}
/// String contents as an atom, keeping `"5"` as text.
fn str_atom(h: &mut Heap, f: &Flat) -> Key { h.atom_flat(f) }
