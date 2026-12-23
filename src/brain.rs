//! The browser's memory drawn as a brain: every point is a page he has read or kept, a site, or a page the crawler has
//! walked or seen a way to. Where a point sits says what it is. The folds are only the outline.

use crate::crawl::{self, key};
use crate::ink::{on_curve, Ink, C};
use crate::memory::Entry;
use crate::url;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// Pages on his own sites: the front.
    Mine,
    /// Kept on purpose: the top.
    Kept,
    /// Read for a while: the sides.
    Read,
    /// Sites, in the middle, tying their pages together.
    Site,
    /// Walked by the crawler since the pane was opened: where the eyes are.
    Walked,
    /// Seen, not walked yet: the cerebellum.
    Ahead,
}
pub const PARTS: [Part; 6] = [Part::Mine, Part::Kept, Part::Read, Part::Site, Part::Walked, Part::Ahead];

impl Part {
    pub fn color(self) -> C {
        [(77, 214, 255), (240, 190, 100), (200, 160, 255), (125, 255, 176), (190, 255, 100), (190, 170, 120)][self as usize]
    }
    pub fn name(self) -> &'static str {
        ["Your sites", "Kept", "Read", "Sites", "Walked", "Ahead"][self as usize]
    }
    /// Centre, half-size, and whether it is in both halves.
    fn place(self) -> ([f32; 3], [f32; 3], bool) {
        match self {
            Part::Mine => ([0.0, 0.32, 0.52], [0.56, 0.38, 0.48], false),
            Part::Kept => ([0.0, 0.62, -0.18], [0.5, 0.24, 0.5], false),
            Part::Read => ([0.5, 0.0, -0.1], [0.2, 0.28, 0.66], true),
            Part::Site => ([0.0, 0.16, 0.0], [0.24, 0.18, 0.34], false),
            Part::Walked => ([0.0, -0.06, 1.28], [0.34, 0.3, 0.22], false),
            Part::Ahead => ([0.0, -0.42, -0.62], [0.44, 0.2, 0.27], false),
        }
    }
}

type P3 = [f32; 3];

pub struct Node {
    pub key: String,
    pub name: String,
    pub url: String,
    pub part: Part,
    p: P3,
    heat: f32,
    links: u32,
    /// On screen: x, y, depth, size.
    q: (f32, f32, f32, f32),
}

struct Tie {
    a: usize,
    b: usize,
    /// Found by the spider: one page names another.
    found: bool,
    seed: f32,
}

/// Words to be written on the picture by whoever owns the fonts.
pub struct Label {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub color: C,
    /// Put the words left of the point.
    pub left: bool,
}

pub struct Brain {
    pub nodes: Vec<Node>,
    ties: Vec<Tie>,
    at: HashMap<String, usize>,
    folds: Vec<Vec<(P3, P3)>>,
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub turning: bool,
    pub chosen: Option<usize>,
    /// Where the spider is.
    pub here: Option<usize>,
    clock: f32,
}

fn hash(s: &str) -> u32 {
    s.bytes().fold(2_166_136_261, |h, b| (h ^ b as u32).wrapping_mul(16_777_619))
}
/// Numbers from 0 to 1 that are the same every time for the same seed.
struct Dice(u32);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let mut t = (self.0 ^ self.0 >> 15).wrapping_mul(1 | self.0);
        t = t.wrapping_add((t ^ t >> 7).wrapping_mul(61 | t)) ^ t;
        ((t ^ t >> 14) >> 8) as f32 / 16_777_216.0
    }
}

fn spot(key: &str, part: Part) -> P3 {
    let (c, r, twin) = part.place();
    let mut d = Dice(hash(key));
    let (u, th) = (d.roll() * 2.0 - 1.0, d.roll() * TAU);
    let (q, k) = ((1.0 - u * u).sqrt(), 0.45 + 0.55 * d.roll().cbrt());
    let side = if twin && d.roll() < 0.5 { -1.0 } else { 1.0 };
    let mut x = c[0] * side + q * th.cos() * r[0] * k;
    if matches!(part, Part::Mine | Part::Kept | Part::Ahead) {
        x += if x < 0.0 { -0.05 } else { 0.05 };
    }
    [x, c[1] + u * r[1] * k, c[2] + q * th.sin() * r[2] * k]
}

