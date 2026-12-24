//! Drawings: `<svg>` in a page, and SVG files. Read once into plain shapes, then painted sharp at any size.

use crate::canvas::{at, invert, mul, Ink, Pad, M, ONE};
use crate::color::{self, Rgba};
use crate::css::Viewport;
use crate::dom::{Dom, NodeId};
use crate::raster::Bitmap;
use crate::style::{self, Styles};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Move(f32, f32),
    Line(f32, f32),
    Curve([f32; 6]),
    Close,
}

#[derive(Clone, Debug)]
enum Color {
    Flat(Rgba),
    /// Straight or round, where it runs, its colours, whether that's measured against the shape, and how it's turned.
    Blend { round: bool, at: [f32; 5], stops: Vec<(f32, Rgba)>, boxed: bool, turn: M },
}

#[derive(Clone, Debug)]
struct Shape {
    path: Arc<Vec<Step>>,
    m: M,
    fill: Option<Color>,
    even: bool,
    stroke: Option<Color>,
    width: f32,
    cap: u8,
    join: u8,
    miter: f32,
    dash: Vec<f32>,
    dash_at: f32,
    /// Only what falls inside all of these shows.
    clips: Vec<(Arc<Vec<Step>>, M, bool)>,
}

#[derive(Clone, Debug)]
pub struct Drawing {
    /// How large it says it is, in CSS pixels.
    pub size: (f32, f32),
    view: [f32; 4],
    fit: Fit,
    shapes: Vec<Shape>,
    /// Tells drawings apart.
    pub key: u64,
}

/// `preserveAspectRatio`: across, down (0 to 1), and whether to fill the box instead of fitting inside it.
#[derive(Clone, Copy, Debug)]
struct Fit(Option<(f32, f32, bool)>);

const MOST: usize = 20_000;

/// An SVG file's drawing.
pub fn file(text: &str) -> Option<Drawing> {
    let dom = crate::html::parse_document(text);
    let root = *dom.find_tag("svg").first()?;
    let px = crate::length::root_px();
    let st = style::compute(&dom, &style::inline_sheets(&dom), Viewport { width: 1000.0, height: 1000.0 });
    crate::length::set_root_px(px);
    Some(read(&dom, root, &st))
}

/// Does a file start the way a drawing does?
pub fn is(b: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&b[..b.len().min(4096)]).to_ascii_lowercase();
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with('<') && head.contains("<svg") && !head.contains("<html")
}

pub fn read(dom: &Dom, root: NodeId, st: &Styles) -> Drawing {
    let mut r = Reader { dom, st, ids: None, shapes: vec![], steps: 0, open: vec![] };
    let view = r.view(root);
    let size = |k: &str| r.attr(root, k).filter(|v| !v.trim_end().ends_with('%')).and_then(number);
    let (w, h) = (size("width"), size("height"));
    let natural = match (w, h, view) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(v)) => (w, w * v[3] / v[2]),
        (None, Some(h), Some(v)) => (h * v[2] / v[3], h),
        (None, None, Some(v)) => (v[2], v[3]),
        _ => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
    };
    let view = view.unwrap_or([0.0, 0.0, natural.0, natural.1]);
    let fit = r.fit(root);
    let look = r.look(root, &Look::default());
    for &c in &dom.nodes[root].children {
        r.walk(c, ONE, &look, (view[2], view[3]), &[], 0);
    }
    let mut key = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |v: u32| key = (key ^ v as u64).wrapping_mul(0x100_0000_01b3);
    for s in &r.shapes {
        for p in s.path.iter().chain(s.clips.iter().flat_map(|c| c.0.iter())) {
            match p {
                Step::Move(x, y) => [1, x.to_bits(), y.to_bits()].into_iter().for_each(&mut eat),
                Step::Line(x, y) => [2, x.to_bits(), y.to_bits()].into_iter().for_each(&mut eat),
                Step::Curve(c) => c.iter().for_each(|v| eat(v.to_bits())),
                Step::Close => eat(3),
            }
        }
        s.m.iter().chain(s.clips.iter().flat_map(|c| c.1.iter())).chain([&s.width, &s.dash_at, &s.miter]).chain(&s.dash).for_each(|v| eat(v.to_bits()));
        eat(s.even as u32 | (s.cap as u32) << 1 | (s.join as u32) << 3);
        for c in [&s.fill, &s.stroke] {
            let flat = |c: &Rgba| (c.0 as u32) << 24 | (c.1 as u32) << 16 | (c.2 as u32) << 8 | c.3 as u32;
            match c {
                None => eat(5),
                Some(Color::Flat(c)) => eat(flat(c)),
                Some(Color::Blend { at, stops, turn, .. }) => {
                    at.iter().chain(turn).for_each(|v| eat(v.to_bits()));
                    stops.iter().for_each(|s| { eat(s.0.to_bits()); eat(flat(&s.1)) });
                }
            }
        }
    }
    view.iter().for_each(|v| eat(v.to_bits()));
    Drawing { size: natural, view, fit, shapes: r.shapes, key }
}

