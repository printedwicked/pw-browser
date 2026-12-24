//! Stage 2b: which rules apply to which element, and what each property ends up as.
//!
//! Order of precedence, lowest first: browser defaults, author rules by specificity then source
//! order, the `style` attribute, then `!important` declarations. Some properties inherit from the
//! parent when nothing sets them. Custom properties (`--x`) inherit and are substituted into `var()`.

use crate::css::{self, Combinator, Compound, Pseudo, Selector, Stylesheet, Viewport};
use crate::dom::{Dom, NodeData, NodeId};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

pub type Style = HashMap<String, String>;

/// The browser's own stylesheet: what bare HTML looks like.
pub const UA_CSS: &str = "
head, script, style, title, meta, link, template, base, datalist, [hidden] { display: none }
html, body, div, p, h1, h2, h3, h4, h5, h6, ul, ol, dl, dt, dd, center, header, footer, main, section, nav, article, aside, figure,
figcaption, form, fieldset, blockquote, pre, address, hr, details, summary, legend, menu { display: block }
dialog, area, param, source, track, audio { display: none }
dialog[open] { display: block }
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
    "white-space", "visibility", "list-style-type", "word-spacing", "cursor", "direction", "color-scheme",
];

pub struct Styles {
    /// Computed style per node id; empty for text and comment nodes.
    pub by_node: Vec<Arc<Style>>,
    /// Boxes the style sheet adds: at the start (0) or end (1) of an element.
    pub added: Arc<Added>,
}
pub type Added = HashMap<(NodeId, u8), Arc<Style>>;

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

type Sheets = Rc<[Index; 2]>;

/// The parsed sheets, kept for the next time: scripts change the page far more often than its styles.
fn sheets(css: &str, viewport: Viewport) -> (u64, Sheets) {
    use std::hash::{Hash, Hasher};
    thread_local!(static KEPT: std::cell::RefCell<Vec<(u64, Sheets)>> = const { std::cell::RefCell::new(vec![]) });
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (css, viewport.width.to_bits(), viewport.height.to_bits()).hash(&mut h);
    let key = h.finish();
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if let Some(x) = k.iter().find(|x| x.0 == key) {
            return x.clone();
        }
        let s = (key, Rc::new([Index::new(css::parse(UA_CSS, viewport)), Index::new(css::parse(css, viewport))]));
        k.truncate(3);
        k.insert(0, s.clone());
        s
    })
}

/// What was worked out last time and what changed since, so only those parts are done again.
#[derive(Default)]
pub struct Kept {
    key: u64,
    index: Option<Sheets>,
    styles: Vec<Arc<Style>>,
    vars: Vec<Rc<Style>>,
    added: Arc<Added>,
    root: f32,
    /// Which elements have what a `:has()` looks for.
    found: HashSet<(NodeId, usize, usize)>,
    /// Elements to look at again: with everything inside them, or by themselves.
    deep: HashSet<NodeId>,
    alone: HashSet<NodeId>,
}

impl Kept {
    /// Children of this element came or went.
    pub fn moved(&mut self, parent: NodeId) {
        self.deep.insert(parent);
    }
    /// Something changed that any selector may ask about.
    pub fn all(&mut self) {
        self.key = 0;
    }
    /// An attribute is about to change from one value to another.
    pub fn attribute(&mut self, dom: &Dom, n: NodeId, name: &str, was: Option<&str>, now: Option<&str>) {
        let known = self.index.as_ref().is_none_or(|ix| {
            match name {
                "class" => {
                    let (a, b): (HashSet<&str>, HashSet<&str>) = (was.unwrap_or("").split_ascii_whitespace().collect(), now.unwrap_or("").split_ascii_whitespace().collect());
                    a.symmetric_difference(&b).any(|c| ix.iter().any(|i| i.named.contains(*c))) || ix.iter().any(|i| i.asks.contains("class"))
                }
                "id" | "href" => true,
                _ => ix.iter().any(|i| i.asks.contains(name)),
            }
        });
        if known {
            // Whatever comes after it may be told by it too.
            self.deep.insert(dom.nodes[n].parent.unwrap_or(n));
        } else {
            self.alone.insert(n);
        }
    }
}

pub fn compute(dom: &Dom, author_css: &str, viewport: Viewport) -> Styles {
    compute_again(dom, author_css, viewport, &mut Kept::default())
}

