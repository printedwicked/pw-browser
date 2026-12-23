//! What scripts draw on a `<canvas>`: paths, pictures, gradients and text into a bitmap.

use crate::color::Rgba;
use crate::raster::Bitmap;

pub type M = [f32; 6];
pub const ONE: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
pub fn mul(a: M, b: M) -> M {
    [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]]
}
pub fn at(m: M, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}
pub fn invert(m: M) -> Option<M> {
    let d = m[0] * m[3] - m[1] * m[2];
    if d.abs() < 1e-12 || !d.is_finite() {
        return None;
    }
    Some([m[3] / d, -m[1] / d, -m[2] / d, m[0] / d, (m[2] * m[5] - m[3] * m[4]) / d, (m[1] * m[4] - m[0] * m[5]) / d])
}

#[derive(Clone, Debug)]
pub enum Ink {
    Flat(Rgba),
    /// Points and stops, in the space they were made in.
    Linear([f32; 4], Vec<(f32, Rgba)>),
    Radial([f32; 6], Vec<(f32, Rgba)>),
    Conic([f32; 3], Vec<(f32, Rgba)>),
    /// A picture repeated: across, down.
    Pattern(std::rc::Rc<Bitmap>, bool, bool),
}

#[derive(Clone)]
pub struct State {
    pub m: M,
    pub fill: Ink,
    pub stroke: Ink,
    pub width: f32,
    pub cap: u8,
    pub join: u8,
    pub miter: f32,
    pub dash: Vec<f32>,
    pub dash_at: f32,
    pub alpha: f32,
    pub mode: String,
    pub smooth: bool,
    pub shadow: (Rgba, f32, f32, f32),
    /// How much of each pixel may be drawn on.
    pub clip: Option<std::rc::Rc<Vec<u8>>>,
}
impl Default for State {
    fn default() -> State {
        let black = Ink::Flat(Rgba(0, 0, 0, 255));
        State { m: ONE, fill: black.clone(), stroke: black, width: 1.0, cap: 0, join: 0, miter: 10.0, dash: vec![], dash_at: 0.0, alpha: 1.0, mode: "source-over".into(), smooth: true, shadow: (Rgba(0, 0, 0, 0), 0.0, 0.0, 0.0), clip: None }
    }
}

/// Lines already in canvas pixels; the flag says the shape was closed.
pub type Path = Vec<(Vec<(f32, f32)>, bool)>;

pub struct Pad {
    pub pic: Bitmap,
    pub s: State,
    stack: Vec<State>,
    pub path: Path,
    /// The canvas's own path, put aside while a Path2D is drawn.
    pub kept: Path,
    /// Where the pen is, before the transform.
    pen: (f32, f32),
    pub changed: bool,
}