impl Drawing {
    pub fn draw(&self, w: usize, h: usize) -> Bitmap {
        let mut pad = Pad::new(w, h);
        let base = self.fit.onto(self.view, 0.0, 0.0, w as f32, h as f32);
        for s in &self.shapes {
            pad.save();
            for (path, m, even) in &s.clips {
                pad.s.m = mul(base, *m);
                lay(&mut pad, path);
                pad.clip(*even);
            }
            pad.s.m = mul(base, s.m);
            lay(&mut pad, &s.path);
            if let Some(c) = &s.fill {
                pad.s.fill = ink(c, &s.path);
                pad.fill(s.even);
            }
            if let Some(c) = s.stroke.as_ref().filter(|_| s.width > 0.0) {
                pad.s.stroke = ink(c, &s.path);
                (pad.s.width, pad.s.cap, pad.s.join, pad.s.miter) = (s.width, s.cap, s.join, s.miter);
                (pad.s.dash, pad.s.dash_at) = (s.dash.clone(), s.dash_at);
                pad.stroke();
            }
            pad.restore();
        }
        pad.pic
    }
}

fn lay(pad: &mut Pad, path: &[Step]) {
    pad.path.clear();
    for s in path {
        match *s {
            Step::Move(x, y) => pad.move_to(x, y),
            Step::Line(x, y) => pad.line_to(x, y),
            Step::Curve([a, b, c, d, x, y]) => pad.curve((a, b), (c, d), (x, y)),
            Step::Close => pad.close(),
        }
    }
}

/// Left, top, width and height of a path.
fn bounds(path: &[Step]) -> [f32; 4] {
    let (mut lo, mut hi, mut pen) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN), (0.0, 0.0));
    let mut add = |x: f32, y: f32| {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    };
    for s in path {
        match *s {
            Step::Move(x, y) | Step::Line(x, y) => {
                add(x, y);
                pen = (x, y);
            }
            Step::Curve([a, b, c, d, x, y]) => {
                for i in 1..=8 {
                    let t = i as f32 / 8.0;
                    let u = 1.0 - t;
                    let f = |p: f32, q: f32, r: f32, s: f32| u * u * u * p + 3.0 * u * u * t * q + 3.0 * u * t * t * r + t * t * t * s;
                    add(f(pen.0, a, c, x), f(pen.1, b, d, y));
                }
                pen = (x, y);
            }
            Step::Close => {}
        }
    }
    if lo.0 > hi.0 { [0.0; 4] } else { [lo.0, lo.1, hi.0 - lo.0, hi.1 - lo.1] }
}

fn ink(c: &Color, path: &[Step]) -> Ink {
    match c {
        Color::Flat(c) => Ink::Flat(*c),
        Color::Blend { round, at: p, stops, boxed, turn } => {
            let b = bounds(path);
            let m = if *boxed { mul([b[2], 0.0, 0.0, b[3], b[0], b[1]], *turn) } else { *turn };
            if *round {
                let (c, f) = (at(m, p[0], p[1]), at(m, p[3], p[4]));
                let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
                Ink::Radial([f.0, f.1, 0.0, c.0, c.1, p[2] * k], stops.clone())
            } else {
                let (a, b) = (at(m, p[0], p[1]), at(m, p[2], p[3]));
                Ink::Linear([a.0, a.1, b.0, b.1], stops.clone())
            }
        }
    }
}

impl Fit {
    /// The move from a drawing's own space into a box.
    fn onto(self, v: [f32; 4], x: f32, y: f32, w: f32, h: f32) -> M {
        let (mut kx, mut ky) = (w / v[2].max(1e-6), h / v[3].max(1e-6));
        let (mut dx, mut dy) = (0.0, 0.0);
        if let Some((ax, ay, fill)) = self.0 {
            kx = if fill { kx.max(ky) } else { kx.min(ky) };
            ky = kx;
            (dx, dy) = ((w - v[2] * kx) * ax, (h - v[3] * ky) * ay);
        }
        [kx, 0.0, 0.0, ky, x + dx - v[0] * kx, y + dy - v[1] * ky]
    }
}

/// What shapes take over from the group they're in.
#[derive(Clone)]
struct Look {
    fill: String,
    stroke: String,
    fill_solid: f32,
    stroke_solid: f32,
    solid: f32,
    width: String,
    cap: String,
    join: String,
    miter: f32,
    dash: String,
    dash_at: f32,
    even: bool,
    clip_even: bool,
    color: Rgba,
}
impl Default for Look {
    fn default() -> Self {
        Look { fill: "black".into(), stroke: "none".into(), fill_solid: 1.0, stroke_solid: 1.0, solid: 1.0, width: "1".into(), cap: String::new(), join: String::new(), miter: 4.0, dash: "none".into(), dash_at: 0.0, even: false, clip_even: false, color: Rgba(0, 0, 0, 255) }
    }
}

