//! Regular expressions: parsed to a tree, compiled to small steps, run by a matcher that backtracks on its own stack.

use super::heap::Flat;
use std::collections::HashMap;
use std::sync::OnceLock;

type Ranges = Vec<(u32, u32)>;
fn table() -> &'static HashMap<&'static str, Ranges> {
    static T: OnceLock<HashMap<&'static str, Ranges>> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("unicode.txt").lines().filter_map(|l| l.split_once(' ')).map(|(n, r)| {
            let mut last = 0;
            (n, r.split(',').filter(|x| !x.is_empty()).map(|x| { let (a, b) = x.split_once('-').unwrap_or((x, "0")); let p = |s| u32::from_str_radix(s, 36).unwrap_or(0); let s = last + p(a); last = s + p(b); (s, last) }).collect())
        }).collect()
    })
}
/// Is this code point in the named Unicode set?
pub fn category(c: u32, name: &str) -> bool { table().get(name).is_some_and(|r| has(r, c)) }
fn has(r: &[(u32, u32)], c: u32) -> bool { let i = r.partition_point(|x| x.1 < c); r.get(i).is_some_and(|x| x.0 <= c) }
fn norm(mut r: Ranges) -> Ranges {
    r.sort_unstable();
    let mut out: Ranges = vec![];
    for (a, b) in r { match out.last_mut() { Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b), _ => out.push((a, b)) } }
    out
}
fn invert(r: &[(u32, u32)]) -> Ranges {
    let (mut out, mut at) = (vec![], 0);
    for &(a, b) in r { if a > at { out.push((at, a - 1)); } at = b + 1; }
    if at <= 0x10FFFF { out.push((at, 0x10FFFF)); }
    out
}
fn minus(a: &Ranges, b: &Ranges) -> Ranges { both(a, &invert(b)) }
fn both(a: &[(u32, u32)], b: &[(u32, u32)]) -> Ranges {
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < a.len() && j < b.len() {
        let (s, e) = (a[i].0.max(b[j].0), a[i].1.min(b[j].1));
        if s <= e { out.push((s, e)); }
        if a[i].1 < b[j].1 { i += 1 } else { j += 1 }
    }
    out
}
fn property(s: &str) -> Option<Ranges> {
    let gc: &[(&str, &str, &str)] = &[
        ("L", "Letter", "Lu Ll Lt Lm Lo"), ("LC", "Cased_Letter", "Lu Ll Lt"), ("M", "Mark", "Mn Mc Me"), ("M", "Combining_Mark", "Mn Mc Me"), ("N", "Number", "Nd Nl No"), ("P", "Punctuation", "Pc Pd Ps Pe Pi Pf Po"), ("P", "punct", "Pc Pd Ps Pe Pi Pf Po"), ("S", "Symbol", "Sm Sc Sk So"), ("Z", "Separator", "Zs Zl Zp"), ("C", "Other", "Cc Cf Cs Co Cn"),
        ("Lu", "Uppercase_Letter", "Lu"), ("Ll", "Lowercase_Letter", "Ll"), ("Lt", "Titlecase_Letter", "Lt"), ("Lm", "Modifier_Letter", "Lm"), ("Lo", "Other_Letter", "Lo"), ("Mn", "Nonspacing_Mark", "Mn"), ("Mc", "Spacing_Mark", "Mc"), ("Me", "Enclosing_Mark", "Me"), ("Nd", "Decimal_Number", "Nd"), ("Nd", "digit", "Nd"), ("Nl", "Letter_Number", "Nl"), ("No", "Other_Number", "No"),
        ("Pc", "Connector_Punctuation", "Pc"), ("Pd", "Dash_Punctuation", "Pd"), ("Ps", "Open_Punctuation", "Ps"), ("Pe", "Close_Punctuation", "Pe"), ("Pi", "Initial_Punctuation", "Pi"), ("Pf", "Final_Punctuation", "Pf"), ("Po", "Other_Punctuation", "Po"), ("Sm", "Math_Symbol", "Sm"), ("Sc", "Currency_Symbol", "Sc"), ("Sk", "Modifier_Symbol", "Sk"), ("So", "Other_Symbol", "So"),
        ("Zs", "Space_Separator", "Zs"), ("Zl", "Line_Separator", "Zl"), ("Zp", "Paragraph_Separator", "Zp"), ("Cc", "Control", "Cc"), ("Cc", "cntrl", "Cc"), ("Cf", "Format", "Cf"), ("Cs", "Surrogate", "Cs"), ("Co", "Private_Use", "Co"), ("Cn", "Unassigned", "Cn"),
    ];
    let short: &[(&str, &str)] = &[
        ("AHex", "ASCII_Hex_Digit"), ("Alpha", "Alphabetic"), ("Bidi_C", "Bidi_Control"), ("Bidi_M", "Bidi_Mirrored"), ("CI", "Case_Ignorable"), ("CWCF", "Changes_When_Casefolded"), ("CWCM", "Changes_When_Casemapped"), ("CWL", "Changes_When_Lowercased"), ("CWKCF", "Changes_When_NFKC_Casefolded"), ("CWT", "Changes_When_Titlecased"), ("CWU", "Changes_When_Uppercased"),
        ("DI", "Default_Ignorable_Code_Point"), ("Dep", "Deprecated"), ("Dia", "Diacritic"), ("EComp", "Emoji_Component"), ("EMod", "Emoji_Modifier"), ("EBase", "Emoji_Modifier_Base"), ("EPres", "Emoji_Presentation"), ("ExtPict", "Extended_Pictographic"), ("Ext", "Extender"), ("Gr_Base", "Grapheme_Base"), ("Gr_Ext", "Grapheme_Extend"), ("Hex", "Hex_Digit"), ("IDSB", "IDS_Binary_Operator"),
        ("IDST", "IDS_Trinary_Operator"), ("IDC", "ID_Continue"), ("IDS", "ID_Start"), ("Ideo", "Ideographic"), ("Join_C", "Join_Control"), ("LOE", "Logical_Order_Exception"), ("Lower", "Lowercase"), ("NChar", "Noncharacter_Code_Point"), ("Pat_Syn", "Pattern_Syntax"), ("Pat_WS", "Pattern_White_Space"), ("QMark", "Quotation_Mark"), ("RI", "Regional_Indicator"), ("STerm", "Sentence_Terminal"),
        ("SD", "Soft_Dotted"), ("Term", "Terminal_Punctuation"), ("UIdeo", "Unified_Ideograph"), ("Upper", "Uppercase"), ("VS", "Variation_Selector"), ("space", "White_Space"), ("XIDC", "XID_Continue"), ("XIDS", "XID_Start"),
    ];
    let scripts: &[(&str, &str)] = &[("Latn", "Latin"), ("Grek", "Greek"), ("Cyrl", "Cyrillic"), ("Hani", "Han"), ("Hira", "Hiragana"), ("Kana", "Katakana"), ("Arab", "Arabic"), ("Hebr", "Hebrew"), ("Thai", "Thai"), ("Hang", "Hangul"), ("Deva", "Devanagari"), ("Zyyy", "Common"), ("Zinh", "Inherited"), ("Qaai", "Inherited"), ("Armn", "Armenian"), ("Geor", "Georgian")];
    let general = |v: &str| gc.iter().find(|g| g.0 == v || g.1 == v).map(|g| norm(g.2.split(' ').flat_map(|c| table()[c].clone()).collect()));
    if let Some((k, v)) = s.split_once('=') {
        let v2 = scripts.iter().find(|x| x.0 == v).map_or(v, |x| x.1);
        return match k {
            "General_Category" | "gc" => general(v),
            "Script" | "sc" => table().get(format!("sc={v2}").as_str()).cloned(),
            "Script_Extensions" | "scx" => table().get(format!("scx={v2}").as_str()).or_else(|| table().get(format!("sc={v2}").as_str())).cloned(),
            _ => None,
        };
    }
    match s { "Any" => return Some(vec![(0, 0x10FFFF)]), "ASCII" => return Some(vec![(0, 127)]), "Assigned" => return general("Cn").map(|r| invert(&r)), _ => {} }
    general(s).or_else(|| { let n = short.iter().find(|x| x.0 == s).map_or(s, |x| x.1); if n.contains('=') || gc.iter().any(|g| g.0 == n) { None } else { table().get(n).cloned() } })
}
/// The one spelling that upper and lower case share.
fn canon(c: u32, u: bool) -> u32 {
    if c < 128 { return if u { if (65..91).contains(&c) { c + 32 } else { c } } else if (97..123).contains(&c) { c - 32 } else { c }; }
    let Some(ch) = char::from_u32(c) else { return c };
    let one = |mut i: Box<dyn Iterator<Item = char>>| match (i.next(), i.next()) { (Some(a), None) => Some(a), _ => None };
    if u {
        if c == 0x1E9E { return 0xDF; }
        if c == 0x130 || c == 0x131 { return c; }
        let up = one(Box::new(ch.to_uppercase())).unwrap_or(ch);
        return one(Box::new(up.to_lowercase())).unwrap_or(ch) as u32;
    }
    match one(Box::new(ch.to_uppercase())) { Some(x) if (x as u32) >= 128 => x as u32, _ => c }
}
fn folds(u: bool) -> &'static HashMap<u32, Vec<u32>> {
    static T: OnceLock<[HashMap<u32, Vec<u32>>; 2]> = OnceLock::new();
    &T.get_or_init(|| [false, true].map(|u| {
        let mut m: HashMap<u32, Vec<u32>> = HashMap::new();
        for c in (0..0x1E944).filter(|&c| char::from_u32(c).is_some_and(|x| x.is_alphabetic() || (0x2160..0x24EA).contains(&c) || c == 0x345)) { m.entry(canon(c, u)).or_default().push(c); }
        m.retain(|_, v| v.len() > 1);
        m
    }))[u as usize]
}
fn fold_set(r: Ranges, u: bool) -> Ranges {
    let mut out = r.clone();
    for g in folds(u).values() { if g.iter().any(|&c| has(&r, c)) { out.extend(g.iter().map(|&c| (c, c))); } }
    norm(out)
}