/// Short strokes wandering over the surface, each point with the way the surface faces there.
fn folds() -> Vec<Vec<(P3, P3)>> {
    let skin = |u: f32, th: f32| {
        let q = (1.0 - u * u).max(0.0).sqrt();
        let (x, y, z) = (q * th.cos(), u, q * th.sin());
        let w = 1.0 + 0.035 * (x * 15.0 + z * 11.0).sin() + 0.035 * (y * 17.0 - z * 13.0).sin();
        let mut py = y * 0.74 + 0.2;
        if py < -0.2 {
            py = -0.2 + (py + 0.2) * 0.32;
        }
        if x.abs() < 0.12 && y > 0.0 {
            py -= 0.13 * (1.0 - x.abs() / 0.12);
        }
        ([x * 0.76 * w, py * w, z * 1.06 * w], [x, y, z])
    };
    let mut d = Dice(77);
    let mut out = vec![];
    for _ in 0..230 {
        let (mut u, mut th, mut way) = (d.roll() * 1.9 - 0.95, d.roll() * TAU, d.roll() * TAU);
        out.push((0..15).map(|_| {
            let p = skin(u, th);
            way += (d.roll() - 0.5) * 1.5;
            u = (u + way.sin() * 0.045).clamp(-0.97, 0.97);
            th += way.cos() * 0.05 / (1.0 - u * u).sqrt().max(0.25);
            p
        }).collect());
    }
    for i in 0..26 {
        let u = -0.9 + (i % 13) as f32 / 13.0 * 1.8;
        let q = (1.0 - u * u as f32).sqrt();
        out.push((0..15).map(|j| {
            let th = if i < 13 { 0.0 } else { PI } + j as f32 / 14.0 * PI;
            ([q * th.cos() * 0.5, -0.42 + u * 0.23, -0.62 + q * th.sin() * 0.32], [q * th.cos(), u, q * th.sin()])
        }).collect());
    }
    out
}

fn site_of(u: &str) -> String {
    url::split(u).map_or(String::new(), |x| x.1.trim_start_matches("www.").to_ascii_lowercase())
}

/// The ten words that say most about each page, and which pages share enough of them to belong together.
fn alike(pages: &[&Entry]) -> Vec<(usize, usize)> {
    let mut seen: HashMap<&str, f32> = HashMap::new();
    let low: Vec<Vec<String>> = pages.iter().map(|p| p.words.split_whitespace().take(3000).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect()).collect();
    let tf: Vec<HashMap<&str, u32>> = low.iter().map(|w| crawl::counts(w.iter().map(String::as_str))).collect();
    for t in &tf {
        for w in t.keys() {
            *seen.entry(w).or_insert(0.0) += 1.0;
        }
    }
    let n = pages.len() as f32;
    let top: Vec<Vec<&str>> = tf.iter().map(|t| {
        let mut v: Vec<(f32, &str)> = t.iter().filter(|(w, _)| seen[*w] > 1.0 && seen[*w] < (n * 0.5).max(3.0)).map(|(w, c)| ((1.0 + (*c as f32).ln()) * (n / seen[w]).ln(), *w)).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        v.into_iter().take(10).map(|x| x.1).collect()
    }).collect();
    let mut out = vec![];
    for i in 0..top.len() {
        let mut best: Vec<(usize, usize)> = (0..top.len()).filter(|j| *j != i).map(|j| (top[i].iter().filter(|w| top[j].contains(w)).count(), j)).filter(|x| x.0 >= 3).collect();
        best.sort_by(|a, b| b.cmp(a));
        out.extend(best.into_iter().take(2).map(|(_, j)| (i.min(j), i.max(j))));
    }
    out.sort();
    out.dedup();
    out
}

/// What the shelf adds, worked out away from the window.
#[derive(Default)]
pub struct Shelf {
    pages: Vec<(String, String, Part)>,
    alike: Vec<(String, String)>,
    /// Names to look for in other pages.
    pub names: Vec<(String, String)>,
}

const MOST: usize = 260;

pub fn shelve(all: &[Entry], mine: &dyn Fn(&str) -> bool) -> Shelf {
    let mut v: Vec<&Entry> = all.iter().filter(|e| e.url.starts_with("http")).collect();
    v.sort_by(|a, b| b.kept.cmp(&a.kept).then(b.last.cmp(&a.last)));
    v.truncate(MOST);
    Shelf {
        alike: alike(&v).into_iter().map(|(a, b)| (v[a].url.clone(), v[b].url.clone())).collect(),
        names: v.iter().filter_map(|e| Some((crawl::name_of(&e.title)?, e.url.clone()))).collect(),
        pages: v.iter().map(|e| (e.url.clone(), e.title.clone(), if mine(&e.url) { Part::Mine } else if e.kept { Part::Kept } else { Part::Read })).collect(),
    }
}