struct Reader<'a> {
    dom: &'a Dom,
    st: &'a Styles,
    ids: Option<HashMap<&'a str, NodeId>>,
    shapes: Vec<Shape>,
    /// Elements looked at, and the `<use>`d ones being drawn now: one that uses itself would never end.
    steps: usize,
    open: Vec<NodeId>,
}

impl<'a> Reader<'a> {
    fn attr(&self, n: NodeId, k: &str) -> Option<&'a str> {
        // The reader of HTML writes names small; scripts keep their capitals.
        self.dom.attr(n, k).or_else(|| self.dom.attr(n, &k.to_ascii_lowercase())).map(str::trim).filter(|v| !v.is_empty())
    }
    /// A style: from style sheets first, then from the element itself.
    fn prop(&self, n: NodeId, k: &str) -> Option<String> {
        let own = (n < self.st.by_node.len()).then(|| self.st.get(n, k)).flatten().map(str::trim).filter(|v| !v.is_empty());
        own.or_else(|| self.attr(n, k)).filter(|v| *v != "inherit").map(str::to_string)
    }
    fn id(&mut self, link: &str) -> Option<NodeId> {
        let name = link.split_once('#')?.1.trim_end_matches([')', '"', '\'', ' ']);
        let dom = self.dom;
        self.ids.get_or_insert_with(|| {
            let mut m = HashMap::new();
            for n in 0..dom.nodes.len() {
                if let Some(i) = dom.attr(n, "id") {
                    m.entry(i).or_insert(n);
                }
            }
            m
        }).get(name).copied()
    }
    fn view(&self, n: NodeId) -> Option<[f32; 4]> {
        let v = numbers(self.attr(n, "viewBox")?);
        (v.len() == 4 && v[2] > 0.0 && v[3] > 0.0).then(|| [v[0], v[1], v[2], v[3]])
    }
    fn fit(&self, n: NodeId) -> Fit {
        let v = self.attr(n, "preserveAspectRatio").unwrap_or("xMidYMid").to_ascii_lowercase();
        if v.starts_with("none") {
            return Fit(None);
        }
        let side = |a: &str, b: &str| if v.contains(a) { 0.0 } else if v.contains(b) { 1.0 } else { 0.5 };
        Fit(Some((side("xmin", "xmax"), side("ymin", "ymax"), v.contains("slice"))))
    }
    fn look(&self, n: NodeId, up: &Look) -> Look {
        let mut l = up.clone();
        let num = |k: &str| self.prop(n, k).and_then(|v| portion(&v));
        if let Some(c) = self.st.by_node.get(n).and_then(|_| self.st.get(n, "color")).or_else(|| self.attr(n, "color")).and_then(color::parse) {
            l.color = c;
        }
        for (k, to) in [("fill", &mut l.fill), ("stroke", &mut l.stroke), ("stroke-width", &mut l.width), ("stroke-linecap", &mut l.cap), ("stroke-linejoin", &mut l.join), ("stroke-dasharray", &mut l.dash)] {
            if let Some(v) = self.prop(n, k) {
                *to = v;
            }
        }
        l.fill_solid = num("fill-opacity").unwrap_or(l.fill_solid);
        l.stroke_solid = num("stroke-opacity").unwrap_or(l.stroke_solid);
        l.solid *= num("opacity").unwrap_or(1.0);
        l.miter = num("stroke-miterlimit").unwrap_or(l.miter);
        l.dash_at = self.prop(n, "stroke-dashoffset").and_then(|v| number(&v)).unwrap_or(l.dash_at);
        if let Some(v) = self.prop(n, "fill-rule") {
            l.even = v == "evenodd";
        }
        if let Some(v) = self.prop(n, "clip-rule") {
            l.clip_even = v == "evenodd";
        }
        l
    }
    fn color(&mut self, v: &str, solid: f32, look: &Look) -> Option<Color> {
        let fade = |c: Rgba, k: f32| Rgba(c.0, c.1, c.2, (c.3 as f32 * k.clamp(0.0, 1.0)).round() as u8);
        if let Some(r) = v.strip_prefix("url(") {
            let (link, rest) = r.split_once(')').unwrap_or((r, ""));
            if let Some(n) = self.id(link.trim_matches(['"', '\''])) {
                return self.blend(n, solid, look).filter(|c| !matches!(c, Color::Flat(c) if c.3 == 0));
            }
            // What to use when that isn't there.
            return self.color(rest.trim(), solid, look);
        }
        let c = match v {
            "" | "none" => return None,
            v if v.eq_ignore_ascii_case("currentcolor") => look.color,
            v => color::parse(v)?,
        };
        Some(fade(c, solid)).filter(|c| c.3 > 0).map(Color::Flat)
    }
    fn blend(&mut self, n: NodeId, solid: f32, look: &Look) -> Option<Color> {
        let round = match self.dom.tag(n)?.to_ascii_lowercase().as_str() {
            "lineargradient" => false,
            "radialgradient" => true,
            _ => return None,
        };
        // One gradient may be written as another with changes.
        let mut line = vec![n];
        while let Some(up) = self.attr(line[line.len() - 1], "href").or_else(|| self.attr(line[line.len() - 1], "xlink:href")).and_then(|h| self.id(h)) {
            if line.len() > 8 || line.contains(&up) {
                break;
            }
            line.push(up);
        }
        let get = |k: &str| line.iter().find_map(|&n| self.attr(n, k));
        let len = |k: &str, usual: f32| get(k).and_then(portion).unwrap_or(usual);
        let boxed = get("gradientUnits").is_none_or(|u| !u.eq_ignore_ascii_case("userSpaceOnUse"));
        let turn = get("gradientTransform").map_or(ONE, transform);
        let at = if round {
            let (cx, cy) = (len("cx", 0.5), len("cy", 0.5));
            [cx, cy, len("r", 0.5), len("fx", cx), len("fy", cy)]
        } else {
            [len("x1", 0.0), len("y1", 0.0), len("x2", 1.0), len("y2", 0.0), 0.0]
        };
        let kids = line.iter().map(|&n| self.dom.nodes[n].children.iter().copied().filter(|&c| self.dom.tag(c) == Some("stop")).collect::<Vec<_>>()).find(|k| !k.is_empty())?;
        let mut last = 0.0f32;
        let stops: Vec<(f32, Rgba)> = kids
            .into_iter()
            .map(|s| {
                last = self.attr(s, "offset").and_then(portion).unwrap_or(0.0).clamp(last, 1.0);
                let c = self.prop(s, "stop-color").map_or(Some(Rgba(0, 0, 0, 255)), |c| if c.eq_ignore_ascii_case("currentcolor") { Some(look.color) } else { color::parse(&c) }).unwrap_or(Rgba(0, 0, 0, 255));
                let k = self.prop(s, "stop-opacity").and_then(|v| portion(&v)).unwrap_or(1.0) * solid;
                (last, Rgba(c.0, c.1, c.2, (c.3 as f32 * k.clamp(0.0, 1.0)).round() as u8))
            })
            .collect();
        if stops.len() == 1 {
            return Some(Color::Flat(stops[0].1));
        }
        Some(Color::Blend { round, at, stops, boxed, turn })
    }

    /// The path of one simple element, in its own space.
    fn path(&self, n: NodeId, room: (f32, f32)) -> Option<Vec<Step>> {
        let len = |k: &str, all: f32| self.prop(n, k).and_then(|v| v.strip_suffix('%').map_or_else(|| number(&v), |p| p.trim().parse::<f32>().ok().map(|p| p / 100.0 * all)));
        let x = |k: &str| len(k, room.0);
        let y = |k: &str| len(k, room.1);
        Some(match self.dom.tag(n)? {
            "path" => path(self.attr(n, "d")?),
            "rect" => {
                let (w, h) = (x("width")?, y("height")?);
                let (rx, ry) = (x("rx"), y("ry"));
                let (rx, ry) = (rx.or(ry).unwrap_or(0.0).clamp(0.0, w.max(0.0) / 2.0), ry.or(rx).unwrap_or(0.0).clamp(0.0, h.max(0.0) / 2.0));
                let (x, y) = (x("x").unwrap_or(0.0), y("y").unwrap_or(0.0));
                if w <= 0.0 || h <= 0.0 {
                    return None;
                }
                if rx == 0.0 || ry == 0.0 {
                    return Some(vec![Step::Move(x, y), Step::Line(x + w, y), Step::Line(x + w, y + h), Step::Line(x, y + h), Step::Close]);
                }
                // How far a curve's handles reach to make a quarter circle.
                let (kx, ky) = (rx * 0.447_715_2, ry * 0.447_715_2);
                vec![
                    Step::Move(x + rx, y),
                    Step::Line(x + w - rx, y),
                    Step::Curve([x + w - kx, y, x + w, y + ky, x + w, y + ry]),
                    Step::Line(x + w, y + h - ry),
                    Step::Curve([x + w, y + h - ky, x + w - kx, y + h, x + w - rx, y + h]),
                    Step::Line(x + rx, y + h),
                    Step::Curve([x + kx, y + h, x, y + h - ky, x, y + h - ry]),
                    Step::Line(x, y + ry),
                    Step::Curve([x, y + ky, x + kx, y, x + rx, y]),
                    Step::Close,
                ]
            }
            t @ ("circle" | "ellipse") => {
                let (cx, cy) = (x("cx").unwrap_or(0.0), y("cy").unwrap_or(0.0));
                let (rx, ry) = if t == "circle" { let r = len("r", (room.0 * room.0 + room.1 * room.1).sqrt() / std::f32::consts::SQRT_2)?; (r, r) } else { (x("rx").or(y("ry"))?, y("ry").or(x("rx"))?) };
                if rx <= 0.0 || ry <= 0.0 {
                    return None;
                }
                let (kx, ky) = (rx * 0.552_284_8, ry * 0.552_284_8);
                vec![
                    Step::Move(cx + rx, cy),
                    Step::Curve([cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry]),
                    Step::Curve([cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy]),
                    Step::Curve([cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry]),
                    Step::Curve([cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy]),
                    Step::Close,
                ]
            }
            "line" => vec![Step::Move(x("x1").unwrap_or(0.0), y("y1").unwrap_or(0.0)), Step::Line(x("x2").unwrap_or(0.0), y("y2").unwrap_or(0.0))],
            t @ ("polyline" | "polygon") => {
                let v = numbers(self.attr(n, "points")?);
                let mut p: Vec<Step> = v.chunks_exact(2).enumerate().map(|(i, c)| if i == 0 { Step::Move(c[0], c[1]) } else { Step::Line(c[0], c[1]) }).collect();
                if t == "polygon" {
                    p.push(Step::Close);
                }
                p
            }
            _ => return None,
        })
        .filter(|p| !p.is_empty())
    }

    fn walk(&mut self, n: NodeId, m: M, up: &Look, room: (f32, f32), clips: &[(Arc<Vec<Step>>, M, bool)], depth: u8) {
        let Some(tag) = self.dom.tag(n) else { return };
        self.steps += 1;
        if depth > 40 || self.steps > 5 * MOST || self.shapes.len() >= MOST || self.prop(n, "display").as_deref() == Some("none") {
            return;
        }
        if matches!(tag, "defs" | "symbol" | "clippath" | "mask" | "lineargradient" | "radialgradient" | "pattern" | "marker" | "filter" | "style" | "title" | "desc" | "metadata" | "script" | "foreignobject" | "text" | "image") {
            return;
        }
        let look = self.look(n, up);
        let m = self.attr(n, "transform").map_or(m, |t| mul(m, transform(t)));
        let mut clips = clips.to_vec();
        if let Some(c) = self.prop(n, "clip-path").filter(|c| c.starts_with("url(")).and_then(|c| self.id(&c)) {
            let b = self.attr(c, "clipPathUnits").is_some_and(|u| u.eq_ignore_ascii_case("objectBoundingBox"));
            let own = if b { self.path(n, room).map(|p| bounds(&p)) } else { None };
            let cm = own.map_or(m, |b| mul(m, [b[2], 0.0, 0.0, b[3], b[0], b[1]]));
            let cm = self.attr(c, "transform").map_or(cm, |t| mul(cm, transform(t)));
            let mut all: Vec<Step> = vec![];
            let mut even = false;
            for k in self.dom.nodes[c].children.clone() {
                let k = if self.dom.tag(k) == Some("use") { self.attr(k, "href").or_else(|| self.attr(k, "xlink:href")).and_then(|h| self.id(h)).unwrap_or(k) } else { k };
                if let Some(p) = self.path(k, room) {
                    even |= self.look(k, &look).clip_even;
                    let t = self.attr(k, "transform").map_or(ONE, transform);
                    all.extend(p.into_iter().map(|s| moved(s, t)));
                }
            }
            clips.push((Arc::new(all), cm, even));
        }
        match tag {
            "g" | "a" | "switch" => {
                for &c in &self.dom.nodes[n].children {
                    self.walk(c, m, &look, room, &clips, depth + 1);
                }
            }
            "svg" => self.inside(n, n, m, &look, room, &clips, depth),
            "use" => {
                let Some(to) = self.attr(n, "href").or_else(|| self.attr(n, "xlink:href")).and_then(|h| self.id(h)).filter(|t| !self.open.contains(t)) else { return };
                self.open.push(to);
                let len = |k: &str| self.prop(n, k).and_then(|v| number(&v)).unwrap_or(0.0);
                let m = mul(m, [1.0, 0.0, 0.0, 1.0, len("x"), len("y")]);
                if matches!(self.dom.tag(to), Some("symbol" | "svg")) {
                    let look = self.look(to, &look);
                    self.inside(to, n, m, &look, room, &clips, depth);
                } else {
                    self.walk(to, m, &look, room, &clips, depth + 1);
                }
                self.open.pop();
            }
            _ => {
                if matches!(self.prop(n, "visibility").as_deref(), Some("hidden" | "collapse")) {
                    return;
                }
                let Some(p) = self.path(n, room) else { return };
                let fill = if tag == "line" { None } else { self.color(&look.fill.clone(), look.fill_solid * look.solid, &look) };
                let stroke = self.color(&look.stroke.clone(), look.stroke_solid * look.solid, &look);
                if fill.is_none() && stroke.is_none() {
                    return;
                }
                let dash = if look.dash == "none" { vec![] } else { numbers(&look.dash) };
                self.shapes.push(Shape {
                    path: Arc::new(p),
                    m,
                    fill,
                    even: look.even,
                    stroke,
                    width: number(&look.width).unwrap_or(1.0),
                    cap: match look.cap.as_str() { "round" => 1, "square" => 2, _ => 0 },
                    join: match look.join.as_str() { "round" => 1, "bevel" => 2, _ => 0 },
                    miter: look.miter,
                    dash: if dash.iter().any(|d| *d > 0.0) { dash } else { vec![] },
                    dash_at: look.dash_at,
                    clips,
                });
            }
        }
    }

    /// A drawing in a drawing. `from` says where it goes and how large.
    #[allow(clippy::too_many_arguments)]
    fn inside(&mut self, n: NodeId, from: NodeId, m: M, look: &Look, room: (f32, f32), clips: &[(Arc<Vec<Step>>, M, bool)], depth: u8) {
        let len = |k: &str, all: f32| self.attr(from, k).or_else(|| self.attr(n, k)).map_or(Some(all), |v| v.strip_suffix('%').map_or_else(|| number(v), |p| p.parse::<f32>().ok().map(|p| p / 100.0 * all))).unwrap_or(all);
        let (w, h) = (len("width", room.0), len("height", room.1));
        let (x, y) = if n == from { (self.attr(n, "x").and_then(number).unwrap_or(0.0), self.attr(n, "y").and_then(number).unwrap_or(0.0)) } else { (0.0, 0.0) };
        let (m, room) = match self.view(n) {
            Some(v) => (mul(m, self.fit(n).onto(v, x, y, w, h)), (v[2], v[3])),
            None => (mul(m, [1.0, 0.0, 0.0, 1.0, x, y]), (w, h)),
        };
        for &c in &self.dom.nodes[n].children {
            self.walk(c, m, look, room, clips, depth + 1);
        }
    }
}