impl Pad {
    pub fn new(w: usize, h: usize) -> Pad {
        let (w, h) = (w.min(8192), h.min(8192));
        Pad { pic: Bitmap { w, h, px: vec![0; w * h], art: None }, s: State::default(), stack: vec![], path: vec![], kept: vec![], pen: (0.0, 0.0), changed: true }
    }
    pub fn save(&mut self) {
        if self.stack.len() < 512 {
            self.stack.push(self.s.clone());
        }
    }
    pub fn restore(&mut self) {
        if let Some(s) = self.stack.pop() {
            self.s = s;
        }
    }
    // ---- paths
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.pen = (x, y);
        let p = at(self.s.m, x, y);
        self.path.push((vec![p], false));
    }
    pub fn line_to(&mut self, x: f32, y: f32) {
        self.pen = (x, y);
        let p = at(self.s.m, x, y);
        match self.path.last_mut() {
            Some((v, false)) => v.push(p),
            Some((v, true)) => {
                let s = v[0];
                self.path.push((vec![s, p], false));
            }
            None => self.path.push((vec![p], false)),
        }
    }
    pub fn close(&mut self) {
        if let Some(l) = self.path.last_mut() {
            l.1 = true;
        }
    }
    pub fn curve(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32)) {
        if self.path.is_empty() {
            self.move_to(a.0, a.1);
        }
        let s = self.pen;
        let scale = (self.s.m[0].abs() + self.s.m[1].abs()).max(self.s.m[2].abs() + self.s.m[3].abs());
        let len = ((a.0 - s.0).hypot(a.1 - s.1) + (b.0 - a.0).hypot(b.1 - a.1) + (c.0 - b.0).hypot(c.1 - b.1)) * scale;
        let n = ((len.sqrt() * 1.5) as usize).clamp(4, 200);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let f = |s: f32, a: f32, b: f32, c: f32| u * u * u * s + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * c;
            self.line_to(f(s.0, a.0, b.0, c.0), f(s.1, a.1, b.1, c.1));
        }
    }
    pub fn quad(&mut self, a: (f32, f32), c: (f32, f32)) {
        if self.path.is_empty() {
            self.move_to(a.0, a.1);
        }
        let s = self.pen;
        let k = 2.0 / 3.0;
        self.curve((s.0 + (a.0 - s.0) * k, s.1 + (a.1 - s.1) * k), (c.0 + (a.0 - c.0) * k, c.1 + (a.1 - c.1) * k), c);
    }
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(&mut self, x: f32, y: f32, rx: f32, ry: f32, turn: f32, from: f32, to: f32, back: bool) {
        let full = std::f32::consts::TAU;
        let mut sweep = to - from;
        if back {
            sweep = if sweep <= -full { -full } else { sweep.rem_euclid(full) - if sweep.rem_euclid(full) > 0.0 { full } else { 0.0 } };
        } else {
            sweep = if sweep >= full { full } else { sweep.rem_euclid(full) };
        }
        let scale = (self.s.m[0].hypot(self.s.m[1])).max(self.s.m[2].hypot(self.s.m[3]));
        let n = (((rx.max(ry) * scale).sqrt() * 3.0 * sweep.abs() / full * 2.0) as usize).clamp(4, 400);
        let (c, s) = (turn.cos(), turn.sin());
        for i in 0..=n {
            let a = from + sweep * i as f32 / n as f32;
            let (px, py) = (rx * a.cos(), ry * a.sin());
            let (px, py) = (x + px * c - py * s, y + px * s + py * c);
            if i == 0 && self.path.last().is_none_or(|l| l.1) {
                self.move_to(px, py);
            } else {
                self.line_to(px, py);
            }
        }
    }
    pub fn arc_to(&mut self, a: (f32, f32), b: (f32, f32), r: f32) {
        let s = self.pen;
        let (u, v) = ((s.0 - a.0, s.1 - a.1), (b.0 - a.0, b.1 - a.1));
        let (lu, lv) = (u.0.hypot(u.1), v.0.hypot(v.1));
        let cross = u.0 * v.1 - u.1 * v.0;
        if r <= 0.0 || lu < 1e-6 || lv < 1e-6 || cross.abs() < 1e-6 {
            return self.line_to(a.0, a.1);
        }
        let cos = ((u.0 * v.0 + u.1 * v.1) / (lu * lv)).clamp(-1.0, 1.0);
        let d = r / ((cos.acos()) / 2.0).tan();
        let p = (a.0 + u.0 / lu * d, a.1 + u.1 / lu * d);
        let q = (a.0 + v.0 / lv * d, a.1 + v.1 / lv * d);
        let side = if cross > 0.0 { -1.0 } else { 1.0 };
        let c = (p.0 + u.1 / lu * r * side, p.1 - u.0 / lu * r * side);
        self.line_to(p.0, p.1);
        self.ellipse(c.0, c.1, r, r, 0.0, (p.1 - c.1).atan2(p.0 - c.0), (q.1 - c.1).atan2(q.0 - c.0), cross > 0.0);
    }
    pub fn rect_path(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.move_to(x, y);
        self.line_to(x + w, y);
        self.line_to(x + w, y + h);
        self.line_to(x, y + h);
        self.close();
        self.pen = (x, y);
    }

    // ---- painting
    /// How much of each pixel a shape covers, row by row.
    fn cover(&self, path: &Path, even: bool, mut row: impl FnMut(usize, usize, &[f32])) {
        const SUB: usize = 4;
        let (w, h) = (self.pic.w, self.pic.h);
        let mut edges: Vec<(f32, f32, f32, f32, i32)> = vec![];
        for (l, _) in path {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if a.1 == b.1 || !(a.0.is_finite() && a.1.is_finite() && b.0.is_finite() && b.1.is_finite()) {
                    continue;
                }
                let (p, q, d) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                edges.push((p.1, q.1, p.0, (q.0 - p.0) / (q.1 - p.1), d));
            }
        }
        if edges.is_empty() {
            return;
        }
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        let top = edges[0].0.max(0.0) as usize;
        let bottom = (edges.iter().fold(0.0f32, |m, e| m.max(e.1)).ceil().max(0.0) as usize).min(h);
        let mut buf = vec![0.0f32; w + 2];
        let mut live: Vec<usize> = vec![];
        let mut next = 0;
        let mut xs: Vec<(f32, i32)> = vec![];
        for y in top..bottom {
            let (mut lo, mut hi) = (w, 0);
            while next < edges.len() && edges[next].0 < (y + 1) as f32 {
                live.push(next);
                next += 1;
            }
            live.retain(|&e| edges[e].1 > y as f32);
            for s in 0..SUB {
                let sy = y as f32 + (s as f32 + 0.5) / SUB as f32;
                xs.clear();
                for &e in &live {
                    let e = &edges[e];
                    if e.0 <= sy && e.1 > sy {
                        xs.push((e.2 + (sy - e.0) * e.3, e.4));
                    }
                }
                xs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut wind = 0;
                for i in 0..xs.len().saturating_sub(1) {
                    wind += xs[i].1;
                    if if even { i % 2 == 1 } else { wind == 0 } {
                        continue;
                    }
                    let (a, b) = (xs[i].0.clamp(0.0, w as f32), xs[i + 1].0.clamp(0.0, w as f32));
                    if b <= a {
                        continue;
                    }
                    let (ia, ib) = (a as usize, b as usize);
                    lo = lo.min(ia);
                    hi = hi.max((ib + 1).min(w));
                    let k = 1.0 / SUB as f32;
                    if ia == ib {
                        buf[ia] += (b - a) * k;
                    } else {
                        buf[ia] += (ia as f32 + 1.0 - a) * k;
                        buf[ia + 1..ib].iter_mut().for_each(|c| *c += k);
                        buf[ib] += (b - ib as f32) * k;
                    }
                }
            }
            if lo < hi {
                row(y, lo, &buf[lo..hi]);
                buf[lo..(hi + 1).min(w + 2)].fill(0.0);
            }
        }
    }
    fn paint(&mut self, path: &Path, even: bool, ink: &Ink) {
        self.changed = true;
        if self.s.shadow.0 .3 > 0 && (self.s.shadow.1 > 0.0 || self.s.shadow.2 != 0.0 || self.s.shadow.3 != 0.0) {
            let (c, blur, dx, dy) = self.s.shadow;
            let moved: Path = path.iter().map(|(l, c)| (l.iter().map(|p| (p.0 + dx, p.1 + dy)).collect(), *c)).collect();
            let mut mask = vec![0u8; self.pic.w * self.pic.h];
            let w = self.pic.w;
            self.cover(&moved, even, |y, x, r| r.iter().enumerate().for_each(|(i, v)| mask[y * w + x + i] = (v.min(1.0) * 255.0) as u8));
            let b = Bitmap { w, h: self.pic.h, px: vec![], art: None };
            blur_mask(&mut mask, b.w, b.h, (blur / 2.0) as usize);
            let flat = Ink::Flat(c);
            let shade = shader(&flat, ONE);
            let mut pic = std::mem::replace(&mut self.pic, b);
            for y in 0..pic.h {
                let row: Vec<f32> = mask[y * w..(y + 1) * w].iter().map(|&m| m as f32 / 255.0).collect();
                blend_row(&mut pic, &self.s, y, 0, &row, &shade);
            }
            self.pic = pic;
        }
        let Some(inv) = invert(self.s.m) else { return };
        let shade = shader(ink, inv);
        let mut pic = std::mem::replace(&mut self.pic, Bitmap { w: 0, h: 0, px: vec![], art: None });
        let me = Pad { pic: Bitmap { w: pic.w, h: pic.h, px: vec![], art: None }, s: State::default(), stack: vec![], path: vec![], kept: vec![], pen: (0.0, 0.0), changed: false };
        let whole = matches!(self.s.mode.as_str(), "copy" | "source-in" | "destination-in" | "source-out" | "destination-atop");
        if whole {
            // These also change what the shape doesn't touch.
            let w = pic.w;
            let mut mask = vec![0.0f32; w * pic.h];
            me.cover(path, even, |y, x, r| mask[y * w + x..y * w + x + r.len()].copy_from_slice(r));
            for y in 0..pic.h {
                blend_row(&mut pic, &self.s, y, 0, &mask[y * w..(y + 1) * w], &shade);
            }
        } else {
            me.cover(path, even, |y, x, r| blend_row(&mut pic, &self.s, y, x, r, &shade));
        }
        self.pic = pic;
    }
    pub fn fill(&mut self, even: bool) {
        let (p, ink) = (std::mem::take(&mut self.path), self.s.fill.clone());
        self.paint(&p, even, &ink);
        self.path = p;
    }
    pub fn fill_shape(&mut self, p: &Path, even: bool) {
        let ink = self.s.fill.clone();
        self.paint(p, even, &ink);
    }
    pub fn stroke(&mut self) {
        let p = std::mem::take(&mut self.path);
        self.stroke_shape(&p);
        self.path = p;
    }
    pub fn stroke_shape(&mut self, p: &Path) {
        let (o, ink) = (self.outline(p), self.s.stroke.clone());
        self.paint(&o, false, &ink);
    }
    /// The area a pen covers walking along the path.
    fn outline(&self, p: &Path) -> Path {
        let m = self.s.m;
        let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let r = (self.s.width * k / 2.0).max(0.05);
        let mut out: Path = vec![];
        let mut add = |mut v: Vec<(f32, f32)>| {
            // Every piece turns the same way, so overlaps don't cancel.
            let area: f32 = (0..v.len()).map(|i| { let (a, b) = (v[i], v[(i + 1) % v.len()]); a.0 * b.1 - b.0 * a.1 }).sum();
            if area < 0.0 {
                v.reverse();
            }
            out.push((v, true));
        };
        let dot = |c: (f32, f32)| { let n = ((r.sqrt() * 6.0) as usize).clamp(8, 64); (0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; (c.0 + r * a.cos(), c.1 + r * a.sin()) }).collect::<Vec<_>>() };
        for (l, closed) in p {
            let mut l = l.clone();
            l.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
            if *closed && l.len() > 1 {
                l.push(l[0]);
                l.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
            }
            if l.len() < 2 {
                if self.s.cap == 1 && !l.is_empty() {
                    add(dot(l[0]));
                }
                continue;
            }
            let parts = if self.s.dash.is_empty() { vec![(l, *closed)] } else { dashes(&l, &self.s.dash.iter().map(|d| d * k).collect::<Vec<_>>(), self.s.dash_at * k) };
            for (l, closed) in parts {
                let n = l.len();
                for i in 0..n - 1 {
                    let (mut a, mut b) = (l[i], l[i + 1]);
                    let len = (b.0 - a.0).hypot(b.1 - a.1);
                    if len < 1e-6 {
                        continue;
                    }
                    let (dx, dy) = ((b.0 - a.0) / len * r, (b.1 - a.1) / len * r);
                    if self.s.cap == 2 && !closed {
                        if i == 0 { a = (a.0 - dx, a.1 - dy); }
                        if i == n - 2 { b = (b.0 + dx, b.1 + dy); }
                    }
                    add(vec![(a.0 - dy, a.1 + dx), (b.0 - dy, b.1 + dx), (b.0 + dy, b.1 - dx), (a.0 + dy, a.1 - dx)]);
                    let after = if i + 2 < n { Some(l[i + 2]) } else if closed { Some(l[1]) } else { None };
                    let Some(c) = after.filter(|_| r > 0.6) else { continue };
                    let b = l[i + 1];
                    let len2 = (c.0 - b.0).hypot(c.1 - b.1);
                    if len2 < 1e-6 {
                        continue;
                    }
                    let (ex, ey) = ((c.0 - b.0) / len2 * r, (c.1 - b.1) / len2 * r);
                    let turn = dx * ey - dy * ex;
                    if turn.abs() < 1e-6 * r * r {
                        continue;
                    }
                    if self.s.join == 1 {
                        add(dot(b));
                        continue;
                    }
                    let s = if turn > 0.0 { 1.0 } else { -1.0 };
                    let (p, q) = ((b.0 + dy * s, b.1 - dx * s), (b.0 + ey * s, b.1 - ex * s));
                    let cos = (dx * ex + dy * ey) / (r * r);
                    let half = ((1.0 + cos) / 2.0).max(0.0).sqrt();
                    if self.s.join == 0 && half > 1e-3 && 1.0 / half <= self.s.miter {
                        let mid = ((p.0 + q.0) / 2.0 - b.0, (p.1 + q.1) / 2.0 - b.1);
                        let ml = mid.0.hypot(mid.1).max(1e-6);
                        let k = r / half / ml;
                        add(vec![b, p, (b.0 + mid.0 * k, b.1 + mid.1 * k), q]);
                    } else {
                        add(vec![b, p, q]);
                    }
                }
                if self.s.cap == 1 && !closed {
                    add(dot(l[0]));
                    add(dot(l[n - 1]));
                }
            }
        }
        out
    }
    pub fn clip(&mut self, even: bool) {
        let (w, h) = (self.pic.w, self.pic.h);
        let mut mask = vec![0u8; w * h];
        let old = self.s.clip.take();
        let p = std::mem::take(&mut self.path);
        self.cover(&p, even, |y, x, r| for (i, c) in r.iter().enumerate() { let at = y * w + x + i; mask[at] = (c.min(1.0) * old.as_ref().map_or(255.0, |o| o[at] as f32)) as u8; });
        self.path = p;
        self.s.clip = Some(std::rc::Rc::new(mask));
    }
    pub fn clear(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.changed = true;
        let m = self.s.m;
        let (pw, ph) = (self.pic.w as f32, self.pic.h as f32);
        if m[1] == 0.0 && m[2] == 0.0 && self.s.clip.is_none() {
            let (a, b) = (at(m, x, y), at(m, x + w, y + h));
            let f = |v: f32, max: f32| v.round().clamp(0.0, max) as usize;
            let (x0, x1, y0, y1) = (f(a.0.min(b.0), pw), f(a.0.max(b.0), pw), f(a.1.min(b.1), ph), f(a.1.max(b.1), ph));
            for y in y0..y1 {
                self.pic.px[y * self.pic.w + x0..y * self.pic.w + x1].fill(0);
            }
            return;
        }
        let (old, path) = (self.s.clone(), std::mem::take(&mut self.path));
        self.s.mode = "destination-out".into();
        self.s.alpha = 1.0;
        self.s.shadow.0 = Rgba(0, 0, 0, 0);
        self.rect_path(x, y, w, h);
        let p = std::mem::take(&mut self.path);
        self.paint(&p, false, &Ink::Flat(Rgba(0, 0, 0, 255)));
        self.s = old;
        self.path = path;
    }
    pub fn box_shape(&self, x: f32, y: f32, w: f32, h: f32) -> Path {
        vec![([(x, y), (x + w, y), (x + w, y + h), (x, y + h)].iter().map(|p| at(self.s.m, p.0, p.1)).collect(), true)]
    }
    /// Draw part of a picture (`s`) into a box (`d`): x, y, width, height.
    pub fn picture(&mut self, img: &Bitmap, s: [f32; 4], d: [f32; 4]) {
        if s[2] == 0.0 || s[3] == 0.0 || img.w == 0 || img.h == 0 {
            return;
        }
        let shape = self.box_shape(d[0], d[1], d[2], d[3]);
        let map = mul(self.s.m, [d[2] / s[2], 0.0, 0.0, d[3] / s[3], d[0] - s[0] * d[2] / s[2], d[1] - s[1] * d[3] / s[3]]);
        let Some(inv) = invert(map) else { return };
        self.changed = true;
        // Shrinking a lot needs averaging, or fine detail turns to speckle.
        let step = (inv[0].hypot(inv[1])).max(inv[2].hypot(inv[3]));
        let (img, inv) = if step > 2.0 && self.s.smooth {
            let k = step.min(img.w.min(img.h).max(1) as f32);
            let (w, h) = (((img.w as f32 / k).ceil() as usize).max(1), ((img.h as f32 / k).ceil() as usize).max(1));
            let (kx, ky) = (w as f32 / img.w as f32, h as f32 / img.h as f32);
            (std::borrow::Cow::Owned(crate::raster::scale(img, w, h)), mul([kx, 0.0, 0.0, ky, 0.0, 0.0], inv))
        } else {
            (std::borrow::Cow::Borrowed(img), inv)
        };
        let smooth = self.s.smooth;
        let shade = |x: f32, y: f32| { let (u, v) = at(inv, x, y); sample(&img, u, v, smooth) };
        let mut pic = std::mem::replace(&mut self.pic, Bitmap { w: 0, h: 0, px: vec![], art: None });
        let me = Pad { pic: Bitmap { w: pic.w, h: pic.h, px: vec![], art: None }, s: State::default(), stack: vec![], path: vec![], kept: vec![], pen: (0.0, 0.0), changed: false };
        me.cover(&shape, false, |y, x, r| blend_row(&mut pic, &self.s, y, x, r, &shade));
        self.pic = pic;
    }
    /// A text mask at its top left corner, in canvas space, coloured by the fill.
    pub fn stamp(&mut self, mask: &[u8], w: usize, h: usize, x: f32, y: f32) {
        if w == 0 || h == 0 {
            return;
        }
        let ink = self.s.fill.clone();
        let Some(back) = invert(self.s.m) else { return };
        let paint = shader(&ink, back);
        let shape = self.box_shape(x, y, w as f32, h as f32);
        let m = self.s.m;
        let shade = move |px: f32, py: f32| {
            let (u, v) = at(back, px, py);
            let (u, v) = (u - x, v - y);
            if u < 0.0 || v < 0.0 || u as usize >= w || v as usize >= h {
                return [0.0; 4];
            }
            let k = mask[v as usize * w + u as usize] as f32 / 255.0;
            let c = paint(px, py);
            [c[0] * k, c[1] * k, c[2] * k, c[3] * k]
        };
        let _ = m;
        self.changed = true;
        let mut pic = std::mem::replace(&mut self.pic, Bitmap { w: 0, h: 0, px: vec![], art: None });
        let me = Pad { pic: Bitmap { w: pic.w, h: pic.h, px: vec![], art: None }, s: State::default(), stack: vec![], path: vec![], kept: vec![], pen: (0.0, 0.0), changed: false };
        me.cover(&shape, false, |y, x, r| blend_row(&mut pic, &self.s, y, x, r, &shade));
        self.pic = pic;
    }
    /// Is a point, in canvas pixels, inside the current path?
    pub fn inside(&self, x: f32, y: f32, even: bool) -> bool {
        let mut wind = 0;
        for (l, _) in &self.path {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if (a.1 <= y) != (b.1 <= y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                    wind += if even { 1 } else if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
        if even { wind % 2 != 0 } else { wind != 0 }
    }
    /// Plain RGBA bytes, not premultiplied, as scripts expect.
    pub fn read(&self, x: i32, y: i32, w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0u8; w * h * 4];
        for j in 0..h as i32 {
            for i in 0..w as i32 {
                let (sx, sy) = (x + i, y + j);
                if sx < 0 || sy < 0 || sx as usize >= self.pic.w || sy as usize >= self.pic.h {
                    continue;
                }
                let p = self.pic.px[sy as usize * self.pic.w + sx as usize];
                let a = p >> 24;
                if a == 0 {
                    continue;
                }
                let o = (j as usize * w + i as usize) * 4;
                let f = |s: u32| (((p >> s & 255) * 255 + a / 2) / a).min(255) as u8;
                out[o..o + 4].copy_from_slice(&[f(16), f(8), f(0), a as u8]);
            }
        }
        out
    }
    /// Put bytes back: all of them at (x, y), but only inside the `dirty` box.
    pub fn write(&mut self, data: &[u8], w: usize, h: usize, x: i32, y: i32, dirty: [i32; 4]) {
        self.changed = true;
        for j in dirty[1].max(0)..(dirty[1] + dirty[3]).min(h as i32) {
            for i in dirty[0].max(0)..(dirty[0] + dirty[2]).min(w as i32) {
                let (dx, dy) = (x + i, y + j);
                if dx < 0 || dy < 0 || dx as usize >= self.pic.w || dy as usize >= self.pic.h {
                    continue;
                }
                let o = (j as usize * w + i as usize) * 4;
                let Some(c) = data.get(o..o + 4) else { return };
                let a = c[3] as u32;
                let f = |v: u8| (v as u32 * a + 127) / 255;
                self.pic.px[dy as usize * self.pic.w + dx as usize] = a << 24 | f(c[0]) << 16 | f(c[1]) << 8 | f(c[2]);
            }
        }
    }
}