/// The same, starting from the last answer. Every change to the tree since then must have been noted in `kept`.
pub fn compute_again(dom: &Dom, author_css: &str, viewport: Viewport, kept: &mut Kept) -> Styles {
    VIEWPORT.with(|c| c.set(viewport));
    let (key, index) = sheets(author_css, viewport);
    kept.index = Some(index.clone());
    crate::length::set_root_px(16.0);
    let mut fresh = kept.key != key || kept.styles.is_empty();
    let old = std::mem::take(&mut kept.styles);
    let old_vars = std::mem::take(&mut kept.vars);
    let old_added = std::mem::take(&mut kept.added);
    let mut added = Added::new();
    let marked = [0, 1].map(|m| index.iter().any(|i| !i.marked[m].empty()));
    let (mut deep, alone) = (std::mem::take(&mut kept.deep), std::mem::take(&mut kept.alone));
    let mut found = HashSet::new();
    if index.iter().any(|i| !i.seekers.is_empty()) {
        for n in dom.descendants(Dom::ROOT).into_iter().filter(|&n| dom.is_element(n)) {
            for (i, ix) in index.iter().enumerate() {
                ix.seek.about(dom, n, &mut |(_, k)| if matches_compound(dom, n, &ix.seekers[k]) { found.insert((n, i, k)); });
            }
        }
        // A change anywhere can turn one of these round, and with it all that hangs on the element.
        deep.extend(found.symmetric_difference(&kept.found).filter_map(|f| dom.nodes.get(f.0)?.parent));
    }
    kept.found = found;
    fresh |= deep.contains(&Dom::ROOT);
    let none = Arc::new(Style::new());
    let mut by_node: Vec<Arc<Style>> = vec![none.clone(); dom.nodes.len()];
    // What registered properties are until something sets them.
    let first = Rc::new(index[1].sheet.initial.iter().cloned().collect::<Style>());
    let mut vars: Vec<Rc<Style>> = vec![first.clone(); dom.nodes.len()];
    // For each element: must it, and all inside it, be matched again; and did its own style come out different?
    let mut again = vec![(fresh, fresh); dom.nodes.len()];
    // From the top down, so a parent's style is ready before its children need it.
    for id in dom.descendants(Dom::ROOT) {
        let up = dom.nodes[id].parent;
        let inside = up.map_or((fresh, fresh), |p| again[p]);
        let redo = fresh || inside.0 || deep.contains(&id);
        again[id].0 = redo;
        if !dom.is_element(id) {
            continue;
        }
        if !redo && !inside.1 && !alone.contains(&id) && old.get(id).is_some_and(|s| !s.is_empty()) {
            by_node[id] = old[id].clone();
            vars[id] = old_vars[id].clone();
            again[id].1 = false;
            if up == Some(Dom::ROOT) { crate::length::set_root_px(kept.root); }
            for m in 0..2 { if let Some(s) = old_added.get(&(id, m)) { added.insert((id, m), s.clone()); } }
            continue;
        }
        let parent = up.filter(|&p| dom.is_element(p));
        let inherited = parent.map_or_else(|| first.clone(), |p| vars[p].clone());
        let (style, own) = compute_one(dom, id, parent.map(|p| &*by_node[p]), inherited, &index, None);
        if up == Some(Dom::ROOT) && dom.tag(id) == Some("html") {
            let px = style.get("font-size").and_then(|v| v.strip_suffix("px")).and_then(|v| v.parse().ok()).filter(|p| *p > 0.0).unwrap_or(16.0);
            crate::length::set_root_px(px);
            // Any size inside may count in it.
            fresh |= px != kept.root;
            kept.root = px;
        }
        for m in 0..2 {
            if !marked[m as usize] || style.get("display").is_some_and(|d| d == "none") || matches!(dom.tag(id), Some("img" | "input" | "br" | "video" | "iframe" | "textarea" | "select" | "canvas" | "svg")) { continue; }
            let (s, _) = compute_one(dom, id, Some(&style), own.clone(), &index, Some(m));
            if s.get("content").is_some_and(|c| c != "none" && c != "normal") { added.insert((id, m), Arc::new(s)); }
        }
        if !fresh && old.get(id).is_some_and(|s| **s == style) && (Rc::ptr_eq(&old_vars[id], &own) || old_vars[id] == own) {
            by_node[id] = old[id].clone();
            vars[id] = old_vars[id].clone();
            again[id].1 = false;
        } else {
            by_node[id] = Arc::new(style);
            vars[id] = own;
            again[id].1 = true;
        }
    }
    kept.key = key;
    kept.styles = by_node.clone();
    kept.vars = vars;
    let added = Arc::new(added);
    kept.added = added.clone();
    Styles { by_node, added }
}

