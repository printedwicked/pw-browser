//! Stage 2a: CSS text -> rules.
//!
//! Handles style rules, selector lists, `!important`, comments and `@media` (width and screen/print
//! tests against the viewport). Other at-rules are skipped whole.

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    /// `[name]` or `[name=value]`
    pub attrs: Vec<(String, Option<String>)>,
    pub pseudo: Vec<Pseudo>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pseudo {
    Root,
    FirstChild,
    LastChild,
    FirstOfType,
    LastOfType,
    OnlyChild,
    Empty,
    Link,
    /// `:nth-child(an+b)`
    NthChild(i32, i32),
    NthLastChild(i32, i32),
    NthOfType(i32, i32),
    Not(Vec<Selector>),
    Is(Vec<Selector>),
    /// The same, adding nothing to how much a rule counts.
    Where(Vec<Selector>),
    /// `~=`, `|=`, `^=`, `$=`, `*=`: (operator, name, value)
    Attr(u8, String, String),
    /// Something near it, seen from the element: `:has(> img)`.
    Has(Vec<Selector>),
    /// The element a `:has()` starts from.
    Scope,
    Checked,
    Disabled,
    Enabled,
    /// A custom element is defined once a script has said what it does.
    Defined,
    /// The boxes a style sheet may add at the start and end of an element.
    Before,
    After,
    /// `:hover`, `::selection` and anything else this engine does not act on: never matches.
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Combinator {
    Descendant,
    Child,
    NextSibling,
    LaterSibling,
}

/// A complex selector, stored right to left: `parts[0]` is the element itself, and each later
/// entry says how the next compound relates to the one before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    pub subject: Compound,
    pub ancestors: Vec<(Combinator, Compound)>,
}

impl Selector {
    /// (ids, classes+attributes+pseudo-classes, tags)
    pub fn specificity(&self) -> (u32, u32, u32) {
        let mut s = (0, 0, 0);
        for c in std::iter::once(&self.subject).chain(self.ancestors.iter().map(|(_, c)| c)) {
            s.0 += c.id.is_some() as u32;
            s.1 += (c.classes.len() + c.attrs.len()) as u32;
            for p in &c.pseudo {
                // `:is()` and `:not()` count as the best of what's inside, `:where()` as nothing.
                let t = match p {
                    Pseudo::Where(_) | Pseudo::Scope => (0, 0, 0),
                    Pseudo::Is(l) | Pseudo::Not(l) | Pseudo::Has(l) => l.iter().map(|x| x.specificity()).max().unwrap_or_default(),
                    _ => (0, 1, 0),
                };
                s = (s.0 + t.0, s.1 + t.1, s.2 + t.2);
            }
            s.2 += c.tag.is_some() as u32;
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Debug, Clone)]
pub struct Rule {
    /// Later layers win over earlier ones, and what's in none wins over all.
    pub layer: u32,
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// `@property`: the value before anything sets it, and those that aren't handed down.
    pub initial: Vec<(String, String)>,
    pub alone: std::collections::HashSet<String>,
}

/// A sheet while it's being read.
#[derive(Default)]
struct Build {
    sheet: Stylesheet,
    /// Every layer in the order they're first named, each by its full path; and the one being read.
    layers: Vec<Vec<String>>,
    layer: Vec<String>,
}

impl Build {
    /// Name a layer, and those it's inside.
    fn name(&mut self, path: Vec<String>) -> u32 {
        for n in 1..=path.len() {
            if !self.layers.iter().any(|l| l[..] == path[..n]) {
                self.layers.push(path[..n].to_vec());
            }
        }
        self.layers.iter().position(|l| *l == path).map_or(u32::MAX, |i| i as u32)
    }

    fn inside(&mut self, name: &str, body: &str, vp: Viewport) {
        let was = self.layer.clone();
        let name = if name.is_empty() { format!("({})", self.layers.len()) } else { name.to_string() };
        self.layer.extend(name.split('.').map(|n| n.trim().to_string()));
        self.name(self.layer.clone());
        parse_rules(body, vp, self);
        self.layer = was;
    }