fn dashes(l: &[(f32, f32)], d: &[f32], at: f32) -> Path {
    let total: f32 = d.iter().sum();
    if total <= 0.01 {
        return vec![(l.to_vec(), false)];
    }
    let mut left = at.rem_euclid(total * if d.len() % 2 == 1 { 2.0 } else { 1.0 });
    let mut i = 0;
    while left >= d[i % d.len()] {
        left -= d[i % d.len()];
        i += 1;
    }
    let mut left = d[i % d.len()] - left;
    let mut out: Path = vec![];
    let mut cur = if i % 2 == 0 { vec![l[0]] } else { vec![] };
    for w in l.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        loop {
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            if len <= left {
                left -= len;
                if i % 2 == 0 {
                    cur.push(b);
                }
                break;
            }
            let k = left / len;
            a = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
            if i % 2 == 0 {
                cur.push(a);
                out.push((std::mem::take(&mut cur), false));
            } else {
                cur = vec![a];
            }
            i += 1;
            left = d[i % d.len()].max(0.01);
            if out.len() > 20000 {
                return out;
            }
        }
    }
    if cur.len() > 1 {
        out.push((cur, false));
    }
    out
}

fn blur_mask(m: &mut Vec<u8>, w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    for _ in 0..2 {
        for (n, len, step, gap) in [(h, w, 1usize, w), (w, h, w, 1usize)] {
            for i in 0..n {
                let base = i * gap;
                let line: Vec<u32> = (0..len).map(|j| m[base + j * step] as u32).collect();
                let mut sum: u32 = line[..r.min(len)].iter().sum();
                for j in 0..len {
                    if j + r < len { sum += line[j + r]; }
                    m[base + j * step] = (sum / (2 * r as u32 + 1)).min(255) as u8;
                    if j >= r { sum -= line[j - r]; }
                }
            }
        }
    }
}