fn moved(s: Step, m: M) -> Step {
    match s {
        Step::Move(x, y) => { let p = at(m, x, y); Step::Move(p.0, p.1) }
        Step::Line(x, y) => { let p = at(m, x, y); Step::Line(p.0, p.1) }
        Step::Curve(c) => { let (a, b, d) = (at(m, c[0], c[1]), at(m, c[2], c[3]), at(m, c[4], c[5])); Step::Curve([a.0, a.1, b.0, b.1, d.0, d.1]) }
        Step::Close => Step::Close,
    }
}

/// A number, whatever unit follows; points, inches and so on in pixels.
fn number(v: &str) -> Option<f32> {
    let v = v.trim();
    let end = v.find(|c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E') || c == '%').unwrap_or(v.len());
    // "2em": the e belongs to the unit.
    let (n, unit) = match v[..end].parse::<f32>() {
        Ok(n) => (n, &v[end..]),
        Err(_) => { let e = v.find(['e', 'E'])?; (v[..e].parse().ok()?, &v[e..]) }
    };
    Some(n * match unit { "pt" => 4.0 / 3.0, "pc" => 16.0, "in" => 96.0, "cm" => 37.795, "mm" => 3.7795, "em" | "rem" => 16.0, _ => 1.0 }).filter(|v| v.is_finite())
}

/// 0.4, or 40%.
fn portion(v: &str) -> Option<f32> {
    v.trim().strip_suffix('%').map_or_else(|| number(v), |p| p.trim().parse::<f32>().ok().map(|p| p / 100.0))
}

fn numbers(v: &str) -> Vec<f32> {
    let mut s = Scan { b: v.as_bytes(), at: 0 };
    std::iter::from_fn(|| s.number()).collect()
}

struct Scan<'a> {
    b: &'a [u8],
    at: usize,
}
impl Scan<'_> {
    fn skip(&mut self) {
        while self.b.get(self.at).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.at += 1;
        }
    }
    /// The next number, which may run straight into the one after it: `1-.5.5`.
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let from = self.at;
        let mut i = self.at;
        if matches!(self.b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let digits = |i: &mut usize| { let a = *i; while self.b.get(*i).is_some_and(u8::is_ascii_digit) { *i += 1; } *i > a };
        let mut some = digits(&mut i);
        if self.b.get(i) == Some(&b'.') {
            i += 1;
            some |= digits(&mut i);
        }
        if !some {
            return None;
        }
        if matches!(self.b.get(i), Some(b'e' | b'E')) {
            let mut j = i + 1;
            if matches!(self.b.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if digits(&mut j) {
                i = j;
            }
        }
        self.at = i;
        std::str::from_utf8(&self.b[from..i]).ok()?.parse().ok().filter(|v: &f32| v.is_finite())
    }
    /// An arc's yes or no: one digit, with nothing needed after it.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.b.get(self.at)?;
        self.at += 1;
        matches!(c, b'0' | b'1').then_some(c == b'1')
    }
}

