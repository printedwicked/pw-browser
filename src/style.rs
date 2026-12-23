//! Stage 2b: which rules apply to which element, and what each property ends up as.
//!
//! Order of precedence, lowest first: browser defaults, author rules by specificity then source
//! order, the `style` attribute, then `!important` declarations. Some properties inherit from the
//! parent when nothing sets them. Custom properties (`--x`) inherit and are substituted into `var()`.

use crate::css::{self, Combinator, Compound, Pseudo, Selector, Stylesheet, Viewport};
use crate::dom::{Dom, NodeData, NodeId};
use std::collections::HashMap;
use std::rc::Rc;

pub type Style = HashMap<String, String>;

/// The browser's own stylesheet: what bare HTML looks like.
pub const UA_CSS: &str = "
head, script, style, title, meta, link, template, base, datalist, [hidden] { display: none }
html, body, div, p, h1, h2, h3, h4, h5, h6, ul, ol, dl, dt, dd, center, header, footer, main, section, nav, article, aside, figure,
figcaption, form, fieldset, blockquote, pre, address, hr, details, summary, legend, menu { display: block }
dialog, area, param, source, track, audio { display: none }
dialog[open] { display: block }
[#full] { position: fixed !important; left: 0 !important; top: 0 !important; width: 100% !important; height: 100% !important; max-width: none !important; max-height: none !important; margin: 0 !important; z-index: 2147483647 !important; background-color: black }
video[#full] { object-fit: contain }
li { display: list-item }
table { display: table; border-spacing: 2px; text-align: left }
tr { display: table-row }
thead, tbody, tfoot { display: table-row-group }
td, th { display: table-cell; padding: 1px }
th { text-align: center }
center { text-align: -webkit-center }
caption { display: block; text-align: center }
col, colgroup { display: none }
button, input, select, textarea { display: inline-block; font-size: 13.33px; font-weight: normal; line-height: normal; text-align: left; letter-spacing: normal; text-transform: none; color: #000 }
button { padding: 2px 8px; background-color: #efefef; border: 1px solid #767676; border-radius: 3px; text-align: center }
mark { background-color: #ff0 }
sup { vertical-align: super; font-size: .75em }
sub { vertical-align: sub; font-size: .75em }
s, del, strike { text-decoration: line-through }
u, ins { text-decoration: underline }
body { margin: 8px }
p, dl, blockquote, figure, pre { margin-top: 1em; margin-bottom: 1em }
ol { list-style-type: decimal }
ul, ol, menu { margin-top: 1em; margin-bottom: 1em; padding-left: 40px }
blockquote, figure { margin-left: 40px; margin-right: 40px }
li ul, li ol { margin-top: 0; margin-bottom: 0 }
dd { margin-left: 40px }
h1 { font-size: 2em; margin-top: .67em; margin-bottom: .67em; font-weight: bold }
h2 { font-size: 1.5em; margin-top: .83em; margin-bottom: .83em; font-weight: bold }
h3 { font-size: 1.17em; margin-top: 1em; margin-bottom: 1em; font-weight: bold }
h4 { margin-top: 1.33em; margin-bottom: 1.33em; font-weight: bold }
h5 { font-size: .83em; margin-top: 1.67em; margin-bottom: 1.67em; font-weight: bold }
h6 { font-size: .67em; margin-top: 2.33em; margin-bottom: 2.33em; font-weight: bold }
b, strong, th { font-weight: bold }
i, em, cite, var, address { font-style: italic }
a[href] { color: #0000ee; text-decoration: underline; cursor: pointer }
small { font-size: .83em }
pre, code, kbd, samp { font-family: monospace }
pre { white-space: pre }
hr { border-top: 1px solid gray; margin-top: .5em; margin-bottom: .5em }
";

const INHERITED: &[&str] = &[
    "color", "font-family", "font-size", "font-style", "font-weight", "line-height", "letter-spacing", "text-align", "text-transform",
    "white-space", "visibility", "list-style-type", "word-spacing", "cursor", "direction",
];

pub struct Styles {
    /// Computed style per node id; empty for text and comment nodes.
    pub by_node: Vec<Style>,
}

impl Styles {
    pub fn get(&self, node: NodeId, prop: &str) -> Option<&str> {
        self.by_node[node].get(prop).map(String::as_str)
    }
    pub fn display(&self, node: NodeId) -> &str {
        self.get(node, "display").unwrap_or("inline")
    }
    /// Font size in pixels (always present on elements).
    pub fn font_px(&self, node: NodeId) -> f32 {
        self.get(node, "font-size").and_then(|v| v.strip_suffix("px")).and_then(|v| v.parse().ok()).unwrap_or(16.0)
    }
}

/// Gather the author CSS a page carries in <style> elements, in document order.
pub fn inline_sheets(dom: &Dom) -> String {
    dom.find_tag("style").into_iter().map(|n| dom.text_content(n)).collect::<Vec<_>>().join("\n")
}

thread_local!(static VIEWPORT: std::cell::Cell<Viewport> = const { std::cell::Cell::new(Viewport { width: 1280.0, height: 800.0 }) });

/// The parsed sheets, kept for the next time: scripts change the page far more often than its styles.
fn sheets(css: &str, viewport: Viewport) -> Rc<(Stylesheet, Stylesheet)> {
    use std::hash::{Hash, Hasher};
    type Kept = Vec<(u64, Rc<(Stylesheet, Stylesheet)>)>;
    thread_local!(static KEPT: std::cell::RefCell<Kept> = const { std::cell::RefCell::new(vec![]) });
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (css, viewport.width.to_bits(), viewport.height.to_bits()).hash(&mut h);
    let key = h.finish();
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if let Some(x) = k.iter().find(|x| x.0 == key) {
            return x.1.clone();
        }
        let s = Rc::new((css::parse(UA_CSS, viewport), css::parse(css, viewport)));
        k.truncate(3);
        k.insert(0, (key, s.clone()));
        s
    })
}

pub fn compute(dom: &Dom, author_css: &str, viewport: Viewport) -> Styles {
    VIEWPORT.with(|c| c.set(viewport));
    let sheets = sheets(author_css, viewport);
    let index = [Index::new(&sheets.0), Index::new(&sheets.1)];
    let mut by_node: Vec<Style> = vec![Style::new(); dom.nodes.len()];
    // What registered properties are until something sets them.
    let first = Rc::new(sheets.1.initial.iter().cloned().collect::<Style>());
    let mut vars: Vec<Rc<Style>> = vec![first.clone(); dom.nodes.len()];
    // From the top down, so a parent's style is ready before its children need it.
    for id in dom.descendants(Dom::ROOT) {
        if !dom.is_element(id) {
            continue;
        }
        let parent = dom.nodes[id].parent.filter(|&p| dom.is_element(p));
        let inherited = parent.map_or_else(|| first.clone(), |p| vars[p].clone());
        let (style, own) = compute_one(dom, id, parent.map(|p| &by_node[p]), inherited, &index);
        by_node[id] = style;
        vars[id] = own;
    }
    Styles { by_node }
}

/// A sheet's selectors filed under the most telling part of their subject, so an element is only tested against
/// rules that could match it.
struct Index<'a> {
    sheet: &'a Stylesheet,
    ids: HashMap<&'a str, Vec<(usize, usize)>>,
    classes: HashMap<&'a str, Vec<(usize, usize)>>,
    tags: HashMap<&'a str, Vec<(usize, usize)>>,
    any: Vec<(usize, usize)>,
}

impl<'a> Index<'a> {
    fn new(sheet: &'a Stylesheet) -> Self {
        let mut ix = Index { sheet, ids: HashMap::new(), classes: HashMap::new(), tags: HashMap::new(), any: vec![] };
        for (r, rule) in sheet.rules.iter().enumerate() {
            for (k, sel) in rule.selectors.iter().enumerate() {
                let c = &sel.subject;
                match (&c.id, c.classes.first(), &c.tag) {
                    (Some(id), _, _) => ix.ids.entry(id).or_default().push((r, k)),
                    (_, Some(cl), _) => ix.classes.entry(cl).or_default().push((r, k)),
                    (_, _, Some(t)) => ix.tags.entry(t).or_default().push((r, k)),
                    _ => ix.any.push((r, k)),
                }
            }
        }
        ix
    }

    /// Matching rules with the specificity of their best selector.
    fn matching(&self, dom: &Dom, id: NodeId) -> Vec<(usize, (u32, u32, u32))> {
        let mut best: HashMap<usize, (u32, u32, u32)> = HashMap::new();
        let mut test = |list: &[(usize, usize)]| {
            for &(r, k) in list {
                let sel = &self.sheet.rules[r].selectors[k];
                if matches(dom, id, sel) {
                    let sp = sel.specificity();
                    let e = best.entry(r).or_insert(sp);
                    *e = (*e).max(sp);
                }
            }
        };
        test(&self.any);
        if let Some(l) = dom.tag(id).and_then(|t| self.tags.get(t)) {
            test(l);
        }
        if let Some(l) = dom.attr(id, "id").and_then(|t| self.ids.get(t)) {
            test(l);
        }
        for c in dom.attr(id, "class").unwrap_or("").split_ascii_whitespace() {
            if let Some(l) = self.classes.get(c) {
                test(l);
            }
        }
        best.into_iter().collect()
    }
}

/// Old HTML attributes that style an element (`bgcolor`, `width`, `align` ...), as declarations.
fn attribute_hints(dom: &Dom, id: NodeId) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    let tag = dom.tag(id).unwrap_or("");
    let size = |v: &str| if v.trim().ends_with('%') { v.trim().to_string() } else { format!("{}px", v.trim().trim_end_matches("px")) };
    let size = |v: &str| if v.trim().ends_with("em") { v.trim().to_string() } else { size(v) };
    let get = |n: &str| dom.attr(id, n).filter(|v| !v.trim().is_empty());
    if let Some(v) = get("bgcolor") {
        out.push(("background-color", v.to_string()));
    }
    if matches!(tag, "table" | "td" | "th" | "img" | "iframe" | "video" | "hr" | "svg") {
        if let Some(v) = get("width") {
            out.push(("width", size(v)));
        }
        if let Some(v) = get("height") {
            if tag != "table" {
                out.push(("height", size(v)));
            }
        }
    }
    if let Some(v) = get("align") {
        match (tag, v.to_ascii_lowercase().as_str()) {
            ("img" | "table", s @ ("left" | "right")) => out.push(("float", s.to_string())),
            ("table", "center") => out.extend([("margin-left", "auto".into()), ("margin-right", "auto".into())]),
            ("img", _) => {}
            (_, s) => out.push(("text-align", s.to_string())),
        }
    }
    if tag == "font" {
        if let Some(v) = get("color") {
            out.push(("color", v.to_string()));
        }
    }
    if tag == "table" {
        if let Some(v) = get("cellspacing") {
            out.push(("border-spacing", size(v)));
        }
    }
    if matches!(tag, "td" | "th") {
        let mut cur = dom.nodes[id].parent;
        while let Some(p) = cur {
            if dom.tag(p) == Some("table") {
                if let Some(v) = dom.attr(p, "cellpadding") {
                    out.push(("padding", size(v)));
                }
                break;
            }
            cur = dom.nodes[p].parent;
        }
    }
    if let Some(v) = get("valign") {
        out.push(("vertical-align", v.to_ascii_lowercase()));
    }
    if tag == "ol" {
        if let Some(t) = get("type") {
            out.push(("list-style-type", match t { "a" => "lower-alpha", "A" => "upper-alpha", "i" => "lower-roman", "I" => "upper-roman", _ => "decimal" }.into()));
        }
    }
    out
}

fn compute_one(dom: &Dom, id: NodeId, parent: Option<&Style>, mut vars: Rc<Style>, index: &[Index; 2]) -> (Style, Rc<Style>) {
    // (important, origin, layer, specificity, source order, name, value)
    let mut found: Vec<(bool, u8, i64, (u32, u32, u32), usize, &str, &str)> = vec![];
    for (origin, ix) in index.iter().enumerate() {
        for (r, spec) in ix.matching(dom, id) {
            let layer = ix.sheet.rules[r].layer as i64;
            for (k, d) in ix.sheet.rules[r].declarations.iter().enumerate() {
                // Among important ones the first layer wins.
                found.push((d.important, if d.important && origin == 0 { 4 } else { origin as u8 * 2 }, if d.important { -layer } else { layer }, spec, (r + 1) * 4096 + k.min(4095), &d.name, &d.value));
            }
        }
    }
    let hints = attribute_hints(dom, id);
    for (k, (name, value)) in hints.iter().enumerate() {
        found.push((false, 1, 0, (0, 0, 0), k, name, value));
    }
    let inline = dom.attr(id, "style").map(css::parse_declarations).unwrap_or_default();
    for (k, d) in inline.iter().enumerate() {
        found.push((d.important, 3, 0, (0, 0, 0), k, &d.name, &d.value));
    }
    found.sort_by_key(|f| (f.0, f.1, f.2, f.3, f.4));

    let mut style = Style::new();
    if let Some(p) = parent {
        for k in INHERITED {
            if let Some(v) = p.get(*k) {
                style.insert(k.to_string(), v.clone());
            }
        }
    }
    let parent_font = parent.and_then(|p| p.get("font-size")).and_then(|v| v.strip_suffix("px")).and_then(|v| v.parse::<f32>().ok()).unwrap_or(16.0);
    let mut declared: Vec<(&str, &str)> = vec![];
    // Registered properties may keep to the element that sets them; the rest reach its children.
    let mut alone: Vec<(&str, &str)> = vec![];
    for (_, _, _, _, _, name, value) in found {
        if name.starts_with("--") {
            if index[1].sheet.alone.contains(name) {
                alone.push((name, value));
                continue;
            }
            let vars = Rc::make_mut(&mut vars);
            match value {
                "initial" => { vars.remove(name); }
                "inherit" | "unset" => {}
                _ => { vars.insert(name.to_string(), value.to_string()); }
            }
        } else {
            declared.push((name, value));
        }
    }
    let mut own = vars.clone();
    for (name, value) in alone {
        Rc::make_mut(&mut own).insert(name.to_string(), value.to_string());
    }
    for (name, value) in declared {
        let value = substitute_vars(value, &own, 0);
        match value.as_str() {
            "inherit" if name == "font" => {
                for k in ["font-style", "font-weight", "font-size", "line-height", "font-family"] {
                    match parent.and_then(|p| p.get(k)) {
                        Some(v) => style.insert(k.to_string(), v.clone()),
                        None => style.remove(k),
                    };
                }
            }
            "inherit" => {
                match parent.and_then(|p| p.get(name)) {
                    Some(v) => style.insert(name.to_string(), v.clone()),
                    None => style.remove(name),
                };
            }
            "initial" | "unset" | "revert" => {
                if !(value == "unset" && INHERITED.contains(&name)) {
                    style.remove(name);
                }
            }
            _ => expand_shorthand(name, &value, &mut style),
        }
    }
    // Font size is resolved to pixels here, because every `em` below depends on it.
    let font = match style.get("font-size").map(String::as_str) {
        None => parent_font,
        Some(v) => font_size_px(v, parent_font),
    };
    style.insert("font-size".into(), format!("{font}px"));
    (style, vars)
}

fn font_size_px(v: &str, parent: f32) -> f32 {
    let v = v.trim();
    if let Some(pct) = v.strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()) {
        return parent * pct / 100.0;
    }
    match v {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => crate::length::resolve(v, parent, Some(parent), VIEWPORT.with(|c| c.get())).filter(|p| *p >= 0.0).unwrap_or(parent),
    }
}

/// Replace every `var(--name, fallback)` using the element's custom properties.
pub fn substitute_vars(value: &str, style: &Style, depth: u8) -> String {
    let Some(start) = value.find("var(") else { return value.to_string() };
    if depth > 12 {
        return String::new(); // a cycle such as --a: var(--b); --b: var(--a)
    }
    let inner_start = start + 4;
    let mut level = 1;
    let mut end = value.len();
    for (i, c) in value[inner_start..].char_indices() {
        match c {
            '(' => level += 1,
            ')' => {
                level -= 1;
                if level == 0 {
                    end = inner_start + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = &value[inner_start..end];
    let (name, fallback) = inner.split_once(',').map_or((inner.trim(), None), |(n, f)| (n.trim(), Some(f.trim())));
    let replacement = match style.get(name).filter(|_| !circular(name, style)) {
        Some(v) => substitute_vars(v, style, depth + 1),
        None => fallback.map(|f| substitute_vars(f, style, depth + 1)).unwrap_or_default(),
    };
    let rest = if end < value.len() { &value[end + 1..] } else { "" };
    // What's put in stays a word of its own: `var(--a)20%` is two.
    let word = |c: char| c.is_alphanumeric() || matches!(c, '%' | '#' | '.' | ')' | '-');
    let gap = |a: &str, b: &str| if a.ends_with(word) && b.starts_with(|c| word(c) && c != ')') { " " } else { "" };
    let before = &value[..start];
    substitute_vars(&format!("{before}{}{replacement}{}{rest}", gap(before, &replacement), gap(&replacement, rest)), style, depth + 1)
}

/// Whether a custom property's value leads back to itself, which makes it invalid: users get their fallback.
fn circular(name: &str, style: &Style) -> bool {
    let (mut todo, mut seen) = (vec![name], vec![]);
    while let Some(at) = todo.pop() {
        for used in style.get(at).map_or("", |v| v.as_str()).split("var(").skip(1) {
            let used = used.split([',', ')']).next().unwrap_or("").trim();
            if used == name {
                return true;
            }
            if seen.len() < 64 && !seen.contains(&used) {
                seen.push(used);
                todo.push(used);
            }
        }
    }
    false
}

/// `center/cover` as `center / cover`, leaving slashes inside brackets and quotes alone.
fn spaced(v: &str) -> String {
    let (mut level, mut quote, mut out) = (0, None, String::new());
    for c in v.chars() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => level += 1,
            (None, ')') => level -= 1,
            _ => {}
        }
        if c == '/' && level == 0 && quote.is_none() { out.push_str(" / ") } else { out.push(c) }
    }
    out
}

fn expand_shorthand(name: &str, value: &str, style: &mut Style) {
    match name {
        "margin" | "padding" => {
            let v = css::split_top(value, ' ');
            let (t, r, b, l) = match v.len() {
                1 => (&v[0], &v[0], &v[0], &v[0]),
                2 => (&v[0], &v[1], &v[0], &v[1]),
                3 => (&v[0], &v[1], &v[2], &v[1]),
                4 => (&v[0], &v[1], &v[2], &v[3]),
                _ => return,
            };
            for (side, val) in [("top", t), ("right", r), ("bottom", b), ("left", l)] {
                style.insert(format!("{name}-{side}"), val.clone());
            }
        }
        "inline-size" | "block-size" | "min-inline-size" | "max-inline-size" | "min-block-size" | "max-block-size" => {
            style.insert(name.replace("inline-size", "width").replace("block-size", "height"), value.to_string());
        }
        "inset" => {
            let mut four = Style::new();
            expand_shorthand("margin", value, &mut four);
            for side in ["top", "right", "bottom", "left"] {
                if let Some(v) = four.remove(&format!("margin-{side}")) {
                    style.insert(side.into(), v);
                }
            }
        }
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" => {
            let (base, axis) = name.split_once('-').unwrap();
            let v = css::split_top(value, ' ');
            let (Some(a), Some(b)) = (v.first(), v.last()) else { return };
            let (s1, s2) = if axis == "inline" { ("left", "right") } else { ("top", "bottom") };
            style.insert(format!("{base}-{s1}"), a.clone());
            style.insert(format!("{base}-{s2}"), b.clone());
        }
        // Lines run left to right and down here, so start is left or top.
        "margin-block-start" | "margin-block-end" | "padding-block-start" | "padding-block-end" => {
            let side = if name.ends_with("start") { "top" } else { "bottom" };
            style.insert(format!("{}-{side}", &name[..name.find('-').unwrap()]), value.into());
        }
        "inset-inline" | "inset-block" => {
            let v = css::split_top(value, ' ');
            let (Some(a), Some(b)) = (v.first(), v.last()) else { return };
            let (s1, s2) = if name == "inset-inline" { ("left", "right") } else { ("top", "bottom") };
            style.insert(s1.into(), a.clone());
            style.insert(s2.into(), b.clone());
        }
        "inset-inline-start" | "inset-inline-end" | "inset-block-start" | "inset-block-end" => {
            let side = match &name[6..] { "inline-start" => "left", "inline-end" => "right", "block-start" => "top", _ => "bottom" };
            style.insert(side.into(), value.into());
        }
        _ if name.starts_with("border-inline") || name.starts_with("border-block") => {
            let (sides, rest) = match name.strip_prefix("border-inline") {
                Some(rest) => (["left", "right"], rest),
                None => (["top", "bottom"], &name["border-block".len()..]),
            };
            let (sides, what) = if let Some(what) = rest.strip_prefix("-start") {
                (&sides[..1], what)
            } else if let Some(what) = rest.strip_prefix("-end") {
                (&sides[1..], what)
            } else {
                (&sides[..], rest)
            };
            for side in sides {
                expand_shorthand(&format!("border-{side}{what}"), value, style);
            }
        }
        "margin-inline-start" | "padding-inline-start" => {
            style.insert(format!("{}-left", &name[..name.find('-').unwrap()]), value.into());
        }
        "margin-inline-end" | "padding-inline-end" => {
            style.insert(format!("{}-right", &name[..name.find('-').unwrap()]), value.into());
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let (mut width, mut line, mut color) = ("3px".to_string(), "none".to_string(), String::new());
            for part in css::split_top(value, ' ') {
                match part.as_str() {
                    "none" | "hidden" => line = "none".into(),
                    "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => line = part,
                    "thin" => width = "1px".into(),
                    "medium" => width = "3px".into(),
                    "thick" => width = "5px".into(),
                    _ if part.starts_with(|c: char| c.is_ascii_digit() || c == '.') || part.starts_with("calc(") => width = part,
                    _ => color = part,
                }
            }
            let sides: &[&str] = if name == "border" { &["top", "right", "bottom", "left"] } else { &[&name[7..]] };
            for side in sides {
                style.insert(format!("border-{side}-width"), width.clone());
                style.insert(format!("border-{side}-style"), line.clone());
                style.insert(format!("border-{side}-color"), color.clone());
            }
            if name == "border" {
                style.insert(name.into(), value.into());
            }
        }
        "border-width" | "border-style" | "border-color" => {
            let mut four = Style::new();
            expand_shorthand("margin", value, &mut four);
            for side in ["top", "right", "bottom", "left"] {
                if let Some(v) = four.remove(&format!("margin-{side}")) {
                    style.insert(format!("border-{side}-{}", &name[7..]), v);
                }
            }
            style.insert(name.into(), value.into());
        }
        "list-style" => {
            for part in css::split_top(value, ' ') {
                if !matches!(part.as_str(), "inside" | "outside") && !part.starts_with("url(") {
                    style.insert("list-style-type".into(), part);
                }
            }
        }
        "text-decoration-line" => {
            style.insert("text-decoration".into(), value.into());
        }
        "gap" | "grid-gap" => {
            let v = css::split_top(value, ' ');
            if let (Some(a), Some(b)) = (v.first(), v.last()) {
                style.insert("row-gap".into(), a.clone());
                style.insert("column-gap".into(), b.clone());
            }
        }
        "flex-flow" => {
            for part in css::split_top(value, ' ') {
                style.insert(if part.contains("wrap") { "flex-wrap" } else { "flex-direction" }.into(), part);
            }
        }
        "place-items" => {
            let v = css::split_top(value, ' ');
            if let (Some(a), Some(b)) = (v.first(), v.last()) {
                style.insert("align-items".into(), a.clone());
                style.insert("justify-items".into(), b.clone());
            }
        }
        "font" => {
            let parts = css::split_top(&value.replace(" / ", "/").replace("/ ", "/").replace(" /", "/"), ' ');
            // A bare number before the size is a weight: `400 17px/1.6 serif`.
            let size = |p: &str| {
                let p = p.split('/').next().unwrap_or("");
                (p.starts_with(|c: char| c.is_ascii_digit() || c == '.') && p.parse::<f32>().is_err())
                    || ["clamp(", "calc(", "min(", "max("].iter().any(|f| p.starts_with(f))
                    || matches!(p, "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large" | "smaller" | "larger")
            };
            if let Some(i) = parts.iter().position(|p| size(p)) {
                for p in &parts[..i] {
                    match p.as_str() {
                        "normal" | "small-caps" => None,
                        "italic" | "oblique" => style.insert("font-style".into(), p.clone()),
                        _ => style.insert("font-weight".into(), p.clone()),
                    };
                }
                let (size, line) = parts[i].split_once('/').unwrap_or((&parts[i], "normal"));
                style.insert("font-size".into(), size.into());
                style.insert("line-height".into(), line.into());
                style.insert("font-family".into(), parts[i + 1..].join(" "));
            }
        }
        "grid-template" | "grid" => {
            // Rows, then columns; areas are strings among the rows, each with its row's height after it.
            let (rows, cols) = match css::split_top(value, '/') { v if v.len() == 2 => (v[0].trim().to_string(), v[1].trim().to_string()), v => (v[0].trim().to_string(), String::new()) };
            let parts = css::split_top(&rows, ' ');
            let named: Vec<&str> = parts.iter().map(String::as_str).filter(|p| p.starts_with(['"', '\''])).collect();
            style.insert("grid-template-areas".into(), named.join(" "));
            style.insert("grid-template-columns".into(), cols);
            style.insert("grid-template-rows".into(), parts.iter().map(String::as_str).filter(|p| !p.starts_with(['"', '\'']) && !p.is_empty()).collect::<Vec<_>>().join(" "));
        }
        "background" | "mask" | "-webkit-mask" => {
            // Layers, front to back; each part is told by its looks.
            for k in ["color", "image", "size", "position", "repeat"] {
                style.remove(&format!("{name}-{k}"));
            }
            let (mut image, mut size, mut at, mut repeat) = (vec![], vec![], vec![], vec![]);
            for layer in css::split_top(value, ',') {
                let (mut i, mut s, mut p, mut r, mut slash) = (String::from("none"), vec![], vec![], vec![], false);
                for part in css::split_top(&spaced(&layer), ' ') {
                    match part.as_str() {
                        "/" => slash = true,
                        "repeat" | "no-repeat" | "repeat-x" | "repeat-y" | "round" | "space" => r.push(part),
                        "scroll" | "fixed" | "local" | "border-box" | "padding-box" | "content-box" | "none" | "" => {}
                        _ if part.contains("gradient(") || part.starts_with("url(") => i = part,
                        _ if name == "background" && crate::color::parse(&part).is_some() => {
                            style.insert("background-color".into(), part);
                        }
                        _ if slash => s.push(part),
                        _ => p.push(part),
                    }
                }
                let or = |v: Vec<String>, d: &str| if v.is_empty() { d.to_string() } else { v.join(" ") };
                image.push(i);
                size.push(or(s, "auto"));
                at.push(or(p, "0% 0%"));
                repeat.push(or(r, "repeat"));
            }
            // What it says about size and place counts for a picture set later on, too.
            for (k, v) in [("image", image), ("size", size), ("position", at), ("repeat", repeat)] {
                style.insert(format!("{name}-{k}"), v.join(", "));
            }
            style.insert(name.into(), value.into());
        }
        _ => {
            style.insert(name.into(), value.into());
        }
    }
}

pub fn matches(dom: &Dom, node: NodeId, sel: &Selector) -> bool {
    matches_compound(dom, node, &sel.subject) && matches_chain(dom, node, &sel.ancestors)
}

fn matches_chain(dom: &Dom, node: NodeId, chain: &[(Combinator, Compound)]) -> bool {
    let Some(((comb, compound), rest)) = chain.split_first() else { return true };
    let parent = dom.nodes[node].parent.filter(|&p| dom.is_element(p));
    match comb {
        Combinator::Child => parent.map_or(false, |p| matches_compound(dom, p, compound) && matches_chain(dom, p, rest)),
        Combinator::Descendant => {
            let mut cur = parent;
            while let Some(p) = cur {
                if matches_compound(dom, p, compound) && matches_chain(dom, p, rest) {
                    return true;
                }
                cur = dom.nodes[p].parent.filter(|&q| dom.is_element(q));
            }
            false
        }
        Combinator::NextSibling => dom.prev_elements(node).first().map_or(false, |&s| matches_compound(dom, s, compound) && matches_chain(dom, s, rest)),
        Combinator::LaterSibling => dom.prev_elements(node).into_iter().any(|s| matches_compound(dom, s, compound) && matches_chain(dom, s, rest)),
    }
}

/// Element siblings after `id`.
fn after(dom: &Dom, id: NodeId) -> Vec<NodeId> {
    let Some(p) = dom.nodes[id].parent else { return vec![] };
    dom.nodes[p].children.iter().rev().copied().take_while(|&c| c != id).filter(|&c| dom.is_element(c)).collect()
}

fn nth_ok(pos: i32, a: i32, b: i32) -> bool {
    if a == 0 { pos == b } else { (pos - b) % a == 0 && (pos - b) / a >= 0 }
}

fn matches_compound(dom: &Dom, node: NodeId, c: &Compound) -> bool {
    let NodeData::Element { tag, .. } = &dom.nodes[node].data else { return false };
    if c.tag.as_ref().map_or(false, |t| t != tag) {
        return false;
    }
    if c.id.as_deref().map_or(false, |id| dom.attr(node, "id") != Some(id)) {
        return false;
    }
    if !c.classes.iter().all(|cl| dom.has_class(node, cl)) {
        return false;
    }
    if !c.attrs.iter().all(|(k, v)| match (dom.attr(node, k), v) {
        (Some(_), None) => true,
        (Some(have), Some(want)) => have == want,
        (None, _) => false,
    }) {
        return false;
    }
    c.pseudo.iter().all(|p| match p {
        Pseudo::Never => false,
        Pseudo::Root => dom.nodes[node].parent == Some(Dom::ROOT),
        Pseudo::Not(list) => !list.iter().any(|s| matches(dom, node, s)),
        Pseudo::Is(list) | Pseudo::Where(list) => list.iter().any(|s| matches(dom, node, s)),
        Pseudo::Link => dom.tag(node) == Some("a") && dom.attr(node, "href").is_some(),
        Pseudo::Empty => dom.nodes[node].children.is_empty(),
        Pseudo::Attr(op, k, want) => dom.attr(node, k).map_or(false, |have| {
            !want.is_empty()
                && match op {
                    b'~' => have.split_ascii_whitespace().any(|w| w == want),
                    b'|' => have == want || have.starts_with(&format!("{want}-")),
                    b'^' => have.starts_with(want.as_str()),
                    b'$' => have.ends_with(want.as_str()),
                    _ => have.contains(want.as_str()),
                }
        }),
        Pseudo::NthChild(a, b) => nth_ok(dom.prev_elements(node).len() as i32 + 1, *a, *b),
        Pseudo::NthLastChild(a, b) => nth_ok(after(dom, node).len() as i32 + 1, *a, *b),
        Pseudo::NthOfType(a, b) => nth_ok(dom.prev_elements(node).iter().filter(|&&s| dom.tag(s) == Some(tag)).count() as i32 + 1, *a, *b),
        Pseudo::FirstOfType => !dom.prev_elements(node).iter().any(|&s| dom.tag(s) == Some(tag)),
        Pseudo::LastOfType => !after(dom, node).iter().any(|&s| dom.tag(s) == Some(tag)),
        Pseudo::OnlyChild => dom.prev_elements(node).is_empty() && after(dom, node).is_empty(),
        Pseudo::FirstChild => dom.prev_elements(node).is_empty(),
        Pseudo::LastChild => {
            let sibs = &dom.nodes[dom.nodes[node].parent.unwrap_or(Dom::ROOT)].children;
            sibs.iter().rev().find(|&&s| dom.is_element(s)) == Some(&node)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    const VP: Viewport = Viewport { width: 1280.0, height: 800.0 };

    fn styled(page: &str) -> (Dom, Styles) {
        let dom = html::parse(page);
        let css = inline_sheets(&dom);
        let styles = compute(&dom, &css, VP);
        (dom, styles)
    }

    #[test]
    fn font_shorthand() {
        let d = crate::html::parse_document("<p>a<i>b</i><b>c</b><u>d</u>");
        let st = compute(&d, "p{font:400 17px/1.6 Arial, sans-serif} i{font:italic normal 600 clamp(10px, 1vw, 12px) / 2 serif} b{font:inherit} u{font:bold small x}", Viewport { width: 800.0, height: 600.0 });
        let n = |t: &str| d.find_tag(t)[0];
        assert_eq!((st.font_px(n("p")), st.get(n("p"), "font-weight"), st.get(n("p"), "font-family")), (17.0, Some("400"), Some("Arial, sans-serif")));
        assert_eq!((st.font_px(n("i")), st.get(n("i"), "font-weight"), st.get(n("i"), "font-style")), (10.0, Some("600"), Some("italic")));
        assert_eq!((st.font_px(n("b")), st.get(n("b"), "font-weight")), (17.0, Some("400")));
        assert_eq!(st.get(n("u"), "font-weight"), Some("bold"));
    }

    #[test]
    fn browser_defaults() {
        let (dom, st) = styled("<html><head><title>t</title></head><body><h1>A</h1><p>b <b>c</b></p></body></html>");
        assert_eq!(st.display(dom.find_tag("head")[0]), "none");
        assert_eq!(st.display(dom.find_tag("p")[0]), "block");
        assert_eq!(st.display(dom.find_tag("b")[0]), "inline");
        assert_eq!(st.get(dom.find_tag("b")[0], "font-weight"), Some("bold"));
        assert_eq!(st.font_px(dom.find_tag("h1")[0]), 32.0);
        assert_eq!(st.get(dom.find_tag("body")[0], "margin-left"), Some("8px"));
    }

    #[test]
    fn specificity_order_inline_and_important() {
        let (dom, st) = styled(
            "<style>p { color: red } .x { color: green } #y { color: blue } p.x { margin: 1px 2px } .x { color: teal }
             .z { color: pink !important }</style>
             <p class=x id=y>1</p><p class=x>2</p><p class=x style='color: gold'>3</p><p class='x z' id=y style='color: gold'>4</p>",
        );
        let p = dom.find_tag("p");
        assert_eq!(st.get(p[0], "color"), Some("blue"));
        assert_eq!(st.get(p[1], "color"), Some("teal"));
        assert_eq!(st.get(p[2], "color"), Some("gold"));
        assert_eq!(st.get(p[3], "color"), Some("pink"));
        assert_eq!((st.get(p[1], "margin-top"), st.get(p[1], "margin-left")), (Some("1px"), Some("2px")));
    }

    #[test]
    fn inheritance_and_relative_font_sizes() {
        let (dom, st) = styled("<style>div { color: red; font-size: 20px; border: 1px solid } span { font-size: 1.5em } em { font-size: 50% }</style><div><span>a<em>b</em></span></div>");
        let (span, em) = (dom.find_tag("span")[0], dom.find_tag("em")[0]);
        assert_eq!(st.get(span, "color"), Some("red"));
        assert_eq!(st.get(span, "border"), None);
        assert_eq!(st.font_px(span), 30.0);
        assert_eq!(st.font_px(em), 15.0);
    }

    #[test]
    fn layers_registered_properties_and_plain_sides() {
        let (dom, st) = styled(
            "<style>@layer low, high; @layer high { b { width: 2px; height: 2px !important } } @layer low { #x { width: 1px; height: 1px !important; top: 1px } } b { top: 5px }
             @property --line { syntax: '*'; inherits: false; initial-value: solid }
             b { --line: dashed; border-top-style: var(--line); margin-block-start: 7px; inset-inline: 1px 2px; border-inline-start-width: 3px }
             i { border-top-style: var(--line) } :where(b > i, #x > i) { width: 4px } i { width: 6px }
             @media (width >= 48rem) { i { height: 8px } } @media (width < 48rem) { i { height: 9px } }
             @supports not (color: red) { i { top: 1px } } .\\32xl\\:a { left: 3px }</style><b id=x><i class='2xl:a'>x</i></b>",
        );
        let (b, i) = (dom.find_tag("b")[0], dom.find_tag("i")[0]);
        let all = |n, k: &[&str]| k.iter().map(|k| st.get(n, k).unwrap_or("-").to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(all(b, &["width", "height", "top", "border-top-style", "margin-top", "left", "right", "border-left-width"]), "2px 1px 5px dashed 7px 1px 2px 3px");
        assert_eq!(all(i, &["border-top-style", "width", "height", "top", "left"]), "solid 6px 8px - 3px");
    }

    #[test]
    fn a_circular_custom_property_gives_way_to_the_fallback() {
        let (dom, st) = styled("<style>i { --m: var(--m, 1rem); --a: var(--b); --b: var(--a); width: calc(var(--m, 2rem) + 4px); height: var(--a, 3px) }</style><i>x</i>");
        let i = dom.find_tag("i")[0];
        assert_eq!((st.get(i, "width"), st.get(i, "height")), (Some("calc(2rem + 4px)"), Some("3px")));
        let (dom, st) = styled("<style>i { --c: #f97316; --n: 4; color: color-mix(in oklab,var(--c)20%,transparent); width: calc(var(--n)*2px) }</style><i>x</i>");
        let i = dom.find_tag("i")[0];
        assert_eq!((st.get(i, "color"), st.get(i, "width")), (Some("color-mix(in oklab,#f97316 20%,transparent)"), Some("calc(4*2px)")));
    }

    #[test]
    fn custom_properties_and_var() {
        let (dom, st) = styled(
            "<style>:root { --brand: #005186; --gap: 8px } .card { --gap: 12px; padding: var(--gap) calc(var(--gap) * 2); color: var(--brand) }
             .card b { background: var(--missing, gold); border-color: var(--nope) }</style><div class=card><b>x</b></div><i>y</i>",
        );
        let (card, b) = (dom.find_tag("div")[0], dom.find_tag("b")[0]);
        assert_eq!(st.get(card, "color"), Some("#005186"));
        assert_eq!(st.get(card, "padding-top"), Some("12px"));
        assert_eq!(st.get(card, "padding-left"), Some("calc(12px * 2)"));
        assert_eq!(st.get(b, "background-color"), Some("gold"));
        assert_eq!(st.get(b, "border-color"), Some(""));
        assert_eq!(st.get(card, "--gap"), None);
    }

    #[test]
    fn combinators_and_structural_pseudo_classes() {
        let (dom, st) = styled(
            "<style>ul > li { a: child } nav li { b: desc } li + li { c: next } li:first-child { d: first } li:last-child { e: last }
             h2 ~ p { f: later } a:hover { g: never } [data-k=v] { h: attr }</style>
             <nav><ul><li>1</li><li data-k=v>2</li><li>3</li></ul></nav><h2>t</h2><div></div><p>x</p>",
        );
        let li = dom.find_tag("li");
        let has = |n, k| st.get(n, k).is_some();
        assert!(has(li[0], "a") && has(li[0], "b") && !has(li[0], "c") && has(li[0], "d") && !has(li[0], "e"));
        assert!(has(li[1], "c") && has(li[1], "h") && !has(li[1], "d"));
        assert!(has(li[2], "e") && !has(li[2], "h"));
        assert!(has(dom.find_tag("p")[0], "f"));
    }
}
