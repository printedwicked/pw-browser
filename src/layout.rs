//! Stage 3: computed styles -> boxes with a size and a position, flattened into a list of things to paint.
//!
//! Every box is laid out in its own coordinates and returned as a [`Frag`]; the parent moves it into place. Covers
//! block and inline flow, floats, flexbox, grid, tables, replaced elements and positioned boxes.

use crate::color::{self, Rgba};
use crate::shade::{self, Shade, Shadow};
use crate::css::{split_top, Viewport};
use crate::dom::{Dom, NodeData, NodeId};
use crate::length;
use crate::style::Styles;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Font {
    /// The CSS family list, as written.
    pub family: String,
    /// Tenths of a CSS pixel, so fonts can be compared and hashed.
    pub size10: u32,
    pub weight: u16,
    pub italic: bool,
    /// `letter-spacing`, in tenths of a CSS pixel.
    pub space10: i32,
}

/// What layout needs to know about the outside world.
pub trait Metrics {
    fn width(&mut self, text: &str, font: &Font) -> f32;
    /// (ascent, descent)
    fn vertical(&mut self, font: &Font) -> (f32, f32);
    /// Does one of the page's own fonts have this character?
    fn draws(&mut self, _c: char, _font: &Font) -> bool {
        false
    }
    /// Natural size of a loaded image.
    fn image(&self, src: &str) -> Option<(f32, f32)>;
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn intersect(self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect { x, y, w: ((self.x + self.w).min(o.x + o.w) - x).max(0.0), h: ((self.y + self.h).min(o.y + o.h) - y).max(0.0) }
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    Fill,
    Contain,
    Cover,
    /// Its own size, or smaller if that's what fits.
    Down,
    /// This wide and high in CSS pixels (its own size, or its own shape, where nothing is given), again and again
    /// across and down if asked.
    Size(Option<f32>, Option<f32>, bool, bool),
}

/// How a picture meets what is already drawn under it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Mix {
    #[default]
    Plain,
    Screen,
    Multiply,
}

/// Where a picture sits when it doesn't match its box (0 to 1 each way), how it mixes with what's under it, and a
/// fade from top to bottom: where it starts, how solid there, where it ends, how solid there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lay {
    pub at: (f32, f32),
    /// And this many CSS pixels further on.
    pub off: (f32, f32),
    pub mix: Mix,
    pub fade: Option<[f32; 4]>,
    /// How see-through, 0 to 1.
    pub solid: f32,
    /// `filter`, worked into one sum: for each of red, green and blue, how much of each goes in and what is added.
    pub filter: Option<[[f32; 4]; 3]>,
    /// How far the blur spreads, in CSS pixels.
    pub blur: f32,
    /// Only the picture's shape counts, filled with this.
    pub tint: Option<Rgba>,
}

pub const PLAIN: Lay = Lay { at: (0.5, 0.5), off: (0.0, 0.0), mix: Mix::Plain, fade: None, solid: 1.0, filter: None, blur: 0.0, tint: None };

#[derive(Debug, Clone)]
pub enum Paint {
    Rect { color: Rgba, radius: f32 },
    Gradient { shade: std::sync::Arc<Shade>, solid: f32, radius: f32 },
    /// Drawn round the box (or inside it), never under it.
    Shadow { shadow: Shadow, radius: f32 },
    /// Border: widths and colours in top, right, bottom, left order.
    Border { width: [f32; 4], color: [Rgba; 4], radius: f32 },
    Text { text: String, font: std::sync::Arc<Font>, color: Rgba, underline: bool, strike: bool },
    Image { src: String, fit: Fit, radius: f32, lay: Lay },
    Drawing { art: std::sync::Arc<crate::svg::Drawing>, lay: Lay },
}

#[derive(Debug, Clone)]
pub struct Item {
    pub r: Rect,
    /// Stays put in the window while the page scrolls under it.
    pub fixed: bool,
    pub clip: Option<Rect>,
    pub paint: Paint,
}

#[derive(Debug, Clone)]
pub struct Link {
    pub r: Rect,
    pub fixed: bool,
    pub href: String,
}

#[derive(Clone)]
pub struct Page {
    pub items: Vec<Item>,
    pub links: Vec<Link>,
    /// Things that can be typed in, ticked or pressed, in painting order.
    pub controls: Vec<(NodeId, Rect, bool)>,
    /// Every element's border box in painting order, one per line for inline ones. Last in each: is it fixed in the window?
    pub boxes: Vec<(NodeId, Rect, bool)>,
    /// `id` and `name` targets with their vertical position.
    pub anchors: Vec<(String, f32)>,
    pub width: f32,
    pub height: f32,
    pub background: Rgba,
}

struct Abs {
    node: NodeId,
    x: f32,
    y: f32,
    fixed: bool,
}

#[derive(Default)]
struct Frag {
    w: f32,
    h: f32,
    /// Margins: top, right, bottom, left. None = auto.
    m: [Option<f32>; 4],
    items: Vec<Item>,
    /// How many of `items`, from the front, are this box's own background and border.
    own: usize,
    /// Positioned content, painted later, by z-index.
    top: Vec<(i32, Item)>,
    links: Vec<Link>,
    anchors: Vec<(String, f32)>,
    abs: Vec<Abs>,
    baseline: Option<f32>,
}

impl Frag {
    fn shift(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for i in self.items.iter_mut().chain(self.top.iter_mut().map(|t| &mut t.1)) {
            i.r.x += dx;
            i.r.y += dy;
            if let Some(c) = &mut i.clip {
                c.x += dx;
                c.y += dy;
            }
        }
        for l in &mut self.links {
            l.r.x += dx;
            l.r.y += dy;
        }
        for a in &mut self.anchors {
            a.1 += dy;
        }
        for a in &mut self.abs {
            a.x += dx;
            a.y += dy;
        }
        if let Some(b) = &mut self.baseline {
            *b += dy;
        }
    }

    /// Move `child` to (x, y) and take over everything it paints.
    fn take(&mut self, mut child: Frag, x: f32, y: f32) {
        child.shift(x, y);
        self.items.append(&mut child.items);
        self.top.append(&mut child.top);
        self.links.append(&mut child.links);
        self.anchors.append(&mut child.anchors);
        self.abs.append(&mut child.abs);
    }

    fn margin(&self, side: usize) -> f32 {
        self.m[side].unwrap_or(0.0)
    }

    /// Everything drawn grows or shrinks around a point.
    fn scale(&mut self, ox: f32, oy: f32, sx: f32, sy: f32) {
        if (sx - 1.0).abs() < 1e-4 && (sy - 1.0).abs() < 1e-4 {
            return;
        }
        let k = sx.min(sy);
        let fit = |r: &mut Rect| *r = Rect::new(ox + (r.x - ox) * sx, oy + (r.y - oy) * sy, r.w * sx, r.h * sy);
        for i in self.items.iter_mut().chain(self.top.iter_mut().map(|t| &mut t.1)) {
            fit(&mut i.r);
            if let Some(c) = &mut i.clip {
                fit(c);
            }
            match &mut i.paint {
                Paint::Rect { radius, .. } | Paint::Gradient { radius, .. } | Paint::Image { radius, .. } => *radius *= k,
                Paint::Border { width, radius, .. } => {
                    *radius *= k;
                    *width = width.map(|w| w * k);
                }
                Paint::Shadow { shadow, radius } => {
                    *radius *= k;
                    (shadow.x, shadow.y, shadow.blur, shadow.spread) = (shadow.x * sx, shadow.y * sy, shadow.blur * k, shadow.spread * k);
                }
                Paint::Drawing { .. } => {}
                Paint::Text { font, .. } => {
                    let mut f = Font::clone(font);
                    f.size10 = ((f.size10 as f32 * k).round() as u32).max(1);
                    f.space10 = (f.space10 as f32 * k).round() as i32;
                    *font = std::sync::Arc::new(f);
                }
            }
        }
        self.links.iter_mut().for_each(|l| fit(&mut l.r));
        self.anchors.iter_mut().for_each(|a| a.1 = oy + (a.1 - oy) * sy);
        for a in &mut self.abs {
            (a.x, a.y) = (ox + (a.x - ox) * sx, oy + (a.y - oy) * sy);
        }
    }

    /// Stretch the box itself to a new height; its content stays where it is.
    fn grow(&mut self, h: f32) {
        let old = self.h;
        for i in &mut self.items[..self.own] {
            if (i.r.h - old).abs() < 0.6 {
                i.r.h = h;
            }
        }
        // Only its own: the element, and the link it may be.
        let mine = 1 + self.links.first().is_some_and(|l| !l.href.starts_with('\u{2}')) as usize;
        for l in self.links.iter_mut().take(mine) {
            if l.r.y == 0.0 && (l.r.h - old).abs() < 0.6 {
                l.r.h = h;
            }
        }
        self.h = h;
    }
}

#[derive(Default)]
struct Floats {
    v: Vec<(Rect, bool)>,
}

impl Floats {
    /// Free horizontal span at `y` between `x0` and `x1`.
    fn band(&self, y: f32, h: f32, x0: f32, x1: f32) -> (f32, f32) {
        let (mut a, mut b) = (x0, x1);
        for (r, left) in &self.v {
            if r.y < y + h.max(1.0) && r.y + r.h > y {
                if *left {
                    a = a.max(r.x + r.w)
                } else {
                    b = b.min(r.x)
                }
            }
        }
        (a, b)
    }
    fn next_edge(&self, y: f32) -> Option<f32> {
        self.v.iter().map(|(r, _)| r.y + r.h).filter(|e| *e > y + 0.01).min_by(f32::total_cmp)
    }
    fn clear(&self, which: &str) -> f32 {
        self.v.iter().filter(|(_, l)| which == "both" || (which == "left") == *l).map(|(r, _)| r.y + r.h).fold(0.0, f32::max)
    }
}

/// The formatting context a box is laid out in: its floats, and where the box sits among them.
struct Env<'a> {
    floats: &'a mut Floats,
    x: f32,
    y: f32,
}

#[derive(Default, Clone, Copy)]
struct Want {
    /// Border-box size imposed by the parent.
    w: Option<f32>,
    h: Option<f32>,
    /// Shrink to fit instead of filling the container.
    shrink: bool,
    /// Height of the containing block, for percentages.
    cbh: Option<f32>,
}

#[derive(Clone, Copy, Default)]
struct Edges {
    m: [Option<f32>; 4],
    p: [f32; 4],
    b: [f32; 4],
}

impl Edges {
    fn across(&self) -> f32 {
        self.p[1] + self.p[3] + self.b[1] + self.b[3]
    }
    fn down(&self) -> f32 {
        self.p[0] + self.p[2] + self.b[0] + self.b[2]
    }
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const MAX_DEPTH: u32 = 600;

/// How a run of inline text looks.
struct Look {
    font: std::sync::Arc<Font>,
    color: Rgba,
    bg: Option<Rgba>,
    underline: bool,
    strike: bool,
    link: Option<Rc<str>>,
    /// The element these words sit in.
    el: NodeId,
    line: f32,
    raise: f32,
    keep_lines: bool,
    no_wrap: bool,
    break_word: bool,
    hidden: bool,
    upper: u8,
}

enum Tok {
    Word(String, f32, Rc<Look>),
    Space(f32, Rc<Look>),
    Br(Rc<Look>),
    Gap(f32),
    Atom(Frag, u8),
    Out(NodeId),
    Anchor(String),
}

pub fn layout(dom: &Dom, styles: &Styles, vp: Viewport, metrics: &mut dyn Metrics) -> Page {
    if let Some((d, st)) = crate::style::with_added(dom, styles) {
        let mut p = layout(&d, &st, vp, metrics);
        p.boxes.retain(|b| b.0 < dom.nodes.len());
        return p;
    }
    let mut e = Engine { dom, st: styles, vp, m: metrics, widths: HashMap::new(), intr: HashMap::new(), blocky: HashMap::new(), depth: 0, relays: 0, tall: None };
    let root = dom.nodes[Dom::ROOT].children.iter().copied().find(|&c| dom.tag(c) == Some("html")).unwrap_or(Dom::ROOT);
    crate::length::set_root_px(if dom.is_element(root) { styles.font_px(root) } else { 16.0 });
    let mut floats = Floats::default();
    let mut f = Frag::default();
    if dom.is_element(root) {
        let r = e.boxed(root, vp.width, Want { cbh: Some(vp.height), ..Want::default() }, Some(Env { floats: &mut floats, x: 0.0, y: 0.0 }));
        let (x, y) = (r.margin(3), r.margin(0));
        f.h = r.h + y + r.margin(2);
        f.take(r, x, y);
    } else {
        // No <html> tag: lay out whatever is there.
        let kids = e.children(root);
        f.h = e.flow(root, &kids, vp.width, (false, false), Some(vp.height), &mut Env { floats: &mut floats, x: 0.0, y: 0.0 }, &mut f).0;
    }
    f.w = vp.width;
    let page_h = f.h.max(vp.height);
    e.place_abs(&mut f, vp.width, vp.height, true);
    // Stack: negative z-index, then normal content, then positioned content by z-index.
    let mut top = std::mem::take(&mut f.top);
    top.sort_by_key(|t| t.0);
    let split = top.iter().position(|t| t.0 >= 0).unwrap_or(top.len());
    let above = top.split_off(split);
    let mut items: Vec<Item> = top.into_iter().map(|t| t.1).collect();
    items.append(&mut f.items);
    items.extend(above.into_iter().map(|t| t.1));
    items.retain(|i| i.clip.map_or(true, |c| c.w > 0.0 && c.h > 0.0) && i.r.x.is_finite() && i.r.y.is_finite());
    let body = dom.find_tag("body").first().copied();
    let bg = |n: Option<NodeId>| n.and_then(|n| styles.get(n, "background-color")).and_then(color::parse).filter(|c| c.3 > 0);
    let height = items.iter().filter(|i| i.clip.is_none() && !i.fixed).map(|i| i.r.y + i.r.h).fold(page_h.min(f.h.max(1.0)), f32::max).min(2_000_000.0);
    let width = items.iter().filter(|i| i.clip.is_none() && !i.fixed).map(|i| i.r.x + i.r.w).fold(vp.width, f32::max).min(vp.width * 4.0);
    let (marks, links): (Vec<Link>, Vec<Link>) = f.links.into_iter().partition(|l| l.href.starts_with('\u{2}'));
    let boxes: Vec<(NodeId, Rect, bool)> = marks.into_iter().filter_map(|l| Some((l.href[1..].parse().ok()?, l.r, l.fixed))).collect();
    let (controls, links): (Vec<Link>, Vec<Link>) = links.into_iter().partition(|l| l.href.starts_with('\u{1}'));
    let controls = controls.into_iter().filter_map(|l| Some((l.href[1..].parse().ok()?, l.r, l.fixed))).collect();
    Page { items, links, controls, boxes, anchors: f.anchors, width, height, background: bg(Some(root).filter(|&r| dom.is_element(r))).or(bg(body)).unwrap_or(if styles.get(root, "color-scheme").is_some_and(|v| v.contains("dark") && !v.contains("light")) { Rgba(18, 18, 18, 255) } else { Rgba(255, 255, 255, 255) }) }
}

struct Engine<'a> {
    dom: &'a Dom,
    st: &'a Styles,
    vp: Viewport,
    m: &'a mut dyn Metrics,
    widths: HashMap<(std::sync::Arc<Font>, String), f32>,
    /// Outer (min-content, max-content) width per node.
    intr: HashMap<NodeId, (f32, f32)>,
    blocky: HashMap<NodeId, bool>,
    depth: u32,
    /// Height that percentages count from, for things standing in the line being laid out.
    tall: Option<f32>,
    relays: u32,
}