#[derive(Debug, Clone)]
enum N { Empty, Char(u32, bool), Set(usize), Line(bool, bool), Word(bool, bool), Cap(Box<N>, u32), Back(Vec<u32>, bool), Look(Box<N>, bool, bool), Cat(Vec<N>), Alt(Vec<N>), Rep(Box<N>, u32, u32, bool, u32, u32) }
#[derive(Debug, Clone, Copy)]
enum Op {
    Char(u32), CharI(u32), Set(u32), Line(bool, bool), Word(bool, bool), Split(u32, u32), Jmp(u32), Save(u32), Reset(u32, u32), Back(u32, bool), Look(u32, bool), Pass, Done,
    Mark(u32), Moved(u32), Zero(u32), Loop(u32), Inc(u32), Run(u32), Behind(bool),
}
#[derive(Debug)]
struct Set { r: Ranges, ascii: u128 }
#[derive(Debug)]
struct LoopInfo { reg: u32, min: u32, max: u32, greedy: bool, exit: u32 }
#[derive(Debug, Default)]
pub struct Prog { ops: Vec<Op>, sets: Vec<Set>, loops: Vec<LoopInfo>, runs: Vec<(u32, u32, u32, bool)>, backs: Vec<Vec<u32>>, regs: u32, pub groups: u32, pub names: Vec<(String, u32)>, unicode: bool, first: Option<Box<[bool; 128]>> }