fn premul(c: Rgba) -> [f32; 4] {
    let a = c.3 as f32 / 255.0;
    [c.0 as f32 / 255.0 * a, c.1 as f32 / 255.0 * a, c.2 as f32 / 255.0 * a, a]
}
fn unpack(p: u32) -> [f32; 4] {
    let f = |s: u32| (p >> s & 255) as f32 / 255.0;
    [f(16), f(8), f(0), f(24)]
}
fn pack(c: [f32; 4]) -> u32 {
    let a = c[3].clamp(0.0, 1.0);
    let f = |v: f32| (v.clamp(0.0, a) * 255.0 + 0.5) as u32;
    f(a) << 24 | f(c[0]) << 16 | f(c[1]) << 8 | f(c[2])
}
fn sample(b: &Bitmap, u: f32, v: f32, smooth: bool) -> [f32; 4] {
    let get = |x: i32, y: i32| unpack(b.px[y.clamp(0, b.h as i32 - 1) as usize * b.w + x.clamp(0, b.w as i32 - 1) as usize]);
    if !smooth {
        return get(u.floor() as i32, v.floor() as i32);
    }
    let (u, v) = (u - 0.5, v - 0.5);
    let (x, y) = (u.floor(), v.floor());
    let (fx, fy) = (u - x, v - y);
    let (x, y) = (x as i32, y as i32);
    let (a, b, c, d) = (get(x, y), get(x + 1, y), get(x, y + 1), get(x + 1, y + 1));
    std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
}
fn ramp(stops: &[(f32, Rgba)], t: f32) -> [f32; 4] {
    let Some(first) = stops.first() else { return [0.0; 4] };
    if t <= first.0 {
        return premul(first.1);
    }
    for w in stops.windows(2) {
        if t < w[1].0 {
            let k = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6);
            let (a, b) = (premul(w[0].1), premul(w[1].1));
            return std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k);
        }
    }
    premul(stops[stops.len() - 1].1)
}
/// The colour of an ink at a canvas pixel.
fn shader<'a>(ink: &'a Ink, inv: M) -> Box<dyn Fn(f32, f32) -> [f32; 4] + 'a> {
    match ink {
        Ink::Flat(c) => {
            let c = premul(*c);
            Box::new(move |_, _| c)
        }
        Ink::Linear(p, s) => {
            let (dx, dy) = (p[2] - p[0], p[3] - p[1]);
            let l = dx * dx + dy * dy;
            Box::new(move |x, y| { let (x, y) = at(inv, x, y); if l == 0.0 { [0.0; 4] } else { ramp(s, ((x - p[0]) * dx + (y - p[1]) * dy) / l) } })
        }
        Ink::Radial(p, s) => Box::new(move |x, y| {
            let (x, y) = at(inv, x, y);
            let (cdx, cdy, dr) = (p[3] - p[0], p[4] - p[1], p[5] - p[2]);
            let (px, py) = (x - p[0], y - p[1]);
            let a = cdx * cdx + cdy * cdy - dr * dr;
            let b = px * cdx + py * cdy + p[2] * dr;
            let c = px * px + py * py - p[2] * p[2];
            let t = if a.abs() < 1e-6 { if b.abs() < 1e-9 { return [0.0; 4]; } c / (2.0 * b) } else {
                let d = b * b - a * c;
                if d < 0.0 { return [0.0; 4]; }
                let q = d.sqrt();
                let (t1, t2) = ((b + q) / a, (b - q) / a);
                let (hi, lo) = (t1.max(t2), t1.min(t2));
                if p[2] + hi * dr >= 0.0 { hi } else { lo }
            };
            if p[2] + t * dr < 0.0 { return [0.0; 4]; }
            ramp(s, t)
        }),
        Ink::Conic(p, s) => Box::new(move |x, y| { let (x, y) = at(inv, x, y); ramp(s, ((y - p[2]).atan2(x - p[1]) - p[0]).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU) }),
        Ink::Pattern(b, rx, ry) => Box::new(move |x, y| {
            let (x, y) = at(inv, x, y);
            let (w, h) = (b.w as f32, b.h as f32);
            if (!rx && !(0.0..w).contains(&x)) || (!ry && !(0.0..h).contains(&y)) || b.px.is_empty() { return [0.0; 4]; }
            unpack(b.px[(y.rem_euclid(h) as usize).min(b.h - 1) * b.w + (x.rem_euclid(w) as usize).min(b.w - 1)])
        }),
    }
}
fn blend_row(pic: &mut Bitmap, s: &State, y: usize, x0: usize, cover: &[f32], shade: &dyn Fn(f32, f32) -> [f32; 4]) {
    let w = pic.w;
    let row = &mut pic.px[y * w + x0..(y * w + x0 + cover.len()).min((y + 1) * w)];
    let plain = s.mode == "source-over";
    for (i, d) in row.iter_mut().enumerate() {
        let mut k = cover[i].min(1.0) * s.alpha;
        if let Some(c) = &s.clip {
            let c = c[y * w + x0 + i];
            if c == 0 { continue; }
            k *= c as f32 / 255.0;
        }
        if k <= 0.0 && plain {
            continue;
        }
        let c = shade((x0 + i) as f32 + 0.5, y as f32 + 0.5);
        let c = [c[0] * k, c[1] * k, c[2] * k, c[3] * k];
        if plain && c[3] >= 0.999 {
            *d = pack(c);
            continue;
        }
        let b = unpack(*d);
        *d = pack(mix(&s.mode, c, b));
    }
}
fn mix(mode: &str, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    let (a, b) = (s[3], d[3]);
    let (fs, fd) = match mode {
        "source-over" => (1.0, 1.0 - a), "source-in" => (b, 0.0), "source-out" => (1.0 - b, 0.0), "source-atop" => (b, 1.0 - a),
        "destination-over" => (1.0 - b, 1.0), "destination-in" => (0.0, a), "destination-out" => (0.0, 1.0 - a), "destination-atop" => (1.0 - b, a),
        "lighter" => (1.0, 1.0), "copy" => (1.0, 0.0), "xor" => (1.0 - b, 1.0 - a),
        _ => {
            // The blends that work on plain colours.
            let f = |cs: f32, cb: f32| match mode {
                "multiply" => cs * cb, "screen" => cs + cb - cs * cb, "darken" => cs.min(cb), "lighten" => cs.max(cb), "difference" => (cs - cb).abs(), "exclusion" => cs + cb - 2.0 * cs * cb,
                "overlay" => if cb <= 0.5 { 2.0 * cs * cb } else { 1.0 - 2.0 * (1.0 - cs) * (1.0 - cb) }, "hard-light" => if cs <= 0.5 { 2.0 * cs * cb } else { 1.0 - 2.0 * (1.0 - cs) * (1.0 - cb) },
                "color-dodge" => if cb == 0.0 { 0.0 } else if cs >= 1.0 { 1.0 } else { (cb / (1.0 - cs)).min(1.0) }, "color-burn" => if cb >= 1.0 { 1.0 } else if cs <= 0.0 { 0.0 } else { 1.0 - ((1.0 - cb) / cs).min(1.0) },
                "soft-light" => if cs <= 0.5 { cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb) } else { let g = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { cb.sqrt() }; cb + (2.0 * cs - 1.0) * (g - cb) },
                _ => cs,
            };
            let un = |c: f32, a: f32| if a > 0.0 { c / a } else { 0.0 };
            return std::array::from_fn(|i| if i == 3 { a + b - a * b } else { s[i] * (1.0 - b) + d[i] * (1.0 - a) + a * b * f(un(s[i], a), un(d[i], b)) });
        }
    };
    std::array::from_fn(|i| s[i] * fs + d[i] * fd)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes() {
        let mut p = Pad::new(20, 20);
        p.s.fill = Ink::Flat(Rgba(255, 0, 0, 255));
        let r = p.box_shape(5.0, 5.0, 10.0, 10.0);
        p.fill_shape(&r, false);
        assert_eq!((p.pic.px[10 * 20 + 10], p.pic.px[2 * 20 + 2]), (0xFFFF_0000, 0));
        p.clear(5.0, 5.0, 5.0, 10.0);
        assert_eq!((p.pic.px[10 * 20 + 6], p.pic.px[10 * 20 + 12]), (0, 0xFFFF_0000));
        p.ellipse(10.0, 10.0, 4.0, 4.0, 0.0, 0.0, 7.0, false);
        assert!(p.inside(10.0, 10.0, false) && !p.inside(1.0, 1.0, false));
        assert_eq!(p.read(12, 10, 1, 1), [255, 0, 0, 255]);
        p.s.width = 2.0;
        p.path.clear();
        p.move_to(0.0, 1.0);
        p.line_to(20.0, 1.0);
        p.stroke();
        assert_eq!(p.pic.px[10] >> 24, 255);
    }
}