impl Engine<'_> {
    fn get(&self, n: NodeId, p: &str) -> &str {
        self.st.get(n, p).unwrap_or("")
    }

    fn len(&self, n: NodeId, p: &str, base: Option<f32>) -> Option<f32> {
        let v = self.st.get(n, p)?;
        length::resolve(v, self.st.font_px(n), base, self.vp).map(|x| x.clamp(-1e6, 1e6))
    }

    /// Element whose style applies to this node: itself, or its parent for text.
    fn styled(&self, n: NodeId) -> NodeId {
        if self.dom.is_element(n) { n } else { self.dom.nodes[n].parent.unwrap_or(n) }
    }

    fn edges(&self, n: NodeId, cbw: f32) -> Edges {
        let mut e = Edges::default();
        for (i, s) in SIDES.iter().enumerate() {
            let v = self.get(n, &format!("margin-{s}"));
            e.m[i] = if v == "auto" { None } else { Some(length::resolve(v, self.st.font_px(n), Some(cbw), self.vp).unwrap_or(0.0)) };
            e.p[i] = self.len(n, &format!("padding-{s}"), Some(cbw)).unwrap_or(0.0).max(0.0);
            let line = self.get(n, &format!("border-{s}-style"));
            if !matches!(line, "" | "none" | "hidden") {
                e.b[i] = match self.get(n, &format!("border-{s}-width")) {
                    "" | "medium" => 3.0,
                    "thin" => 1.0,
                    "thick" => 5.0,
                    v => length::resolve(v, self.st.font_px(n), None, self.vp).unwrap_or(0.0).max(0.0),
                };
            }
        }
        e
    }

    fn hidden_node(&self, n: NodeId) -> bool {
        match &self.dom.nodes[n].data {
            NodeData::Element { .. } => self.st.display(n) == "none" || (self.dom.tag(n) == Some("input") && self.dom.attr(n, "type").map_or(false, |t| t.eq_ignore_ascii_case("hidden"))),
            NodeData::Text(_) => false,
            _ => true,
        }
    }

    fn position(&self, n: NodeId) -> &str {
        if self.dom.is_element(n) { self.get(n, "position") } else { "" }
    }

    fn out_of_flow(&self, n: NodeId) -> bool {
        matches!(self.position(n), "absolute" | "fixed")
    }

    fn floated(&self, n: NodeId) -> bool {
        self.dom.is_element(n) && matches!(self.get(n, "float"), "left" | "right")
    }

    fn is_block(&mut self, n: NodeId) -> bool {
        if !self.dom.is_element(n) {
            return false;
        }
        if let Some(&b) = self.blocky.get(&n) {
            return b;
        }
        let b = match self.st.display(n) {
            "none" | "inline-block" | "inline-flex" | "inline-grid" | "inline-table" => false,
            // An inline element that wraps block content behaves as a block.
            "inline" | "contents" => {
                !matches!(self.dom.tag(n), Some("svg" | "img" | "button" | "select" | "textarea" | "video" | "canvas" | "iframe"))
                    && self.dom.nodes[n].children.clone().into_iter().any(|c| !self.out_of_flow(c) && !self.floated(c) && self.is_block(c))
            }
            _ => true,
        };
        self.blocky.insert(n, b);
        b
    }

    fn color(&self, n: NodeId, prop: &str) -> Option<Rgba> {
        match self.get(n, prop) {
            "" => None,
            "currentcolor" | "currentColor" => color::parse(self.get(n, "color")),
            v if v.contains('(') && v.to_ascii_lowercase().contains("currentcolor") => color::parse(&v.to_ascii_lowercase().replace("currentcolor", self.get(n, "color"))),
            v => color::parse(v),
        }
    }

    fn font(&self, n: NodeId) -> std::sync::Arc<Font> {
        let weight = match self.get(n, "font-weight") {
            "" | "normal" => 400,
            "bold" | "bolder" => 700,
            "lighter" => 300,
            v => v.parse::<f32>().map_or(400, |w| w.clamp(100.0, 900.0) as u16),
        };
        std::sync::Arc::new(Font {
            family: self.get(n, "font-family").to_string(),
            size10: (self.st.font_px(n).clamp(1.0, 600.0) * 10.0).round() as u32,
            weight,
            italic: matches!(self.get(n, "font-style"), "italic" | "oblique"),
            space10: self.len(n, "letter-spacing", None).map_or(0, |v| (v.clamp(-100.0, 200.0) * 10.0).round() as i32),
        })
    }

    fn look(&self, n: NodeId, link: Option<Rc<str>>, up: Option<&Look>) -> Look {
        let px = self.st.font_px(n);
        let line = match self.get(n, "line-height") {
            "" | "normal" => px * 1.2,
            // A sum of bare numbers is a multiple too.
            v if v.starts_with("calc(") && !v[5..].contains(|c: char| c.is_ascii_alphabetic() || c == '%') => length::resolve(v, px, None, self.vp).map_or(px * 1.2, |k| k * px),
            v => v.parse::<f32>().map(|k| k * px).ok().or_else(|| length::resolve(v, px, Some(px), self.vp)).unwrap_or(px * 1.2),
        };
        let deco = self.get(n, "text-decoration");
        let white = self.get(n, "white-space");
        Look {
            font: self.font(n),
            color: self.color(n, "color").unwrap_or(Rgba(0, 0, 0, 255)),
            bg: self.color(n, "background-color").filter(|c| c.3 > 0 && up.is_some()).or(up.and_then(|u| u.bg)),
            underline: deco.contains("underline") || (up.map_or(false, |u| u.underline) && !deco.contains("none")),
            strike: deco.contains("line-through") || up.map_or(false, |u| u.strike),
            link,
            el: n,
            line: line.max(0.0),
            raise: match self.get(n, "vertical-align") {
                "super" => px * 0.45,
                "sub" => -px * 0.2,
                _ => up.map_or(0.0, |u| u.raise),
            },
            keep_lines: white.starts_with("pre") || white == "break-spaces",
            no_wrap: matches!(white, "nowrap" | "pre"),
            break_word: matches!(self.get(n, "overflow-wrap"), "anywhere" | "break-word")
                || matches!(self.get(n, "word-break"), "break-all" | "break-word")
                || self.get(n, "word-wrap") == "break-word",
            hidden: matches!(self.get(n, "visibility"), "hidden" | "collapse"),
            upper: match self.get(n, "text-transform") {
                "uppercase" => 1,
                "lowercase" => 2,
                "capitalize" => 3,
                _ => 0,
            },
        }
    }

    fn text_width(&mut self, t: &str, f: &std::sync::Arc<Font>) -> f32 {
        let key = (f.clone(), t.to_string());
        if let Some(w) = self.widths.get(&key) {
            return *w;
        }
        let w = self.m.width(t, f);
        self.widths.insert(key, w);
        w
    }

    fn href(&self, n: NodeId) -> Option<Rc<str>> {
        // Controls travel with the links and are told apart at the end.
        if matches!(self.dom.tag(n), Some("input" | "textarea" | "select" | "button" | "label" | "summary")) {
            return Some(Rc::from(format!("\u{1}{n}")));
        }
        (self.dom.tag(n) == Some("a")).then(|| self.dom.attr(n, "href")).flatten().map(Rc::from)
    }

    fn link_above(&self, n: NodeId) -> Option<Rc<str>> {
        let mut cur = Some(n);
        while let Some(c) = cur {
            if let Some(h) = self.href(c) {
                return Some(h);
            }
            cur = self.dom.nodes[c].parent;
        }
        None
    }

    // ------------------------------------------------------------------ inline content

    fn tokens(&mut self, n: NodeId, look: &Rc<Look>, cbw: f32, out: &mut Vec<Tok>, space: &mut bool, measure: bool) {
        if self.hidden_node(n) || self.depth > MAX_DEPTH {
            return;
        }
        if let NodeData::Text(t) = &self.dom.nodes[n].data {
            let t = t.clone();
            self.words(&t, look, out, space);
            return;
        }
        if self.out_of_flow(n) || self.floated(n) {
            out.push(Tok::Out(n));
            return;
        }
        let tag = self.dom.tag(n).unwrap_or("").to_string();
        if tag == "br" {
            out.push(Tok::Br(look.clone()));
            *space = true;
            return;
        }
        if let Some(id) = self.dom.attr(n, "id").or_else(|| self.dom.attr(n, "name")) {
            out.push(Tok::Anchor(id.to_string()));
        }
        let display = self.st.display(n).to_string();
        let replaced = self.replaced(n);
        let boxy = (display == "inline" || display == "contents") && {
            let bg = self.color(n, "background-color").map_or(false, |c| c.3 > 0) || self.get(n, "background-image").contains('(');
            let e = self.edges(n, cbw);
            (bg && e.across() > 0.0 || e.b[0] + e.b[1] + e.b[3] > 0.0) && self.dom.text_content(n).trim().len() < 60
        };
        if replaced || boxy || display.starts_with("inline-") || !matches!(display.as_str(), "inline" | "contents") {
            let align = match self.get(n, "vertical-align") {
                "middle" => 1,
                "top" | "text-top" => 2,
                "bottom" | "text-bottom" => 3,
                _ => 0,
            };
            let f = if measure {
                let (min, max) = self.intrinsic(n);
                // The narrowest it can be travels as the height: nothing is drawn while measuring.
                Frag { w: max, h: min, ..Frag::default() }
            } else {
                self.boxed(n, cbw, Want { shrink: !self.sizeless(n), cbh: self.tall, ..Want::default() }, None)
            };
            out.push(Tok::Atom(f, align));
            *space = false;
            return;
        }
        let link = self.href(n).or_else(|| look.link.clone());
        let mine = Rc::new(self.look(n, link, Some(look)));
        let e = self.edges(n, cbw);
        let (l, r) = (e.m[3].unwrap_or(0.0) + e.p[3] + e.b[3], e.m[1].unwrap_or(0.0) + e.p[1] + e.b[1]);
        if l != 0.0 {
            out.push(Tok::Gap(l));
        }
        self.depth += 1;
        for c in self.dom.nodes[n].children.clone() {
            self.tokens(c, &mine, cbw, out, space, measure);
        }
        self.depth -= 1;
        if r != 0.0 {
            out.push(Tok::Gap(r));
        }
    }

    fn words(&mut self, t: &str, look: &Rc<Look>, out: &mut Vec<Tok>, space: &mut bool) {
        let mut word = String::new();
        let sp = self.text_width(" ", &look.font);
        let flush = |e: &mut Self, word: &mut String, out: &mut Vec<Tok>| {
            if word.is_empty() {
                return;
            }
            let w = std::mem::take(word);
            let w = match look.upper {
                1 => w.to_uppercase(),
                2 => w.to_lowercase(),
                3 => {
                    let mut c = w.chars();
                    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
                }
                _ => w,
            };
            let width = e.text_width(&w, &look.font);
            out.push(Tok::Word(w, width, look.clone()));
        };
        for c in t.chars() {
            match c {
                // Private-use characters are pictures in an icon font: nothing to draw without it.
                '\u{E000}'..='\u{F8FF}' if !self.m.draws(c, &look.font) => {}
                // Soft hyphens and joiners have no shape.
                '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{2060}' | '\r' => {}
                '\n' if look.keep_lines => {
                    flush(self, &mut word, out);
                    out.push(Tok::Br(look.clone()));
                    *space = false;
                }
                ' ' | '\t' if look.keep_lines => {
                    flush(self, &mut word, out);
                    out.push(Tok::Space(if c == '\t' { sp * 8.0 } else { sp }, look.clone()));
                    *space = false;
                }
                ' ' | '\t' | '\n' | '\x0c' => {
                    flush(self, &mut word, out);
                    if !*space {
                        out.push(Tok::Space(sp, look.clone()));
                    }
                    *space = true;
                }
                _ => {
                    word.push(c);
                    *space = false;
                    // Scripts without spaces may break after any character.
                    if matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xFF00..=0xFF60) {
                        flush(self, &mut word, out);
                        out.push(Tok::Space(0.0, look.clone()));
                    }
                }
            }
        }
        flush(self, &mut word, out);
    }

    /// Lay a run of inline nodes into lines. Returns the height used.
    fn lines(&mut self, block: NodeId, nodes: &[NodeId], w: f32, y0: f32, env: &mut Env, out: &mut Frag) -> f32 {
        let base = Rc::new(self.look(block, self.link_above(block), None));
        let (mut toks, mut space) = (vec![], true);
        for &n in nodes {
            self.tokens(n, &base, w, &mut toks, &mut space, false);
        }
        if !toks.iter().any(|t| !matches!(t, Tok::Space(_, l) if !l.keep_lines)) {
            return 0.0;
        }
        let align = match self.get(block, "text-align") {
            "center" | "-webkit-center" => 0.5,
            "right" | "end" => 1.0,
            _ => 0.0,
        };
        let indent = self.len(block, "text-indent", Some(w)).filter(|i| i.abs() < 400.0).unwrap_or(0.0);
        let mut y = y0;
        let mut line: Vec<(f32, Tok)> = vec![];
        let mut x = indent;
        let mut toks: std::collections::VecDeque<Tok> = toks.into();
        let mut band = env.floats.band(env.y + y, base.line, env.x, env.x + w);
        while let Some(t) = toks.pop_front() {
            match t {
                Tok::Out(n) if self.floated(n) => {
                    let used = if line.iter().all(|t| matches!(t.1, Tok::Space(..) | Tok::Anchor(_))) { y } else { y + base.line };
                    self.place_float(n, w, used, env, out);
                    band = env.floats.band(env.y + y, base.line, env.x, env.x + w);
                }
                Tok::Out(n) => out.abs.push(Abs { node: n, x: x + band.0 - env.x, y, fixed: self.position(n) == "fixed" }),
                Tok::Anchor(a) => out.anchors.push((a, y)),
                Tok::Br(l) => {
                    y += self.finish(&mut line, y, band, env.x, align, &base, l.line, out);
                    x = 0.0;
                    band = env.floats.band(env.y + y, base.line, env.x, env.x + w);
                }
                Tok::Gap(g) => {
                    line.push((x, Tok::Gap(g)));
                    x += g;
                }
                Tok::Space(g, l) => {
                    if !line.is_empty() || l.keep_lines {
                        line.push((x, Tok::Space(g, l)));
                        x += g;
                    }
                }
                t => {
                    // Everything up to the next space moves to the next line together.
                    let mut chunk = vec![t];
                    if !matches!(chunk[0], Tok::Atom(..)) {
                        while matches!(toks.front(), Some(Tok::Word(..) | Tok::Gap(_))) {
                            chunk.push(toks.pop_front().unwrap());
                        }
                    }
                    let size = |t: &Tok| match t {
                        Tok::Word(_, w, _) | Tok::Gap(w) => *w,
                        Tok::Atom(f, _) => f.w + f.margin(1) + f.margin(3),
                        _ => 0.0,
                    };
                    let cw: f32 = chunk.iter().map(size).sum();
                    let fixed = match &chunk[0] { Tok::Word(_, _, l) => l.no_wrap, _ => base.no_wrap };
                    let has = line.iter().any(|t| matches!(t.1, Tok::Word(..) | Tok::Atom(..)));
                    if x + cw > band.1 - band.0 + 0.5 && !(fixed && has && (base.no_wrap || !matches!(line.last(), Some((_, Tok::Atom(..)))))) {
                        if has {
                            y += self.finish(&mut line, y, band, env.x, align, &base, 0.0, out);
                            x = 0.0;
                            band = env.floats.band(env.y + y, base.line, env.x, env.x + w);
                        }
                        // Beside a float with too little room: go below it.
                        while cw > band.1 - band.0 && (band.0 > env.x || band.1 < env.x + w) {
                            let Some(next) = env.floats.next_edge(env.y + y) else { break };
                            y = next - env.y;
                            band = env.floats.band(env.y + y, base.line, env.x, env.x + w);
                        }
                        // One long word that may be cut.
                        if cw > band.1 - band.0 && chunk.len() == 1 {
                            if let Tok::Word(text, _, l) = &chunk[0] {
                                if l.break_word && text.chars().count() > 1 {
                                    let (mut head, l) = (String::new(), l.clone());
                                    for c in text.chars() {
                                        head.push(c);
                                        if self.m.width(&head, &l.font) > (band.1 - band.0).max(1.0) && head.chars().count() > 1 {
                                            head.pop();
                                            break;
                                        }
                                    }
                                    let tail = text[head.len()..].to_string();
                                    if !tail.is_empty() {
                                        let tw = self.text_width(&tail, &l.font);
                                        toks.push_front(Tok::Word(tail, tw, l.clone()));
                                    }
                                    let hw = self.text_width(&head, &l.font);
                                    chunk = vec![Tok::Word(head, hw, l)];
                                }
                            }
                        }
                    }
                    for t in chunk {
                        let s = size(&t);
                        line.push((x, t));
                        x += s;
                    }
                }
            }
        }
        y += self.finish(&mut line, y, band, env.x, align, &base, 0.0, out);
        y - y0
    }

    /// Put one line's pieces on a common baseline. Returns the line's height.
    #[allow(clippy::too_many_arguments)]
    fn finish(&mut self, line: &mut Vec<(f32, Tok)>, y: f32, band: (f32, f32), x0: f32, align: f32, base: &Rc<Look>, min: f32, out: &mut Frag) -> f32 {
        while matches!(line.last(), Some((_, Tok::Space(..)))) {
            line.pop();
        }
        let mut line = std::mem::take(line);
        if line.is_empty() {
            return min;
        }
        let (mut above, mut below, mut tall) = (0.0f32, 0.0f32, 0.0f32);
        let mut end = 0.0f32;
        for (x, t) in &line {
            match t {
                Tok::Word(_, w, l) => {
                    let (a, d) = self.m.vertical(&l.font);
                    let half = (l.line - a - d) / 2.0;
                    above = above.max(a + half + l.raise);
                    below = below.max(d + half - l.raise);
                    end = end.max(x + w);
                }
                Tok::Atom(f, al) => {
                    let h = f.h + f.margin(0) + f.margin(2);
                    match al {
                        0 => {
                            let b = f.baseline.map_or(h, |b| b + f.margin(0));
                            above = above.max(b);
                            below = below.max(h - b);
                        }
                        1 => {
                            let mid = base.font.size10 as f32 / 10.0 * 0.25;
                            above = above.max(h / 2.0 + mid);
                            below = below.max(h / 2.0 - mid);
                        }
                        _ => tall = tall.max(h),
                    }
                    end = end.max(x + f.w + f.margin(1) + f.margin(3));
                }
                Tok::Gap(g) => end = end.max(x + g),
                _ => {}
            }
        }
        // The block's own font sets a minimum line, except, in old pages, for a line of nothing but images and boxes.
        if self.dom.strict && line.iter().any(|t| matches!(t.1, Tok::Atom(..))) || line.iter().any(|t| matches!(t.1, Tok::Word(..))) {
            let (a, d) = self.m.vertical(&base.font);
            let half = (base.line - a - d) / 2.0;
            above = above.max(a + half);
            below = below.max(d + half);
        }
        let height = (above + below).max(tall).max(min);
        let dx = band.0 - x0 + ((band.1 - band.0 - end) * align).max(0.0);
        let baseline = y + above;
        out.baseline = Some(baseline);
        let mut run: Option<(f32, f32, String, Rc<Look>)> = None;
        let mut items: Vec<Item> = vec![];
        let mut links: Vec<Link> = vec![];
        let mut emit = |e: &mut Self, r: Option<(f32, f32, String, Rc<Look>)>| {
            let Some((x, w, text, l)) = r else { return };
            let (a, d) = e.m.vertical(&l.font);
            let r = Rect::new(x + dx, baseline - a - l.raise, w, a + d);
            links.push(Link { r, fixed: false, href: format!("\u{2}{}", l.el) });
            if let Some(h) = &l.link {
                links.push(Link { r, fixed: false, href: h.to_string() });
            }
            if l.hidden {
                return;
            }
            if let Some(bg) = l.bg {
                items.push(Item { r, fixed: false, clip: None, paint: Paint::Rect { color: bg, radius: 0.0 } });
            }
            items.push(Item { r, fixed: false, clip: None, paint: Paint::Text { text, font: l.font.clone(), color: l.color, underline: l.underline, strike: l.strike } });
        };
        let mut frags = vec![];
        let mut pending: Option<(f32, Rc<Look>)> = None;
        for (x, t) in line.drain(..) {
            match t {
                Tok::Word(s, w, l) => {
                    match &mut run {
                        Some((rx, rw, text, rl)) if Rc::ptr_eq(rl, &l) => {
                            if pending.is_some() {
                                text.push(' ');
                            }
                            text.push_str(&s);
                            *rw = x + w - *rx;
                        }
                        _ => {
                            emit(self, run.take());
                            run = Some((x, w, s, l));
                        }
                    }
                    pending = None;
                }
                Tok::Space(g, l) if l.keep_lines || g == 0.0 => {
                    emit(self, run.take());
                    pending = None;
                }
                Tok::Space(g, l) => pending = Some((g, l)),
                Tok::Atom(f, al) => {
                    emit(self, run.take());
                    let h = f.h + f.margin(0) + f.margin(2);
                    let top = match al {
                        0 => baseline - f.baseline.map_or(h, |b| b + f.margin(0)),
                        1 => baseline - h / 2.0 - base.font.size10 as f32 / 40.0,
                        2 => y,
                        _ => y + height - h,
                    };
                    frags.push((x + dx + f.margin(3), top + f.margin(0), f));
                }
                _ => {
                    emit(self, run.take());
                    pending = None;
                }
            }
        }
        emit(self, run.take());
        out.items.append(&mut items);
        out.links.append(&mut links);
        for (x, y, f) in frags {
            out.take(f, x, y);
        }
        height
    }

    fn place_float(&mut self, n: NodeId, w: f32, y: f32, env: &mut Env, out: &mut Frag) {
        let f = self.boxed(n, w, Want { shrink: true, cbh: self.tall, ..Want::default() }, None);
        let left = self.get(n, "float") == "left";
        let (fw, fh) = (f.w + f.margin(1) + f.margin(3), f.h + f.margin(0) + f.margin(2));
        let mut fy = env.y + y.max(env.floats.clear(self.get(n, "clear")) - env.y);
        // Not above an earlier float.
        fy = env.floats.v.iter().map(|(r, _)| r.y).fold(fy, f32::max);
        let mut band = env.floats.band(fy, fh, env.x, env.x + w);
        while fw > band.1 - band.0 + 0.5 {
            let Some(next) = env.floats.next_edge(fy) else { break };
            fy = next;
            band = env.floats.band(fy, fh, env.x, env.x + w);
        }
        let fx = if left { band.0 } else { band.1 - fw };
        env.floats.v.push((Rect::new(fx, fy, fw, fh), left));
        let (ml, mt) = (f.margin(3), f.margin(0));
        out.take(f, fx - env.x + ml, fy - env.y + mt);
    }

    // ------------------------------------------------------------------ block content

    /// Lay out children one under another, with inline runs between them turned into lines.
    /// Returns (height, margin that sticks out at the top, margin that sticks out at the bottom).
    fn flow(&mut self, block: NodeId, nodes: &[NodeId], w: f32, open: (bool, bool), cbh: Option<f32>, env: &mut Env, out: &mut Frag) -> (f32, f32, f32) {
        let (mut y, mut run) = (0.0f32, vec![]);
        // Margin waiting to be collapsed with the next one.
        let mut gap = 0.0f32;
        let (mut first, mut top_margin) = (true, 0.0f32);
        for &n in nodes {
            if self.hidden_node(n) {
                continue;
            }
            let block_child = self.dom.is_element(n) && !self.out_of_flow(n) && !self.floated(n) && self.is_block(n);
            if !block_child {
                run.push(n);
                continue;
            }
            if !run.is_empty() {
                let run = std::mem::take(&mut run);
                let was = std::mem::replace(&mut self.tall, cbh);
                let h = self.lines(block, &run, w, y + gap, env, out);
                self.tall = was;
                if h > 0.0 {
                    y += gap + h;
                    gap = 0.0;
                    first = false;
                }
            }
            let e = self.edges(n, w);
            let mt = e.m[0].unwrap_or(0.0);
            let clear = self.get(n, "clear").to_string();
            let clear_y = if matches!(clear.as_str(), "left" | "right" | "both") { env.floats.clear(&clear) - env.y } else { f32::MIN };
            let guess = if first && open.0 { 0.0 } else { collapse(gap, mt) };
            let at = (y + guess).max(clear_y);
            // A box with its own formatting context sits beside floats; any other box runs under them and only its
            // lines get shorter.
            let own = self.own_context(n);
            let (mut bx, mut bw) = (0.0, w);
            if own && !env.floats.v.is_empty() {
                let (min, _) = self.intrinsic(n);
                let mut yy = env.y + at;
                loop {
                    let band = env.floats.band(yy, 1.0, env.x, env.x + w);
                    if band.1 - band.0 >= min.min(w) || (band.0 <= env.x && band.1 >= env.x + w) {
                        bx = band.0 - env.x;
                        bw = band.1 - band.0;
                        break;
                    }
                    match env.floats.next_edge(yy) {
                        Some(next) => yy = next,
                        None => break,
                    }
                }
            }
            let f = {
                let inner = Env { floats: env.floats, x: env.x + bx, y: env.y + at };
                self.boxed(n, bw, Want { cbh, ..Want::default() }, if own { None } else { Some(inner) })
            };
            let mt = f.margin(0);
            let at = if first && open.0 {
                top_margin = collapse(gap, mt);
                y.max(clear_y)
            } else {
                (y + collapse(gap, mt)).max(clear_y)
            };
            let x = match (f.m[3], f.m[1]) {
                (None, None) => ((bw - f.w) / 2.0).max(0.0),
                (None, Some(r)) => (bw - f.w - r).max(0.0),
                (Some(l), _) if self.get(block, "text-align") == "-webkit-center" => l.max((bw - f.w) / 2.0),
                (Some(l), _) => l,
            };
            let empty = f.h == 0.0;
            y = at + f.h;
            if empty && first && open.0 {
                gap = collapse(top_margin, f.margin(2));
            } else {
                gap = if empty { collapse(collapse(gap, mt), f.margin(2)) } else { f.margin(2) };
                if empty {
                    y = at - collapse(0.0, mt).max(0.0).min(at);
                }
                first = false;
            }
            out.take(f, bx + x, at);
        }
        if !run.is_empty() {
            let was = std::mem::replace(&mut self.tall, cbh);
                let h = self.lines(block, &run, w, y + gap, env, out);
                self.tall = was;
            if h > 0.0 {
                y += gap + h;
                gap = 0.0;
            }
        }
        if open.1 { (y, top_margin, gap) } else { (y + gap, top_margin, 0.0) }
    }

    fn own_context(&self, n: NodeId) -> bool {
        matches!(self.st.display(n), "flex" | "grid" | "table" | "flow-root" | "inline-block" | "inline-flex" | "inline-grid" | "table-cell")
            || self.clips(n)
            || self.replaced(n)
    }

    fn clips(&self, n: NodeId) -> bool {
        !matches!(self.dom.tag(n), Some("html" | "body"))
            && ["overflow", "overflow-x", "overflow-y"].iter().any(|p| matches!(self.get(n, p).split(' ').next(), Some("hidden" | "auto" | "scroll" | "clip")))
    }

    fn replaced(&self, n: NodeId) -> bool {
        matches!(self.dom.tag(n), Some("img" | "svg" | "video" | "canvas" | "iframe" | "input" | "textarea" | "select" | "hr" | "object" | "embed" | "progress" | "meter"))
            && self.dom.tag(n) != Some("hr")
    }

    /// An inline drawing with a `viewBox` and no size of its own.
    fn sizeless(&self, n: NodeId) -> bool {
        // A share of the box it's in is no size of its own.
        let own = |k: &str| self.dom.attr(n, k).is_some_and(|v| !v.trim().ends_with('%') && v.trim() != "auto");
        self.dom.tag(n) == Some("svg") && !own("width") && !own("height") && self.dom.attr(n, "viewbox").or(self.dom.attr(n, "viewBox")).is_some()
    }

    /// Natural content size of a replaced element.
    fn natural(&mut self, n: NodeId) -> (f32, f32, bool) {
        let num = |v: Option<&str>| v.and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
        match self.dom.tag(n).unwrap_or("") {
            "img" | "video" => {
                let got = self.source(n).and_then(|s| self.m.image(&s));
                let (aw, ah) = (num(self.dom.attr(n, "width")), num(self.dom.attr(n, "height")));
                match (got, aw, ah) {
                    (Some((w, h)), _, _) => (w, h, true),
                    (None, Some(w), Some(h)) => (w, h, true),
                    (None, Some(w), None) => (w, 0.0, false),
                    _ if self.dom.tag(n) == Some("video") => (300.0, 150.0, true),
                    _ => (0.0, 0.0, false),
                }
            }
            "svg" => {
                let vb: Vec<f32> = self.dom.attr(n, "viewbox").or(self.dom.attr(n, "viewBox")).unwrap_or("").split(|c: char| c == ',' || c.is_whitespace()).filter_map(|x| x.parse().ok()).collect();
                match (num(self.dom.attr(n, "width")), num(self.dom.attr(n, "height"))) {
                    (Some(w), Some(h)) => (w, h, true),
                    _ if vb.len() == 4 && vb[3] > 0.0 => (vb[2].min(300.0), vb[3] * vb[2].min(300.0) / vb[2].max(1.0), true),
                    _ => (24.0, 24.0, true),
                }
            }
            "canvas" => (num(self.dom.attr(n, "width")).unwrap_or(300.0), num(self.dom.attr(n, "height")).unwrap_or(150.0), true),
            "iframe" | "object" | "embed" => (300.0, 150.0, false),
            "textarea" => (num(self.dom.attr(n, "cols")).unwrap_or(20.0) * 8.0, num(self.dom.attr(n, "rows")).unwrap_or(2.0) * 18.0, false),
            "select" => (120.0, 18.0, false),
            "progress" | "meter" => (160.0, 14.0, false),
            _ => match self.dom.attr(n, "type").unwrap_or("text") {
                "hidden" => (0.0, 0.0, false),
                "checkbox" | "radio" => (13.0, 13.0, false),
                "submit" | "button" | "reset" => {
                    let f = self.font(n);
                    let label = self.label(n);
                    (self.text_width(&label, &f) + 16.0, self.st.font_px(n) * 1.35, false)
                }
                _ => (num(self.dom.attr(n, "size")).unwrap_or(20.0) * 8.0, self.st.font_px(n) * 1.35, false),
            },
        }
    }

    fn label(&self, n: NodeId) -> String {
        let v = self.dom.attr(n, "value").unwrap_or("");
        match (self.dom.attr(n, "type").unwrap_or("text"), v) {
            ("submit", "") => "Submit".into(),
            ("reset", "") => "Reset".into(),
            _ => v.to_string(),
        }
    }

    /// The image address this engine will ask for.
    fn source(&self, n: NodeId) -> Option<String> {
        image_source(self.dom, n)
    }

    /// Outer width range: (min-content, max-content), margins included.
    fn intrinsic(&mut self, n: NodeId) -> (f32, f32) {
        if let Some(&r) = self.intr.get(&n) {
            return r;
        }
        if self.depth > MAX_DEPTH || self.hidden_node(n) {
            return (0.0, 0.0);
        }
        self.depth += 1;
        let r = self.intrinsic_inner(n);
        self.depth -= 1;
        self.intr.insert(n, r);
        r
    }

    fn intrinsic_inner(&mut self, n: NodeId) -> (f32, f32) {
        if !self.dom.is_element(n) {
            let p = self.styled(n);
            return self.run_width(p, &[n]);
        }
        let e = self.edges(n, 0.0);
        let margins = e.m[1].unwrap_or(0.0) + e.m[3].unwrap_or(0.0);
        let border_box = self.get(n, "box-sizing") == "border-box";
        let extra = if border_box { 0.0 } else { e.across() };
        let (min, max);
        if let Some(w) = self.len(n, "width", None) {
            (min, max) = (w + extra, w + extra);
        } else if self.replaced(n) {
            let (mut w, h, ratio) = self.natural(n);
            if let (Some(hh), true) = (self.len(n, "height", None), ratio && h > 0.0) {
                w = hh * w / h;
            }
            let pct = self.get(n, "width").ends_with('%') || self.get(n, "max-width").ends_with('%');
            (min, max) = (if pct { 0.0 } else { w + e.across() }, w + e.across());
        } else {
            let kids: Vec<NodeId> = self.dom.nodes[n].children.iter().copied().filter(|&c| !self.hidden_node(c) && !self.out_of_flow(c)).collect();
            let display = self.st.display(n).to_string();
            let gap = self.len(n, "column-gap", None).unwrap_or(0.0);
            let (mut lo, mut hi) = (0.0f32, 0.0f32);
            match display.trim_start_matches("inline-") {
                "flex" if !self.get(n, "flex-direction").starts_with("column") => {
                    let kids: Vec<_> = kids.into_iter().filter(|&c| !self.blank(c)).collect();
                    let wrap = self.get(n, "flex-wrap").starts_with("wrap");
                    for (i, &c) in kids.iter().enumerate() {
                        let (a, b) = self.intrinsic(c);
                        let g = if i > 0 { gap } else { 0.0 };
                        lo = if wrap { lo.max(a) } else { lo + a + g };
                        hi += b + g;
                    }
                }
                "flex" => {
                    for c in kids {
                        let (a, b) = self.intrinsic(c);
                        (lo, hi) = (lo.max(a), hi.max(b));
                    }
                }
                "grid" => {
                    let (mut a, mut b) = (0.0f32, 0.0f32);
                    for &c in &kids {
                        let (x, y) = self.intrinsic(c);
                        (a, b) = (a.max(x), b.max(y));
                    }
                    let tracks = self.tracks(self.get(n, "grid-template-columns"), n, 1.0, gap).len().max(1) as f32;
                    let auto = self.get(n, "grid-template-columns").contains("auto-fi");
                    (lo, hi) = if auto { (a, b * kids.len() as f32) } else { (a * tracks + gap * (tracks - 1.0), b * tracks + gap * (tracks - 1.0)) };
                }
                "table" => {
                    let t = self.table_cells(n);
                    let cols = self.table_columns(&t);
                    let sp = self.len(n, "border-spacing", None).unwrap_or(0.0) * (cols.len() as f32 + 1.0);
                    lo = cols.iter().map(|c| c.0).sum::<f32>() + sp;
                    hi = cols.iter().map(|c| c.1).sum::<f32>() + sp;
                }
                _ => {
                    let (mut run, mut floats) = (vec![], 0.0);
                    for c in kids {
                        if self.floated(c) {
                            let (a, b) = self.intrinsic(c);
                            lo = lo.max(a);
                            floats += b;
                        } else if self.is_block(c) {
                            let r = self.run_width(n, &std::mem::take(&mut run));
                            let (a, b) = self.intrinsic(c);
                            (lo, hi) = (lo.max(a).max(r.0), hi.max(b).max(r.1));
                        } else {
                            run.push(c);
                        }
                    }
                    let r = self.run_width(n, &run);
                    (lo, hi) = (lo.max(r.0), hi.max(r.1) + floats);
                }
            }
            if self.clips(n) {
                lo = lo.min(20.0);
            }
            (min, max) = (lo + e.across(), hi + e.across());
        }
        let floor = self.len(n, "min-width", None).map_or(0.0, |w| w + extra);
        let ceil = self.len(n, "max-width", None).map_or(f32::MAX, |w| w + extra);
        (min.min(ceil).max(floor) + margins, max.min(ceil).max(floor) + margins)
    }

    fn run_width(&mut self, block: NodeId, nodes: &[NodeId]) -> (f32, f32) {
        if nodes.is_empty() {
            return (0.0, 0.0);
        }
        let look = Rc::new(self.look(block, None, None));
        let (mut toks, mut space) = (vec![], true);
        for &n in nodes {
            self.tokens(n, &look, 0.0, &mut toks, &mut space, true);
        }
        let (mut lo, mut hi, mut word, mut line, mut trail) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for t in toks {
            match t {
                Tok::Word(_, w, l) => {
                    word += w;
                    line += trail + w;
                    trail = 0.0;
                    if !l.break_word {
                        lo = lo.max(word);
                    }
                }
                Tok::Gap(w) => {
                    word += w;
                    line += w;
                }
                Tok::Atom(f, _) => {
                    word = if look.no_wrap { word + f.w } else { 0.0 };
                    lo = lo.max(f.h).max(word);
                    line += trail + f.w;
                    trail = 0.0;
                }
                Tok::Space(w, l) => {
                    trail += w;
                    if l.no_wrap { word += w } else { word = 0.0 }
                }
                Tok::Br(_) => {
                    hi = hi.max(line);
                    (line, word, trail) = (0.0, 0.0, 0.0);
                }
                _ => {}
            }
        }
        (lo, hi.max(line).max(lo) + 0.01)
    }

    fn blank(&self, n: NodeId) -> bool {
        matches!(&self.dom.nodes[n].data, NodeData::Text(t) if t.trim().is_empty())
    }

    // ------------------------------------------------------------------ any box

    fn boxed(&mut self, n: NodeId, cbw: f32, want: Want, env: Option<Env>) -> Frag {
        if self.depth > MAX_DEPTH {
            return Frag::default();
        }
        if !self.dom.is_element(n) {
            // Loose text inside a flex or grid container.
            let p = self.styled(n);
            let (_, max) = self.intrinsic(n);
            let w = want.w.unwrap_or(if want.shrink { max.min(cbw) } else { cbw });
            let (mut f, mut fl) = (Frag { w, m: [Some(0.0); 4], ..Frag::default() }, Floats::default());
            f.h = self.lines(p, &[n], w, 0.0, &mut Env { floats: &mut fl, x: 0.0, y: 0.0 }, &mut f);
            return f;
        }
        self.depth += 1;
        let f = self.boxed_inner(n, cbw, want, env);
        self.depth -= 1;
        f
    }

    fn boxed_inner(&mut self, n: NodeId, cbw: f32, want: Want, env: Option<Env>) -> Frag {
        let mut e = self.edges(n, cbw);
        let border_box = self.get(n, "box-sizing") == "border-box";
        let (dx, dy) = (if border_box { e.across() } else { 0.0 }, if border_box { e.down() } else { 0.0 });
        let avail = (cbw - e.m[1].unwrap_or(0.0) - e.m[3].unwrap_or(0.0) - e.across()).max(0.0);
        let display = self.st.display(n).to_string();
        let inner = display.trim_start_matches("inline-").to_string();
        let replaced = self.replaced(n);
        let min_w = self.len(n, "min-width", Some(cbw)).map_or(0.0, |v| (v - dx).max(0.0));
        let max_w = self.len(n, "max-width", Some(cbw)).map_or(f32::MAX, |v| (v - dx).max(0.0));
        let min_h = self.len(n, "min-height", want.cbh).map_or(0.0, |v| (v - dy).max(0.0));
        let max_h = self.len(n, "max-height", want.cbh).map_or(f32::MAX, |v| (v - dy).max(0.0));
        let css_w = self.len(n, "width", Some(cbw)).map(|v| (v - dx).max(0.0));
        let css_h = self.len(n, "height", want.cbh).map(|v| (v - dy).max(0.0));
        let ratio = self.get(n, "aspect-ratio").to_string();
        let ratio = {
            let r = ratio.trim_start_matches("auto").trim();
            let mut p = r.split('/').map(|x| x.trim().parse::<f32>().ok());
            match (p.next().flatten(), p.next()) {
                (Some(a), Some(Some(b))) if b > 0.0 && a > 0.0 => Some(a / b),
                (Some(a), None) if a > 0.0 => Some(a),
                _ => None,
            }
        };

        let (w, mut fixed_h);
        if replaced {
            let (nw, nh, keep) = self.natural(n);
            let r = ratio.or(if keep && nh > 0.0 && nw > 0.0 { Some(nw / nh) } else { None });
            let fw = want.w.map(|v| (v - e.across()).max(0.0)).or(css_w);
            let fh = want.h.map(|v| (v - e.down()).max(0.0)).or(css_h);
            let clamp_w = |v: f32| v.min(max_w).max(min_w);
            let clamp_h = |v: f32| v.min(max_h).max(min_h);
            // Limits on one side carry over to the other through the picture's shape, as CSS 2.1 section 10.4 has it.
            let (rw, rh) = match (fw, fh, r) {
                (Some(a), Some(b), _) => (clamp_w(a), clamp_h(b)),
                (Some(a), None, Some(r)) => (clamp_w(a), clamp_h(clamp_w(a) / r)),
                (Some(a), None, None) => (clamp_w(a), clamp_h(nh)),
                (None, Some(b), Some(r)) => (clamp_w(clamp_h(b) * r), clamp_h(b)),
                (None, Some(b), None) => (clamp_w(nw), clamp_h(b)),
                (None, None, Some(r)) => {
                    // A drawing with a shape but no size takes the room there is.
                    let mut a = clamp_w(if self.sizeless(n) && !want.shrink { avail } else { nw });
                    if a / r > max_h {
                        a = (max_h * r).max(min_w);
                    } else if a / r < min_h {
                        a = (min_h * r).min(max_w);
                    }
                    (a, clamp_h(a / r))
                }
                (None, None, None) => (clamp_w(nw), clamp_h(nh)),
            };
            (w, fixed_h) = (rw, Some(rh));
        } else {
            let mut v = match (want.w, css_w) {
                (Some(v), _) => (v - e.across()).max(0.0),
                (None, Some(v)) => v,
                (None, None) if want.shrink || inner == "table" => {
                    let (lo, hi) = self.intrinsic(n);
                    let z = self.edges(n, 0.0);
                    let out = z.across() + z.m[1].unwrap_or(0.0) + z.m[3].unwrap_or(0.0);
                    let auto_ratio = ratio.filter(|_| hi <= out).zip(css_h).map(|(r, h)| r * h);
                    auto_ratio.unwrap_or((hi - out).min(avail).max((lo - out).min(avail.max(lo - out))).max(0.0))
                }
                _ => match self.get(n, "width") {
                    "max-content" | "fit-content" | "min-content" | "-moz-fit-content" => {
                        let (lo, hi) = self.intrinsic(n);
                        let z = self.edges(n, 0.0);
                    let out = z.across() + z.m[1].unwrap_or(0.0) + z.m[3].unwrap_or(0.0);
                        match self.get(n, "width") {
                            "min-content" => lo - out,
                            "max-content" => hi - out,
                            _ => (hi - out).min(avail),
                        }
                        .max(0.0)
                    }
                    _ => avail,
                },
            };
            if want.w.is_none() {
                v = v.min(max_w).max(min_w);
            }
            w = v;
            fixed_h = want.h.map(|v| (v - e.down()).max(0.0)).or(css_h.map(|h| h.min(max_h).max(min_h)));
            if fixed_h.is_none() {
                fixed_h = ratio.map(|r| w / r).filter(|_| self.dom.nodes[n].children.iter().all(|&c| self.blank(c) || self.out_of_flow(c) || self.replaced(c)));
            }
        }
        let bw = w + e.across();
        // A box narrower than its container with one `auto` margin is pushed by it; flow() handles that.
        let (px, py) = (e.b[3] + e.p[3], e.b[0] + e.p[0]);
        let mut c = Frag { w: bw, ..Frag::default() };
        let kids: Vec<NodeId> = if replaced { vec![] } else { self.children(n) };
        let mut content_h = 0.0;
        if replaced {
            self.draw_replaced(n, w, fixed_h.unwrap_or(0.0), &mut c);
        } else {
            match inner.as_str() {
                "flex" => content_h = self.flex(n, &kids, w, fixed_h, min_h, &mut c),
                "grid" => content_h = self.grid(n, &kids, w, fixed_h, &mut c),
                "table" => content_h = self.table(n, w, &mut c),
                _ => {
                    let own = env.is_none() || self.own_context(n) || self.floated(n);
                    let open = (
                        !own && e.p[0] + e.b[0] == 0.0,
                        !own && e.p[2] + e.b[2] == 0.0 && fixed_h.is_none() && min_h == 0.0,
                    );
                    let mut local = Floats::default();
                    let (h, mt, mb) = match env {
                        Some(env) if !own => self.flow(n, &kids, w, open, fixed_h, &mut Env { floats: env.floats, x: env.x + px + e.m[3].unwrap_or(0.0), y: env.y + py }, &mut c),
                        _ => {
                            let r = self.flow(n, &kids, w, open, fixed_h, &mut Env { floats: &mut local, x: 0.0, y: 0.0 }, &mut c);
                            (r.0.max(local.clear("both")), r.1, r.2)
                        }
                    };
                    content_h = h;
                    if open.0 {
                        e.m[0] = Some(collapse(e.m[0].unwrap_or(0.0), mt));
                    }
                    if open.1 {
                        e.m[2] = Some(collapse(e.m[2].unwrap_or(0.0), mb));
                    }
                }
            }
        }
        // `-webkit-line-clamp`: only so many lines are shown.
        if let (Ok(lines @ 1..), true) = (self.get(n, "-webkit-line-clamp").parse::<u32>(), self.clips(n)) {
            content_h = content_h.min(lines as f32 * self.look(n, None, None).line);
        }
        let h = fixed_h.unwrap_or_else(|| content_h.min(max_h).max(min_h)) + e.down();
        if display == "list-item" {
            self.marker(n, &mut c);
        }
        // Buttons centre their label.
        let nudge = if self.dom.tag(n) == Some("button") && !matches!(inner.as_str(), "flex" | "grid") { ((h - e.down() - content_h) / 2.0).max(0.0) } else { 0.0 };

        let mut f = Frag { w: bw, h, m: e.m, ..Frag::default() };
        let unseen = matches!(self.get(n, "visibility"), "hidden" | "collapse");
        if !unseen && !matches!(self.dom.tag(n), Some("html" | "body")) {
            self.background(n, bw, h, &e, &mut f);
        } else if self.dom.tag(n) == Some("body") {
            self.background(n, bw, h, &e, &mut f);
        }
        f.own = f.items.len();
        let base = c.baseline;
        f.take(c, px, py + nudge);
        if !unseen {
            self.dye(n, bw, h, &mut f);
        }
        f.baseline = base.map(|b| b + py + nudge).filter(|_| !self.clips(n) || self.dom.tag(n) == Some("button"));
        if matches!(self.dom.tag(n), Some("input" | "select")) {
            f.baseline = Some(h - e.b[2] - e.p[2] - self.st.font_px(n) * 0.3);
        }
        if let Some(id) = self.dom.attr(n, "id").or_else(|| self.dom.attr(n, "name")) {
            f.anchors.push((id.to_string(), 0.0));
        }
        f.links.insert(0, Link { r: Rect::new(0.0, 0.0, bw, h), fixed: false, href: format!("\u{2}{n}") });
        if let Some(href) = self.href(n) {
            f.links.insert(0, Link { r: Rect::new(0.0, 0.0, bw, h), fixed: false, href: href.to_string() });
        } else if replaced {
            if let Some(href) = self.link_above(n) {
                f.links.push(Link { r: Rect::new(0.0, 0.0, bw, h), fixed: false, href: href.to_string() });
            }
        }
        let pos = self.position(n).to_string();
        let z = self.get(n, "z-index").parse::<i32>().ok();
        let transform = self.get(n, "transform").to_string();
        if matches!(pos.as_str(), "relative" | "absolute" | "fixed" | "sticky") || (transform.contains('(') && transform != "none") {
            f.shift(-e.b[3], -e.b[0]);
            self.place_abs(&mut f, bw - e.b[1] - e.b[3], h - e.b[0] - e.b[2], false);
            f.shift(e.b[3], e.b[0]);
        }
        if self.clips(n) {
            let r = Rect::new(e.b[3], e.b[0], bw - e.b[1] - e.b[3], h - e.b[0] - e.b[2]);
            let own = f.own;
            for i in f.items[own..].iter_mut().chain(f.top.iter_mut().map(|t| &mut t.1)) {
                i.clip = Some(i.clip.map_or(r, |c| c.intersect(r)));
            }
            f.items.retain(|i| i.clip.map_or(true, |c| c.w > 0.0 && c.h > 0.0));
            f.top.retain(|i| i.1.clip.map_or(true, |c| c.w > 0.0 && c.h > 0.0));
            for l in &mut f.links {
                l.r = l.r.intersect(Rect::new(0.0, 0.0, bw, h));
            }
            f.links.retain(|l| l.r.w > 0.0 && l.r.h > 0.0);
        }
        if let Some([t, r, b, l]) = self.inset(n, bw, h) {
            let r = Rect::new(l, t, (bw - l - r).max(0.0), (h - t - b).max(0.0));
            for i in f.items.iter_mut().chain(f.top.iter_mut().map(|t| &mut t.1)) { i.clip = Some(i.clip.map_or(r, |c| c.intersect(r))); }
            f.items.retain(|i| i.clip.map_or(true, |c| c.w > 0.0 && c.h > 0.0));
            f.top.retain(|i| i.1.clip.map_or(true, |c| c.w > 0.0 && c.h > 0.0));
            f.own = f.own.min(f.items.len());
        }
        if self.get(n, "opacity").parse::<f32>().map_or(false, |o| o <= 0.01) || clipped_away(self.get(n, "clip")) || self.get(n, "clip-path").contains("inset(50%") {
            f.items.clear();
            f.top.clear();
            f.links.clear();
            f.own = 0;
        }
        if pos == "relative" {
            let dx = self.len(n, "left", Some(cbw)).or_else(|| self.len(n, "right", Some(cbw)).map(|r| -r)).unwrap_or(0.0);
            let dy = self.len(n, "top", want.cbh).or_else(|| self.len(n, "bottom", want.cbh).map(|r| -r)).unwrap_or(0.0);
            f.shift(dx, dy);
        }
        if let Some([sx, sy, tx, ty]) = self.moves(n, bw, h) {
            let (at, off) = self.spot(n, self.get(n, "transform-origin"), 0.5);
            f.scale(bw * at.0 + off.0, h * at.1 + off.1, sx, sy);
            f.shift(tx, ty);
        }
        // A positioned box paints after its normal siblings, as one layer.
        if matches!(pos.as_str(), "relative" | "absolute" | "fixed" | "sticky") {
            let z = z.unwrap_or(0);
            if pos != "relative" || z != 0 {
                let mut top = std::mem::take(&mut f.top);
                top.sort_by_key(|t| t.0);
                let at = top.iter().position(|t| t.0 >= 0).unwrap_or(top.len());
                let above = top.split_off(at);
                let mut layer: Vec<(i32, Item)> = f.items.drain(..f.own.min(f.items.len())).map(|i| (z, i)).collect();
                layer.extend(top.into_iter().map(|t| (z, t.1)));
                layer.extend(f.items.drain(..).map(|i| (z, i)));
                layer.extend(above.into_iter().map(|t| (z, t.1)));
                f.top = layer;
                f.own = 0;
            }
        }
        f
    }

    /// Children as layout sees them: `display: contents` boxes give way to their own children.
    fn children(&self, n: NodeId) -> Vec<NodeId> {
        let mut out = vec![];
        for &c in &self.dom.nodes[n].children {
            if self.dom.is_element(c) && self.st.display(c) == "contents" {
                out.extend(self.children(c));
            } else if !self.hidden_node(c) {
                out.push(c);
            }
        }
        // A closed <details> shows only its summary.
        if self.dom.tag(n) == Some("details") && self.dom.attr(n, "open").is_none() {
            out.retain(|&c| self.dom.tag(c) == Some("summary"));
        }
        out
    }

    /// `transform` as growth and movement, each across and down, around the box's origin. Turning a box away in 3D narrows
    /// it, and moving it away behind a `perspective` shrinks it; turning it on the flat, and slanting, are left out.
    fn moves(&self, n: NodeId, w: f32, h: f32) -> Option<[f32; 4]> {
        let (mut sx, mut sy, mut x, mut y, mut z, mut any) = (1.0f32, 1.0f32, 0.0f32, 0.0f32, 0.0f32, false);
        let len = |v: &str, base| length::resolve(v.trim(), self.st.font_px(n), Some(base), self.vp).unwrap_or(0.0);
        let num = |v: Option<&&str>| v.and_then(|v| { let v = v.trim(); v.strip_suffix('%').map_or_else(|| v.parse().ok(), |p| p.parse::<f32>().ok().map(|p| p / 100.0)) });
        let turn = |v: &str| [("grad", 0.9), ("deg", 1.0), ("turn", 360.0), ("rad", 57.295_78)].iter().find_map(|(u, k)| v.trim().strip_suffix(u)?.parse::<f32>().ok().map(|v| v * k)).unwrap_or(0.0).to_radians().cos().abs();
        let alone = |k: &str| self.get(n, k).to_string();
        let (first, second) = (alone("translate"), alone("scale"));
        if !matches!(first.as_str(), "" | "none") {
            let v = split_top(&first, ' ');
            (x, y, any) = (len(&v[0], w), v.get(1).map_or(0.0, |v| len(v, h)), true);
        }
        if !matches!(second.as_str(), "" | "none") {
            let v: Vec<&str> = second.split_whitespace().collect();
            sx = num(v.first()).unwrap_or(1.0);
            (sy, any) = (num(v.get(1)).unwrap_or(sx), true);
        }
        let mut eye = 0.0;
        for part in split_top(self.get(n, "transform"), ' ') {
            let Some((name, args)) = part.split_once('(') else { continue };
            let args = split_top(args.strip_suffix(')').unwrap_or(args), ',');
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            match name {
                "translate" | "translate3d" => {
                    x += sx * len(args[0], w);
                    y += sy * args.get(1).map_or(0.0, |v| len(v, h));
                    z += args.get(2).map_or(0.0, |v| len(v, 0.0));
                }
                "translateX" => x += sx * len(args[0], w),
                "translateY" => y += sy * len(args[0], h),
                "translateZ" => z += len(args[0], 0.0),
                "scale" | "scale3d" => {
                    let k = num(args.first()).unwrap_or(1.0);
                    sx *= k;
                    sy *= num(args.get(1)).unwrap_or(k);
                }
                "scaleX" => sx *= num(args.first()).unwrap_or(1.0),
                "scaleY" => sy *= num(args.first()).unwrap_or(1.0),
                "rotateY" => sx *= turn(args[0]),
                "rotateX" => sy *= turn(args[0]),
                "matrix" if args.len() == 6 => {
                    let v = |i: usize| num(args.get(i)).unwrap_or(0.0);
                    // A turned one keeps its size.
                    (x, y) = (x + sx * v(4), y + sy * v(5));
                    (sx, sy) = (sx * v(0).hypot(v(1)), sy * v(2).hypot(v(3)));
                }
                "perspective" => eye = len(args[0], 0.0),
                _ => continue,
            }
            any = true;
        }
        if !any {
            return None;
        }
        if z != 0.0 {
            let mut up = self.dom.nodes[n].parent;
            while let Some(p) = up.filter(|&p| eye == 0.0 && self.dom.is_element(p)) {
                eye = self.len(p, "perspective", None).unwrap_or(0.0);
                up = self.dom.nodes[p].parent.filter(|_| self.get(p, "transform-style") == "preserve-3d");
            }
            if eye > 0.0 {
                // Behind the eye there's nothing to see.
                let k = if z < eye { eye / (eye - z) } else { 0.0 };
                (sx, sy, x, y) = (sx * k, sy * k, x * k, y * k);
            }
        }
        Some([sx.abs(), sy.abs(), x, y])
    }

    /// Lay out the positioned boxes collected in `f`, whose padding box is `w` by `h` at the origin.
    fn place_abs(&mut self, f: &mut Frag, w: f32, h: f32, root: bool) {
        // At the root, boxes that were inside these come round again.
        while !f.abs.is_empty() {
            self.place_some(f, w, h, root);
            if !root {
                return;
            }
        }
    }

    fn place_some(&mut self, f: &mut Frag, w: f32, h: f32, root: bool) {
        let (mine, later): (Vec<Abs>, Vec<Abs>) = std::mem::take(&mut f.abs).into_iter().partition(|a| root || !a.fixed);
        f.abs = later;
        for a in mine {
            let n = a.node;
            let (l, r) = (self.len(n, "left", Some(w)), self.len(n, "right", Some(w)));
            let (t, b) = (self.len(n, "top", Some(h)), self.len(n, "bottom", Some(h)));
            let e = self.edges(n, w);
            let auto_w = matches!(self.get(n, "width"), "" | "auto");
            let auto_h = matches!(self.get(n, "height"), "" | "auto");
            let ends = |x: Option<f32>, y: Option<f32>, m: (Option<f32>, Option<f32>), full: f32| {
                x.zip(y).map(|(x, y)| (full - x - y - m.0.unwrap_or(0.0) - m.1.unwrap_or(0.0)).max(0.0))
            };
            let want = Want {
                w: if auto_w && !self.replaced(n) { ends(l, r, (e.m[3], e.m[1]), w) } else { None },
                h: if auto_h && !self.replaced(n) { ends(t, b, (e.m[0], e.m[2]), h) } else { None },
                shrink: true,
                cbh: Some(h),
            };
            let room = if l.is_some() || r.is_some() { w - l.unwrap_or(0.0) - r.unwrap_or(0.0) } else { (w - a.x).max(w * 0.3) };
            let fit = if auto_w && !self.replaced(n) {
                Some((self.intrinsic(n).1 - e.m[1].unwrap_or(0.0) - e.m[3].unwrap_or(0.0)).min(room.max(1.0)))
            } else {
                None
            };
            let mut c = self.boxed(n, w, Want { w: want.w.or(fit), ..want }, None);
            let x = match (l, r) {
                (Some(l), Some(r)) if c.m[3].is_none() && c.m[1].is_none() => l + ((w - l - r - c.w) / 2.0).max(0.0),
                (Some(l), _) => l + c.margin(3),
                (None, Some(r)) => w - r - c.w - c.margin(1),
                _ => a.x + c.margin(3),
            };
            let y = match (t, b) {
                (Some(t), Some(b)) if c.m[0].is_none() && c.m[2].is_none() => t + ((h - t - b - c.h) / 2.0).max(0.0),
                (Some(t), _) => t + c.margin(0),
                (None, Some(b)) => h - b - c.h - c.margin(2),
                _ => a.y + c.margin(0),
            };
            // Its own descendants may be fixed: leave those for the root.
            let abs = std::mem::take(&mut c.abs);
            if a.fixed {
                c.items.iter_mut().chain(c.top.iter_mut().map(|t| &mut t.1)).for_each(|i| i.fixed = true);
                c.links.iter_mut().for_each(|l| l.fixed = true);
                c.anchors.clear();
            }
            f.take(c, x, y);
            f.abs.extend(abs);
        }
    }

    fn background(&mut self, n: NodeId, w: f32, h: f32, e: &Edges, f: &mut Frag) {
        let r = Rect::new(0.0, 0.0, w, h);
        let radius = split_top(self.get(n, "border-radius"), ' ').first().and_then(|v| length::resolve(v, self.st.font_px(n), Some(w.min(h)), self.vp)).unwrap_or(0.0).clamp(0.0, w.min(h) / 2.0);
        let mut own: Vec<Item> = vec![];
        let mut add = |paint| own.push(Item { r, fixed: false, clip: None, paint });
        let lay = self.lay(n);
        let ink = self.color(n, "color").unwrap_or(Rgba(0, 0, 0, 255));
        let mut inner = vec![];
        for mut shadow in shade::shadows(self.get(n, "box-shadow"), &|v| length::resolve(v, self.st.font_px(n), None, self.vp), ink, &|c| self.paint(n, c)).into_iter().rev() {
            shadow.color.3 = (shadow.color.3 as f32 * lay.solid) as u8;
            if shadow.inside { inner.push(shadow) } else { add(Paint::Shadow { shadow, radius }) }
        }
        // An icon cut out of a flat colour: the picture gives the shape.
        let mask = ["mask-image", "-webkit-mask-image"].iter().find_map(|k| css_url(split_top(self.get(n, k), ',').first()?).map(|u| (u, k.trim_end_matches("image"))));
        if let (Some(color), Some((src, kind))) = (self.color(n, "background-color").filter(|c| c.3 > 0), &mask) {
            let first = |k: &str| split_top(self.get(n, &format!("{kind}{k}")), ',').first().map_or(String::new(), |v| v.trim().to_string());
            let (at, off) = self.spot(n, &first("position"), 0.0);
            let fit = self.sized(n, &first("size"), &first("repeat"), w, h);
            add(Paint::Image { src: src.clone(), fit, radius, lay: Lay { at, off, tint: Some(color), ..lay } });
        } else if let Some(color) = self.color(n, "background-color").filter(|c| c.3 > 0) {
            let blur = self.blur(n);
            add(if blur > 0.5 {
                // A flat shape out of focus: only its soft edge is left.
                Paint::Shadow { shadow: Shadow { x: 0.0, y: 0.0, blur: blur * 2.0, spread: 0.0, color: Rgba(color.0, color.1, color.2, (color.3 as f32 * lay.solid) as u8), inside: false, whole: true }, radius }
            } else {
                self.cut(n, w, h, color).unwrap_or(Paint::Rect { color, radius })
            });
        }
        let layers = split_top(self.get(n, "background-image"), ',');
        let nth = |k: &str, i: usize| {
            let v = split_top(self.get(n, k), ',');
            if v.is_empty() { String::new() } else { v[i % v.len()].trim().to_string() }
        };
        for (i, layer) in layers.iter().enumerate().rev() {
            if layer.contains("gradient(") {
                if nth("background-clip", i) == "text" {
                    continue;
                }
                let size = nth("background-size", i);
                let fit = self.sized(n, &size, &nth("background-repeat", i), w, h);
                let (tw, th, rx, ry) = match fit { Fit::Size(a, b, rx, ry) => (a.unwrap_or(w), b.unwrap_or(h), rx, ry), _ => (w, h, false, false) };
                if let Some(mut g) = self.shade(n, layer, tw, th) {
                    if tw < w - 0.5 || th < h - 0.5 || tw > w + 0.5 || th > h + 0.5 {
                        let (at, off) = self.spot(n, &nth("background-position", i), 0.0);
                        g.tile = Some(([(w - tw) * at.0 + off.0, (h - th) * at.1 + off.1, tw.max(0.1), th.max(0.1)], rx, ry));
                        g.size = (w, h);
                    }
                    add(Paint::Gradient { shade: std::sync::Arc::new(g), solid: lay.solid, radius });
                }
            } else if let Some(src) = css_url(layer) {
                let fit = self.sized(n, &nth("background-size", i), &nth("background-repeat", i), w, h);
                let (at, off) = self.spot(n, &nth("background-position", i), 0.0);
                add(Paint::Image { src, fit, radius, lay: Lay { at, off, ..lay } });
            }
        }
        for shadow in inner {
            add(Paint::Shadow { shadow, radius });
        }
        if e.b.iter().any(|b| *b > 0.0) {
            let own = self.color(n, "color").unwrap_or(Rgba(0, 0, 0, 255));
            let mut color = [own; 4];
            for (i, s) in SIDES.iter().enumerate() {
                color[i] = self.color(n, &format!("border-{s}-color")).unwrap_or(own);
            }
            add(Paint::Border { width: e.b, color, radius });
        }
        f.items.append(&mut own);
    }

    /// `clip-path: inset()`: how much is cut off each side.
    fn inset(&self, n: NodeId, w: f32, h: f32) -> Option<[f32; 4]> {
        let v = self.get(n, "clip-path").trim().strip_prefix("inset(")?.trim_end_matches(')').split(" round ").next()?;
        let p: Vec<f32> = split_top(v, ' ').iter().filter(|p| !p.trim().is_empty()).enumerate().map(|(i, p)| length::resolve(p, self.st.font_px(n), Some(if i % 2 == 0 { h } else { w }), self.vp)).collect::<Option<_>>()?;
        let at = |i: usize, or: usize| p.get(i).or(p.get(or)).or(p.first()).copied().unwrap_or(0.0);
        Some([at(0, 0), at(1, 0), at(2, 0), at(3, 1)])
    }

    /// `clip-path: polygon()` or `circle()`: a flat background as the shape it is cut to.
    fn cut(&self, n: NodeId, w: f32, h: f32, color: Rgba) -> Option<Paint> {
        let v = self.get(n, "clip-path").trim();
        let len = |v: &str, full: f32| length::resolve(v.trim(), self.st.font_px(n), Some(full), self.vp);
        let d = if let Some(p) = v.strip_prefix("polygon(") {
            let mut d = String::new();
            for (i, p) in split_top(p.strip_suffix(')')?, ',').iter().filter(|p| !matches!(p.trim(), "nonzero" | "evenodd")).enumerate() {
                let xy: Vec<_> = split_top(p.trim(), ' ').into_iter().filter(|p| !p.trim().is_empty()).collect();
                d.push_str(&format!("{}{} {}", if i == 0 { 'M' } else { 'L' }, len(xy.first()?, w)?, len(xy.get(1)?, h)?));
            }
            format!("<path d='{d}Z' fill='rgb({} {} {})' fill-opacity='{}'/>", color.0, color.1, color.2, color.3 as f32 / 255.0)
        } else {
            let (r, at) = v.strip_prefix("circle(")?.strip_suffix(')')?.split_once("at").map_or((v.strip_prefix("circle(")?.strip_suffix(')')?, "50% 50%"), |x| x);
            let at = split_top(&at.trim().replace("center", "50%").replace("left", "0%").replace("top", "0%").replace("right", "100%").replace("bottom", "100%"), ' ').iter().map(|p| p.to_string()).collect::<Vec<_>>();
            let r = if r.trim().is_empty() || r.contains("side") { w.min(h) / 2.0 } else { len(r, w.hypot(h) / std::f32::consts::SQRT_2)? };
            format!("<circle r='{r}' cx='{}' cy='{}' fill='rgb({} {} {})' fill-opacity='{}'/>", len(at.first()?, w)?, len(at.get(1).or(at.first())?, h)?, color.0, color.1, color.2, color.3 as f32 / 255.0)
        };
        Some(Paint::Drawing { art: std::sync::Arc::new(crate::svg::file(&format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}'>{d}</svg>"))?), lay: self.lay(n) })
    }

    fn paint(&self, n: NodeId, v: &str) -> Option<Rgba> {
        let low = v.to_ascii_lowercase();
        if low.contains("currentcolor") { color::parse(&low.replace("currentcolor", self.get(n, "color"))) } else { color::parse(v) }
    }

    fn shade(&self, n: NodeId, v: &str, w: f32, h: f32) -> Option<Shade> {
        let len = |v: &str, full: f32| length::resolve(v, self.st.font_px(n), Some(full), self.vp);
        Shade::read(v, w, h, &len, &|c| self.paint(n, c))
    }

    /// See-through words over a gradient cut to their shape: each word takes the colour the gradient has there.
    fn dye(&self, n: NodeId, w: f32, h: f32, f: &mut Frag) {
        if !["background-clip", "-webkit-background-clip"].iter().any(|k| self.get(n, k).contains("text")) {
            return;
        }
        let Some(g) = split_top(self.get(n, "background-image"), ',').iter().find_map(|l| self.shade(n, l, w, h)) else { return };
        for i in f.items.iter_mut().chain(f.top.iter_mut().map(|t| &mut t.1)) {
            if let Paint::Text { color, .. } = &mut i.paint {
                if color.3 < 128 {
                    let c = g.at(i.r.x + i.r.w / 2.0, i.r.y + i.r.h / 2.0);
                    *color = Rgba(c.0, c.1, c.2, c.3.max(40));
                }
            }
        }
    }

    /// `background-size` and `-repeat` (or a mask's), for a box this large.
    fn sized(&self, n: NodeId, size: &str, repeat: &str, w: f32, h: f32) -> Fit {
        let (rx, ry) = match repeat.split_once(' ') {
            Some((x, y)) => (x != "no-repeat", y.trim() != "no-repeat"),
            None => (!matches!(repeat, "no-repeat" | "repeat-y"), !matches!(repeat, "no-repeat" | "repeat-x")),
        };
        match size {
            "cover" => Fit::Cover,
            // Repeating to fill what's left over is rare and never wanted; one copy reads the same.
            "contain" => Fit::Contain,
            v => {
                let mut two = split_top(v, ' ').into_iter();
                let mut one = |base: f32| two.next().filter(|t| t != "auto").and_then(|t| length::resolve(&t, self.st.font_px(n), Some(base), self.vp)).filter(|v| *v > 0.0);
                Fit::Size(one(w), one(h), rx, ry)
            }
        }
    }

    /// `right 10px center` and the like: how far along each way (0 to 1), and pixels on top of that.
    fn spot(&self, n: NodeId, at: &str, unset: f32) -> ((f32, f32), (f32, f32)) {
        let (mut x, mut y): (Option<(f32, f32)>, Option<(f32, f32)>) = (None, None);
        let mut parts = split_top(at, ' ').into_iter().filter(|p| !p.is_empty()).peekable();
        while let Some(p) = parts.next() {
            let far = matches!(p.as_str(), "right" | "bottom");
            let place = match p.as_str() {
                "left" | "top" | "right" | "bottom" => {
                    let more = parts.next_if(|q| !matches!(q.as_str(), "left" | "right" | "top" | "bottom" | "center")).unwrap_or_default();
                    let k = more.strip_suffix('%').and_then(|v| v.parse::<f32>().ok()).map_or(0.0, |v| v / 100.0);
                    let px = if more.ends_with('%') { 0.0 } else { length::resolve(&more, self.st.font_px(n), None, self.vp).unwrap_or(0.0) };
                    if far { (1.0 - k, -px) } else { (k, px) }
                }
                "center" => (0.5, 0.0),
                v => match v.strip_suffix('%').and_then(|v| v.parse::<f32>().ok()) {
                    Some(k) => (k / 100.0, 0.0),
                    None => (0.0, length::resolve(v, self.st.font_px(n), None, self.vp).unwrap_or(0.0)),
                },
            };
            match p.as_str() {
                "top" | "bottom" => {
                    // `top left`: what came first was the vertical one.
                    y = Some(place);
                }
                "left" | "right" => {
                    if let (Some(c), None) = (x, y) {
                        y = Some(c);
                    }
                    x = Some(place);
                }
                _ if x.is_none() => x = Some(place),
                _ => y = Some(place),
            }
        }
        // One value given: the other is the middle.
        let rest = if x.is_some() || y.is_some() { 0.5 } else { unset };
        let (x, y) = (x.unwrap_or((rest, 0.0)), y.unwrap_or((rest, 0.0)));
        ((x.0, y.0), (x.1, y.1))
    }

    fn blur(&self, n: NodeId) -> f32 {
        let v = self.get(n, "filter");
        v.split("blur(").nth(1).and_then(|v| v.split(')').next()).and_then(|v| length::resolve(v, self.st.font_px(n), None, self.vp)).unwrap_or(0.0).clamp(0.0, 400.0)
    }

    fn lay(&self, n: NodeId) -> Lay {
        let (at, off) = self.spot(n, self.get(n, "object-position"), 0.5);
        let mix = match self.get(n, "mix-blend-mode") {
            "screen" | "lighten" | "plus-lighter" | "color-dodge" => Mix::Screen,
            "multiply" | "darken" | "color-burn" => Mix::Multiply,
            _ => Mix::Plain,
        };
        let fade = ["mask-image", "-webkit-mask-image"].iter().find_map(|k| fading(self.get(n, k)));
        let mut solid = 1.0;
        let mut up = Some(n);
        while let Some(k) = up.filter(|&k| self.dom.is_element(k)) {
            solid *= self.get(k, "opacity").trim().parse::<f32>().map_or(1.0, |o| o.clamp(0.0, 1.0));
            up = self.dom.nodes[k].parent;
        }
        Lay { at, off, mix, fade, solid, filter: filter(self.get(n, "filter")), blur: self.blur(n), tint: None }
    }

    fn draw_replaced(&mut self, n: NodeId, w: f32, h: f32, out: &mut Frag) {
        let r = Rect::new(0.0, 0.0, w, h);
        if self.get(n, "visibility") == "hidden" || w <= 0.0 || h <= 0.0 {
            return;
        }
        let tag = self.dom.tag(n).unwrap_or("").to_string();
        let grey = Rgba(118, 118, 118, 255);
        let lay = self.lay(n);
        let mut push = |r, paint| out.items.push(Item { r, fixed: false, clip: Some(Rect::new(-6.0, -4.0, w + 12.0, h + 8.0)), paint });
        let framed = |e: &Self| ["top", "bottom"].iter().any(|s| !e.get(n, &format!("border-{s}-style")).is_empty());
        match tag.as_str() {
            "svg" => {
                if w > 0.0 && h > 0.0 {
                    push(r, Paint::Drawing { art: std::sync::Arc::new(crate::svg::read(self.dom, n, self.st)), lay });
                }
            }
            // Whatever a script has drawn; the picture is filed under the element's number.
            "canvas" => push(r, Paint::Image { src: format!("canvas:{n}"), fit: Fit::Fill, radius: 0.0, lay }),
            "img" | "video" => {
                // Dark until its picture comes, as a player is.
                if tag == "video" && self.dom.attr(n, "autoplay").is_none() {
                    push(r, Paint::Rect { color: Rgba(16, 16, 18, 255), radius: 0.0 });
                }
                if let Some(src) = self.source(n) {
                    let fit = match self.get(n, "object-fit") {
                        "cover" => Fit::Cover,
                        "contain" => Fit::Contain,
                        "scale-down" => Fit::Down,
                        "none" => Fit::Size(None, None, false, false),
                        _ if tag == "video" => Fit::Contain,
                        _ => Fit::Fill,
                    };
                    let radius = length::resolve(self.get(n, "border-radius"), 16.0, Some(w.min(h)), self.vp).unwrap_or(0.0).min(w.min(h) / 2.0);
                    // A video's cover is fetched because it shows up here.
                    if tag == "video" || self.m.image(&src).is_some() {
                        push(r, Paint::Image { src, fit, radius, lay });
                    } else if let Some(alt) = self.dom.attr(n, "alt").filter(|a| !a.trim().is_empty() && h >= 12.0) {
                        let look = self.look(n, None, None);
                        push(Rect::new(0.0, 0.0, w, h), Paint::Text { text: alt.to_string(), font: look.font, color: look.color, underline: false, strike: false });
                    }
                }
                if tag == "video" && plays(self.dom, n) && w > 60.0 && h > 44.0 {
                    let d = (w.min(h) * 0.3).clamp(36.0, 76.0);
                    let (x, y) = ((w - d) / 2.0, (h - d) / 2.0);
                    push(Rect::new(x, y, d, d), Paint::Rect { color: Rgba(0, 0, 0, 170), radius: d / 2.0 });
                    let font = Font { family: "Segoe UI Symbol".into(), size10: (d * 4.6) as u32, weight: 400, italic: false, space10: 0 };
                    let (tw, (up, down)) = (self.m.width("\u{25B6}", &font), self.m.vertical(&font));
                    push(Rect::new(x + (d - tw) / 2.0 + d * 0.03, y + (d - up - down) / 2.0, tw, up + down), Paint::Text { text: "\u{25B6}".into(), font: std::sync::Arc::new(font), color: Rgba(255, 255, 255, 255), underline: false, strike: false });
                }
            }
            "iframe" | "object" | "embed" => push(r, Paint::Rect { color: Rgba(225, 225, 228, 255), radius: 0.0 }),
            "input" if self.dom.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("range")) => {
                let v = |k: &str| self.dom.attr(n, k).and_then(|v| v.trim().parse::<f32>().ok());
                let (lo, hi) = (v("min").unwrap_or(0.0), v("max").unwrap_or(100.0));
                let k = ((v("value").unwrap_or((lo + hi) / 2.0) - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
                let color = self.color(n, "accent-color").unwrap_or(Rgba(0, 117, 255, 255));
                let (y, x) = (h / 2.0, 8.0 + (w - 16.0).max(0.0) * k);
                push(Rect::new(0.0, y - 2.5, w, 5.0), Paint::Rect { color: Rgba(200, 200, 200, 255), radius: 2.5 });
                push(Rect::new(0.0, y - 2.5, x, 5.0), Paint::Rect { color, radius: 2.5 });
                push(Rect::new(x - 8.0, y - 8.0, 16.0, 16.0), Paint::Rect { color, radius: 8.0 });
            }
            "input" | "textarea" | "select" => {
                let kind = self.dom.attr(n, "type").unwrap_or("text").to_string();
                if kind == "hidden" {
                    return;
                }
                let button = matches!(kind.as_str(), "submit" | "button" | "reset") && tag == "input";
                let edges = self.edges(n, 0.0);
                let plain = self.color(n, "background-color").is_none() && !framed(self);
                let full = Rect::new(-edges.p[3], -edges.p[0], w + edges.p[1] + edges.p[3], h + edges.p[0] + edges.p[2]);
                if plain {
                    push(full, Paint::Rect { color: if button { Rgba(239, 239, 239, 255) } else { Rgba(255, 255, 255, 255) }, radius: 2.0 });
                    push(full, Paint::Border { width: [1.0; 4], color: [grey; 4], radius: 2.0 });
                }
                let (text, faint) = match tag.as_str() {
                    "textarea" => (crate::form::value(self.dom, n), false),
                    _ if kind.eq_ignore_ascii_case("password") => ("\u{2022}".repeat(self.label(n).chars().count()), false),
                    "select" => {
                        let opts: Vec<NodeId> = self.dom.descendants(n).into_iter().filter(|&c| self.dom.tag(c) == Some("option")).collect();
                        let pick = opts.iter().find(|&&c| self.dom.attr(c, "selected").is_some()).or(opts.first());
                        (pick.map_or(String::new(), |&c| self.dom.text_content(c).trim().to_string()), false)
                    }
                    _ if matches!(kind.as_str(), "checkbox" | "radio") => {
                        let mark = if self.dom.attr(n, "checked").is_some() { "\u{2713}" } else { "" };
                        (mark.to_string(), false)
                    }
                    _ => (self.label(n), false),
                };
                let (text, faint) = if text.is_empty() { (self.dom.attr(n, "placeholder").unwrap_or("").to_string(), true) } else { (text, faint) };
                if tag == "select" {
                    let look = self.look(n, None, None);
                    let (a, d) = self.m.vertical(&look.font);
                    push(Rect::new((w - 13.0).max(0.0), (h - a - d) / 2.0, 12.0, a + d), Paint::Text { text: "\u{25BE}".into(), font: look.font, color: look.color, underline: false, strike: false });
                }
                if !text.is_empty() {
                    let look = self.look(n, None, None);
                    let (a, d) = self.m.vertical(&look.font);
                    let tw = self.text_width(&text, &look.font);
                    let x = if button { ((w - tw) / 2.0).max(0.0) } else if kind == "text" || !plain { 2.0 } else { 3.0 };
                    let y = if tag == "textarea" { 2.0 } else { (h - a - d) / 2.0 };
                    push(Rect::new(x, y, tw, a + d), Paint::Text { text, font: look.font, color: if faint { grey } else { look.color }, underline: false, strike: false });
                }
            }
            _ => {}
        }
    }

    fn marker(&mut self, n: NodeId, c: &mut Frag) {
        let kind = self.get(n, "list-style-type").to_string();
        if kind == "none" {
            return;
        }
        let index = || {
            let start = self.dom.nodes[n].parent.and_then(|p| self.dom.attr(p, "start")).and_then(|s| s.parse::<i32>().ok()).unwrap_or(1);
            self.dom.attr(n, "value").and_then(|v| v.parse().ok()).unwrap_or(start + self.dom.prev_elements(n).len() as i32)
        };
        let text = match kind.as_str() {
            "decimal" | "decimal-leading-zero" => format!("{}.", index()),
            "lower-alpha" | "lower-latin" => format!("{}.", (b'a' + ((index() - 1).rem_euclid(26)) as u8) as char),
            "upper-alpha" | "upper-latin" => format!("{}.", (b'A' + ((index() - 1).rem_euclid(26)) as u8) as char),
            "lower-roman" => format!("{}.", roman(index()).to_lowercase()),
            "upper-roman" => format!("{}.", roman(index())),
            "circle" => "\u{25E6}".into(),
            "square" => "\u{25AA}".into(),
            _ => "\u{2022}".into(),
        };
        let look = self.look(n, None, None);
        if look.hidden {
            return;
        }
        let (a, d) = self.m.vertical(&look.font);
        let w = self.text_width(&text, &look.font);
        let first = c.items.iter().filter(|i| matches!(i.paint, Paint::Text { .. })).map(|i| i.r).next();
        let y = first.map_or((look.line - a - d) / 2.0, |r| r.y + (r.h - a - d) * 0.8);
        c.items.push(Item { r: Rect::new(-w - 7.0, y, w, a + d), fixed: false, clip: None, paint: Paint::Text { text, font: look.font, color: look.color, underline: false, strike: false } });
    }

    // ------------------------------------------------------------------ flexbox

    fn flex(&mut self, n: NodeId, kids: &[NodeId], w: f32, fixed_h: Option<f32>, min_h: f32, out: &mut Frag) -> f32 {
        let dir = self.get(n, "flex-direction").to_string();
        let column = dir.starts_with("column");
        let (rg, cg) = (self.len(n, "row-gap", Some(w)).unwrap_or(0.0), self.len(n, "column-gap", Some(w)).unwrap_or(0.0));
        let mut items: Vec<NodeId> = vec![];
        for &k in kids {
            if self.out_of_flow(k) {
                out.abs.push(Abs { node: k, x: 0.0, y: 0.0, fixed: self.position(k) == "fixed" });
            } else if !self.blank(k) && self.dom.nodes.get(k).is_some() {
                items.push(k);
            }
        }
        let order = |e: &Self, k: NodeId| if e.dom.is_element(k) { e.get(k, "order").parse::<i32>().unwrap_or(0) } else { 0 };
        items.sort_by_key(|&k| order(self, k));
        if dir.ends_with("reverse") {
            items.reverse();
        }
        if items.is_empty() {
            return 0.0;
        }
        let align_items = self.get(n, "align-items").to_string();
        let justify = self.get(n, "justify-content").to_string();
        let align = |e: &Self, k: NodeId| {
            let own = if e.dom.is_element(k) { e.get(k, "align-self") } else { "" };
            let v = if own.is_empty() || own == "auto" { align_items.as_str() } else { own };
            match v.trim_start_matches("safe ").trim_start_matches("first ") {
                "center" => 1,
                "flex-end" | "end" => 2,
                "flex-start" | "start" => 3,
                "baseline" => 4,
                _ => 0,
            }
        };
        let auto = |v: Option<f32>| v.is_none() as u32 as f32;

        if column {
            let mut frags = vec![];
            for &k in &items {
                let a = align(self, k);
                let e = if self.dom.is_element(k) { self.edges(k, w) } else { Edges { m: [Some(0.0); 4], ..Edges::default() } };
                let has_w = self.dom.is_element(k) && !matches!(self.get(k, "width"), "" | "auto");
                let fill = a == 0 && !has_w && e.m[1].is_some() && e.m[3].is_some();
                let wide = (fill && self.dom.is_element(k) && self.replaced(k)).then(|| (w - e.m[1].unwrap_or(0.0) - e.m[3].unwrap_or(0.0)).max(0.0));
                let wide = wide.map(|v| v.min(self.len(k, "max-width", Some(w)).unwrap_or(f32::MAX)));
                let mut f = self.boxed(k, w, Want { w: wide, shrink: !fill, cbh: fixed_h, ..Want::default() }, None);
                if let Some(b) = self.flex_of(k, fixed_h).2 {
                    if b > f.h {
                        f.grow(b);
                    }
                }
                frags.push((k, a, f));
            }
            let used: f32 = frags.iter().map(|(_, _, f)| f.h + f.margin(0) + f.margin(2)).sum::<f32>() + rg * (frags.len() as f32 - 1.0);
            let height = fixed_h.unwrap_or(used.max(min_h));
            let mut free = height - used;
            // Too tall for a box of fixed height: pictures that may shrink give way.
            if fixed_h.is_some() && free < -0.5 {
                let gives: Vec<f32> = frags.iter().map(|(k, _, f)| {
                    let may = self.dom.is_element(*k) && self.replaced(*k) && (self.len(*k, "min-height", None) == Some(0.0) || self.clips(*k) || self.get(*k, "height").ends_with('%'));
                    if may { self.flex_of(*k, None).1 * f.h } else { 0.0 }
                }).collect();
                let all: f32 = gives.iter().sum();
                if all > 0.0 {
                    for ((k, a, f), g) in frags.iter_mut().zip(&gives).filter(|x| *x.1 > 0.0) {
                        let h = (f.h + free * g / all).max(0.0);
                        self.relay(*k, w, f, h, *a);
                    }
                    free = 0.0;
                }
            }
            let grow: f32 = frags.iter().map(|(k, ..)| self.flex_of(*k, None).0).sum();
            if free > 0.5 && grow > 0.0 {
                for (k, a, f) in &mut frags {
                    let g = self.flex_of(*k, None).0;
                    if g > 0.0 {
                        let h = f.h + free * g / grow.max(1.0);
                        self.relay(*k, w, f, h, *a);
                    }
                }
                free = 0.0;
            }
            let autos: f32 = frags.iter().map(|(_, _, f)| auto(f.m[0]) + auto(f.m[2])).sum();
            let (mut y, gap) = if autos > 0.0 { (0.0, 0.0) } else { spread(&justify, free, frags.len()) };
            let each = if autos > 0.0 { free.max(0.0) / autos } else { 0.0 };
            for (_, a, f) in frags {
                y += f.m[0].unwrap_or(each);
                let room = w - f.w - f.margin(1) - f.margin(3);
                let x = match (f.m[3], f.m[1]) {
                    (None, None) => room / 2.0,
                    (None, _) => room,
                    (Some(l), None) => l,
                    (Some(l), _) => l + if a == 1 { room / 2.0 } else if a == 2 { room } else { 0.0 },
                };
                let (h, mb) = (f.h, f.m[2].unwrap_or(each));
                if out.baseline.is_none() {
                    out.baseline = f.baseline.map(|b| b + y);
                }
                let base = out.baseline;
                out.take(f, x, y);
                out.baseline = base;
                y += h + mb + rg + gap;
            }
            return used.max(if fixed_h.is_some() { height } else { 0.0 });
        }

        // Row: hypothetical sizes, lines, then grow or shrink each line.
        struct It {
            k: NodeId,
            base: f32,
            lo: f32,
            hi: f32,
            m: f32,
            grow: f32,
            shrink: f32,
            size: f32,
        }
        let mut list = vec![];
        for &k in &items {
            let (min, max) = self.intrinsic(k);
            if !self.dom.is_element(k) {
                list.push(It { k, base: max, lo: min, hi: f32::MAX, m: 0.0, grow: 0.0, shrink: 1.0, size: max });
                continue;
            }
            let e = self.edges(k, w);
            let m = e.m[1].unwrap_or(0.0) + e.m[3].unwrap_or(0.0);
            // Percent padding is unknown to intrinsic(); add what it missed.
            let more = e.across() - self.edges(k, 0.0).across();
            let extra = if self.get(k, "box-sizing") == "border-box" { 0.0 } else { e.across() };
            let (grow, shrink, basis) = self.flex_of(k, Some(w));
            let css_w = self.len(k, "width", Some(w)).map(|v| v + extra);
            let mut content = (max - m + more).max(0.0);
            // A picture's own width may come from its height, or from limits that need the container's size.
            let picture = self.replaced(k);
            if picture && css_w.is_none() {
                let tall = fixed_h.filter(|_| !self.get(n, "flex-wrap").starts_with("wrap") && align(self, k) == 0 && matches!(self.get(k, "height"), "" | "auto") && e.m[0].is_some() && e.m[2].is_some()).map(|h| h - e.m[0].unwrap_or(0.0) - e.m[2].unwrap_or(0.0));
                content = self.boxed(k, w, Want { h: tall, cbh: fixed_h, shrink: true, ..Want::default() }, None).w;
            }
            let base = basis.map(|b| b + extra).or(css_w).unwrap_or(content).max(e.across());
            let lo = match self.len(k, "min-width", Some(w)) {
                Some(v) => v + extra,
                None if self.clips(k) => 0.0,
                None if picture && css_w.is_none() => content,
                None if picture => (max - m + more).max(0.0).min(css_w.unwrap_or(f32::MAX)),
                None => (min - m + more).max(0.0).min(css_w.unwrap_or(f32::MAX)),
            };
            let hi = self.len(k, "max-width", Some(w)).map_or(f32::MAX, |v| v + extra);
            list.push(It { k, base, lo: lo.min(hi), hi, m, grow, shrink, size: base.min(hi).max(lo.min(hi)) });
        }
        let wrap = self.get(n, "flex-wrap").starts_with("wrap");
        let mut rows: Vec<Vec<It>> = vec![vec![]];
        let mut used = 0.0;
        for it in list {
            let need = it.size + it.m;
            if wrap && !rows.last().unwrap().is_empty() && used + cg + need > w + 0.5 {
                rows.push(vec![]);
                used = 0.0;
            }
            used += need + if rows.last().unwrap().is_empty() { 0.0 } else { cg };
            rows.last_mut().unwrap().push(it);
        }
        let single = rows.len() == 1;
        let mut y = 0.0;
        let count = rows.len();
        for (ri, mut row) in rows.into_iter().enumerate() {
            let gaps = cg * (row.len() as f32 - 1.0);
            let growing = row.iter().map(|i| i.size + i.m).sum::<f32>() + gaps < w;
            let mut frozen = vec![false; row.len()];
            for i in &mut row {
                i.size = i.base;
            }
            for _ in 0..row.len() + 1 {
                let total: f32 = row.iter().map(|i| i.size + i.m).sum::<f32>() + gaps;
                let free = w - total;
                let weight = |i: &It| if growing { i.grow } else { i.shrink * i.base };
                let sum: f32 = row.iter().zip(&frozen).filter(|(_, f)| !**f).map(|(i, _)| weight(i)).sum();
                let mut hit = false;
                if sum > 0.0 && (free > 0.01) == growing && free.abs() > 0.01 {
                    let share = if growing { free * sum.min(1.0) / sum } else { free / sum };
                    for (i, f) in row.iter_mut().zip(&frozen) {
                        if !f {
                            i.size += share * weight(i);
                        }
                    }
                }
                for (i, f) in row.iter_mut().zip(&mut frozen) {
                    let c = i.size.min(i.hi).max(i.lo);
                    if !*f && (c - i.size).abs() > 0.01 {
                        *f = true;
                        hit = true;
                    }
                    i.size = c;
                }
                if !hit {
                    break;
                }
            }
            let mut frags: Vec<(NodeId, u8, Frag)> = vec![];
            for i in &row {
                let a = align(self, i.k);
                frags.push((i.k, a, self.boxed(i.k, w, Want { w: Some(i.size), cbh: fixed_h, ..Want::default() }, None)));
            }
            let base_of = |f: &Frag| f.baseline.unwrap_or(f.h) + f.margin(0);
            let base = frags.iter().filter(|f| f.1 == 4).map(|f| base_of(&f.2)).fold(0.0, f32::max);
            let mut line = frags
                .iter()
                .map(|(_, a, f)| if *a == 4 { base - base_of(f) + f.h + f.margin(0) + f.margin(2) } else { f.h + f.margin(0) + f.margin(2) })
                .fold(0.0, f32::max);
            if single {
                line = fixed_h.unwrap_or(line.max(min_h));
            }
            let total: f32 = frags.iter().map(|(_, _, f)| f.w + f.margin(1) + f.margin(3)).sum::<f32>() + gaps;
            let free = w - total;
            let autos: f32 = frags.iter().map(|(_, _, f)| auto(f.m[1]) + auto(f.m[3])).sum();
            let (mut x, gap) = if autos > 0.0 && free > 0.0 { (0.0, 0.0) } else { spread(&justify, free, frags.len()) };
            let each = if autos > 0.0 { free.max(0.0) / autos } else { 0.0 };
            for (k, a, mut f) in frags {
                let room = line - f.h - f.margin(0) - f.margin(2);
                if a == 0 && room > 0.5 && f.m[0].is_some() && f.m[2].is_some() && (!self.dom.is_element(k) || matches!(self.get(k, "height"), "" | "auto")) {
                    let (h, fw) = (f.h + room, f.w);
                    self.relay_w(k, w, &mut f, fw, h);
                }
                let room = line - f.h - f.margin(0) - f.margin(2);
                let dy = match (f.m[0], f.m[2]) {
                    (None, None) => room / 2.0,
                    (None, _) => room,
                    (Some(t), _) => t + match a {
                        1 => room / 2.0,
                        2 => room,
                        4 => base - base_of(&f),
                        _ => 0.0,
                    },
                };
                x += f.m[3].unwrap_or(each);
                let (fw, mr) = (f.w, f.m[1].unwrap_or(each));
                if out.baseline.is_none() {
                    out.baseline = f.baseline.map(|b| b + y + dy);
                }
                let keep = out.baseline;
                out.take(f, x, y + dy);
                out.baseline = keep;
                x += fw + mr + cg + gap;
            }
            y += line + if ri + 1 < count { rg } else { 0.0 };
        }
        y
    }

    /// Give a flex or grid item its final height. Containers are laid out again so their content can use it.
    fn relay_w(&mut self, k: NodeId, cbw: f32, f: &mut Frag, w: f32, h: f32) {
        let nested = self.dom.is_element(k)
            && (matches!(self.st.display(k), "flex" | "grid" | "inline-flex" | "inline-grid")
                || self.dom.nodes[k].children.iter().any(|&c| self.dom.is_element(c) && (self.get(c, "height").ends_with('%') || self.out_of_flow(c))));
        if self.dom.is_element(k) && self.replaced(k) {
            *f = self.boxed(k, cbw, Want { w: Some(w), h: Some(h), cbh: Some(h), shrink: false }, None);
        } else if nested && self.relays < 3 {
            self.relays += 1;
            *f = self.boxed(k, cbw, Want { w: Some(w), h: Some(h), cbh: Some(h), shrink: false }, None);
            self.relays -= 1;
        } else {
            f.grow(h);
        }
    }

    fn relay(&mut self, k: NodeId, cbw: f32, f: &mut Frag, h: f32, _align: u8) {
        let w = f.w;
        self.relay_w(k, cbw, f, w, h);
    }

    /// (grow, shrink, basis in pixels)
    fn flex_of(&self, k: NodeId, base: Option<f32>) -> (f32, f32, Option<f32>) {
        if !self.dom.is_element(k) {
            return (0.0, 1.0, None);
        }
        let (mut g, mut s, mut b) = (0.0, 1.0, None);
        let font = self.st.font_px(k);
        let flex = self.get(k, "flex");
        match flex {
            "" | "initial" => {}
            "none" => (g, s) = (0.0, 0.0),
            "auto" => (g, s) = (1.0, 1.0),
            v => {
                let parts = split_top(v, ' ');
                let nums: Vec<f32> = parts.iter().filter_map(|p| p.parse().ok()).collect();
                g = nums.first().copied().unwrap_or(1.0);
                s = nums.get(1).copied().unwrap_or(1.0);
                match parts.iter().find(|p| p.parse::<f32>().is_err()) {
                    Some(p) => b = length::resolve(p, font, base, self.vp),
                    None => b = nums.get(2).copied().or(Some(0.0)),
                }
            }
        }
        if let Ok(v) = self.get(k, "flex-grow").parse() {
            g = v;
        }
        if let Ok(v) = self.get(k, "flex-shrink").parse() {
            s = v;
        }
        if let Some(v) = self.len(k, "flex-basis", base) {
            b = Some(v);
        }
        (g, s, b)
    }

    // ------------------------------------------------------------------ grid

    /// Track list -> (min px, max px or fr). A `fr` track has `.2 > 0`; an auto track has all zero.
    fn tracks(&self, spec: &str, n: NodeId, w: f32, gap: f32) -> Vec<(f32, f32, f32)> {
        let font = self.st.font_px(n);
        let one = |t: &str| -> (f32, f32, f32) {
            let t = t.trim();
            let side = |t: &str| -> (f32, f32) {
                match t.strip_suffix("fr").and_then(|x| x.parse::<f32>().ok()) {
                    Some(f) => (0.0, f.max(0.001)),
                    None => (length::resolve(t, font, Some(w), self.vp).unwrap_or(0.0).max(0.0), 0.0),
                }
            };
            if let Some(a) = t.strip_prefix("minmax(").and_then(|a| a.strip_suffix(')')) {
                let p = split_top(a, ',');
                if p.len() == 2 {
                    let (lo, hi) = (side(&p[0]), side(&p[1]));
                    return (lo.0, hi.0.max(lo.0), hi.1);
                }
            }
            if t.starts_with("fit-content") {
                return (0.0, 0.0, 0.0);
            }
            let s = side(t);
            (s.0, s.0, s.1)
        };
        let mut out = vec![];
        for part in split_top(spec, ' ') {
            if part.starts_with('[') {
                continue;
            }
            if let Some(a) = part.strip_prefix("repeat(").and_then(|a| a.strip_suffix(')')) {
                let Some((count, rest)) = a.split_once(',') else { continue };
                let inner: Vec<_> = split_top(rest, ' ').iter().filter(|t| !t.starts_with('[')).map(|t| one(t)).collect();
                let times = match count.trim() {
                    "auto-fill" | "auto-fit" => {
                        let each: f32 = inner.iter().map(|t| if t.0 > 0.0 { t.0 } else { t.1 }).sum::<f32>() + gap * inner.len() as f32;
                        if each > gap { ((w + gap) / each).floor().max(1.0) as usize } else { 1 }
                    }
                    c => c.parse().unwrap_or(1),
                };
                for _ in 0..times.min(200) {
                    out.extend(inner.iter().copied());
                }
            } else if part != "none" && part != "subgrid" {
                out.push(one(&part));
            }
        }
        out.truncate(400);
        out
    }

    /// `[name]` in a list of tracks, and which line it names.
    fn line_names(&self, spec: &str, n: NodeId, w: f32, gap: f32) -> Vec<(String, usize)> {
        let (mut out, mut at) = (vec![], 0);
        if !spec.contains('[') {
            return out;
        }
        let mut add = |p: &str, at: usize| p.trim_matches(['[', ']']).split_whitespace().for_each(|x| out.push((x.to_string(), at)));
        for p in split_top(spec, ' ') {
            if p.starts_with('[') {
                add(&p, at);
                continue;
            }
            let count = self.tracks(&p, n, w, gap).len();
            if let Some((_, rest)) = p.strip_prefix("repeat(").and_then(|a| a.strip_suffix(')')).filter(|a| a.contains('[')).and_then(|a| a.split_once(',')) {
                let inner = split_top(rest.trim(), ' ');
                let each = inner.iter().filter(|t| !t.starts_with('[')).count().max(1);
                for r in 0..count / each {
                    let mut k = at + r * each;
                    for t in &inner {
                        if t.starts_with('[') { add(t, k) } else { k += 1 }
                    }
                }
            }
            at += count;
        }
        out
    }

    fn grid(&mut self, n: NodeId, kids: &[NodeId], w: f32, fixed_h: Option<f32>, out: &mut Frag) -> f32 {
        let (rg, cg) = (self.len(n, "row-gap", Some(w)).unwrap_or(0.0), self.len(n, "column-gap", Some(w)).unwrap_or(0.0));
        let spec = self.get(n, "grid-template-columns").to_string();
        let mut cols = self.tracks(&spec, n, w, cg);
        let rows_spec = self.tracks(&self.get(n, "grid-template-rows").to_string(), n, fixed_h.unwrap_or(0.0), rg);
        // Named areas: name -> (row, column, rows, columns)
        let mut areas: HashMap<String, (usize, usize, usize, usize)> = HashMap::new();
        for (r, line) in self.get(n, "grid-template-areas").split(['"', '\'']).filter(|s| !s.trim().is_empty()).enumerate() {
            for (c, name) in line.split_whitespace().enumerate() {
                let a = areas.entry(name.to_string()).or_insert((r, c, 1, 1));
                a.2 = r + 1 - a.0;
                a.3 = (c + 1).max(a.1 + 1) - a.1;
                while cols.len() < c + 1 {
                    cols.push((0.0, 0.0, 0.0));
                }
            }
        }
        if cols.is_empty() {
            cols.push((0.0, 0.0, 0.001));
        }
        let nc = cols.len();
        // Every area's edges are lines with a name, too.
        let (mut col_names, mut row_names) = (self.line_names(&spec, n, w, cg), self.line_names(&self.get(n, "grid-template-rows").to_string(), n, fixed_h.unwrap_or(0.0), rg));
        for (k, a) in &areas {
            col_names.extend([(format!("{k}-start"), a.1), (format!("{k}-end"), a.1 + a.3)]);
            row_names.extend([(format!("{k}-start"), a.0), (format!("{k}-end"), a.0 + a.2)]);
        }
        let mut items: Vec<(NodeId, Option<usize>, usize, Option<usize>, usize)> = vec![];
        for &k in kids {
            if self.out_of_flow(k) {
                out.abs.push(Abs { node: k, x: 0.0, y: 0.0, fixed: self.position(k) == "fixed" });
                continue;
            }
            if self.blank(k) {
                continue;
            }
            if !self.dom.is_element(k) {
                items.push((k, None, 1, None, 1));
                continue;
            }
            let area = self.get(k, "grid-area").to_string();
            let one = area.split('/').map(str::trim).collect::<Vec<_>>();
            if let Some(&(r, c, rs, cs)) = areas.get(one[0]).filter(|_| one.iter().all(|a| *a == one[0])) {
                items.push((k, Some(c), cs, Some(r), rs));
                continue;
            }
            let line = |e: &Self, axis: &str, count: Option<usize>| -> (Option<usize>, usize) {
                let short = e.get(k, &format!("grid-{axis}"));
                let (s, t) = short.split_once('/').unwrap_or((short, ""));
                let s = if s.trim().is_empty() { e.get(k, &format!("grid-{axis}-start")) } else { s }.trim().to_string();
                let t = if t.trim().is_empty() { e.get(k, &format!("grid-{axis}-end")) } else { t }.trim().to_string();
                let part = |i: usize| one.get(i).map_or(String::new(), |v| v.to_string());
                let (s, t) = match (s.as_str(), t.as_str(), axis) {
                    ("", "", "row") if !area.is_empty() => (part(0), part(2)),
                    ("", "", "column") if !area.is_empty() => (if one.len() > 1 { part(1) } else { part(0) }, part(3)),
                    _ => (s, t),
                };
                // One name alone is both its lines.
                let t = if t.is_empty() && !s.is_empty() && !s.starts_with("span") && s != "auto" && s.parse::<i32>().is_err() { s.clone() } else { t };
                let span = |v: &str| v.strip_prefix("span").and_then(|x| x.trim().parse::<usize>().ok());
                let names = if axis == "row" { &row_names } else { &col_names };
                let at = |v: &str, end: &str| v.parse::<i32>().ok().and_then(|i| if i > 0 { Some(i as usize - 1) } else { count.map(|c| (c as i32 + 1 + i).max(0) as usize) }).or_else(|| {
                    let (name, nth) = v.split_once(' ').map_or((v, 1), |(a, b)| b.trim().parse::<usize>().map_or((v, 1), |i| (a, i.max(1))));
                    let full = format!("{name}{end}");
                    names.iter().filter(|x| x.0 == full).nth(nth - 1).or_else(|| names.iter().filter(|x| x.0 == name).nth(nth - 1)).map(|x| x.1)
                });
                match (at(&s, "-start"), at(&t, "-end"), span(&s).or(span(&t))) {
                    (Some(a), Some(b), _) => (Some(a.min(b)), (b.max(a) - a.min(b)).max(1)),
                    (Some(a), None, sp) => (Some(a), sp.unwrap_or(1)),
                    (None, Some(b), sp) => (Some(b.saturating_sub(sp.unwrap_or(1))), sp.unwrap_or(1)),
                    (None, None, sp) => (None, sp.unwrap_or(1)),
                }
            };
            let (c, cs) = line(self, "column", Some(nc));
            let (r, rs) = line(self, "row", Some(rows_spec.len()));
            items.push((k, c.map(|c| c.min(nc - 1)), cs.clamp(1, nc), r.map(|r| r.min(500)), rs.clamp(1, 500)));
        }
        items.sort_by_key(|i| if self.dom.is_element(i.0) { self.get(i.0, "order").parse::<i32>().unwrap_or(0) } else { 0 });
        // Placement.
        let mut taken: Vec<Vec<bool>> = vec![];
        let free = |taken: &mut Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize| {
            while taken.len() < r + rs {
                taken.push(vec![false; nc]);
            }
            c + cs <= nc && (r..r + rs).all(|r| (c..c + cs).all(|c| !taken[r][c]))
        };
        let mut placed: Vec<(NodeId, usize, usize, usize, usize)> = vec![];
        let mut fill = |taken: &mut Vec<Vec<bool>>, k, r: usize, c: usize, rs: usize, cs: usize| {
            for row in taken.iter_mut().skip(r).take(rs) {
                for x in row.iter_mut().skip(c).take(cs) {
                    *x = true;
                }
            }
            placed.push((k, r, c, rs, cs));
        };
        for &(k, c, cs, r, rs) in &items {
            if let (Some(c), Some(r)) = (c, r) {
                let cs = cs.min(nc - c);
                free(&mut taken, r, c, rs, cs);
                fill(&mut taken, k, r, c, rs, cs);
            }
        }
        let (mut cr, mut cc) = (0, 0);
        for &(k, c, cs, r, rs) in &items {
            if c.is_some() && r.is_some() {
                continue;
            }
            let cs = c.map_or(cs, |c| cs.min(nc - c));
            let (mut y, mut x) = (r.unwrap_or(cr), c.unwrap_or(if r.is_some() { 0 } else { cc }));
            if let (Some(c), None) = (c, r) {
                if c < cc {
                    y += 1;
                }
            }
            for _ in 0..20000 {
                if free(&mut taken, y, x, rs, cs) {
                    break;
                }
                x = if c.is_some() { nc } else { x + 1 };
                if x + cs > nc {
                    y += 1;
                    x = c.unwrap_or(0);
                }
            }
            if x + cs > nc {
                continue;
            }
            fill(&mut taken, k, y, x, rs, cs);
            if r.is_none() {
                (cr, cc) = (y, x + cs);
                if cc >= nc {
                    (cr, cc) = (y + 1, 0);
                }
            }
        }
        // Column widths: fixed, then auto by content, then fr share what is left.
        let total_gap = cg * (nc as f32 - 1.0);
        let mut width: Vec<f32> = cols.iter().map(|c| c.0).collect();
        let mut grow: Vec<f32> = vec![0.0; nc];
        for (i, c) in cols.iter().enumerate() {
            if c.2 > 0.0 || c.1 > 0.0 {
                // minmax(0, 60rem) takes up to that much of what is left.
                grow[i] = if c.2 > 0.0 { 0.0 } else { c.1 - c.0 };
                continue;
            }
            let (mut lo, mut hi) = (0.0f32, 0.0f32);
            for p in placed.iter().filter(|p| p.2 == i && p.4 == 1) {
                let (a, b) = self.intrinsic(p.0);
                (lo, hi) = (lo.max(a), hi.max(b));
            }
            width[i] = lo;
            grow[i] = hi - lo;
        }
        let mut left = w - total_gap - width.iter().sum::<f32>();
        // Every column that may grow gets the same, until it has all it can use.
        loop {
            let open = grow.iter().filter(|g| **g > 0.01).count() as f32;
            if open == 0.0 || left <= 0.01 {
                break;
            }
            let share = left / open;
            for i in (0..nc).filter(|&i| grow[i] > 0.01).collect::<Vec<_>>() {
                let more = share.min(grow[i]);
                width[i] += more;
                grow[i] -= more;
                left -= more;
            }
        }
        let fr: f32 = cols.iter().map(|c| c.2).sum();
        if fr > 0.0 {
            let mut lows: Vec<f32> = vec![0.0; nc];
            for (i, c) in cols.iter().enumerate().filter(|(_, c)| c.2 > 0.0) {
                lows[i] = c.0;
                if !spec.contains("minmax(0") {
                    for p in placed.iter().filter(|p| p.2 == i && p.4 == 1) {
                        lows[i] = lows[i].max(self.intrinsic(p.0).0);
                    }
                }
            }
            let mut space = left + cols.iter().enumerate().filter(|(_, c)| c.2 > 0.0).map(|(i, _)| width[i]).sum::<f32>();
            let mut open: Vec<usize> = (0..nc).filter(|&i| cols[i].2 > 0.0).collect();
            loop {
                let sum: f32 = open.iter().map(|&i| cols[i].2).sum();
                let share = (space / sum.max(0.0001)).max(0.0);
                let tight: Vec<usize> = open.iter().copied().filter(|&i| lows[i] > share * cols[i].2 + 0.01).collect();
                if tight.is_empty() {
                    for &i in &open {
                        width[i] = share * cols[i].2;
                    }
                    break;
                }
                for i in tight {
                    width[i] = lows[i];
                    space -= lows[i];
                    open.retain(|&o| o != i);
                }
                if open.is_empty() {
                    break;
                }
            }
        } else if left > 0.0 && !matches!(self.get(n, "justify-content"), "center" | "start" | "end" | "space-between") {
            let autos: Vec<usize> = (0..nc).filter(|&i| cols[i].1 == 0.0).collect();
            for &i in &autos {
                width[i] += left / autos.len() as f32;
            }
        }
        let used = width.iter().sum::<f32>() + total_gap;
        let shift = match self.get(n, "justify-content") {
            "center" => ((w - used) / 2.0).max(0.0),
            "end" | "flex-end" => (w - used).max(0.0),
            _ => 0.0,
        };
        let mut xs = vec![shift];
        for cw in &width {
            xs.push(xs.last().unwrap() + cw + cg);
        }
        let ji = self.get(n, "justify-items").to_string();
        let ai = self.get(n, "align-items").to_string();
        let nr = placed.iter().map(|p| p.1 + p.3).max().unwrap_or(0).max(rows_spec.len());
        let auto_row = self.tracks(&self.get(n, "grid-auto-rows").to_string(), n, 0.0, 0.0);
        let mut heights: Vec<f32> = (0..nr).map(|r| rows_spec.get(r).or(auto_row.first()).map_or(0.0, |t| t.0.max(t.1))).collect();
        let mut frags: Vec<(usize, usize, usize, usize, NodeId, Frag, String)> = vec![];
        for (k, r, c, rs, cs) in placed {
            let cell = xs[c + cs] - cg - xs[c];
            let own = if self.dom.is_element(k) { self.get(k, "justify-self") } else { "" };
            let j = if own.is_empty() || own == "auto" { ji.clone() } else { own.to_string() };
            let shrink = matches!(j.as_str(), "center" | "start" | "end" | "flex-start" | "flex-end" | "left" | "right");
            let f = self.boxed(k, cell, Want { shrink, ..Want::default() }, None);
            if rs == 1 {
                heights[r] = heights[r].max(f.h + f.margin(0) + f.margin(2));
            }
            frags.push((r, c, rs, cs, k, f, j));
        }
        for (r, _, rs, _, _, f, _) in &frags {
            let have: f32 = heights[*r..r + rs].iter().sum::<f32>() + rg * (*rs as f32 - 1.0);
            let need = f.h + f.margin(0) + f.margin(2) - have;
            if *rs > 1 && need > 0.0 {
                for h in &mut heights[*r..r + rs] {
                    *h += need / *rs as f32;
                }
            }
        }
        if let Some(h) = fixed_h {
            let free = h - heights.iter().sum::<f32>() - rg * (nr as f32 - 1.0).max(0.0);
            let grow: Vec<usize> = (0..nr).filter(|&r| rows_spec.get(r).map_or(true, |t| t.2 > 0.0 || t.1 == 0.0)).collect();
            if free > 0.0 && !grow.is_empty() && !matches!(self.get(n, "align-content"), "center" | "start") {
                for &r in &grow {
                    heights[r] += free / grow.len() as f32;
                }
            }
        }
        let mut ys = vec![0.0];
        for h in &heights {
            ys.push(ys.last().unwrap() + h + rg);
        }
        for (r, c, rs, cs, k, mut f, j) in frags {
            let (cw, ch) = (xs[c + cs] - cg - xs[c], ys[r + rs] - rg - ys[r]);
            let own = if self.dom.is_element(k) { self.get(k, "align-self") } else { "" };
            let a = if own.is_empty() || own == "auto" { ai.clone() } else { own.to_string() };
            if self.dom.is_element(k) && self.get(k, "height").ends_with('%') && self.replaced(k) {
                let shrink = matches!(j.as_str(), "center" | "start" | "end" | "flex-start" | "flex-end" | "left" | "right");
                f = self.boxed(k, cw, Want { shrink, cbh: Some(ch), ..Want::default() }, None);
            }
            let room = ch - f.h - f.margin(0) - f.margin(2);
            let stretch = !matches!(a.as_str(), "center" | "start" | "end" | "flex-start" | "flex-end" | "baseline");
            if stretch && room > 0.5 && self.dom.is_element(k) && matches!(self.get(k, "height"), "" | "auto") && !self.replaced(k) {
                let (h, fw) = (f.h + room, f.w);
                self.relay_w(k, cw, &mut f, fw, h);
            }
            let (rx, ry) = (cw - f.w - f.margin(1) - f.margin(3), ch - f.h - f.margin(0) - f.margin(2));
            let x = match (f.m[3], f.m[1]) {
                (None, None) => rx / 2.0,
                (None, _) => rx,
                (Some(l), _) => l + match j.as_str() { "center" => rx / 2.0, "end" | "flex-end" | "right" => rx, _ => 0.0 },
            };
            let y = f.margin(0) + match a.as_str() { "center" => ry / 2.0, "end" | "flex-end" => ry, _ => 0.0 };
            out.take(f, xs[c] + x, ys[r] + y);
        }
        (ys.last().unwrap() - if nr > 0 { rg } else { 0.0 }).max(0.0)
    }

    // ------------------------------------------------------------------ tables

    /// Every cell with its row, column, column span and row span.
    fn table_cells(&self, n: NodeId) -> Vec<(NodeId, usize, usize, usize, usize)> {
        let mut rows = vec![];
        self.table_rows(n, &mut rows, 0);
        let mut out = vec![];
        let mut busy: HashMap<(usize, usize), ()> = HashMap::new();
        for (r, row) in rows.iter().enumerate() {
            let mut c = 0;
            for &cell in self.dom.nodes[*row].children.iter().filter(|&&c| self.dom.is_element(c) && self.st.display(c) != "none") {
                while busy.contains_key(&(r, c)) {
                    c += 1;
                }
                let span = |a: &str, max: usize| self.dom.attr(cell, a).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, max);
                let (cs, rs) = (span("colspan", 100), span("rowspan", 1000).min(rows.len() - r));
                for y in r..r + rs {
                    for x in c..c + cs {
                        busy.insert((y, x), ());
                    }
                }
                out.push((cell, r, c, cs, rs));
                c += cs;
            }
        }
        out
    }

    fn table_rows(&self, n: NodeId, rows: &mut Vec<NodeId>, depth: u8) {
        for &c in &self.dom.nodes[n].children {
            if !self.dom.is_element(c) {
                continue;
            }
            match self.st.display(c) {
                "table-row" => rows.push(c),
                "none" | "table-cell" | "table" => {}
                _ if depth < 4 && self.dom.tag(c) != Some("caption") => self.table_rows(c, rows, depth + 1),
                _ => {}
            }
        }
    }

    /// (min, max, fixed) per column.
    fn table_columns(&mut self, cells: &[(NodeId, usize, usize, usize, usize)]) -> Vec<(f32, f32, bool)> {
        let count = cells.iter().map(|c| c.2 + c.3).max().unwrap_or(0);
        let mut cols = vec![(0.0f32, 0.0f32, false); count];
        for wide in [false, true] {
            for &(k, _, c, cs, _) in cells.iter().filter(|c| (c.3 > 1) == wide) {
                let (lo, hi) = self.intrinsic(k);
                if !wide {
                    cols[c] = (cols[c].0.max(lo), cols[c].1.max(hi), cols[c].2 || self.len(k, "width", None).is_some());
                } else {
                    let (a, b) = cols[c..c + cs].iter().fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1));
                    for x in &mut cols[c..c + cs] {
                        x.0 += ((lo - a) / cs as f32).max(0.0);
                        x.1 += ((hi - b) / cs as f32).max(0.0);
                    }
                }
            }
        }
        cols
    }

    fn table(&mut self, n: NodeId, w: f32, out: &mut Frag) -> f32 {
        let cells = self.table_cells(n);
        let cols = self.table_columns(&cells);
        let sp = if self.get(n, "border-collapse") == "collapse" { 0.0 } else { self.len(n, "border-spacing", None).unwrap_or(0.0) };
        let mut y = 0.0;
        for c in self.children(n) {
            if self.dom.tag(c) == Some("caption") {
                let f = self.boxed(c, w, Want::default(), None);
                y += f.h;
                out.take(f, 0.0, y);
                y = out.items.last().map_or(y, |i| (i.r.y + i.r.h).max(y)) + 4.0;
            }
        }
        if cols.is_empty() {
            return y;
        }
        let space = (w - sp * (cols.len() as f32 + 1.0)).max(0.0);
        // Percentage widths first, then content decides.
        let mut width: Vec<f32> = cols.iter().map(|c| c.0).collect();
        let mut pct = vec![false; cols.len()];
        for &(k, _, c, cs, _) in &cells {
            if cs == 1 && self.get(k, "width").ends_with('%') {
                if let Some(v) = self.len(k, "width", Some(space)) {
                    width[c] = width[c].max(v);
                    pct[c] = true;
                }
            }
        }
        let mut left = space - width.iter().sum::<f32>();
        let want: Vec<f32> = cols.iter().zip(&width).zip(&pct).map(|((c, w), p)| if *p { 0.0 } else { (c.1 - w).max(0.0) }).collect();
        let sum: f32 = want.iter().sum();
        if left > 0.0 && sum > 0.0 {
            let k = (left / sum).min(1.0);
            for (w, x) in width.iter_mut().zip(&want) {
                *w += x * k;
            }
            left -= sum * k;
        }
        if left > 0.5 {
            let loose: Vec<usize> = (0..cols.len()).filter(|&i| !cols[i].2 && !pct[i]).collect();
            let who = if loose.is_empty() { (0..cols.len()).collect() } else { loose };
            let total: f32 = who.iter().map(|&i| cols[i].1.max(1.0)).sum();
            for i in who {
                width[i] += left * cols[i].1.max(1.0) / total;
            }
        }
        let mut xs = vec![sp];
        for cw in &width {
            xs.push(xs.last().unwrap() + cw + sp);
        }
        let nr = cells.iter().map(|c| c.1 + c.4).max().unwrap_or(0);
        let mut heights = vec![0.0f32; nr];
        let mut frags = vec![];
        let mut rows = vec![];
        self.table_rows(n, &mut rows, 0);
        for (r, &row) in rows.iter().enumerate() {
            if r < nr {
                heights[r] = self.len(row, "height", None).unwrap_or(0.0);
            }
        }
        for (k, r, c, cs, rs) in cells {
            let f = self.boxed(k, w, Want { w: Some((xs[c + cs] - sp - xs[c]).max(0.0)), ..Want::default() }, None);
            if rs == 1 {
                heights[r] = heights[r].max(f.h);
            }
            frags.push((k, r, c, rs, f));
        }
        for (_, r, _, rs, f) in &frags {
            let have = heights[*r..r + rs].iter().sum::<f32>() + sp * (*rs as f32 - 1.0);
            if *rs > 1 && f.h > have {
                heights[r + rs - 1] += f.h - have;
            }
        }
        let mut ys = vec![y + sp];
        for h in &heights {
            ys.push(ys.last().unwrap() + h + sp);
        }
        for (r, &row) in rows.iter().enumerate().take(nr) {
            if let Some(color) = self.color(row, "background-color").filter(|c| c.3 > 0) {
                out.items.push(Item { r: Rect::new(sp, ys[r], w - 2.0 * sp, heights[r]), fixed: false, clip: None, paint: Paint::Rect { color, radius: 0.0 } });
            }
            if let Some(id) = self.dom.attr(row, "id") {
                out.anchors.push((id.to_string(), ys[r]));
            }
        }
        for (k, r, c, rs, mut f) in frags {
            let h = ys[r + rs] - sp - ys[r];
            let room = h - f.h;
            if room > 0.0 {
                f.grow(h);
                let dy = match self.get(k, "vertical-align") {
                    "top" | "baseline" => 0.0,
                    "bottom" => room,
                    _ => room / 2.0,
                };
                let own = f.own;
                for i in &mut f.items[own..] {
                    i.r.y += dy;
                    if let Some(c) = &mut i.clip {
                        c.y += dy;
                    }
                }
                for l in &mut f.links {
                    l.r.y += dy;
                }
            }
            out.take(f, xs[c], ys[r]);
        }
        *ys.last().unwrap()
    }
}