/// `d="M0 0h10v10z"`. Reading stops at the first mistake, keeping what came before.
fn path(d: &str) -> Vec<Step> {
    let mut s = Scan { b: d.as_bytes(), at: 0 };
    let (mut out, mut pen, mut start) = (vec![], (0.0f32, 0.0f32), (0.0f32, 0.0f32));
    // The last curve's second handle, for curves that carry on smoothly.
    let (mut cubic, mut quad): (Option<(f32, f32)>, Option<(f32, f32)>) = (None, None);
    let mut op = 0u8;
    loop {
        s.skip();
        match s.b.get(s.at) {
            None => return out,
            Some(c) if c.is_ascii_alphabetic() => {
                op = *c;
                s.at += 1;
            }
            // More numbers: the same again, and a line after a move.
            _ => op = match op { b'M' => b'L', b'm' => b'l', b'z' | b'Z' | 0 => return out, o => o },
        }
        let near = op.is_ascii_lowercase();
        let base = if near { pen } else { (0.0, 0.0) };
        let mut step = || -> Option<()> {
            macro_rules! point { () => { (s.number()? + base.0, s.number()? + base.1) } }
            let (was_cubic, was_quad) = (cubic.take(), quad.take());
            match op.to_ascii_uppercase() {
                b'M' => {
                    pen = point!();
                    start = pen;
                    out.push(Step::Move(pen.0, pen.1));
                    return Some(());
                }
                b'Z' => {
                    out.push(Step::Close);
                    pen = start;
                    return Some(());
                }
                b'L' => pen = point!(),
                b'H' => pen.0 = s.number()? + base.0,
                b'V' => pen.1 = s.number()? + base.1,
                c @ (b'C' | b'S') => {
                    let a = if c == b'C' { point!() } else { was_cubic.map_or(pen, |q| (2.0 * pen.0 - q.0, 2.0 * pen.1 - q.1)) };
                    let (b, e) = (point!(), point!());
                    out.push(Step::Curve([a.0, a.1, b.0, b.1, e.0, e.1]));
                    (pen, cubic) = (e, Some(b));
                    return Some(());
                }
                c @ (b'Q' | b'T') => {
                    let q = if c == b'Q' { point!() } else { was_quad.map_or(pen, |q| (2.0 * pen.0 - q.0, 2.0 * pen.1 - q.1)) };
                    let e = point!();
                    let k = 2.0 / 3.0;
                    out.push(Step::Curve([pen.0 + (q.0 - pen.0) * k, pen.1 + (q.1 - pen.1) * k, e.0 + (q.0 - e.0) * k, e.1 + (q.1 - e.1) * k, e.0, e.1]));
                    (pen, quad) = (e, Some(q));
                    return Some(());
                }
                b'A' => {
                    let (rx, ry, turn, large, sweep) = (s.number()?, s.number()?, s.number()?, s.flag()?, s.flag()?);
                    let e = point!();
                    arc(&mut out, pen, rx.abs(), ry.abs(), turn.to_radians(), large, sweep, e);
                    pen = e;
                    return Some(());
                }
                _ => return None,
            }
            out.push(Step::Line(pen.0, pen.1));
            Some(())
        };
        // A shape can carry on after it was closed.
        let done = step().is_none();
        if done {
            return out;
        }
    }
}