struct P<'a> { s: Vec<u32>, i: usize, u: bool, v: bool, ic: bool, ml: bool, dot: bool, named: bool, caps: u32, total: u32, names: Vec<(String, u32)>, alt: Vec<Vec<String>>, out: &'a mut Prog, depth: u32, later: bool }
type R<T> = Result<T, String>;

impl P<'_> {
    fn at(&self, k: usize) -> u32 { *self.s.get(self.i + k).unwrap_or(&u32::MAX) }
    fn is(&self, c: char) -> bool { self.at(0) == c as u32 }
    fn eat(&mut self, c: char) -> bool { let y = self.is(c); self.i += y as usize; y }
    fn looking(&self, t: &str) -> bool { t.chars().enumerate().all(|(k, c)| self.at(k) == c as u32) }
    fn alt(&mut self) -> R<N> {
        self.depth += 1;
        if self.depth > 300 { return Err("too deep".into()); }
        let mut v = vec![];
        let mut all: Vec<String> = vec![];
        loop {
            self.alt.push(vec![]);
            let c = self.cat()?;
            all.extend(self.alt.pop().unwrap_or_default());
            v.push(c);
            if !self.eat('|') { break; }
        }
        for n in all { self.name_used(n, v.len() > 1)?; }
        self.depth -= 1;
        Ok(if v.len() == 1 { v.remove(0) } else { N::Alt(v) })
    }
    fn name_used(&mut self, n: String, _multi: bool) -> R<()> {
        if let Some(a) = self.alt.last_mut() { if a.contains(&n) { return Err("Duplicate capture group name".into()); } a.push(n); }
        Ok(())
    }
    fn cat(&mut self) -> R<N> {
        let mut v = vec![];
        while self.i < self.s.len() && !self.is('|') && !self.is(')') {
            let before = self.caps;
            let (a, can) = self.atom()?;
            let (mut min, mut max) = (1, 1);
            let q = self.i;
            if self.eat('*') { (min, max) = (0, u32::MAX) } else if self.eat('+') { (min, max) = (1, u32::MAX) } else if self.eat('?') { (min, max) = (0, 1) } else if self.is('{') {
                match self.braces() { Some((a, b)) => { if a > b { return Err("numbers out of order in {} quantifier".into()); } (min, max) = (a, b) } None => { if self.u { return Err("Incomplete quantifier".into()); } v.push(a); continue; } }
            }
            if q == self.i { v.push(a); continue; }
            if !can { return Err("Nothing to repeat".into()); }
            let greedy = !self.eat('?');
            v.push(N::Rep(Box::new(a), min, max, greedy, before, self.caps));
        }
        Ok(match v.len() { 0 => N::Empty, 1 => v.remove(0), _ => N::Cat(v) })
    }
    fn number(&mut self) -> Option<u32> {
        let s = self.i;
        let mut n = 0u64;
        while (48..58).contains(&self.at(0)) { n = (n * 10 + self.at(0) as u64 - 48).min(u32::MAX as u64); self.i += 1; }
        (self.i > s).then_some(n as u32)
    }
    fn braces(&mut self) -> Option<(u32, u32)> {
        let s = self.i;
        self.i += 1;
        let r = (|| { let a = self.number()?; let b = if self.eat(',') { if self.is('}') { u32::MAX } else { self.number()? } } else { a }; self.eat('}').then_some((a, b)) })();
        if r.is_none() { self.i = s; }
        r
    }
    fn set(&mut self, r: Ranges, neg: bool) -> N {
        let mut r = norm(r);
        if self.ic { r = fold_set(r, self.u); }
        if neg { r = invert(&r); }
        let ascii = (0..128).filter(|&c| has(&r, c)).fold(0, |a, c| a | 1u128 << c);
        self.out.sets.push(Set { r, ascii });
        N::Set(self.out.sets.len() - 1)
    }
    fn group_name(&mut self) -> R<String> {
        let mut n = String::new();
        loop {
            let c = self.at(0);
            if c == u32::MAX { return Err("Invalid capture group name".into()); }
            self.i += 1;
            let mut c = c;
            if c == '>' as u32 { break; }
            if c == '\\' as u32 { if !self.eat('u') { return Err("Invalid Unicode escape".into()); } let old = std::mem::replace(&mut self.u, true); let r = self.unicode(); self.u = old; c = r.ok_or("Invalid Unicode escape")?; }
            if (0xD800..0xDC00).contains(&c) && (0xDC00..0xE000).contains(&self.at(0)) { c = 0x10000 + ((c - 0xD800) << 10) + self.at(0) - 0xDC00; self.i += 1; }
            let c = char::from_u32(c).ok_or("Invalid capture group name")?;
            if !(if n.is_empty() { super::lex::id_start(c) } else { super::lex::id_part(c) }) { return Err("Invalid capture group name".into()); }
            n.push(c);
        }
        if n.is_empty() { return Err("Invalid capture group name".into()); }
        Ok(n)
    }
    /// One thing to match, and whether it can be repeated.
    fn atom(&mut self) -> R<(N, bool)> {
        let c = self.at(0);
        let ch = char::from_u32(c).unwrap_or('\u{FFFD}');
        self.i += 1;
        Ok((match ch {
            '^' => return Ok((N::Line(true, self.ml), false)),
            '$' => return Ok((N::Line(false, self.ml), false)),
            '.' => { let r = if self.dot { vec![(0, 0x10FFFF)] } else { invert(&[(10, 10), (13, 13), (0x2028, 0x2029)]) }; let ic = std::mem::take(&mut self.ic); let n = self.set(r, false); self.ic = ic; n }
            '(' => {
                if self.eat('?') {
                    for (t, neg, behind) in [("=", false, false), ("!", true, false), ("<=", false, true), ("<!", true, true)] {
                        if self.looking(t) {
                            self.i += t.len();
                            let a = self.alt()?;
                            if !self.eat(')') { return Err("Unterminated group".into()); }
                            return Ok((N::Look(Box::new(a), neg, behind), !behind && !self.u));
                        }
                    }
                    if self.eat('<') {
                        let n = self.group_name()?;
                        self.caps += 1;
                        let id = self.caps;
                        self.name_used(n.clone(), false)?;
                        self.names.push((n, id));
                        let a = self.alt()?;
                        if !self.eat(')') { return Err("Unterminated group".into()); }
                        return Ok((N::Cap(Box::new(a), id), true));
                    }
                    let old = (self.ic, self.ml, self.dot);
                    let (mut on, mut seen) = (true, String::new());
                    while !self.is(':') {
                        let c = char::from_u32(self.at(0)).unwrap_or(' ');
                        self.i += 1;
                        if c == '-' && on { on = false; continue; }
                        if !"ims".contains(c) || seen.contains(c) { return Err("Invalid group".into()); }
                        seen.push(c);
                        match c { 'i' => self.ic = on, 'm' => self.ml = on, _ => self.dot = on }
                    }
                    if !on && seen.is_empty() { return Err("Invalid group".into()); }
                    self.i += 1;
                    let a = self.alt()?;
                    (self.ic, self.ml, self.dot) = old;
                    if !self.eat(')') { return Err("Unterminated group".into()); }
                    a
                } else {
                    self.caps += 1;
                    let id = self.caps;
                    let a = self.alt()?;
                    if !self.eat(')') { return Err("Unterminated group".into()); }
                    N::Cap(Box::new(a), id)
                }
            }
            '[' => self.class()?,
            '\\' => return self.escape(),
            '*' | '+' | '?' => return Err("Nothing to repeat".into()),
            '{' if self.u || { self.i -= 1; let b = self.braces().is_some(); if !b { self.i += 1; } b } => return Err("Nothing to repeat".into()),
            '}' | ']' if self.u => return Err("Lone quantifier brackets".into()),
            _ => self.lit(c),
        }, true))
    }
    fn lit(&self, c: u32) -> N { if self.ic { N::Char(canon(c, self.u), true) } else { N::Char(c, false) } }
    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for k in 0..n { v = v * 16 + char::from_u32(self.at(k))?.to_digit(16)?; }
        self.i += n;
        Some(v)
    }
    fn unicode(&mut self) -> Option<u32> {
        if self.u && self.is('{') {
            let s = self.i;
            self.i += 1;
            let mut v = 0u32;
            while let Some(d) = char::from_u32(self.at(0)).and_then(|c| c.to_digit(16)) { v = v.saturating_mul(16).saturating_add(d); self.i += 1; }
            if self.i == s + 1 || !self.eat('}') || v > 0x10FFFF { return None; }
            return Some(v);
        }
        let a = self.hex(4)?;
        if self.u && (0xD800..0xDC00).contains(&a) && self.looking("\\u") { let s = self.i; self.i += 2; match self.hex(4) { Some(b) if (0xDC00..0xE000).contains(&b) => return Some(0x10000 + ((a - 0xD800) << 10) + b - 0xDC00), _ => self.i = s } }
        Some(a)
    }
    /// `\d \w \s \p{..}` and their opposites.
    fn shorthand(&mut self, ch: char) -> R<Option<Ranges>> {
        let r = match ch.to_ascii_lowercase() {
            'd' => vec![(48, 57)],
            'w' => { let r = vec![(48, 57), (65, 90), (95, 95), (97, 122)]; if self.ic && self.u { fold_set(r, true) } else { r } }
            's' => norm(vec![(9, 13), (32, 32), (0xa0, 0xa0), (0x1680, 0x1680), (0x2000, 0x200a), (0x2028, 0x2029), (0x202f, 0x202f), (0x205f, 0x205f), (0x3000, 0x3000), (0xfeff, 0xfeff)]),
            'p' if self.u => {
                if !self.eat('{') { return Err("Invalid property name".into()); }
                let mut n = String::new();
                while !self.eat('}') { n.push(char::from_u32(self.at(0)).ok_or("Invalid property name")?); self.i += 1; }
                let r = property(&n).ok_or("Invalid property name")?;
                if self.ic && self.v && ch == 'P' { return Ok(Some(invert(&fold_set(r, true)))); }
                r
            }
            _ => return Ok(None),
        };
        Ok(Some(if ch.is_ascii_uppercase() { invert(&r) } else { r }))
    }
    fn escape(&mut self) -> R<(N, bool)> {
        let c = self.at(0);
        let Some(ch) = char::from_u32(c) else { return Err("\\ at end of pattern".into()) };
        self.i += 1;
        if ch == 'b' || ch == 'B' { return Ok((N::Word(ch == 'B', self.ic && self.u), false)); }
        if let Some(r) = self.shorthand(ch)? { let n = self.set(r, false); return Ok((n, true)); }
        if ch == 'k' && (self.u || self.named) {
            if !self.eat('<') { return Err("Invalid named reference".into()); }
            let n = self.group_name()?;
            self.later = true;
            self.out.names.push((n, self.out.backs.len() as u32));
            self.out.backs.push(vec![]);
            return Ok((N::Back(vec![u32::MAX, self.out.backs.len() as u32 - 1], self.ic), true));
        }
        if ('1'..='9').contains(&ch) {
            self.i -= 1;
            let s = self.i;
            let n = self.number().unwrap_or(0);
            if n <= self.total { return Ok((N::Back(vec![n], self.ic), true)); }
            if self.u { return Err("Invalid escape".into()); }
            self.i = s + 1;
            if ch >= '8' { return Ok((self.lit(c), true)); }
        }
        let c = self.char_escape(false)?;
        Ok((self.lit(c), true))
    }
    fn char_escape(&mut self, class: bool) -> R<u32> {
        let c = self.s[self.i - 1];
        let ch = char::from_u32(c).unwrap_or('\u{FFFD}');
        Ok(match ch {
            't' => 9, 'n' => 10, 'v' => 11, 'f' => 12, 'r' => 13,
            'c' => { let l = char::from_u32(self.at(0)).unwrap_or(' '); if l.is_ascii_alphabetic() || (class && !self.u && (l.is_ascii_digit() || l == '_')) { self.i += 1; l as u32 % 32 } else if self.u { return Err("Invalid unicode escape".into()) } else { self.i -= 1; '\\' as u32 } }
            'x' => match self.hex(2) { Some(v) => v, None if self.u => return Err("Invalid escape".into()), None => c },
            'u' => match self.unicode() { Some(v) => v, None if self.u => return Err("Invalid Unicode escape".into()), None => c },
            '0' if !(48..58).contains(&self.at(0)) => 0,
            '0'..='7' if !self.u => { let mut v = c - 48; for _ in 0..if v < 4 { 2 } else { 1 } { if (48..56).contains(&self.at(0)) { v = v * 8 + self.at(0) - 48; self.i += 1; } } v }
            _ if self.u => if "^$\\.*+?()[]{}|/".contains(ch) || (class && ch == '-') { c } else { return Err("Invalid escape".into()) },
            _ => c,
        })
    }
    fn class(&mut self) -> R<N> {
        let neg = self.eat('^');
        if self.v {
            let (r, s) = self.vclass()?;
            if neg { if !s.is_empty() { return Err("Negated character class may contain strings".into()); } return Ok(self.set(r, true)); }
            let set = self.set(r, false);
            if s.is_empty() { return Ok(set); }
            let mut s = s;
            s.sort_by_key(|x| std::cmp::Reverse(x.len()));
            let mut v: Vec<N> = s.iter().filter(|x| !x.is_empty()).map(|x| N::Cat(x.iter().map(|&c| self.lit(c)).collect())).collect();
            v.push(set);
            if s.iter().any(|x| x.is_empty()) { v.push(N::Empty); }
            return Ok(N::Alt(v));
        }
        let mut r: Ranges = vec![];
        loop {
            if self.i >= self.s.len() { return Err("Unterminated character class".into()); }
            if self.eat(']') { break; }
            let a = self.class_atom()?;
            if self.is('-') && self.at(1) != ']' as u32 && self.at(1) != u32::MAX {
                self.i += 1;
                let b = self.class_atom()?;
                match (a, b) {
                    (Ok(a), Ok(b)) => { if a > b { return Err("Range out of order in character class".into()); } r.push((a, b)) }
                    (a, b) => { if self.u { return Err("Invalid character class".into()); } for x in [a, b] { match x { Ok(c) => r.push((c, c)), Err(s) => r.extend(s) } } r.push((45, 45)) }
                }
            } else { match a { Ok(c) => r.push((c, c)), Err(s) => r.extend(s) } }
        }
        Ok(self.set(r, neg))
    }
    fn class_atom(&mut self) -> R<Result<u32, Ranges>> {
        let c = self.at(0);
        if c == u32::MAX { return Err("Unterminated character class".into()); }
        self.i += 1;
        if c != '\\' as u32 { return Ok(Ok(c)); }
        let ch = char::from_u32(self.at(0)).ok_or("\\ at end of pattern")?;
        self.i += 1;
        if ch == 'b' { return Ok(Ok(8)); }
        if let Some(r) = self.shorthand(ch)? { return Ok(Err(r)); }
        if ('1'..='9').contains(&ch) { if self.u { return Err("Invalid class escape".into()); } }
        self.char_escape(true).map(Ok)
    }
    fn vclass(&mut self) -> R<(Ranges, Vec<Vec<u32>>)> {
        type S = (Ranges, Vec<Vec<u32>>);
        let mut acc: S = (vec![], vec![]);
        let (mut op, mut n) = (' ', 0);
        loop {
            if self.i >= self.s.len() { return Err("Unterminated character class".into()); }
            if self.eat(']') { return Ok((norm(acc.0), acc.1)); }
            let mut joint = false;
            for (t, o) in [("&&", '&'), ("--", '-')] {
                if self.looking(t) { if n == 0 || (op != ' ' && op != o) || (op == ' ' && n > 1) { return Err("Invalid set operation in character class".into()); } op = o; self.i += 2; joint = true; }
            }
            if op != ' ' && !joint { return Err("Invalid set operation in character class".into()); }
            let item: S = if self.eat('[') {
                let neg = self.eat('^');
                let (r, s) = self.vclass()?;
                if neg { if !s.is_empty() { return Err("Negated character class may contain strings".into()); } let r = if self.ic { fold_set(r, true) } else { r }; (invert(&r), vec![]) } else { (r, s) }
            } else if self.looking("\\q{") {
                self.i += 3;
                let (mut all, mut cur) = (vec![], vec![]);
                loop {
                    if self.eat('}') { all.push(cur); break; }
                    if self.eat('|') { all.push(std::mem::take(&mut cur)); continue; }
                    cur.push(self.vchar()?);
                }
                (norm(all.iter().filter(|x| x.len() == 1).map(|x| (x[0], x[0])).collect()), all.into_iter().filter(|x| x.len() != 1).collect())
            } else if self.is('\\') && char::from_u32(self.at(1)).is_some_and(|c| "dDwWsSpP".contains(c)) {
                let ch = char::from_u32(self.at(1)).unwrap_or(' ');
                self.i += 2;
                (self.shorthand(ch)?.unwrap_or_default(), vec![])
            } else {
                let a = self.vchar()?;
                if op == ' ' && self.is('-') && self.at(1) != '-' as u32 { self.i += 1; let b = self.vchar()?; if a > b { return Err("Range out of order in character class".into()); } (vec![(a, b)], vec![]) } else { (vec![(a, a)], vec![]) }
            };
            n += 1;
            let item = if self.ic { (fold_set(item.0, true), item.1) } else { item };
            match op {
                '&' if n > 1 => { acc.0 = both(&norm(acc.0), &norm(item.0)); acc.1.retain(|s| item.1.contains(s)); }
                '-' if n > 1 => { acc.0 = minus(&norm(acc.0), &norm(item.0)); acc.1.retain(|s| !item.1.contains(s)); }
                _ => { acc.0.extend(item.0); acc.1.extend(item.1); }
            }
        }
    }
    fn vchar(&mut self) -> R<u32> {
        let c = self.at(0);
        let Some(ch) = char::from_u32(c) else { if c == u32::MAX { return Err("Unterminated character class".into()); } self.i += 1; return Ok(c) };
        if "()[]{}/-|".contains(ch) { return Err("Invalid character in character class".into()); }
        if "&!#$%*+,.:;<=>?@^`~".contains(ch) && self.at(1) == c { return Err("Invalid set operation in character class".into()); }
        self.i += 1;
        if ch != '\\' { return Ok(c); }
        let e = char::from_u32(self.at(0)).ok_or("\\ at end of pattern")?;
        self.i += 1;
        if e == 'b' { return Ok(8); }
        if "&-!#%,:;<=>@`~".contains(e) { return Ok(e as u32); }
        if ('1'..='9').contains(&e) { return Err("Invalid class escape".into()); }
        self.char_escape(true)
    }
}