/// The film a `<video>` names, in itself or in a `<source>`.
pub fn film(dom: &Dom, n: NodeId) -> Option<String> {
    let of = |n| ["src", "data-src"].iter().find_map(|k| dom.attr(n, k)).map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("blob:")).map(str::to_string);
    of(n).or_else(|| dom.descendants(n).into_iter().filter(|&c| dom.tag(c) == Some("source")).find_map(of))
}

/// Something to press play on, not a moving backdrop.
pub fn plays(dom: &Dom, n: NodeId) -> bool {
    dom.tag(n) == Some("video") && (dom.attr(n, "controls").is_some() || dom.attr(n, "autoplay").is_none())
}

/// `src`, or the first address of `srcset` or a lazy-loading attribute when `src` is missing or a placeholder.
pub fn image_source(dom: &Dom, n: NodeId) -> Option<String> {
    if dom.tag(n) == Some("video") {
        // Without a cover, a frame from the film itself.
        return dom.attr(n, "poster").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).or_else(|| film(dom, n).map(|f| format!("film:{f}")));
    }
    let src = dom.attr(n, "src").map(str::trim).filter(|s| !s.is_empty());
    let lazy = ["data-src", "data-lazy-src", "data-original"].iter().find_map(|a| dom.attr(n, a)).filter(|s| !s.trim().is_empty());
    let set = || dom.attr(n, "srcset").and_then(|s| s.split(',').next()).and_then(|s| s.split_whitespace().next());
    match src {
        Some(s) if !s.starts_with("data:") || lazy.is_none() => Some(s.to_string()),
        _ => lazy.or_else(set).map(str::to_string),
    }
}