    fn done(mut self) -> Stylesheet {
        // A layer's place: where each part of its path was first named, and what's directly in it after what's in layers inside it.
        let place = |path: &[String]| -> Vec<usize> { (1..=path.len()).map(|n| self.layers.iter().position(|l| l[..] == path[..n]).unwrap_or(0)).chain([usize::MAX]).collect() };
        let places: Vec<Vec<usize>> = self.layers.iter().map(|l| place(l)).collect();
        let ranks: Vec<u32> = places.iter().map(|p| places.iter().filter(|q| *q < p).count() as u32).collect();
        for r in &mut self.sheet.rules {
            r.layer = ranks.get(r.layer as usize).copied().unwrap_or(ranks.len() as u32);
        }
        self.sheet
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

pub fn parse(css: &str, viewport: Viewport) -> Stylesheet {
    let clean = strip_comments(css);
    let mut b = Build::default();
    parse_rules(&clean, viewport, &mut b);
    b.done()
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = match rest[i + 2..].find("*/") {
            Some(j) => &rest[i + 2 + j + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Index of the `}` that closes a block whose `{` has just been consumed. Quotes are respected.
fn block_end(s: &str) -> usize {
    let (mut depth, mut quote) = (1usize, 0u8);
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            c if quote != 0 => {
                if c == quote {
                    quote = 0
                }
            }
            b'"' | b'\'' => quote = b[i],
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    s.len()
}

fn parse_rules(mut s: &str, vp: Viewport, out: &mut Build) {
    loop {
        s = s.trim_start();
        if s.is_empty() {
            return;
        }
        let brace = s.find('{');
        if s.starts_with('@') {
            let semi = s.find(';');
            // `@import x;` and `@charset` end at a semicolon and have no block.
            if let Some(sc) = semi {
                if brace.map_or(true, |b| sc < b) {
                    // `@layer base, utilities;` only says which comes first.
                    for name in s[..sc].strip_prefix("@layer").into_iter().flat_map(|l| l.split(',')) {
                        let path = out.layer.iter().cloned().chain(name.split('.').map(|n| n.trim().to_string())).collect();
                        out.name(path);
                    }
                    s = &s[sc + 1..];
                    continue;
                }
            }
            let Some(b) = brace else { return };
            let prelude = s[1..b].trim();
            let body = &s[b + 1..];
            let end = block_end(body);
            if let Some(query) = prelude.strip_prefix("media") {
                if media_matches(query, vp) {
                    parse_rules(&body[..end], vp, out);
                }
            }
            if prelude.strip_prefix("supports").is_some_and(supported) {
                parse_rules(&body[..end], vp, out);
            } else if let Some(name) = prelude.strip_prefix("layer") {
                out.inside(name.trim(), &body[..end], vp);
            } else if let Some(name) = prelude.strip_prefix("property") {
                let d = parse_declarations(&body[..end]);
                let get = |k: &str| d.iter().find(|d| d.name == k).map(|d| d.value.as_str());
                if get("inherits") == Some("false") {
                    out.sheet.alone.insert(name.trim().to_string());
                }
                if let Some(v) = get("initial-value") {
                    out.sheet.initial.push((name.trim().to_string(), v.to_string()));
                }
            }
            s = &body[(end + 1).min(body.len())..];
            continue;
        }
        let Some(b) = brace else { return };
        let prelude = &s[..b];
        let body = &s[b + 1..];
        let end = block_end(body);
        let selectors: Vec<Selector> = split_top(prelude, ',').iter().filter_map(|x| parse_selector(x)).collect();
        let block = &body[..end];
        let declarations = if block.contains('{') { nested(block, prelude, vp, out) } else { parse_declarations(block) };
        if !selectors.is_empty() && !declarations.is_empty() {
            let layer = if out.layer.is_empty() { u32::MAX } else { out.name(out.layer.clone()) };
            out.sheet.rules.push(Rule { layer, selectors, declarations });
        }
        s = &body[(end + 1).min(body.len())..];
    }
}

/// A block with rules inside it (CSS nesting). Pushes the inner rules with their parent written in and returns the
/// block's own declarations.
fn nested(block: &str, parent: &str, vp: Viewport, out: &mut Build) -> Vec<Declaration> {
    let (mut own, mut rest) = (String::new(), block);
    while let Some(b) = rest.find('{') {
        let start = rest[..b].rfind(';').map_or(0, |i| i + 1);
        own.push_str(&rest[..start]);
        let head = rest[start..b].trim();
        let body = &rest[b + 1..];
        let end = block_end(body);
        if head.starts_with('@') {
            if head.strip_prefix("@media").map_or(false, |q| media_matches(q, vp)) || head.strip_prefix("@supports").is_some_and(supported) {
                parse_rules(&format!("{parent} {{ {} }}", &body[..end]), vp, out);
            }
        } else {
            for p in split_top(parent, ',') {
                let sel: Vec<String> =
                    split_top(head, ',').iter().map(|h| if h.contains('&') { h.replace('&', &p) } else { format!("{p} {h}") }).collect();
                parse_rules(&format!("{} {{ {} }}", sel.join(","), &body[..end]), vp, out);
            }
        }
        rest = &body[(end + 1).min(body.len())..];
    }
    own.push_str(rest);
    parse_declarations(&own)
}

/// `@supports`: only what's known to be missing here is answered no.
fn supported(q: &str) -> bool {
    let q = q.trim();
    let terms = |word: &str| -> Option<Vec<String>> {
        let (mut depth, mut from, mut out) = (0, 0, vec![]);
        for (i, c) in q.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ' ' if depth == 0 && q[i..].to_ascii_lowercase().starts_with(word) => {
                    out.push(q[from..i].to_string());
                    from = i + word.len();
                }
                _ => {}
            }
        }
        (from > 0).then(|| { out.push(q.get(from..).unwrap_or("").to_string()); out })
    };
    if let Some(t) = terms(" or ") {
        return t.iter().any(|t| supported(t));
    }
    if let Some(t) = terms(" and ") {
        return t.iter().all(|t| supported(t));
    }
    if let Some(t) = q.strip_prefix("not") {
        return !supported(t);
    }
    match q.strip_prefix('(').filter(|_| close_paren(q, 0) == q.len()).and_then(|t| t.strip_suffix(')')) {
        Some(t) if t.trim_start().starts_with('(') || t.trim_start().starts_with("not") => supported(t),
        Some(t) => !["-moz-", "-ms-", "-webkit-hyphens", "margin-trim", "rgb(from", "-apple-", "hanging-punctuation"].iter().any(|x| t.contains(x)),
        None => true,
    }
}

/// `odd`, `even`, `3`, `2n+1`, `-n+3` -> (a, b)
fn nth(text: &str) -> Option<(i32, i32)> {
    let t: String = text.to_ascii_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    match t.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    match t.split_once('n') {
        None => Some((0, t.parse().ok()?)),
        Some((a, b)) => {
            let a = match a {
                "" | "+" => 1,
                "-" => -1,
                _ => a.parse().ok()?,
            };
            Some((a, if b.is_empty() { 0 } else { b.trim_start_matches('+').parse().ok()? }))
        }
    }
}

/// Index just past the `)` that closes the `(` at `open`.
pub fn close_paren(s: &str, open: usize) -> usize {
    let mut depth = 0;
    for (i, c) in s[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return open + i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// Split on `sep`, ignoring separators inside parentheses, brackets or quotes.
pub fn split_top(s: &str, sep: char) -> Vec<String> {
    let (mut depth, mut quote, mut cur, mut out) = (0i32, None::<char>, String::new(), vec![]);
    for c in s.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => {}
            },
        }
        if c == sep && depth == 0 && quote.is_none() {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out.into_iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

pub fn parse_declarations(body: &str) -> Vec<Declaration> {
    let mut out = vec![];
    for part in split_top(body, ';') {
        let Some(colon) = part.find(':') else { continue };
        let name = part[..colon].trim();
        let mut value = part[colon + 1..].trim();
        if name.is_empty() || value.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '{') {
            continue;
        }
        let lower = value.to_ascii_lowercase();
        let important = lower.ends_with("!important") || lower.ends_with("! important");
        if important {
            value = value[..value.rfind('!').unwrap()].trim();
        }
        // Custom properties keep their case; everything else is lowercased by name.
        let name = if name.starts_with("--") { name.to_string() } else { name.to_ascii_lowercase() };
        out.push(Declaration { name, value: value.to_string(), important });
    }
    out
}

fn media_matches(query: &str, vp: Viewport) -> bool {
    // A comma means "or".
    split_top(&query.to_ascii_lowercase(), ',').iter().any(|q| condition(q, vp))
}

/// `screen and (min-width: 40em)`, `not ((hover) or (width < 30em))`.
fn condition(q: &str, vp: Viewport) -> bool {
    let q = q.trim();
    // Words outside any brackets.
    let cut = |word: &str| -> Vec<String> {
        let (mut depth, mut out, mut cur) = (0, vec![], String::new());
        for w in q.split_whitespace() {
            if depth == 0 && w == word {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            depth += w.matches('(').count() as i32 - w.matches(')').count() as i32;
            cur.push_str(w);
            cur.push(' ');
        }
        out.push(cur);
        out
    };
    let any = cut("or");
    if any.len() > 1 {
        return any.iter().any(|t| condition(t, vp));
    }
    // `not` takes in all that follows it.
    if let Some(rest) = q.strip_prefix("not ").or_else(|| q.strip_prefix("not").filter(|r| r.starts_with('('))) {
        return !condition(rest, vp);
    }
    let all = cut("and");
    if all.len() > 1 {
        return all.iter().all(|t| condition(t, vp));
    }
    let q = q.strip_prefix("only ").unwrap_or(q).trim();
    let Some(inner) = q.strip_prefix('(').and_then(|t| t.strip_suffix(')')).map(str::trim) else {
        return matches!(q, "all" | "screen" | "");
    };
    if inner.starts_with('(') || inner.starts_with("not") {
        return condition(inner, vp);
    }
    if inner.contains(['<', '>', '=']) {
        return in_range(inner, vp);
    }
    let (name, value) = inner.split_once(':').map_or((inner, ""), |(a, b)| (a.trim(), b.trim()));
    let px = crate::length::resolve(&value.replace("rem", "em"), 16.0, None, vp);
    let ratio = || value.split_once('/').map_or_else(|| value.parse().ok(), |(a, b)| Some(a.trim().parse::<f32>().ok()? / b.trim().parse::<f32>().ok()?));
    let shape = vp.width / vp.height.max(1.0);
    match (name, px) {
        ("min-width" | "min-device-width", Some(v)) => vp.width >= v,
        ("max-width" | "max-device-width", Some(v)) => vp.width <= v,
        ("min-height" | "min-device-height", Some(v)) => vp.height >= v,
        ("max-height" | "max-device-height", Some(v)) => vp.height <= v,
        ("min-aspect-ratio", _) => ratio().is_some_and(|r| shape >= r),
        ("max-aspect-ratio", _) => ratio().is_some_and(|r| shape <= r),
        ("orientation", _) => (value == "landscape") == (vp.width >= vp.height),
        ("prefers-color-scheme", _) => value == "light",
        ("prefers-reduced-motion" | "prefers-contrast" | "prefers-reduced-transparency", _) => value == "no-preference",
        ("hover" | "any-hover", _) => matches!(value, "hover" | ""),
        ("pointer" | "any-pointer", _) => matches!(value, "fine" | ""),
        ("scripting", _) => value == "enabled",
        ("update", _) => value == "fast",
        ("display-mode", _) => value == "browser",
        ("forced-colors" | "inverted-colors", _) => value == "none",
        ("color" | "width" | "height", _) => value.is_empty(),
        ("max-resolution", _) => value.trim_end_matches("dppx").trim_end_matches('x').parse::<f32>().is_ok_and(|v| v >= 1.0),
        _ => false,
    }
}

/// `width >= 48rem`, or `30em < width <= 60em`.
fn in_range(q: &str, vp: Viewport) -> bool {
    let (mut sides, mut signs, mut cur) = (vec![], vec![], String::new());
    for c in q.chars() {
        match c {
            '<' | '>' => {
                sides.push(std::mem::take(&mut cur));
                signs.push(c.to_string());
            }
            '=' if cur.is_empty() && !signs.is_empty() => signs.last_mut().unwrap().push('='),
            _ => cur.push(c),
        }
    }
    sides.push(cur);
    let value = |t: &str| match t.trim() {
        "width" => Some(vp.width),
        "height" => Some(vp.height),
        // Here `rem` is always the browser's own size.
        t => crate::length::resolve(&t.replace("rem", "em"), 16.0, None, vp),
    };
    let v: Option<Vec<f32>> = sides.iter().map(|s| value(s)).collect();
    v.is_some_and(|v| signs.iter().enumerate().all(|(i, s)| match s.as_str() {
        "<" => v[i] < v[i + 1],
        "<=" => v[i] <= v[i + 1],
        ">" => v[i] > v[i + 1],
        _ => v[i] >= v[i + 1],
    }))
}

/// `12px`, `1.5em`, `2rem`, `0` -> pixels. `em` is relative to `font_px`; `rem` to 16.
pub fn length_px(value: &str, font_px: f32) -> Option<f32> {
    let v = value.trim().to_ascii_lowercase();
    let split = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(v.len());
    let n: f32 = v[..split].parse().ok()?;
    match &v[split..] {
        "px" => Some(n),
        "" if n == 0.0 => Some(0.0),
        "em" => Some(n * font_px),
        "rem" => Some(n * 16.0),
        "pt" => Some(n * 96.0 / 72.0),
        _ => None,
    }
}

/// A selector list, or nothing if any part of it can't be read.
pub fn selectors(text: &str) -> Option<Vec<Selector>> {
    split_top(text, ',').iter().map(|s| parse_selector(s)).collect()
}

/// Does a media query hold at this size?
pub fn media(query: &str, vp: Viewport) -> bool {
    media_matches(query, vp)
}

fn parse_selector(text: &str) -> Option<Selector> {
    // Tokenise into compounds and the combinators between them, left to right.
    let mut parts: Vec<(Combinator, Compound)> = vec![];
    let mut pending = Combinator::Descendant;
    let mut cur = String::new();
    let mut depth = 0;
    let flush = |cur: &mut String, pending: &mut Combinator, parts: &mut Vec<(Combinator, Compound)>| -> Option<()> {
        if !cur.is_empty() {
            parts.push((*pending, parse_compound(cur)?));
            cur.clear();
            *pending = Combinator::Descendant;
        }
        Some(())
    };
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            // What follows a backslash is part of a name; a code (`\32 `) takes the space after it along.
            cur.push(c);
            let mut n = 0;
            while n < 6 && chars.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                cur.extend(chars.next());
                n += 1;
            }
            if n == 0 || chars.peek() == Some(&' ') {
                cur.extend(chars.next());
            }
            continue;
        }
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (c.is_whitespace() || matches!(c, '>' | '+' | '~')) {
            flush(&mut cur, &mut pending, &mut parts)?;
            match c {
                '>' => pending = Combinator::Child,
                '+' => pending = Combinator::NextSibling,
                '~' => pending = Combinator::LaterSibling,
                _ => {}
            }
        } else {
            cur.push(c);
        }
    }
    flush(&mut cur, &mut pending, &mut parts)?;
    // Reverse: the last compound is the subject; each combinator moves to the compound on its left.
    let (mut link, subject) = parts.pop()?;
    let mut ancestors = vec![];
    while let Some((next_link, compound)) = parts.pop() {
        ancestors.push((link, compound));
        link = next_link;
    }
    Some(Selector { subject, ancestors })
}

/// What stands in a `:has()`: a selector tied to the element it is asked of.
fn near(text: &str) -> Option<Selector> {
    let t = text.trim();
    let (link, rest) = match t.as_bytes().first()? {
        b'>' => (Combinator::Child, &t[1..]),
        b'+' => (Combinator::NextSibling, &t[1..]),
        b'~' => (Combinator::LaterSibling, &t[1..]),
        _ => (Combinator::Descendant, t),
    };
    let mut s = parse_selector(rest)?;
    s.ancestors.push((link, Compound { pseudo: vec![Pseudo::Scope], ..Compound::default() }));
    Some(s)
}

/// A sheet with whatever it left open closed, so that one with a brace missing can't swallow the sheets after it.
pub fn closed(text: &str) -> String {
    let (mut open, mut quote, mut out) = (0usize, None, String::with_capacity(text.len() + 4));
    let mut c = text.chars().peekable();
    while let Some(ch) = c.next() {
        match (quote, ch) {
            (_, '\\') => {
                out.push(ch);
                out.extend(c.next());
                continue;
            }
            (None, '/') if c.peek() == Some(&'*') => {
                let mut last = c.next();
                while let Some(x) = c.next() {
                    if last == Some('*') && x == '/' { break; }
                    last = Some(x);
                }
                out.push(' ');
                continue;
            }
            (None, '"' | '\'') => quote = Some(ch),
            // A line's end closes a string that was never closed.
            (Some(q), _) if ch == q || ch == '\n' => quote = None,
            (None, '{') => open += 1,
            (None, '}') if open == 0 => continue,
            (None, '}') => open -= 1,
            _ => {}
        }
        out.push(ch);
    }
    out.extend(quote);
    out.push_str(&"}".repeat(open));
    out
}

/// A name with its backslashes worked out.
pub fn plain(name: &str) -> String {
    let mut out = String::new();
    let mut parts = name.split('\\');
    out.push_str(parts.next().unwrap_or(""));
    let mut raw = false;
    for p in parts {
        if raw || p.is_empty() {
            // A backslash after a backslash is a backslash.
            if raw { out.push_str(p); raw = false; } else { out.push('\\'); raw = true; }
            continue;
        }
        let n = p.bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
        if n > 0 {
            out.push(u32::from_str_radix(&p[..n], 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
        }
        out.push_str(p[n..].strip_prefix(' ').filter(|_| n > 0).unwrap_or(&p[n..]));
    }
    out
}

fn parse_compound(text: &str) -> Option<Compound> {
    let mut c = Compound::default();
    let b = text.as_bytes();
    let mut i = 0;
    let ident_end = |from: usize| -> usize {
        let mut j = from;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b'_' || b[j] == b'\\' || b[j] >= 0x80) {
            if b[j] == b'\\' {
                let n = b[j + 1..].iter().take(6).take_while(|c| c.is_ascii_hexdigit()).count();
                j += 1 + n.max(1) + (n > 0 && b.get(j + 1 + n) == Some(&b' ')) as usize;
            } else {
                j += 1;
            }
        }
        let mut j = j.min(b.len());
        while !text.is_char_boundary(j) {
            j += 1;
        }
        j
    };
    while i < b.len() {
        match b[i] {
            b'*' => i += 1,
            b'#' => {
                let e = ident_end(i + 1);
                c.id = Some(plain(&text[i + 1..e]));
                i = e;
            }
            b'.' => {
                let e = ident_end(i + 1);
                c.classes.push(plain(&text[i + 1..e]));
                i = e;
            }
            b'[' => {
                let e = text[i..].find(']')? + i;
                let inner = &text[i + 1..e];
                match inner.split_once('=') {
                    Some((k, v)) if k.ends_with(|ch| matches!(ch, '~' | '|' | '^' | '$' | '*')) => c.pseudo.push(Pseudo::Attr(
                        k.as_bytes()[k.len() - 1],
                        k[..k.len() - 1].trim().to_ascii_lowercase(),
                        v.trim().trim_matches(|q| q == '"' || q == '\'').to_string(),
                    )),
                    Some((k, v)) => c.attrs.push((k.trim().to_ascii_lowercase(), Some(v.trim().trim_matches(|q| q == '"' || q == '\'').to_string()))),
                    None => c.attrs.push((inner.trim().to_ascii_lowercase(), None)),
                }
                i = e + 1;
            }
            b':' => {
                let start = if b.get(i + 1) == Some(&b':') { i + 2 } else { i + 1 };
                let mut e = ident_end(start);
                let name = text[start..e].to_ascii_lowercase();
                let mut arg = "";
                if b.get(e) == Some(&b'(') {
                    let close = close_paren(text, e);
                    arg = text[e + 1..close].trim_end_matches(')');
                    if text[e + 1..close].matches(')').count() > 1 {
                        arg = &text[e + 1..close - 1];
                    }
                    e = close;
                }
                let list = || split_top(arg, ',').iter().filter_map(|x| parse_selector(x)).collect::<Vec<_>>();
                c.pseudo.push(match (start - i, name.as_str()) {
                    (1, "root") => Pseudo::Root,
                    (1, "first-child") => Pseudo::FirstChild,
                    (1, "last-child") => Pseudo::LastChild,
                    (1, "first-of-type") => Pseudo::FirstOfType,
                    (1, "last-of-type") => Pseudo::LastOfType,
                    (1, "only-child") => Pseudo::OnlyChild,
                    (1, "empty") => Pseudo::Empty,
                    (1, "link") | (1, "any-link") => Pseudo::Link,
                    (1, "nth-child") => nth(arg).map_or(Pseudo::Never, |(a, b)| Pseudo::NthChild(a, b)),
                    (1, "nth-last-child") => nth(arg).map_or(Pseudo::Never, |(a, b)| Pseudo::NthLastChild(a, b)),
                    (1, "nth-of-type") => nth(arg).map_or(Pseudo::Never, |(a, b)| Pseudo::NthOfType(a, b)),
                    (1, "not") => Pseudo::Not(list()),
                    (1, "is" | "-webkit-any" | "matches") => Pseudo::Is(list()),
                    (1, "where") => Pseudo::Where(list()),
                    (1, "has") => Pseudo::Has(split_top(arg, ',').iter().filter_map(|x| near(x)).collect()),
                    (1, "checked") => Pseudo::Checked,
                    (1, "disabled") => Pseudo::Disabled,
                    (1, "enabled") => Pseudo::Enabled,
                    (1, "defined") => Pseudo::Defined,
                    (1, "required") => Pseudo::Is(parse_selector("[required]").into_iter().collect()),
                    (1, "optional") => Pseudo::Is(parse_selector(":is(input,select,textarea):not([required])").into_iter().collect()),
                    (1, "open") => Pseudo::Is(parse_selector("[open]").into_iter().collect()),
                    (1, "scope") => Pseudo::Root,
                    (_, "before") => Pseudo::Before,
                    (_, "after") => Pseudo::After,
                    _ => Pseudo::Never,
                });
                i = e;
            }
            ch if ch.is_ascii_alphabetic() => {
                let e = ident_end(i);
                c.tag = Some(text[i..e].to_ascii_lowercase());
                i = e;
            }
            _ => return None,
        }
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    const VP: Viewport = Viewport { width: 1280.0, height: 800.0 };

    #[test]
    fn a_broken_sheet_is_closed() {
        assert_eq!(closed("a{b:c}} /* { */ @media x { d{e:'}'"), "a{b:c}   @media x { d{e:'}'}}");
    }

    #[test]
    fn media_conditions() {
        for q in ["not print, braille", "(min-width: 50em) and (max-width: 90rem)", "not ((hover: none) or (width < 30em))", "(max-width: 2px) or (400px <= width)", "not (max-width: 10em)", "only screen and (min-aspect-ratio: 16/10)"] {
            assert!(media(q, VP), "{q}");
        }
        for q in ["print", "not all", "(width>=2000px)", "not (hover)", "screen and (max-width: 40em), print"] {
            assert!(!media(q, VP), "{q}");
        }
    }

    #[test]
    fn rules_selectors_and_declarations() {
        let s = parse("/* c */ h1, .a.b > p#x { color: red; margin: 0 auto !important; --Gap: 4px }\n a[href]:hover{x:y}", VP);
        assert_eq!(s.rules.len(), 2);
        let r = &s.rules[0];
        assert_eq!(r.selectors.len(), 2);
        assert_eq!(r.selectors[0].subject.tag.as_deref(), Some("h1"));
        let sel = &r.selectors[1];
        assert_eq!(sel.subject.tag.as_deref(), Some("p"));
        assert_eq!(sel.subject.id.as_deref(), Some("x"));
        assert_eq!(sel.ancestors[0].0, Combinator::Child);
        assert_eq!(sel.ancestors[0].1.classes, vec!["a", "b"]);
        assert_eq!(sel.specificity(), (1, 2, 1));
        assert_eq!(r.declarations[1], Declaration { name: "margin".into(), value: "0 auto".into(), important: true });
        assert_eq!(r.declarations[2].name, "--Gap");
        assert_eq!(s.rules[1].selectors[0].subject.pseudo, vec![Pseudo::Never]);
    }

    #[test]
    fn media_queries_follow_the_viewport() {
        let css = "@import url(x.css); @media (min-width: 900px) { .w { a: b } } @media (max-width: 600px) { .n { a: b } }
                   @media print { .p { a: b } } @media screen and (min-width: 40em) { .e { a: b } } @font-face { font-family: X } .z { a: b }";
        let names = |vp| parse(css, vp).rules.iter().map(|r| r.selectors[0].subject.classes[0].clone()).collect::<Vec<_>>();
        assert_eq!(names(VP), vec!["w", "e", "z"]);
        assert_eq!(names(Viewport { width: 400.0, height: 800.0 }), vec!["n", "z"]);
    }

    #[test]
    fn values_with_semicolons_and_braces_in_strings() {
        let s = parse("a { background: url('data:image/png;base64,AA=='); content: \"}\" } b { c: d }", VP);
        assert_eq!(s.rules.len(), 2);
        assert_eq!(s.rules[0].declarations[0].value, "url('data:image/png;base64,AA==')");
        assert_eq!(length_px("1.5em", 20.0), Some(30.0));
        assert_eq!(length_px("auto", 16.0), None);
    }

    #[test]
    fn combinators_read_right_to_left() {
        let s = parse("nav ul > li + li ~ a { x: y }", VP);
        let sel = &s.rules[0].selectors[0];
        assert_eq!(sel.subject.tag.as_deref(), Some("a"));
        let chain: Vec<_> = sel.ancestors.iter().map(|(c, k)| (*c, k.tag.clone().unwrap())).collect();
        assert_eq!(chain, vec![(Combinator::LaterSibling, "li".into()), (Combinator::NextSibling, "li".into()), (Combinator::Child, "ul".into()), (Combinator::Descendant, "nav".into())]);
    }
}