impl Prog {
    pub fn new(src: &Flat, flags: &str) -> R<Prog> {
        let mut seen = String::new();
        for c in flags.chars() { if !"dgimsuvy".contains(c) || seen.contains(c) { return Err("Invalid flags".into()); } seen.push(c); }
        let has = |c| flags.contains(c);
        if has('u') && has('v') { return Err("Invalid flags".into()); }
        let u = has('u') || has('v');
        let mut s = vec![];
        let mut i = 0;
        while i < src.len() { if u { let (c, n) = src.point(i); s.push(c); i += n; } else { s.push(src.at(i) as u32); i += 1; } }
        // Count the groups first: \2 only refers back if there is a second group.
        let (mut total, mut named, mut class, mut k) = (0, false, false, 0);
        while k < s.len() {
            match char::from_u32(s[k]).unwrap_or(' ') { '\\' => k += 1, '[' => class = true, ']' => class = false, '(' if !class => { let g = |j: usize| s.get(k + j).and_then(|c| char::from_u32(*c)); if g(1) != Some('?') { total += 1; } else if g(2) == Some('<') && g(3) != Some('=') && g(3) != Some('!') { total += 1; named = true; } } _ => {} }
            k += 1;
        }
        let mut out = Prog { unicode: u, ..Prog::default() };
        let mut p = P { s, i: 0, u, v: has('v'), ic: has('i'), ml: has('m'), dot: has('s'), named, caps: 0, total, names: vec![], alt: vec![vec![]], out: &mut out, depth: 0, later: false };
        let n = p.alt()?;
        if p.i < p.s.len() { return Err("Unmatched ')'".into()); }
        let names = std::mem::take(&mut p.names);
        let caps = p.caps;
        for (n, i) in std::mem::take(&mut out.names) {
            let v: Vec<u32> = names.iter().filter(|x| x.0 == n).map(|x| x.1).collect();
            if v.is_empty() { return Err("Invalid named capture referenced".into()); }
            out.backs[i as usize] = v;
        }
        out.names = names;
        out.groups = caps + 1;
        out.ops.push(Op::Save(0));
        out.emit(&n, false);
        out.ops.push(Op::Save(1));
        out.ops.push(Op::Done);
        out.first = out.starts(&n);
        Ok(out)
    }
    /// Which plain characters a match can begin with, so the search can skip ahead.
    fn starts(&self, n: &N) -> Option<Box<[bool; 128]>> {
        match n {
            N::Char(c, false) if *c < 128 => { let mut b = Box::new([false; 128]); b[*c as usize] = true; Some(b) }
            N::Set(i) if self.sets[*i].r.last().is_none_or(|r| r.1 < 128) => { let mut b = Box::new([false; 128]); for c in 0..128 { b[c] = self.sets[*i].ascii >> c & 1 == 1; } Some(b) }
            N::Cap(n, _) => self.starts(n),
            N::Cat(v) => self.starts(&v[0]),
            N::Rep(n, min, ..) if *min > 0 => self.starts(n),
            N::Alt(v) => { let mut b = Box::new([false; 128]); for x in v { let y = self.starts(x)?; for c in 0..128 { b[c] |= y[c]; } } Some(b) }
            _ => None,
        }
    }
    fn at(&self) -> u32 { self.ops.len() as u32 }
    fn emit(&mut self, n: &N, back: bool) {
        match n {
            N::Empty => {}
            N::Char(c, i) => self.ops.push(if *i { Op::CharI(*c) } else { Op::Char(*c) }),
            N::Set(i) => self.ops.push(Op::Set(*i as u32)),
            N::Line(a, b) => self.ops.push(Op::Line(*a, *b)),
            N::Word(a, b) => self.ops.push(Op::Word(*a, *b)),
            N::Cap(n, i) => { self.ops.push(Op::Save(i * 2 + back as u32)); self.emit(n, back); self.ops.push(Op::Save(i * 2 + !back as u32)); }
            N::Back(v, i) => { let b = if v[0] == u32::MAX { v[1] } else { self.backs.push(v.clone()); self.backs.len() as u32 - 1 }; self.ops.push(Op::Back(b, *i)) }
            N::Look(n, neg, behind) => {
                let a = self.at();
                self.ops.push(Op::Pass);
                self.ops.push(Op::Behind(*behind));
                self.emit(n, *behind);
                self.ops.push(Op::Pass);
                self.ops[a as usize] = Op::Look(self.at(), *neg);
                self.ops.push(Op::Behind(back));
            }
            N::Cat(v) => { if back { v.iter().rev().for_each(|x| self.emit(x, back)) } else { v.iter().for_each(|x| self.emit(x, back)) } }
            N::Alt(v) => {
                let mut ends = vec![];
                for (i, x) in v.iter().enumerate() {
                    if i + 1 < v.len() { let s = self.at(); self.ops.push(Op::Pass); self.emit(x, back); ends.push(self.at()); self.ops.push(Op::Pass); self.ops[s as usize] = Op::Split(s + 1, self.at()); } else { self.emit(x, back); }
                }
                let e = self.at();
                for i in ends { self.ops[i as usize] = Op::Jmp(e); }
            }
            N::Rep(n, min, max, greedy, c0, c1) => {
                if *max == 0 { return; }
                if let (N::Set(i), false, false) = (&**n, back, self.unicode) { self.runs.push((*i as u32, *min, *max, *greedy)); self.ops.push(Op::Run(self.runs.len() as u32 - 1)); return; }
                let r = self.regs;
                self.regs += 2;
                let split = |a, b| if *greedy { Op::Split(a, b) } else { Op::Split(b, a) };
                if (*min, *max) == (0, 1) {
                    let s = self.at();
                    self.ops.push(Op::Pass);
                    self.ops.push(Op::Mark(r));
                    if c1 > c0 { self.ops.push(Op::Reset(c0 + 1, *c1)); }
                    self.emit(n, back);
                    self.ops.push(Op::Moved(r));
                    self.ops[s as usize] = split(s + 1, self.at());
                    return;
                }
                let counted = !(*min == 0 && *max == u32::MAX);
                if counted { self.ops.push(Op::Zero(r + 1)); }
                let s = self.at();
                let li = self.loops.len();
                if counted { self.loops.push(LoopInfo { reg: r + 1, min: *min, max: *max, greedy: *greedy, exit: 0 }); }
                self.ops.push(Op::Pass);
                self.ops.push(Op::Mark(r));
                if c1 > c0 { self.ops.push(Op::Reset(c0 + 1, *c1)); }
                self.emit(n, back);
                if counted { self.ops.push(Op::Inc(li as u32)); }
                else { self.ops.push(Op::Moved(r)); }
                self.ops.push(Op::Jmp(s));
                let e = self.at();
                if counted { self.loops[li].exit = e; self.ops[s as usize] = Op::Loop(li as u32); } else { self.ops[s as usize] = split(s + 1, e); }
            }
        }
    }
    #[inline]
    fn in_set(&self, i: u32, c: u32) -> bool { let s = &self.sets[i as usize]; if c < 128 { s.ascii >> c & 1 == 1 } else { has(&s.r, c) } }