/// The element under a point in the window: the last one drawn there that doesn't let the mouse through.
pub fn hit(p: &Page, st: &Styles, x: f32, y: f32, scroll: (f32, f32)) -> Option<NodeId> {
    p.boxes.iter().rev().find(|b| (if b.2 { b.1.contains(x, y) } else { b.1.contains(x + scroll.0, y + scroll.1) }) && b.0 < st.by_node.len() && st.get(b.0, "pointer-events") != Some("none") && st.get(b.0, "visibility") != Some("hidden")).map(|b| b.0)
}

/// `url("x")` -> `x`
pub fn css_url(v: &str) -> Option<String> {
    let inner = v.trim().strip_prefix("url(")?.strip_suffix(')')?;
    let inner = inner.trim().trim_matches(['"', '\'']);
    // A backslash in front of a quote is only there to keep the string going.
    Some(if inner.contains('\\') { inner.replace("\\\"", "\"").replace("\\'", "'") } else { inner.to_string() }).filter(|s| !s.is_empty())
}

fn clipped_away(clip: &str) -> bool {
    let Some(inner) = clip.trim().strip_prefix("rect(") else { return false };
    inner.trim_end_matches(')').split([',', ' ']).filter(|p| !p.is_empty()).all(|p| matches!(p.trim_end_matches("px"), "0" | "1"))
}

