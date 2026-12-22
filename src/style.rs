//! Stage 2b: which rules apply to which element, and what each property ends up as.
//!
//! Order of precedence, lowest first: browser defaults, author rules by specificity then source
//! order, the `style` attribute, then `!important` declarations. Some properties inherit from the
//! parent when nothing sets them. Custom properties (`--x`) inherit and are substituted into `var()`.

use crate::css::{self, Combinator, Compound, Pseudo, Selector, Stylesheet, Viewport};
use crate::dom::{Dom, NodeData, NodeId};
use std::collections::HashMap;

pub type Style = HashMap<String, String>;

/// The browser's own stylesheet: what bare HTML looks like.
pub const UA_CSS: &str = "
head, script, style, title, meta, link, template, noscript, base, datalist, [hidden] { display: none }
html, body, div, p, h1, h2, h3, h4, h5, h6, ul, ol, li, dl, dt, dd, header, footer, main, section, nav, article, aside, figure,
figcaption, form, fieldset, blockquote, pre, address, hr, table, details, summary, dialog { display: block }
body { margin: 8px }
p, dl, blockquote, figure, pre { margin-top: 1em; margin-bottom: 1em }
ul, ol { margin-top: 1em; margin-bottom: 1em; padding-left: 40px }
blockquote, figure { margin-left: 40px; margin-right: 40px }
dd { margin-left: 40px }
h1 { font-size: 2em; margin-top: .67em; margin-bottom: .67em; font-weight: bold }
h2 { font-size: 1.5em; margin-top: .83em; margin-bottom: .83em; font-weight: bold }
h3 { font-size: 1.17em; margin-top: 1em; margin-bottom: 1em; font-weight: bold }
h4 { margin-top: 1.33em; margin-bottom: 1.33em; font-weight: bold }
h5 { font-size: .83em; margin-top: 1.67em; margin-bottom: 1.67em; font-weight: bold }
h6 { font-size: .67em; margin-top: 2.33em; margin-bottom: 2.33em; font-weight: bold }
b, strong, th { font-weight: bold }
i, em, cite, var, address { font-style: italic }
a { color: #0000ee; text-decoration: underline }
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

pub fn compute(dom: &Dom, author_css: &str, viewport: Viewport) -> Styles {
    let ua = css::parse(UA_CSS, viewport);
    let author = css::parse(author_css, viewport);
    let mut by_node: Vec<Style> = vec![Style::new(); dom.nodes.len()];
    // Parents always have a smaller index than their children, so one forward pass is enough.
    for id in 0..dom.nodes.len() {
        if !dom.is_element(id) {
            continue;
        }
        let parent = dom.nodes[id].parent.filter(|&p| dom.is_element(p));
        by_node[id] = compute_one(dom, id, parent.map(|p| &by_node[p]), &ua, &author);
    }
    Styles { by_node }
}

fn compute_one(dom: &Dom, id: NodeId, parent: Option<&Style>, ua: &Stylesheet, author: &Stylesheet) -> Style {
    // (important, origin, specificity, source order, name, value)
    let mut found: Vec<(bool, u8, (u32, u32, u32), usize, &str, &str)> = vec![];
    let mut order = 0;
    for (origin, sheet) in [(0u8, ua), (1u8, author)] {
        for rule in &sheet.rules {
            order += 1;
            let best = rule.selectors.iter().filter(|s| matches(dom, id, s)).map(Selector::specificity).max();
            if let Some(spec) = best {
                for d in &rule.declarations {
                    found.push((d.important, origin, spec, order, &d.name, &d.value));
                }
            }
        }
    }
    let inline = dom.attr(id, "style").map(css::parse_declarations).unwrap_or_default();
    for d in &inline {
        order += 1;
        found.push((d.important, 2, (0, 0, 0), order, &d.name, &d.value));
    }
    found.sort_by_key(|f| (f.0, f.1, f.2, f.3));

    let mut style = Style::new();
    if let Some(p) = parent {
        for (k, v) in p {
            if k.starts_with("--") || INHERITED.contains(&k.as_str()) {
                style.insert(k.clone(), v.clone());
            }
        }
    }
    let parent_font = parent.and_then(|p| p.get("font-size")).and_then(|v| v.strip_suffix("px")).and_then(|v| v.parse::<f32>().ok()).unwrap_or(16.0);
    let mut declared: Vec<(String, String)> = vec![];
    for (_, _, _, _, name, value) in found {
        if name.starts_with("--") {
            style.insert(name.to_string(), value.to_string());
        } else {
            declared.push((name.to_string(), value.to_string()));
        }
    }
    for (name, value) in declared {
        let value = substitute_vars(&value, &style, 0);
        match value.as_str() {
            "inherit" => {
                match parent.and_then(|p| p.get(&name)) {
                    Some(v) => style.insert(name, v.clone()),
                    None => style.remove(&name),
                };
            }
            "initial" | "unset" | "revert" => {
                if !(value == "unset" && INHERITED.contains(&name.as_str())) {
                    style.remove(&name);
                }
            }
            _ => expand_shorthand(&name, &value, &mut style),
        }
    }
    // Font size is resolved to pixels here, because every `em` below depends on it.
    let font = match style.get("font-size").map(String::as_str) {
        None => parent_font,
        Some(v) => font_size_px(v, parent_font),
    };
    style.insert("font-size".into(), format!("{font}px"));
    style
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
        _ => css::length_px(v, parent).unwrap_or(parent),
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
    let replacement = match style.get(name) {
        Some(v) => substitute_vars(v, style, depth + 1),
        None => fallback.map(|f| substitute_vars(f, style, depth + 1)).unwrap_or_default(),
    };
    let rest = if end < value.len() { &value[end + 1..] } else { "" };
    substitute_vars(&format!("{}{}{}", &value[..start], replacement, rest), style, depth + 1)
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
        "background" => {
            // Keep the whole value, and pull out a plain colour when there is one.
            for part in css::split_top(value, ' ') {
                if crate::color::parse(&part).is_some() {
                    style.insert("background-color".into(), part);
                }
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