    /// Search from `from`. Positions of each group as start, end pairs; `u32::MAX` for a group that took no part.
    pub fn run(&self, t: &Flat, from: usize, sticky: bool, budget: &mut u64) -> Result<Option<Vec<u32>>, ()> {
        let mut m = M { p: self, t, caps: vec![u32::MAX; self.groups as usize * 2], regs: vec![0; self.regs as usize], stack: vec![], budget };
        let mut i = from;
        while i <= t.len() {
            if let (Some(f), false) = (&self.first, sticky) {
                while i < t.len() && { let c = t.at(i); c > 127 || !f[c as usize] } { i += 1; }
                if i >= t.len() { return Ok(None); }
            }
            if m.go(0, i as u32)? { return Ok(Some(m.caps)); }
            if sticky { return Ok(None); }
            m.caps.fill(u32::MAX);
            i += 1;
        }
        Ok(None)
    }
}
#[derive(Debug, Clone, Copy)]
enum Bt { Go(u32, u32, bool), Cap(u32, u32), Reg(u32, u32), More(u32, u32, u32), Lazy(u32, u32, u32, u32), Wall }
struct M<'a> { p: &'a Prog, t: &'a Flat, caps: Vec<u32>, regs: Vec<u32>, stack: Vec<Bt>, budget: &'a mut u64 }
impl M<'_> {
    fn word(&self, i: i64, fold: bool) -> bool { i >= 0 && (i as usize) < self.t.len() && { let c = self.t.at(i as usize); (c < 128 && (c as u8 == b'_' || (c as u8).is_ascii_alphanumeric())) || (fold && (c == 0x17f || c == 0x212a)) } }
    fn cap(&mut self, i: u32, v: u32) { self.stack.push(Bt::Cap(i, self.caps[i as usize])); self.caps[i as usize] = v; }
    fn reg(&mut self, i: u32, v: u32) { self.stack.push(Bt::Reg(i, self.regs[i as usize])); self.regs[i as usize] = v; }
    fn step(&self, i: u32, back: bool) -> Option<(u32, u32)> {
        if back {
            if i == 0 { return None; }
            let c = self.t.at(i as usize - 1) as u32;
            if self.p.unicode && (0xDC00..0xE000).contains(&c) && i > 1 { let (p, n) = self.t.point(i as usize - 2); if n == 2 { return Some((p, i - 2)); } }
            return Some((c, i - 1));
        }
        if i as usize >= self.t.len() { return None; }
        if self.p.unicode { let (c, n) = self.t.point(i as usize); return Some((c, i + n as u32)); }
        Some((self.t.at(i as usize) as u32, i + 1))
    }
    fn go(&mut self, pc: u32, i: u32) -> Result<bool, ()> {
        let base = self.stack.len();
        let (mut pc, mut i, mut back) = (pc, i, false);
        // Look-arounds in progress: where they began, what follows, whether they must fail.
        let mut looks: Vec<(u32, u32, bool, usize)> = vec![];
        let p = self.p;
        loop {
            if *self.budget == 0 { return Err(()); }
            *self.budget -= 1;
            let mut ok = true;
            match p.ops[pc as usize] {
                Op::Char(c) => match self.step(i, back) { Some((x, j)) if x == c => i = j, _ => ok = false },
                Op::CharI(c) => match self.step(i, back) { Some((x, j)) if canon(x, p.unicode) == c => i = j, _ => ok = false },
                Op::Set(s) => match self.step(i, back) { Some((x, j)) if p.in_set(s, x) => i = j, _ => ok = false },
                Op::Run(r) => {
                    let (s, min, max, greedy) = p.runs[r as usize];
                    let end = self.t.len() as u32;
                    let most = if greedy { max } else { min };
                    let mut j = i;
                    while j < end && j - i < most && p.in_set(s, self.t.at(j as usize) as u32) { j += 1; }
                    if j - i < min { ok = false; } else {
                        if greedy { if j > i + min { self.stack.push(Bt::More(pc + 1, i + min, j - 1)); } } else if max > min { self.stack.push(Bt::Lazy(pc + 1, s, j, max - min)); }
                        i = j;
                    }
                }
                Op::Line(start, ml) => {
                    let nl = |c: u16| matches!(c, 10 | 13 | 0x2028 | 0x2029);
                    ok = if start { i == 0 || (ml && nl(self.t.at(i as usize - 1))) } else { i as usize == self.t.len() || (ml && nl(self.t.at(i as usize))) };
                }
                Op::Word(neg, f) => ok = (self.word(i as i64 - 1, f) != self.word(i as i64, f)) != neg,
                Op::Split(a, b) => { self.stack.push(Bt::Go(b, i, back)); pc = a; continue; }
                Op::Jmp(a) => { pc = a; continue; }
                Op::Save(n) => { self.cap(n, i); }
                Op::Reset(a, b) => for c in a * 2..b * 2 + 2 { if self.caps[c as usize] != u32::MAX { self.cap(c, u32::MAX); } },
                Op::Back(b, ic) => {
                    let g = p.backs[b as usize].iter().map(|&g| (self.caps[g as usize * 2], self.caps[g as usize * 2 + 1])).find(|x| x.0 != u32::MAX && x.1 != u32::MAX);
                    if let Some((s, e)) = g {
                        let n = e - s;
                        let f = |c: u16| if ic { canon(c as u32, p.unicode) } else { c as u32 };
                        if back { if i >= n && (0..n).all(|k| f(self.t.at((s + k) as usize)) == f(self.t.at((i - n + k) as usize))) { i -= n } else { ok = false } }
                        else if (i + n) as usize <= self.t.len() && (0..n).all(|k| f(self.t.at((s + k) as usize)) == f(self.t.at((i + k) as usize))) { i += n } else { ok = false }
                    }
                }
                Op::Behind(b) => back = b,
                Op::Look(end, neg) => { looks.push((i, end, neg, self.stack.len())); self.stack.push(Bt::Wall); }
                Op::Pass => {
                    // The inside of a look-around matched.
                    let Some((s, end, neg, h)) = looks.pop() else { return Ok(false) };
                    if neg { self.undo(h); ok = false; } else {
                        // Keep the captures, forget the other ways it could have matched.
                        let mut w = h;
                        for k in h..self.stack.len() { if matches!(self.stack[k], Bt::Cap(..) | Bt::Reg(..)) { self.stack[w] = self.stack[k]; w += 1; } }
                        self.stack.truncate(w);
                        i = s;
                        pc = end;
                        continue;
                    }
                }
                Op::Mark(r) => self.reg(r, i),
                Op::Moved(r) => ok = self.regs[r as usize] != i,
                Op::Zero(r) => self.reg(r, 0),
                Op::Loop(l) => {
                    let l = &p.loops[l as usize];
                    let n = self.regs[l.reg as usize];
                    if n >= l.min { if n >= l.max { pc = l.exit; continue; } let (a, b) = if l.greedy { (pc + 1, l.exit) } else { (l.exit, pc + 1) }; self.stack.push(Bt::Go(b, i, back)); pc = a; continue; }
                }
                Op::Inc(l) => { let l = &p.loops[l as usize]; let n = self.regs[l.reg as usize]; if n >= l.min && self.regs[l.reg as usize - 1] == i { ok = false; } else { let r = l.reg; self.reg(r, n + 1); } }
                Op::Done => { self.stack.truncate(base); return Ok(true); }
            }
            if ok { pc += 1; continue; }
            loop {
                if self.stack.len() == base { return Ok(false); }
                match self.stack.pop() {
                    None => return Ok(false),
                    Some(Bt::Go(a, b, c)) => { pc = a; i = b; back = c; break; }
                    Some(Bt::Cap(a, b)) => self.caps[a as usize] = b,
                    Some(Bt::Reg(a, b)) => self.regs[a as usize] = b,
                    Some(Bt::More(a, min, j)) => { if j > min { self.stack.push(Bt::More(a, min, j - 1)); } pc = a; i = j; back = false; break; }
                    Some(Bt::Lazy(a, s, j, left)) => { if left > 0 && (j as usize) < self.t.len() && p.in_set(s, self.t.at(j as usize) as u32) { self.stack.push(Bt::Lazy(a, s, j + 1, left - 1)); pc = a; i = j + 1; back = false; break; } }
                    Some(Bt::Wall) => { let Some((s, end, neg, _)) = looks.pop() else { return Ok(false) }; if neg { i = s; pc = end; break; } }
                }
                *self.budget = self.budget.saturating_sub(1);
            }
        }
    }
    fn undo(&mut self, to: usize) {
        while self.stack.len() > to { match self.stack.pop() { Some(Bt::Cap(a, b)) => self.caps[a as usize] = b, Some(Bt::Reg(a, b)) => self.regs[a as usize] = b, _ => {} } }
    }
}