/// `filter`: every colour change in the list as one sum. Blurs and shadows are left out.
fn filter(v: &str) -> Option<[[f32; 4]; 3]> {
    let mut all: Option<[[f32; 4]; 3]> = None;
    for part in split_top(v, ' ') {
        let Some((name, arg)) = part.strip_suffix(')').and_then(|p| p.split_once('(')) else { continue };
        let arg = arg.trim();
        let k = match arg.strip_suffix('%') {
            Some(p) => p.parse::<f32>().ok().map(|v| v / 100.0),
            None => arg.parse::<f32>().ok(),
        }
        .unwrap_or(1.0)
        .max(0.0);
        // Towards grey by `s`, with the weights eyes give to each colour.
        let grey = |s: f32| [[0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s, 0.0], [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s, 0.0], [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s, 0.0]];
        let each = |m: f32, add: f32| [[m, 0.0, 0.0, add], [0.0, m, 0.0, add], [0.0, 0.0, m, add]];
        let m = match name.trim() {
            "invert" => each(1.0 - 2.0 * k.min(1.0), k.min(1.0)),
            "brightness" => each(k, 0.0),
            "contrast" => each(k, 0.5 - 0.5 * k),
            "saturate" => grey(k),
            "grayscale" => grey(1.0 - k.min(1.0)),
            "sepia" => {
                let s = 1.0 - k.min(1.0);
                let t = [[0.393, 0.769, 0.189], [0.349, 0.686, 0.168], [0.272, 0.534, 0.131]];
                std::array::from_fn(|r| std::array::from_fn(|c| if c == 3 { 0.0 } else { t[r][c] * (1.0 - s) + if r == c { s } else { 0.0 } }))
            }
            "hue-rotate" => {
                let turn = [("grad", 0.9), ("deg", 1.0), ("turn", 360.0), ("rad", 57.295_78)].iter().find_map(|(u, k)| arg.strip_suffix(u)?.parse::<f32>().ok().map(|v| v * k)).unwrap_or(0.0);
                let (s, c) = turn.to_radians().sin_cos();
                [
                    [0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928, 0.0],
                    [0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283, 0.0],
                    [0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072, 0.0],
                ]
            }
            _ => continue,
        };
        all = Some(match all {
            None => m,
            Some(was) => std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|i| m[r][i] * was[i][c]).sum::<f32>() + if c == 3 { m[r][3] } else { 0.0 })),
        });
    }
    all
}