/// A sheet's selectors filed under the most telling part of their subject, so an element is only tested against
/// rules that could match it.
struct Index {
    sheet: Stylesheet,
    plain: Lists,
    /// Rules for the boxes added at the start and end of elements.
    marked: [Lists; 2],
    /// Every class and every attribute that any selector mentions.
    named: HashSet<String>,
    asks: HashSet<String>,
    /// The parts of selectors that hold a `:has()`, and where to look them up.
    seekers: Vec<Compound>,
    seek: Lists,
}
#[derive(Default)]
struct Lists {
    ids: HashMap<String, Vec<(usize, usize)>>,
    classes: HashMap<String, Vec<(usize, usize)>>,
    tags: HashMap<String, Vec<(usize, usize)>>,
    any: Vec<(usize, usize)>,
}
impl Lists {
    fn file(&mut self, c: &Compound, at: (usize, usize)) {
        match (&c.id, c.classes.first(), &c.tag) {
            (Some(id), _, _) => self.ids.entry(id.clone()).or_default().push(at),
            (_, Some(cl), _) => self.classes.entry(cl.clone()).or_default().push(at),
            (_, _, Some(t)) => self.tags.entry(t.clone()).or_default().push(at),
            _ => self.any.push(at),
        }
    }
    /// Everything filed under what this element is.
    fn about(&self, dom: &Dom, n: NodeId, f: &mut dyn FnMut((usize, usize))) {
        let lists = [Some(&self.any), dom.tag(n).and_then(|t| self.tags.get(t)), dom.attr(n, "id").and_then(|t| self.ids.get(t))];
        let named = dom.attr(n, "class").unwrap_or("").split_ascii_whitespace().map(|c| self.classes.get(c));
        for l in lists.into_iter().chain(named).flatten() {
            l.iter().for_each(|x| f(*x));
        }
    }
    fn empty(&self) -> bool {
        self.ids.is_empty() && self.classes.is_empty() && self.tags.is_empty() && self.any.is_empty()
    }
}
fn mentions(sel: &Selector, named: &mut HashSet<String>, asks: &mut HashSet<String>, seekers: &mut Vec<Compound>) {
    for c in std::iter::once(&sel.subject).chain(sel.ancestors.iter().map(|a| &a.1)) {
        named.extend(c.classes.iter().cloned());
        asks.extend(c.attrs.iter().map(|a| a.0.clone()));
        if c.pseudo.iter().any(|p| matches!(p, Pseudo::Has(_))) && !seekers.contains(c) {
            seekers.push(c.clone());
        }
        for p in &c.pseudo {
            match p {
                Pseudo::Attr(_, k, _) => { asks.insert(k.clone()); }
                Pseudo::Checked => asks.extend(["checked".to_string(), "selected".to_string()]),
                Pseudo::Disabled | Pseudo::Enabled => { asks.insert("disabled".into()); }
                Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) => l.iter().for_each(|s| mentions(s, named, asks, seekers)),
                _ => {}
            }
        }
    }
}

impl Index {
    fn new(mut sheet: Stylesheet) -> Self {
        let (mut plain, mut marked) = (Lists::default(), [Lists::default(), Lists::default()]);
        let (mut named, mut asks, mut seekers) = (HashSet::new(), HashSet::new(), vec![]);
        for (r, rule) in sheet.rules.iter_mut().enumerate() {
            for (k, sel) in rule.selectors.iter_mut().enumerate() {
                mentions(sel, &mut named, &mut asks, &mut seekers);
                let c = &mut sel.subject;
                let list = match c.pseudo.iter().position(|p| matches!(p, Pseudo::Before | Pseudo::After)) {
                    Some(i) => &mut marked[(c.pseudo.remove(i) == Pseudo::After) as usize],
                    None => &mut plain,
                };
                list.file(c, (r, k));
            }
        }
        let mut seek = Lists::default();
        for (k, c) in seekers.iter().enumerate() {
            seek.file(c, (0, k));
        }
        Index { sheet, plain, marked, named, asks, seekers, seek }
    }