/// An arc between two points, as curves of a quarter turn or less (SVG 1.1, appendix F.6).
#[allow(clippy::too_many_arguments)]
fn arc(out: &mut Vec<Step>, a: (f32, f32), mut rx: f32, mut ry: f32, turn: f32, large: bool, sweep: bool, b: (f32, f32)) {
    if a == b {
        return;
    }
    if rx == 0.0 || ry == 0.0 {
        return out.push(Step::Line(b.0, b.1));
    }
    let (sin, cos) = turn.sin_cos();
    let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let (x, y) = (cos * dx + sin * dy, cos * dy - sin * dx);
    // Too small to reach: grown until it does.
    let k = (x / rx).powi(2) + (y / ry).powi(2);
    if k > 1.0 {
        (rx, ry) = (rx * k.sqrt(), ry * k.sqrt());
    }
    let (p, q) = ((rx * y).powi(2), (ry * x).powi(2));
    let s = (((rx * ry).powi(2) - p - q) / (p + q)).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (s * rx * y / ry, -s * ry * x / rx);
    let mid = (cos * cx - sin * cy + (a.0 + b.0) / 2.0, sin * cx + cos * cy + (a.1 + b.1) / 2.0);
    let from = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut span = ((-y - cy) / ry).atan2((-x - cx) / rx) - from;
    let full = std::f32::consts::TAU;
    if sweep && span < 0.0 {
        span += full;
    } else if !sweep && span > 0.0 {
        span -= full;
    }
    let n = (span.abs() / (full / 4.0) - 1e-3).ceil().max(1.0);
    let d = span / n;
    let h = 4.0 / 3.0 * (d / 4.0).tan();
    let on = |c: f32, s: f32| (mid.0 + cos * rx * c - sin * ry * s, mid.1 + sin * rx * c + cos * ry * s);
    for i in 0..n as usize {
        let (s0, c0) = (from + d * i as f32).sin_cos();
        let (s1, c1) = (from + d * (i + 1) as f32).sin_cos();
        let (p, q) = (on(c0 - h * s0, s0 + h * c0), on(c1 + h * s1, s1 - h * c1));
        let e = if i + 1 == n as usize { b } else { on(c1, s1) };
        out.push(Step::Curve([p.0, p.1, q.0, q.1, e.0, e.1]));
    }
}