/// A mask that fades a picture out towards its top or bottom.
fn fading(v: &str) -> Option<[f32; 4]> {
    let parts = split_top(v.trim().strip_prefix("linear-gradient(")?.strip_suffix(')')?, ',');
    let up = match parts.first()?.trim() {
        "to top" | "0deg" => true,
        d if d.starts_with("to ") && d != "to bottom" || d.ends_with("deg") && d != "180deg" => return None,
        _ => false,
    };
    let stops: Vec<(f32, Option<f32>)> = parts
        .iter()
        .filter_map(|p| {
            let w = split_top(p, ' ');
            let c = color::parse(w.first()?)?;
            Some((c.3 as f32 / 255.0, w.get(1).and_then(|s| s.strip_suffix('%')?.parse::<f32>().ok()).map(|s| s / 100.0)))
        })
        .collect();
    let [a, b] = stops[..] else { return None };
    let (from, to) = ((a.1.unwrap_or(0.0), a.0), (b.1.unwrap_or(1.0), b.0));
    Some(if up { [1.0 - to.0, to.1, 1.0 - from.0, from.1] } else { [from.0, from.1, to.0, to.1] })
}

/// Two margins that touch become one.
fn collapse(a: f32, b: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 {
        a.max(b)
    } else if a < 0.0 && b < 0.0 {
        a.min(b)
    } else {
        a + b
    }
}