impl Default for Brain {
    fn default() -> Self {
        Brain { nodes: vec![], ties: vec![], at: HashMap::new(), folds: folds(), yaw: 0.75, pitch: -0.16, zoom: 1.0, turning: true, chosen: None, here: None, clock: 0.0 }
    }
}

impl Brain {
    pub fn add(&mut self, u: &str, name: &str, part: Part) -> usize {
        let k = key(u);
        let name = if name.trim().is_empty() { url::split(u).map_or(u.to_string(), |x| url::decode(x.2.trim_end_matches('/').rsplit('/').next().unwrap_or("")).replace(['-', '_'], " ")) } else { name.trim().to_string() };
        let name = if name.is_empty() { site_of(u) } else { name };
        if let Some(&i) = self.at.get(&k) {
            let n = &mut self.nodes[i];
            // Seen ahead, now walked: it moves up front.
            if n.part == Part::Ahead && part != Part::Ahead {
                (n.part, n.p, n.name) = (part, spot(&k, part), name);
            }
            return i;
        }
        self.nodes.push(Node { p: spot(&k, part), key: k.clone(), name, url: u.into(), part, heat: 0.0, links: 0, q: (0.0, 0.0, 0.0, 0.0) });
        self.at.insert(k, self.nodes.len() - 1);
        self.nodes.len() - 1
    }

    pub fn site(&mut self, u: &str) -> usize {
        let s = site_of(u);
        self.add(&format!("site:{s}"), &s, Part::Site)
    }

    /// True when the two weren't tied before.
    pub fn tie(&mut self, a: usize, b: usize, found: bool) -> bool {
        let (a, b) = (a.min(b), a.max(b));
        if a == b || self.ties.iter().any(|t| (t.a, t.b) == (a, b)) {
            return false;
        }
        self.nodes[a].links += 1;
        self.nodes[b].links += 1;
        self.ties.push(Tie { a, b, found, seed: (a * 131 + b * 17) as f32 % 97.0 / 97.0 });
        true
    }

    pub fn load(&mut self, s: &Shelf) {
        for (u, t, p) in &s.pages {
            let (n, h) = (self.add(u, t, *p), self.site(u));
            self.tie(n, h, false);
        }
        for (a, b) in &s.alike {
            if let (Some(&a), Some(&b)) = (self.at.get(&key(a)), self.at.get(&key(b))) {
                self.tie(a, b, false);
            }
        }
    }

    pub fn find(&self, u: &str) -> Option<usize> {
        self.at.get(&key(u)).copied()
    }
    pub fn warm(&mut self, i: usize) {
        if let Some(n) = self.nodes.get_mut(i) {
            n.heat = 1.0;
        }
    }
    pub fn count(&self, p: Part) -> usize {
        self.nodes.iter().filter(|n| n.part == p).count()
    }
    pub fn tied(&self, i: usize) -> usize {
        self.nodes.get(i).map_or(0, |n| n.links as usize)
    }

    /// The point under the pointer.
    pub fn under(&self, x: f32, y: f32, slack: f32) -> Option<usize> {
        self.nodes.iter().enumerate().map(|(i, n)| ((n.q.0 - x).hypot(n.q.1 - y) - n.q.3 - n.q.2, i)).filter(|d| d.0 < slack).min_by(|a, b| a.0.total_cmp(&b.0)).map(|d| d.1)
    }