/// `translate(4 2) rotate(45)`, joined into one.
fn transform(v: &str) -> M {
    let mut m = ONE;
    for part in v.split(')') {
        let Some((name, args)) = part.split_once('(') else { continue };
        let a = numbers(&args.replace("deg", " ").replace("px", " "));
        let g = |i: usize| a.get(i).copied().unwrap_or(0.0);
        let t = match name.trim_matches([',', ' ', '\n', '\t', '\r']) {
            "matrix" if a.len() == 6 => [g(0), g(1), g(2), g(3), g(4), g(5)],
            "translate" => [1.0, 0.0, 0.0, 1.0, g(0), g(1)],
            "scale" => [g(0), 0.0, 0.0, a.get(1).copied().unwrap_or(g(0)), 0.0, 0.0],
            "rotate" => {
                let (s, c) = g(0).to_radians().sin_cos();
                mul(mul([1.0, 0.0, 0.0, 1.0, g(1), g(2)], [c, s, -s, c, 0.0, 0.0]), [1.0, 0.0, 0.0, 1.0, -g(1), -g(2)])
            }
            "skewX" => [1.0, 0.0, g(0).to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, g(0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => continue,
        };
        m = mul(m, t);
    }
    // One that flattens everything to nothing draws nothing.
    if invert(m).is_some() { m } else { [0.0; 6] }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(svg: &str, x: usize, y: usize) -> u32 {
        file(svg).unwrap().draw(100, 100).px[y * 100 + x]
    }
    #[test]
    fn paths_in_short_hand() {
        assert_eq!(path("M1 2h3v-1l-.5.5zm1,1 2-2"), vec![Step::Move(1.0, 2.0), Step::Line(4.0, 2.0), Step::Line(4.0, 1.0), Step::Line(3.5, 1.5), Step::Close, Step::Move(2.0, 3.0), Step::Line(4.0, 1.0)]);
        // Flags may run into what follows; a full half turn ends where it says.
        let a = path("M0 0a5 5 0 1110 0");
        assert_eq!(a.last(), Some(&Step::Curve(match a.last() { Some(Step::Curve(c)) => [c[0], c[1], c[2], c[3], 10.0, 0.0], _ => panic!() })));
        assert!(path("M0 0L5").len() == 1 && path("L1 1").len() == 1 && path("").is_empty() && path("M1e999 0").is_empty());
    }
    #[test]
    fn draws_files() {
        let red = 0xFFFF_0000;
        assert!(is(b"\xEF\xBB\xBF<?xml version='1.0'?><!-- x --><svg/>") && !is(b"<!doctype html><html><svg></svg>") && !is(b"\x89PNG"));
        let f = file("<svg viewBox='0 0 24 12' height=6><path d='M0 0h1v1z'/></svg>").unwrap();
        assert_eq!(f.size, (12.0, 6.0));
        // Fitted in the middle, colour taken over from a group, a class, a sprite.
        let s = "<svg viewBox='0 0 10 5'><g fill='red'><rect width=10 height=5 /></g></svg>";
        assert_eq!((dot(s, 50, 50), dot(s, 50, 10)), (red, 0));
        assert_eq!(dot("<svg viewBox='0 0 10 10'><style>.a{fill:#f00}</style><circle class=a cx=5 cy=5 r=4 fill=blue /></svg>", 50, 50), red);
        let s = "<svg viewBox='0 0 10 10'><defs><symbol id=i viewBox='0 0 2 2'><path d='M0 0h1v2H0z'/></symbol></defs><use href='#i' x=2 y=2 width=6 height=6 fill=red /></svg>";
        assert_eq!((dot(s, 30, 50), dot(s, 60, 50), dot(s, 10, 50)), (red, 0, 0));
        let s = "<svg viewBox='0 0 10 10' color=red fill=none stroke=currentColor stroke-width=2><path d='M1 5h8' transform='rotate(90 5 5)'/></svg>";
        assert_eq!((dot(s, 50, 20), dot(s, 20, 50)), (red, 0));
        let s = "<svg viewBox='0 0 10 10'><clipPath id=c><rect width=5 height=10 /></clipPath><linearGradient id=g><stop stop-color=red /><stop offset=1 stop-color=blue /></linearGradient><rect width=10 height=10 fill='url(#g)' clip-path='url(#c)'/></svg>";
        let p = dot(s, 25, 50);
        assert!(dot(s, 75, 50) == 0 && (180..200).contains(&(p >> 16 & 255)) && (55..75).contains(&(p & 255)), "{p:x}");
    }
    #[test]
    fn loops_end() {
        for s in ["<svg><g id=a><use href='#a'/></g></svg>", "<svg><linearGradient id=a href='#b'/><linearGradient id=b href='#a'/><rect width=9 height=9 fill='url(#a)'/></svg>", "<svg viewBox='0 0 0 0'><use href='#x'/><path d='M0 0A1'/></svg>", "<svg><symbol id=s><use href='#s'/><use href='#s'/></symbol><use href='#s'/></svg>"] {
            file(s).unwrap().draw(20, 20);
        }
    }
}