/// `justify-content`: (space before the first item, extra space between items)
fn spread(how: &str, free: f32, count: usize) -> (f32, f32) {
    let n = count as f32;
    let f = free.max(0.0);
    match how.trim_start_matches("safe ") {
        "center" => (free.max(-1e5) / 2.0 * (free > 0.0) as u32 as f32, 0.0),
        "flex-end" | "end" | "right" => (f, 0.0),
        "space-between" if count > 1 => (0.0, f / (n - 1.0)),
        "space-around" => (f / n / 2.0, f / n),
        "space-evenly" => (f / (n + 1.0), f / (n + 1.0)),
        _ => (0.0, 0.0),
    }
}

fn roman(n: i32) -> String {
    let mut n = n.clamp(0, 3999);
    let mut s = String::new();
    for (v, r) in [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{html, style};

    /// Every character is half its font size wide; a line of text is exactly as tall as its font size.
    struct Fake;
    impl Metrics for Fake {
        fn width(&mut self, t: &str, f: &Font) -> f32 {
            t.chars().count() as f32 * f.size10 as f32 / 20.0
        }
        fn vertical(&mut self, f: &Font) -> (f32, f32) {
            (f.size10 as f32 * 0.08, f.size10 as f32 * 0.02)
        }
        fn image(&self, src: &str) -> Option<(f32, f32)> {
            (src == "a.png").then_some((200.0, 100.0))
        }
    }

    fn page(body: &str, w: f32) -> Page {
        let dom = html::parse_document(&format!("<style>body{{margin:0;line-height:1;font-size:10px}}p{{margin:10px 0}}</style><body>{body}</body>"));
        let vp = Viewport { width: w, height: 600.0 };
        let st = style::compute(&dom, &style::inline_sheets(&dom), vp);
        layout(&dom, &st, vp, &mut Fake)
    }
    fn text<'a>(p: &'a Page, t: &str) -> &'a Item {
        p.items.iter().find(|i| matches!(&i.paint, Paint::Text { text, .. } if text == t)).unwrap_or_else(|| panic!("no text {t:?} in {:#?}", p.items))
    }
    fn boxes(p: &Page) -> Vec<Rect> {
        p.items.iter().filter(|i| matches!(i.paint, Paint::Rect { .. })).map(|i| i.r).collect()
    }

    /// fixtures/media.html, with every size as Chrome has it in fixtures/media.txt.
    #[test]
    fn pictures_are_sized_as_in_chrome() {
        struct M;
        impl Metrics for M {
            fn width(&mut self, t: &str, f: &Font) -> f32 { t.chars().count() as f32 * f.size10 as f32 / 20.0 }
            fn vertical(&mut self, f: &Font) -> (f32, f32) { let s = f.size10 as f32 / 10.0; (s * 0.9, s * 0.25) }
            fn image(&self, s: &str) -> Option<(f32, f32)> { let (w, h) = s.split('.').next()?.split_once('x')?; Some((w.parse().ok()?, h.parse().ok()?)) }
        }
        let dom = html::parse_document(include_str!("../fixtures/media.html"));
        let vp = Viewport { width: 1000.0, height: 800.0 };
        let st = style::compute(&dom, &style::inline_sheets(&dom), vp);
        let p = layout(&dom, &st, vp, &mut M);
        for l in include_str!("../fixtures/media.txt").lines() {
            let v: Vec<&str> = l.split(' ').collect();
            let (w, h): (f32, f32) = (v[1].parse().unwrap(), v[2].parse().unwrap());
            let got: Vec<_> = p.boxes.iter().filter(|b| dom.attr(b.0, "id") == Some(v[0])).map(|b| (b.1.w, b.1.h)).collect();
            assert!(got.iter().any(|g| (g.0 - w).abs() <= 1.5 && (g.1 - h).abs() <= 1.5), "{l}: {got:?}");
        }
    }
    #[test]
    fn transforms_grow_and_move() {
        let at = |css: &str| { let p = page(&format!("<div style='perspective:1000px'><div style='width:100px;height:40px;background:red;{css}'></div></div>"), 400.0); let r = boxes(&p)[0]; [r.x, r.y, r.w, r.h].map(|v| v.round()) };
        assert_eq!(at("transform:scale(.5)"), [25.0, 10.0, 50.0, 20.0]);
        assert_eq!(at("transform:translateX(10px) scale(2);transform-origin:0 0"), [10.0, 0.0, 200.0, 80.0]);
        assert_eq!(at("transform:scale(2) translateX(10px);transform-origin:left top"), [20.0, 0.0, 200.0, 80.0]);
        // Twice as far from the eye: half the size, and half the way across.
        assert_eq!(at("transform:translate3d(60px,0,-1000px)"), [55.0, 10.0, 50.0, 20.0]);
        assert_eq!(at("transform:rotateY(60deg)"), [25.0, 0.0, 50.0, 40.0]);
        assert_eq!(at("scale:50%;translate:4px 6px"), [29.0, 16.0, 50.0, 20.0]);
        assert_eq!(at("transform:none"), [0.0, 0.0, 100.0, 40.0]);
    }
    #[test]
    fn backgrounds_keep_their_size() {
        let fit = |css: &str| page(&format!("<div style='width:100px;height:40px;{css}'></div>"), 400.0).items.iter().find_map(|i| if let Paint::Image { fit, lay, .. } = &i.paint { Some((*fit, lay.at, lay.off, lay.blur)) } else { None }).unwrap();
        // A picture set after the shorthand that said how it should sit.
        assert_eq!(fit("background:#000 center/cover no-repeat;background-image:url(a.png)").0, Fit::Cover);
        assert_eq!(fit("background:url(a.png) right 10px top/50% auto no-repeat"), (Fit::Size(Some(50.0), None, false, false), (1.0, 0.0), (-10.0, 0.0), 0.0));
        assert_eq!(fit("background:url(a.png);filter:blur(6px)"), (Fit::Size(None, None, true, true), (0.0, 0.0), (0.0, 0.0), 6.0));
    }
    #[test]
    fn icons_and_drawings() {
        let p = page("<svg viewBox='0 0 4 2' style='width:40px'><path d='M0 0h1v1z'/></svg><i style=\"display:block;width:9px;height:9px;background-color:red;-webkit-mask-image:url('data:image/svg+xml;utf8,<svg xmlns=\\'x\\'></svg>');-webkit-mask-size:contain\"></i>", 200.0);
        let d = p.items.iter().find(|i| matches!(i.paint, Paint::Drawing { .. })).unwrap();
        assert_eq!((d.r.w, d.r.h), (40.0, 20.0));
        let Some(Paint::Image { src, fit, lay, .. }) = p.items.iter().map(|i| &i.paint).find(|p| matches!(p, Paint::Image { .. })) else { panic!() };
        assert!(src.ends_with("<svg xmlns='x'></svg>") && *fit == Fit::Contain && lay.tint.is_some(), "{src}");
        assert!(boxes(&p).is_empty());
        let p = page("<div style=\"display:grid;column-gap:10px;grid-template:min-content 1fr / 50px minmax(0,1fr);grid-template-areas:'a a' 'b c'\"><b style='grid-area:c;background:red'>x</b></div>", 200.0);
        assert_eq!(boxes(&p)[0].x, 60.0);
    }
    #[test]
    fn filters_add_up() {
        let m = super::filter("invert(1) hue-rotate(180deg) saturate(1)").unwrap();
        let on = |c: [f32; 3]| m.map(|r| (r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3]).clamp(0.0, 1.0));
        assert!(on([0.0; 3]).iter().all(|v| *v > 0.99) && on([1.0; 3]).iter().all(|v| *v < 0.01));
        // Gold stays warm.
        let g = on([0.6, 0.4, 0.1]);
        assert!(g[0] > g[2], "{g:?}");
        assert!(super::filter("blur(3px)").is_none() && super::filter("none").is_none());
    }
    #[test]
    fn text_wraps_and_margins_collapse() {
        let p = page("<p>aaaa bbbb cccc</p><p>dd</p>", 50.0);
        assert_eq!(text(&p, "aaaa bbbb").r, Rect::new(0.0, 10.0, 45.0, 10.0));
        assert_eq!(text(&p, "cccc").r.y, 20.0);
        assert_eq!(text(&p, "dd").r.y, 40.0);
        assert_eq!(p.height, 60.0);
    }

    #[test]
    fn padding_border_box_and_auto_margins() {
        let p = page("<div style='width:100px;padding:10px;background:red;margin:0 auto'>x</div><div style='width:100px;padding:10px;box-sizing:border-box;background:blue'>y</div>", 300.0);
        assert_eq!(boxes(&p), vec![Rect::new(90.0, 0.0, 120.0, 30.0), Rect::new(0.0, 30.0, 100.0, 30.0)]);
    }

    #[test]
    fn flex_grows_shrinks_and_centres() {
        let p = page("<div style='display:flex;gap:10px'><i style='flex:1;background:red'>a</i><i style='flex:3;background:red'>b</i></div>", 410.0);
        assert_eq!(boxes(&p), vec![Rect::new(0.0, 0.0, 100.0, 10.0), Rect::new(110.0, 0.0, 300.0, 10.0)]);
        let p = page("<div style='display:flex;justify-content:center;align-items:center;height:50px'><b style='width:20px;height:10px;background:red'></b></div>", 100.0);
        assert_eq!(boxes(&p), vec![Rect::new(40.0, 20.0, 20.0, 10.0)]);
        let p = page("<div style='display:flex;flex-wrap:wrap'><b style='width:60px;height:10px;background:red'></b><b style='width:60px;height:10px;background:red'></b></div>", 100.0);
        assert_eq!(boxes(&p)[1], Rect::new(0.0, 10.0, 60.0, 10.0));
    }

    #[test]
    fn grid_tracks_and_spans() {
        let p = page("<div style='display:grid;grid-template-columns:100px repeat(2,1fr);gap:10px'><b style='background:red'>a</b><b style='background:red'>b</b><b style='background:red'>c</b><b style='background:red;grid-column:1/-1'>d</b></div>", 320.0);
        assert_eq!(boxes(&p), vec![Rect::new(0.0, 0.0, 100.0, 10.0), Rect::new(110.0, 0.0, 100.0, 10.0), Rect::new(220.0, 0.0, 100.0, 10.0), Rect::new(0.0, 20.0, 320.0, 10.0)]);
        let p = page("<div style='display:grid;grid-template-columns:repeat(auto-fill,minmax(90px,1fr))'><b style='background:red'>a</b><b style='background:red'>b</b></div>", 200.0);
        assert_eq!(boxes(&p)[1].x, 100.0);
    }

    #[test]
    fn floats_push_lines_and_are_cleared() {
        let p = page("<div style='float:left;width:30px;height:15px;background:red'></div>aaaa bbbb<div style='clear:both'>cc</div>", 60.0);
        assert_eq!(text(&p, "aaaa").r.x, 30.0);
        assert_eq!(text(&p, "bbbb").r, Rect::new(30.0, 10.0, 20.0, 10.0));
        assert_eq!(text(&p, "cc").r.y, 20.0);
    }

    #[test]
    fn positioned_boxes_and_clipping() {
        let p = page("<div style='position:relative;width:100px;height:50px;overflow:hidden'><b style='position:absolute;right:0;bottom:0;width:10px;height:10px;background:red'></b><b style='position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);width:20px;height:20px;background:blue'></b></div>", 200.0);
        assert_eq!(boxes(&p), vec![Rect::new(90.0, 40.0, 10.0, 10.0), Rect::new(40.0, 15.0, 20.0, 20.0)]);
        assert_eq!(p.items[0].clip, Some(Rect::new(0.0, 0.0, 100.0, 50.0)));
    }

    #[test]
    fn tables_share_columns() {
        let p = page("<table cellspacing=0 cellpadding=0><tr><td>aaaaaaaaaa<td>b<tr><td>c<td>dd</table>", 200.0);
        let (b, d) = (text(&p, "b").r.x, text(&p, "dd").r.x);
        assert!(b == d && (b - 50.0).abs() < 0.1, "{b} {d}");
        assert_eq!(text(&p, "dd").r.y, 10.0);
    }

    #[test]
    fn images_links_and_anchors() {
        let p = page("<a href='/x'><img src='a.png' style='max-width:100%'></a><h2 id=here style='margin:0'>t</h2>", 100.0);
        let img = p.items.iter().find(|i| matches!(i.paint, Paint::Image { .. })).unwrap();
        assert_eq!(img.r, Rect::new(0.0, 0.0, 100.0, 50.0));
        assert!(p.links.iter().any(|l| l.href == "/x" && l.r.contains(50.0, 25.0)));
        assert_eq!(p.anchors.iter().find(|a| a.0 == "here").unwrap().1, 50.0);
    }

    #[test]
    fn broken_markup_does_not_panic() {
        for s in ["<div style='display:grid;grid-column:0/0;grid-template-columns:repeat(0,1fr)'><b style='grid-column:-9/span 40;grid-row:9999'>x", "<table><tr><td colspan=0 rowspan=99999>x", "<div style='display:flex;flex:NaN 1e99 inf'><p style='width:calc(1px/0);flex:1e30'>x", "<ul><li><li style='float:right;width:-5px'>", "<img src='' width=-1 height=0>"] {
            page(s, 50.0);
            page(s, 0.0);
        }
        page(&"<div>".repeat(3000), 50.0);
    }
}