    /// Draw everything into `ink`'s clip box; returns the names to write on it.
    pub fn draw(&mut self, ink: &mut Ink, dt: f32, dpi: f32, still: bool, over: Option<usize>) -> Vec<Label> {
        self.clock += dt;
        if self.turning && !still {
            self.yaw += dt * 0.09;
        }
        let (x0, y0, x1, y1) = (ink.clip.0 as f32, ink.clip.1 as f32, ink.clip.2 as f32, ink.clip.3 as f32);
        let (w, h) = (x1 - x0, y1 - y0);
        if w < 20.0 || h < 20.0 {
            return vec![];
        }
        let (cy, sy, cp, sp) = (self.yaw.cos(), self.yaw.sin(), self.pitch.cos(), self.pitch.sin());
        let size = (w / 2.7).min(h / 2.16) * self.zoom;
        // The walked pages stick out in front: lean the other way to keep them in the picture.
        let o = (x0 + w / 2.0 - size * 0.2 * sy, y0 + h / 2.0 + size * 0.1);
        let see = |p: &P3| {
            let (x, z) = (p[0] * cy + p[2] * sy, -p[0] * sy + p[2] * cy);
            let (y, z) = (p[1] * cp - z * sp, p[1] * sp + z * cp);
            let k = 3.4 / (3.4 - z).max(0.4);
            (o.0 + x * size * k, o.1 - y * size * k, z, k)
        };
        for l in &self.folds {
            let n = l[7].1;
            let nz = (-n[0] * sy + n[2] * cy) * cp + n[1] * sp;
            // Brightest where the surface turns away: that draws the outline.
            let rim = 1.0 - nz.abs();
            let a = if nz > 0.0 { 0.10 } else { 0.04 } + 0.42 * rim * rim * rim;
            let p: Vec<_> = l.iter().map(|p| see(&p.0)).map(|q| (q.0, q.1)).collect();
            ink.path(&p, dpi, (214, 180, 120), a);
        }
        for n in &mut self.nodes {
            let q = see(&n.p);
            n.heat = (n.heat - dt * 0.14).max(0.0);
            let r = (1.7 + (n.links as f32).sqrt().min(5.0) * 0.8 + n.heat * 2.5) * q.3 * (size / (260.0 * dpi)).clamp(0.75, 1.5) * dpi;
            n.q = (q.0, q.1, q.2, r);
        }
        ink.glow = true;
        let focus = self.chosen.or(over);
        let mid = see(&[0.0, 0.12, 0.0]);
        for t in &self.ties {
            let (a, b) = (&self.nodes[t.a], &self.nodes[t.b]);
            let on = focus.is_some_and(|f| f == t.a || f == t.b);
            let warm = a.heat.max(b.heat);
            let mut al = if focus.is_some() { if on { 0.85 } else { 0.04 } } else { 0.08 + 0.08 * (a.q.2 + b.q.2 + 2.0) / 2.0 + 0.4 * warm };
            if focus.is_none() && a.part == Part::Ahead && b.part == Part::Ahead {
                al *= 0.4;
            }
            // A point with many ties shares its light among them.
            if !on && !t.found {
                al *= (9.0 / a.links.max(b.links).max(9) as f32).sqrt();
            }
            let c = if t.found { (235, 255, 255) } else if a.heat >= b.heat { a.part.color() } else { b.part.color() };
            // Fibres bend towards the middle.
            let (pa, pb) = ((a.q.0, a.q.1), (b.q.0, b.q.1));
            let m = ((pa.0 + pb.0) / 2.0, (pa.1 + pb.1) / 2.0);
            let m = (m.0 + (mid.0 - m.0) * 0.4, m.1 + (mid.1 - m.1) * 0.4);
            let width = dpi * if on { 1.5 } else { 0.8 + warm * 0.6 };
            if t.found {
                for i in 0..12 {
                    let u = i as f32 / 12.0;
                    ink.line(on_curve(pa, m, pb, u), on_curve(pa, m, pb, u + 0.045), width * 1.3, c, al.max(0.5));
                }
            } else {
                ink.curve(pa, m, pb, width, c, al);
            }
            if warm > 0.2 && !still && (focus.is_none() || on) {
                let u = (self.clock * (0.3 + t.seed * 0.25) + t.seed).fract();
                ink.dot(on_curve(pa, m, pb, if a.heat >= b.heat { u } else { 1.0 - u }), 1.7 * dpi, (240, 255, 255), 0.8);
            }
        }
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by(|a, b| self.nodes[*a].q.2.total_cmp(&self.nodes[*b].q.2));
        let near = |i: usize| focus.map_or(true, |f| f == i || self.ties.iter().any(|t| (t.a == f && t.b == i) || (t.b == f && t.a == i)));
        for &i in &order {
            let n = &self.nodes[i];
            let k = if near(i) { 1.0 } else { 0.2 } * (0.45 + 0.55 * (n.q.2 + 1.2) / 2.4).clamp(0.3, 1.0);
            let c = n.part.color();
            ink.dot((n.q.0, n.q.1), n.q.3 * 2.6, c, 0.15 * k + n.heat * 0.2);
            ink.dot((n.q.0, n.q.1), n.q.3, c, k);
        }
        ink.glow = false;
        if let Some(n) = self.here.and_then(|h| self.nodes.get(h)) {
            for i in 0..3 {
                ink.ring((n.q.0, n.q.1), n.q.3 + 9.0 * dpi, if still { 0.0 } else { self.clock * 0.9 } + i as f32 * TAU / 3.0, 1.1, 1.5 * dpi, (255, 246, 225), 1.0);
            }
        }
        // Names: the chosen point and its neighbours, or whatever is lit, then the best tied.
        let mut want: Vec<(f32, usize)> = order.iter().filter_map(|&i| {
            let n = &self.nodes[i];
            let s = if Some(i) == focus { 1e4 } else if Some(i) == self.here { 5e3 } else if focus.is_some() { if near(i) { 100.0 + n.q.2 } else { return None } } else if n.heat > 0.3 { 50.0 + n.heat } else if n.q.2 > 0.1 && n.part != Part::Ahead { n.links as f32 / 10.0 } else { return None };
            Some((s, i))
        }).collect();
        want.sort_by(|a, b| b.0.total_cmp(&a.0));
        let most = if focus.is_some() { 16 } else { 9 };
        let mut taken: Vec<(f32, f32, f32)> = vec![];
        want.into_iter().take(most * 2).filter_map(|(_, i)| {
            let n = &self.nodes[i];
            let left = n.q.0 > x0 + w * 0.62;
            let x = if left { n.q.0 - n.q.3 - 7.0 * dpi } else { n.q.0 + n.q.3 + 7.0 * dpi };
            // Roughly how much room the name needs: one that would land on another is left out.
            let long = n.name.chars().count().min(26) as f32 * 6.4 * dpi;
            let (l, r) = if left { (x - long, x) } else { (x, x + long) };
            if taken.len() >= most || taken.iter().any(|t| (t.2 - n.q.1).abs() < 16.0 * dpi && l < t.1 && r > t.0) {
                return None;
            }
            taken.push((l, r, n.q.1));
            (n.q.1 > y0 + 8.0 * dpi && n.q.1 < y1 - 8.0 * dpi && x > x0 && x < x1).then(|| Label { x, y: n.q.1, text: short(&n.name, 26), color: if Some(i) == focus || Some(i) == self.here { (255, 255, 255) } else { n.part.color() }, left })
        }).collect()
    }
}

pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.into() } else { format!("{}\u{2026}", s.chars().take(n - 1).collect::<String>().trim_end()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(u: &str, t: &str, w: &str, kept: bool) -> Entry {
        Entry { url: u.into(), title: t.into(), words: w.into(), kept, last: 1, ..Entry::default() }
    }

    #[test]
    fn the_shelf_becomes_points_and_ties() {
        let all = [
            page("https://a.com/brass", "Cutting brass - A", "brass cutter spindle coolant feed brass", false),
            page("https://b.org/mill/", "Mill notes", "spindle coolant feed cutter vise", true),
            page("https://mine.com/", "Mine", "nothing alike whatsoever", false),
            page("about:home", "Home", "", true),
        ];
        let s = shelve(&all, &|u| u.contains("mine.com"));
        let mut b = Brain::default();
        b.load(&s);
        assert_eq!([Part::Mine, Part::Kept, Part::Read, Part::Site].map(|p| b.count(p)), [1, 1, 1, 3]);
        assert!(s.names.contains(&("cutting brass".into(), "https://a.com/brass".into())));
        let (x, y) = (b.find("https://a.com/brass/").unwrap(), b.find("https://b.org/mill").unwrap());
        assert!(!b.tie(x, y, true), "pages about the same things are tied already");
        assert!(b.tie(x, b.find("https://mine.com").unwrap(), true) && b.tied(x) == 3);
    }

    #[test]
    fn a_page_ahead_moves_up_when_walked_and_keeps_its_place_otherwise() {
        let mut b = Brain::default();
        let i = b.add("https://a.com/x", "", Part::Ahead);
        let was = b.nodes[i].p;
        assert_eq!((b.add("https://a.com/x/", "again", Part::Ahead), b.nodes[i].p, b.nodes[i].name.as_str()), (i, was, "x"));
        b.add("https://a.com/x", "The X page", Part::Walked);
        assert!(b.nodes[i].p != was && b.nodes[i].part == Part::Walked && b.nodes[i].name == "The X page");
    }

    #[test]
    fn drawing_is_quick_and_survives_any_size() {
        let all: Vec<Entry> = (0..400).map(|i| page(&format!("https://s{}.com/p{i}", i % 40), &format!("Page {i}"), "alpha beta gamma delta", i % 5 == 0)).collect();
        let mut b = Brain::default();
        b.load(&shelve(&all, &|_| false));
        for (w, h) in [(0, 0), (1, 900), (30, 30), (840, 1200)] {
            let mut px = vec![0u32; (w * h) as usize];
            b.draw(&mut Ink::new(&mut px, w, h), 0.03, 2.0, false, None);
        }
        let mut px = vec![0u32; 840 * 1200];
        let t = std::time::Instant::now();
        for _ in 0..20 {
            b.draw(&mut Ink::new(&mut px, 840, 1200), 0.03, 2.0, false, None);
        }
        eprintln!("brain: {:?} a picture", t.elapsed() / 20);
    }
}