    /// Matching rules with the specificity of their best selector.
    fn matching(&self, dom: &Dom, id: NodeId, mark: Option<u8>) -> Vec<(usize, (u32, u32, u32))> {
        let lists = mark.map_or(&self.plain, |m| &self.marked[m as usize]);
        let mut best: HashMap<usize, (u32, u32, u32)> = HashMap::new();
        lists.about(dom, id, &mut |(r, k)| {
            let sel = &self.sheet.rules[r].selectors[k];
            if matches(dom, id, sel) {
                let sp = sel.specificity();
                let e = best.entry(r).or_insert(sp);
                *e = (*e).max(sp);
            }
        });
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
    // Drawings read their own attributes; only those that need the page's custom properties come through here.
    for k in ["fill", "stroke", "stop-color"] {
        if let Some(v) = get(k).filter(|v| v.contains("var(")) { out.push((k, v.to_string())); }
    }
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

fn compute_one(dom: &Dom, id: NodeId, parent: Option<&Style>, mut vars: Rc<Style>, index: &[Index; 2], mark: Option<u8>) -> (Style, Rc<Style>) {
    // (important, origin, layer, specificity, source order, name, value)
    let mut found: Vec<(bool, u8, i64, (u32, u32, u32), usize, &str, &str)> = vec![];
    for (origin, ix) in index.iter().enumerate() {
        for (r, spec) in ix.matching(dom, id, mark) {
            let layer = ix.sheet.rules[r].layer as i64;
            for (k, d) in ix.sheet.rules[r].declarations.iter().enumerate() {
                // Among important ones the first layer wins.
                found.push((d.important, origin as u8 * 2, if d.important { -layer } else { layer }, spec, (r + 1) * 4096 + k.min(4095), &d.name, &d.value));
            }
        }
    }
    let hints = if mark.is_some() { vec![] } else { attribute_hints(dom, id) };
    for (k, (name, value)) in hints.iter().enumerate() {
        found.push((false, 1, 0, (0, 0, 0), k, name, value));
    }
    let inline = dom.attr(id, "style").filter(|_| mark.is_none()).map(css::parse_declarations).unwrap_or_default();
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
    // Which half of `light-dark()` this element takes. A page that offers both gets the light one.
    if let Some(v) = declared.iter().rev().find(|d| d.0 == "color-scheme") {
        let v = substitute_vars(v.1, &own, 0);
        if v != "inherit" { style.insert("color-scheme".into(), v); }
    }
    let dark = style.get("color-scheme").is_some_and(|v| v.contains("dark") && !v.contains("light"));
    if dark && parent.is_none() { style.insert("color".into(), "#fff".into()); }
    for (name, value) in declared {
        let mut value = substitute_vars(value, &own, 0);
        while let Some(i) = value.find("light-dark(") {
            let end = css::close_paren(&value, i + 10);
            let pick = css::split_top(&value[i + 11..end].trim_end().strip_suffix(')').unwrap_or(""), ',').get(dark as usize).map_or(String::new(), |p| p.trim().to_string());
            value.replace_range(i..end, &pick);
        }
        if !understood(name, value.trim()) { continue; }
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

/// Could any browser of today act on this? What it can't is skipped, so that the plainer value written before it stays.
fn understood(name: &str, v: &str) -> bool {
    if ["-moz-", "-ms-", "-o-", "progid", "expression("].iter().any(|p| v.starts_with(p)) { return false; }
    if v.is_empty() { return true; }
    let v = v.to_ascii_lowercase();
    if matches!(v.as_str(), "inherit" | "initial" | "unset" | "revert" | "revert-layer") { return true; }
    match name {
        "display" => v.split(' ').all(|w| matches!(w, "none" | "block" | "inline" | "contents" | "flex" | "grid" | "table" | "flow" | "flow-root" | "list-item" | "ruby" | "math" | "-webkit-box" | "-webkit-inline-box" | "-webkit-flex" | "-webkit-inline-flex" | "box") || w.starts_with("inline-") || w.starts_with("table-") || w.starts_with("ruby-")),
        "position" => matches!(v.as_str(), "static" | "relative" | "absolute" | "fixed" | "sticky" | "-webkit-sticky"),
        "float" => matches!(v.as_str(), "left" | "right" | "none" | "inline-start" | "inline-end"),
        "white-space" => v.split(' ').all(|w| matches!(w, "normal" | "nowrap" | "pre" | "pre-wrap" | "pre-line" | "break-spaces" | "collapse" | "preserve" | "wrap" | "preserve-breaks")),
        "visibility" => matches!(v.as_str(), "visible" | "hidden" | "collapse"),
        "box-sizing" => matches!(v.as_str(), "border-box" | "content-box"),
        "overflow" | "overflow-x" | "overflow-y" => v.split(' ').all(|w| matches!(w, "visible" | "hidden" | "clip" | "scroll" | "auto" | "overlay")),
        "color" | "background-color" => v.contains("currentcolor") || crate::color::parse(&v).is_some(),
        "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => v.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '+') || v.contains('(') || matches!(v.as_str(), "auto" | "none" | "min-content" | "max-content" | "fit-content" | "stretch" | "-webkit-fill-available"),
        _ => true,
    }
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
        // Text runs left to right here.
        "float" | "clear" => {
            style.insert(name.into(), match value { "inline-start" => "left", "inline-end" => "right", v => v }.into());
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
        Combinator::LaterSibling => before(dom, node).any(|s| matches_compound(dom, s, compound) && matches_chain(dom, s, rest)),
    }
}

/// Element siblings before and after this one, first to last and last to first.
fn before(dom: &Dom, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    dom.nodes[id].parent.into_iter().flat_map(move |p| dom.nodes[p].children.iter().copied().take_while(move |&c| c != id)).filter(|&c| dom.is_element(c))
}
fn after(dom: &Dom, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    dom.nodes[id].parent.into_iter().flat_map(move |p| dom.nodes[p].children.iter().rev().copied().take_while(move |&c| c != id)).filter(|&c| dom.is_element(c))
}

thread_local!(static SCOPE: std::cell::Cell<NodeId> = const { std::cell::Cell::new(usize::MAX) });

fn some_below(dom: &Dom, n: NodeId, test: &dyn Fn(NodeId) -> bool) -> bool {
    dom.nodes[n].children.iter().any(|&c| dom.is_element(c) && (test(c) || some_below(dom, c, test)))
}
fn form_part(dom: &Dom, n: NodeId) -> bool {
    matches!(dom.tag(n), Some("input" | "button" | "select" | "textarea" | "option" | "optgroup" | "fieldset"))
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
        Pseudo::Never | Pseudo::Before | Pseudo::After => false,
        Pseudo::Scope => SCOPE.with(|s| s.get()) == node,
        Pseudo::Has(list) => {
            let was = SCOPE.with(|s| s.replace(node));
            let hit = list.iter().any(|q| match q.ancestors.last().map(|a| a.0) {
                Some(Combinator::NextSibling | Combinator::LaterSibling) => after(dom, node).any(|s| matches(dom, s, q) || (q.ancestors.len() > 1 && dom.descendants(s).into_iter().any(|d| matches(dom, d, q)))),
                _ => some_below(dom, node, &|d| matches(dom, d, q)),
            });
            SCOPE.with(|s| s.set(was));
            hit
        }
        Pseudo::Checked => match dom.tag(node) {
            Some("option") => dom.attr(node, "selected").is_some(),
            _ => dom.attr(node, "checked").is_some(),
        },
        Pseudo::Disabled => form_part(dom, node) && dom.attr(node, "disabled").is_some(),
        Pseudo::Enabled => form_part(dom, node) && dom.attr(node, "disabled").is_none(),
        Pseudo::Defined => dom.tag(node).is_none_or(|t| !t.contains('-') || dom.defined.contains(t)),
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
        Pseudo::NthChild(a, b) => nth_ok(before(dom, node).count() as i32 + 1, *a, *b),
        Pseudo::NthLastChild(a, b) => nth_ok(after(dom, node).count() as i32 + 1, *a, *b),
        Pseudo::NthOfType(a, b) => nth_ok(before(dom, node).filter(|&s| dom.tag(s) == Some(tag)).count() as i32 + 1, *a, *b),
        Pseudo::FirstOfType => !before(dom, node).any(|s| dom.tag(s) == Some(tag)),
        Pseudo::LastOfType => !after(dom, node).any(|s| dom.tag(s) == Some(tag)),
        Pseudo::OnlyChild => before(dom, node).next().is_none() && after(dom, node).next().is_none(),
        Pseudo::FirstChild => before(dom, node).next().is_none(),
        Pseudo::LastChild => {
            let sibs = &dom.nodes[dom.nodes[node].parent.unwrap_or(Dom::ROOT)].children;
            sibs.iter().rev().find(|&&s| dom.is_element(s)) == Some(&node)
        }
    })
}

/// The page with the boxes its style adds put in as elements of their own, after all the real ones. Nothing if there are none.
pub fn with_added(dom: &Dom, st: &Styles) -> Option<(Dom, Styles)> {
    if st.added.is_empty() {
        return None;
    }
    let (mut d, mut by) = (dom.clone(), st.by_node.clone());
    by.resize(d.nodes.len(), Arc::new(Style::new()));
    let mut list: Vec<_> = st.added.iter().filter(|a| a.1.get("display").is_none_or(|d| d != "none")).collect();
    list.sort_by_key(|a| *a.0);
    for (&(owner, end), style) in list {
        let text = style.get("content").map_or("", String::as_str);
        let picture = text.trim().strip_prefix("url(").and_then(|_| crate::layout::css_url(text));
        let id = d.nodes.len();
        let attrs = picture.clone().map(|p| vec![("src".to_string(), p)]).unwrap_or_default();
        d.nodes.push(crate::dom::Node { parent: Some(owner), children: vec![], data: NodeData::Element { tag: if picture.is_some() { "img".into() } else { "::box".into() }, attrs } });
        by.push(style.clone());
        let words = written(text, dom, owner);
        if picture.is_none() && !words.is_empty() {
            d.append(id, NodeData::Text(words));
            by.push(Arc::new(Style::new()));
        }
        let kids = &mut d.nodes[owner].children;
        if end == 0 { kids.insert(0, id) } else { kids.push(id) }
    }
    Some((d, Styles { by_node: by, added: Arc::default() }))
}

/// The words of a `content` value.
fn written(v: &str, dom: &Dom, n: NodeId) -> String {
    let (mut out, mut rest) = (String::new(), v.trim());
    while let Some(c) = rest.chars().next() {
        match c {
            '"' | '\'' => {
                let mut end = rest.len();
                let mut skip = false;
                for (i, ch) in rest.char_indices().skip(1) {
                    if skip { skip = false } else if ch == '\\' { skip = true } else if ch == c { end = i; break; }
                }
                out.push_str(&css::plain(&rest[1..end]));
                rest = rest.get(end + 1..).unwrap_or("");
            }
            // What follows a slash is for reading aloud.
            '/' => break,
            _ => {
                let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
                let word = &rest[..end];
                if let Some(a) = word.strip_prefix("attr(") { out.push_str(dom.attr(n, &a.trim_end_matches(')').to_ascii_lowercase()).unwrap_or("")); }
                match word { "open-quote" => out.push('\u{201C}'), "close-quote" => out.push('\u{201D}'), _ => {} }
                rest = &rest[end..];
            }
        }
        rest = rest.trim_start();
    }
    out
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
    fn boxes_the_sheet_adds_and_near_selectors() {
        let (dom, st) = styled("<style>b::before{content:'\\201C' attr(title) \";}\"} b:after{content:none} p:has(> i.x){color:red} p:has(+ p){margin-top:3px} x-a:not(:defined){display:none} input:checked{opacity:.5}</style><b title=T>m</b><p><i class=x></i></p><p><u><i class=x></i></u></p><x-a></x-a><input checked>");
        let (d, _) = with_added(&dom, &st).expect("boxes");
        assert_eq!(d.text_content(dom.find_tag("b")[0]), "\u{201C}T;}m");
        let p = dom.find_tag("p");
        assert_eq!((st.get(p[0], "color"), st.get(p[1], "color") == Some("red")), (Some("red"), false));
        assert_eq!((st.get(p[0], "margin-top"), st.get(p[1], "margin-top") == Some("3px")), (Some("3px"), false));
        assert_eq!(st.display(dom.find_tag("x-a")[0]), "none");
        assert_eq!(st.get(dom.find_tag("input")[0], "opacity"), Some(".5"));
    }

    #[test]
    fn values_nobody_knows_are_skipped() {
        let (dom, st) = styled("<style>b{white-space:pre-wrap;white-space:-moz-pre-wrap;color:red;color:rainbow;width:5px;width:-5px;float:inline-end}</style><b>m</b>");
        let b = dom.find_tag("b")[0];
        assert_eq!(["white-space", "color", "width", "float"].map(|k| st.get(b, k)), [Some("pre-wrap"), Some("red"), Some("5px"), Some("right")]);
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
