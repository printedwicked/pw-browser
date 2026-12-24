//! Stage 4a: shapes and pictures -> pixels. Text is drawn by the window system on top of the same buffer.
//!
//! Pixels are premultiplied `0xAARRGGBB`.

use crate::color::Rgba;
use crate::layout::{Fit, Lay, Mix, Rect};
use crate::shade::{Shade, Shadow};

#[derive(Debug, Clone)]
pub struct Bitmap {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    /// What it was drawn from, if it can be drawn again at any size.
    pub art: Option<std::sync::Arc<crate::svg::Drawing>>,
}

pub struct Canvas<'a> {
    pub w: i32,
    pub h: i32,
    pub px: &'a mut [u32],
}

/// Whole-pixel box: left, top, right, bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Px(pub i32, pub i32, pub i32, pub i32);

impl Px {
    pub fn from(r: Rect) -> Px {
        let f = |v: f32| v.clamp(-1e8, 1e8).round() as i32;
        Px(f(r.x), f(r.y), f(r.x + r.w), f(r.y + r.h))
    }
    pub fn and(self, o: Px) -> Px {
        Px(self.0.max(o.0), self.1.max(o.1), self.2.min(o.2), self.3.min(o.3))
    }
    pub fn empty(self) -> bool {
        self.0 >= self.2 || self.1 >= self.3
    }
}

fn premul(c: Rgba) -> u32 {
    let a = c.3 as u32;
    let f = |v: u8| (v as u32 * a + 127) / 255;
    a << 24 | f(c.0) << 16 | f(c.1) << 8 | f(c.2)
}

/// Scale a premultiplied pixel by 0..=255.
fn fade(p: u32, k: u32) -> u32 {
    if k >= 255 {
        return p;
    }
    let f = |s: u32| ((p >> s & 255) * k + 127) / 255 << s;
    f(24) | f(16) | f(8) | f(0)
}

fn over(dst: u32, src: u32) -> u32 {
    match src >> 24 {
        255 => src,
        0 if src == 0 => dst,
        a => {
            let k = 255 - a;
            let f = |s: u32| ((src >> s & 255) + ((dst >> s & 255) * k + 127) / 255).min(255) << s;
            f(24) | f(16) | f(8) | f(0)
        }
    }
}

/// How much of the pixel at (x, y) is inside a rounded box, 0..=255.
fn cover(x: i32, y: i32, b: Px, r: f32) -> u32 {
    if r <= 0.0 {
        return 255;
    }
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let dx = (b.0 as f32 + r - fx).max(fx - (b.2 as f32 - r)).max(0.0);
    let dy = (b.1 as f32 + r - fy).max(fy - (b.3 as f32 - r)).max(0.0);
    if dx == 0.0 || dy == 0.0 {
        return 255;
    }
    ((r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0) * 255.0) as u32
}

impl Canvas<'_> {
    fn bounds(&self) -> Px {
        Px(0, 0, self.w, self.h)
    }

    fn each(&mut self, b: Px, clip: Px, r: f32, mut f: impl FnMut(i32, i32) -> u32) {
        let v = b.and(clip).and(self.bounds());
        if v.empty() {
            return;
        }
        for y in v.1..v.3 {
            let row = y as usize * self.w as usize;
            for x in v.0..v.2 {
                let p = &mut self.px[row + x as usize];
                *p = over(*p, fade(f(x, y), cover(x, y, b, r)));
            }
        }
    }

    pub fn fill(&mut self, b: Px, clip: Px, c: Rgba, r: f32) {
        let p = premul(c);
        self.each(b, clip, r, |_, _| p);
    }

    pub fn gradient(&mut self, b: Px, clip: Px, g: &Shade, k: f32, r: f32) {
        let (kx, ky) = (g.size.0 / (b.2 - b.0).max(1) as f32, g.size.1 / (b.3 - b.1).max(1) as f32);
        let pen = g.pen(k);
        self.each(b, clip, r, |x, y| pen((x - b.0) as f32 * kx + kx / 2.0, (y - b.1) as f32 * ky + ky / 2.0));
    }

    /// A soft copy of the box, moved and grown, seen only outside it; or the same turned inside out. Lengths in screen pixels.
    pub fn shadow(&mut self, b: Px, clip: Px, s: &Shadow, r: f32) {
        let p = premul(s.color);
        let grow = if s.inside { -s.spread } else { s.spread };
        let (x0, y0, x1, y1) = (b.0 as f32 + s.x - grow, b.1 as f32 + s.y - grow, b.2 as f32 + s.x + grow, b.3 as f32 + s.y + grow);
        if x1 <= x0 || y1 <= y0 { return; }
        let r2 = if r > 0.0 { (r + grow).max(0.0) } else { 0.0 }.max(if s.inside { 0.0 } else { s.blur * 0.5 }).min((x1 - x0).min(y1 - y0) / 2.0);
        let soft = s.blur.max(0.5);
        let area = if s.inside { b } else { Px((x0 - soft) as i32 - 1, (y0 - soft) as i32 - 1, (x1 + soft) as i32 + 2, (y1 + soft) as i32 + 2) };
        // How far a pixel is outside the shadow's edge (or inside: less than nothing).
        let (cx, cy, hx, hy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0 - r2, (y1 - y0) / 2.0 - r2);
        self.each(area, clip, 0.0, |x, y| {
            let own = if x >= b.0 && x < b.2 && y >= b.1 && y < b.3 { cover(x, y, b, r) } else { 0 };
            let seen = if s.whole { 255 } else if s.inside { own } else { 255 - own };
            if seen == 0 { return 0; }
            let (dx, dy) = ((x as f32 + 0.5 - cx).abs() - hx, (y as f32 + 0.5 - cy).abs() - hy);
            let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r2;
            let t = (0.5 - d / (2.0 * soft)).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            fade(p, ((if s.inside { 1.0 - t } else { t }) * seen as f32) as u32)
        });
    }

    /// `w` and `c` are top, right, bottom, left.
    pub fn border(&mut self, b: Px, clip: Px, w: [f32; 4], c: [Rgba; 4], r: f32) {
        let t = w.map(|v| if v <= 0.0 { 0 } else { (v.round() as i32).max(1) });
        if r > 0.0 && t[0] > 0 && t.iter().all(|v| *v == t[0]) {
            let (p, inner) = (premul(c[0]), Px(b.0 + t[0], b.1 + t[0], b.2 - t[0], b.3 - t[0]));
            let ir = (r - t[0] as f32).max(0.0);
            self.each(b, clip, r, |x, y| {
                let inside = x >= inner.0 && x < inner.2 && y >= inner.1 && y < inner.3;
                if inside { fade(p, 255 - cover(x, y, inner, ir)) } else { p }
            });
            return;
        }
        self.fill(Px(b.0, b.1, b.2, b.1 + t[0]), clip, c[0], 0.0);
        self.fill(Px(b.0, b.3 - t[2], b.2, b.3), clip, c[2], 0.0);
        self.fill(Px(b.0, b.1 + t[0], b.0 + t[3], b.3 - t[2]), clip, c[3], 0.0);
        self.fill(Px(b.2 - t[1], b.1 + t[0], b.2, b.3 - t[2]), clip, c[1], 0.0);
    }

    /// Draw a picture already scaled to its box.
    pub fn picture(&mut self, img: &Bitmap, x: i32, y: i32, shape: Px, clip: Px, r: f32, lay: &Lay) {
        let b = Px(x, y, x + img.w as i32, y + img.h as i32);
        let w = img.w;
        if lay.mix == Mix::Plain && lay.fade.is_none() && lay.solid > 0.996 {
            return self.each(shape, clip.and(b), r, |px, py| img.px[(py - y) as usize * w + (px - x) as usize]);
        }
        let v = shape.and(clip).and(b).and(self.bounds());
        for py in v.1..v.3.max(v.1) {
            let k = lay.fade.map_or((lay.solid * 255.0) as u32, |[a, ka, b, kb]| {
                let t = (py - shape.1) as f32 / (shape.3 - shape.1).max(1) as f32;
                ((ka + (kb - ka) * ((t - a) / (b - a).max(1e-4)).clamp(0.0, 1.0)) * lay.solid * 255.0) as u32
            });
            let row = py as usize * self.w as usize;
            for px in v.0..v.2 {
                let s = fade(img.px[(py - y) as usize * w + (px - x) as usize], k * cover(px, py, shape, r) / 255);
                let p = &mut self.px[row + px as usize];
                let d = *p;
                *p = match lay.mix {
                    Mix::Plain => over(d, s),
                    // The page underneath is always solid, so these two are short.
                    Mix::Screen => { let f = |n: u32| { let (a, b) = (s >> n & 255, d >> n & 255); (a + b - (a * b + 127) / 255) << n }; f(24) | f(16) | f(8) | f(0) }
                    Mix::Multiply => { let c = 255 - (s >> 24); let f = |n: u32| { let (a, b) = (s >> n & 255, d >> n & 255); (((a + c).min(255) * b + 127) / 255) << n }; 0xff00_0000 | f(16) | f(8) | f(0) }
                };
            }
        }
    }
}

/// Smear a picture over `r` pixels. A wide blur is worked out on a smaller copy: nobody can tell.
pub fn blurred(img: &Bitmap, r: f32) -> Bitmap {
    let f = ((r / 4.0) as usize).clamp(1, 16);
    let mut b = if f > 1 { scale(img, (img.w / f).max(1), (img.h / f).max(1)) } else { img.clone() };
    // Three plain averages in a row come very close to the real curve.
    let n = ((r / f as f32) * 0.94).round().max(1.0) as usize;
    for _ in 0..3 {
        b.px = smear(&b.px, b.w, b.h, n);
        b.px = smear(&b.px, b.h, b.w, n);
    }
    if f > 1 { stretch(&b, img.w, img.h) } else { b }
}

/// Average each pixel with `n` neighbours on either side along its row, and hand the picture back on its side.
fn smear(px: &[u32], w: usize, h: usize, n: usize) -> Vec<u32> {
    let mut out = vec![0; px.len()];
    let all = (2 * n + 1) as u32;
    let part = |p: u32| [p >> 24, p >> 16 & 255, p >> 8 & 255, p & 255];
    for y in 0..h {
        let row = &px[y * w..][..w];
        let at = |i: isize| part(row[i.clamp(0, w as isize - 1) as usize]);
        let mut sum = [0u32; 4];
        for i in -(n as isize)..=n as isize {
            let p = at(i);
            (0..4).for_each(|k| sum[k] += p[k]);
        }
        for x in 0..w {
            let v = sum.map(|s| (s + all / 2) / all);
            out[x * h + y] = v[0] << 24 | v[1] << 16 | v[2] << 8 | v[3];
            let (new, old) = (at((x + n + 1) as isize), at(x as isize - n as isize));
            (0..4).for_each(|k| sum[k] = sum[k] + new[k] - old[k]);
        }
    }
    out
}

/// A picture's shape in one flat colour.
pub fn tinted(img: &Bitmap, c: Rgba) -> Bitmap {
    let p = premul(c);
    Bitmap { w: img.w, h: img.h, px: img.px.iter().map(|a| fade(p, a >> 24)).collect(), art: None }
}

/// Run a picture's colours through a filter.
pub fn filtered(img: &Bitmap, m: &[[f32; 4]; 3]) -> Bitmap {
    let px = img.px.iter().map(|&p| {
        let a = (p >> 24) as f32;
        let c = [(p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32];
        let f = |r: &[f32; 4]| (r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3] * a + 0.5).clamp(0.0, a) as u32;
        p & 0xff00_0000 | f(&m[0]) << 16 | f(&m[1]) << 8 | f(&m[2])
    });
    Bitmap { w: img.w, h: img.h, px: px.collect(), art: None }
}

/// The box an image fills inside `b`: the whole box, or the largest or smallest one with the image's own shape.
/// `s` is screen pixels per CSS pixel.
pub fn fitted(b: Px, iw: usize, ih: usize, fit: Fit, at: (f32, f32), off: (f32, f32), s: f32) -> Px {
    let (w, h) = ((b.2 - b.0) as f32, (b.3 - b.1) as f32);
    let (kx, ky) = (w / iw.max(1) as f32, h / ih.max(1) as f32);
    let k = match fit {
        Fit::Fill => return b,
        Fit::Cover => kx.max(ky),
        Fit::Contain => kx.min(ky),
        Fit::Down => kx.min(ky).min(s),
        Fit::Size(..) => s,
    };
    let (mut nw, mut nh) = (iw as f32 * k, ih as f32 * k);
    if let Fit::Size(sw, sh, ..) = fit {
        let shape = iw.max(1) as f32 / ih.max(1) as f32;
        (nw, nh) = match (sw, sh) {
            (Some(a), Some(b)) => (a * s, b * s),
            (Some(a), None) => (a * s, a * s / shape),
            (None, Some(b)) => (b * s * shape, b * s),
            _ => (nw, nh),
        };
    }
    let (nw, nh) = ((nw.round() as i32).max(1), (nh.round() as i32).max(1));
    let (x, y) = (b.0 + ((b.2 - b.0 - nw) as f32 * at.0 + off.0 * s) as i32, b.1 + ((b.3 - b.1 - nh) as f32 * at.1 + off.1 * s) as i32);
    Px(x, y, x + nw, y + nh)
}

/// Side by side and one under another.
pub fn tiled(img: &Bitmap, across: usize, down: usize) -> Bitmap {
    let mut px = Vec::with_capacity(img.px.len() * across * down);
    for y in 0..img.h * down {
        let row = &img.px[(y % img.h) * img.w..][..img.w];
        (0..across).for_each(|_| px.extend_from_slice(row));
    }
    Bitmap { w: img.w * across, h: img.h * down, px, art: None }
}

/// Resize quickly, for pictures that change many times a second: blends between neighbours, on several threads.
pub fn stretch(img: &Bitmap, w: usize, h: usize) -> Bitmap {
    if w == 0 || h == 0 || img.w == 0 || img.h == 0 || img.w > w * 3 / 2 || img.h > h * 3 / 2 {
        return scale(img, w, h);
    }
    // Where each output pixel sits between two input ones, in 256ths.
    let spots = |n: usize, m: usize| -> Vec<(usize, usize, u32)> {
        (0..m)
            .map(|i| {
                let c = (((i as f32 + 0.5) * n as f32 / m as f32 - 0.5) * 256.0).max(0.0) as usize;
                let a = (c >> 8).min(n - 1);
                (a, (a + 1).min(n - 1), (c & 255) as u32)
            })
            .collect()
    };
    let (xs, ys) = (spots(img.w, w), spots(img.h, h));
    // Two channels at a time in one number.
    let mix = |a: u32, b: u32, k: u32| {
        let two = |a: u32, b: u32| ((a * (256 - k) + b * k) >> 8) & 0x00FF_00FF;
        two(a & 0x00FF_00FF, b & 0x00FF_00FF) | two(a >> 8 & 0x00FF_00FF, b >> 8 & 0x00FF_00FF) << 8
    };
    let mut px = vec![0u32; w * h];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(6);
    let band = h.div_ceil(threads);
    let empty: Vec<bool> = img.px.chunks(img.w).map(|r| r.iter().all(|p| *p == 0)).collect();
    std::thread::scope(|s| {
        for (i, part) in px.chunks_mut(band * w).enumerate() {
            let (xs, ys, empty) = (&xs, &ys, &empty);
            s.spawn(move || {
                for (y, out) in part.chunks_mut(w).enumerate() {
                    let (a, b, ky) = ys[i * band + y];
                    if empty[a] && empty[b] {
                        continue;
                    }
                    let (r0, r1) = (&img.px[a * img.w..(a + 1) * img.w], &img.px[b * img.w..(b + 1) * img.w]);
                    for (o, &(l, r, kx)) in out.iter_mut().zip(xs) {
                        let (p, q, t, u) = (r0[l], r0[r], r1[l], r1[r]);
                        if p | q | t | u != 0 {
                            *o = if p == q && p == t && p == u { p } else { mix(mix(p, q, kx), mix(t, u, kx), ky) };
                        }
                    }
                }
            });
        }
    });
    Bitmap { w, h, px, art: None }
}

/// Resize: averages the pixels a smaller picture covers, blends between neighbours for a larger one.
pub fn scale(img: &Bitmap, w: usize, h: usize) -> Bitmap {
    let (w, h) = (w.max(1), h.max(1));
    if (w, h) == (img.w, img.h) || img.w == 0 || img.h == 0 {
        return img.clone();
    }
    // One axis at a time: for each output pixel, the input pixels under it and their weights.
    let spans = |n: usize, m: usize| -> Vec<(usize, Vec<f32>)> {
        let k = n as f32 / m as f32;
        let half = (k / 2.0).max(0.5);
        (0..m)
            .map(|i| {
                let c = (i as f32 + 0.5) * k;
                let (a, b) = ((c - half - 0.5).floor().max(0.0) as usize, ((c + half + 0.5).ceil() as usize).min(n));
                let mut ws: Vec<f32> = (a..b)
                    .map(|j| {
                        if k > 1.0 {
                            ((j as f32 + 1.0).min(c + half) - (j as f32).max(c - half)).max(0.0)
                        } else {
                            (1.0 - (j as f32 + 0.5 - c).abs()).max(0.0)
                        }
                    })
                    .collect();
                let s: f32 = ws.iter().sum::<f32>().max(1e-6);
                ws.iter_mut().for_each(|w| *w /= s);
                (a, ws)
            })
            .collect()
    };
    let ch = |p: u32| [(p >> 24) as f32, (p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32];
    let xs = spans(img.w, w);
    let ys = spans(img.h, h);
    let mut mid = vec![[0f32; 4]; w * img.h];
    for y in 0..img.h {
        let row = &img.px[y * img.w..(y + 1) * img.w];
        for (x, (a, ws)) in xs.iter().enumerate() {
            let mut s = [0f32; 4];
            for (p, k) in row[*a..].iter().zip(ws) {
                let c = ch(*p);
                for i in 0..4 {
                    s[i] += c[i] * k;
                }
            }
            mid[y * w + x] = s;
        }
    }
    let mut px = vec![0u32; w * h];
    for (y, (a, ws)) in ys.iter().enumerate() {
        for x in 0..w {
            let mut s = [0f32; 4];
            for (j, k) in ws.iter().enumerate() {
                let c = mid[(a + j) * w + x];
                for i in 0..4 {
                    s[i] += c[i] * k;
                }
            }
            let f = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
            px[y * w + x] = f(s[0]) << 24 | f(s[1]) << 16 | f(s[2]) << 8 | f(s[3]);
        }
    }
    Bitmap { w, h, px, art: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_blend_and_clip() {
        let mut px = vec![0xFFFF_FFFF; 16];
        let mut c = Canvas { w: 4, h: 4, px: &mut px };
        c.fill(Px(-5, -5, 2, 2), Px(1, 0, 9, 9), Rgba(255, 0, 0, 255), 0.0);
        c.fill(Px(3, 3, 9, 9), Px(0, 0, 4, 4), Rgba(0, 0, 0, 128), 0.0);
        assert_eq!((px[0], px[1], px[2], px[5]), (0xFFFF_FFFF, 0xFFFF_0000, 0xFFFF_FFFF, 0xFFFF_0000));
        assert_eq!(px[15] & 255, 127);
    }

    #[test]
    fn scaling_keeps_flat_colour_and_averages() {
        let b = Bitmap { w: 2, h: 1, px: vec![0xFF00_0000, 0xFFFF_FFFF], art: None };
        assert_eq!(scale(&b, 1, 1).px[0], 0xFF80_8080);
        let flat = Bitmap { w: 3, h: 3, px: vec![0xFF12_3456; 9], art: None };
        assert!(scale(&flat, 7, 5).px.iter().all(|p| *p == 0xFF12_3456));
        assert!(scale(&flat, 2, 1).px.iter().all(|p| *p == 0xFF12_3456));
        assert_eq!(fitted(Px(0, 0, 100, 100), 200, 100, Fit::Contain, (0.5, 0.5), (0.0, 0.0), 1.0), Px(0, 25, 100, 75));
        let size = |fit, at, off, s| fitted(Px(0, 0, 100, 100), 40, 20, fit, at, off, s);
        assert_eq!(size(Fit::Size(None, None, false, false), (1.0, 0.0), (-10.0, 5.0), 1.0), Px(50, 5, 90, 25));
        assert_eq!(size(Fit::Size(Some(20.0), None, true, true), (0.0, 0.0), (0.0, 0.0), 2.0), Px(0, 0, 40, 20));
        assert_eq!(size(Fit::Down, (0.5, 0.5), (0.0, 0.0), 1.0), Px(30, 40, 70, 60));
        // A blur spreads one bright pixel and loses nothing on the way.
        let mut one = Bitmap { w: 41, h: 41, px: vec![0xFF00_0000; 41 * 41], art: None };
        one.px[20 * 41 + 20] = 0xFFFF_FFFF;
        let b = blurred(&one, 1.0);
        assert!((b.w, b.h) == (41, 41) && b.px[20 * 41 + 20] & 255 > b.px[20 * 41 + 22] & 255 && b.px[20 * 41 + 22] & 255 > 0 && b.px[0] == 0xFF00_0000);
        assert!(blurred(&Bitmap { w: 90, h: 60, px: vec![0xFF80_4020; 5400], art: None }, 40.0).px.iter().all(|p| *p == 0xFF80_4020));
        let t = tiled(&Bitmap { w: 2, h: 1, px: vec![1, 2], art: None }, 2, 2);
        assert_eq!((t.w, t.h, t.px), (4, 2, vec![1, 2, 1, 2, 1, 2, 1, 2]));
    }
    #[test]
    fn light_and_dark_pictures_mix() {
        let img = Bitmap { w: 1, h: 2, px: vec![0xff00_0000, 0xff80_8080], art: None };
        let mix = |mix, fade| { let mut px = vec![0xff40_4040u32; 2]; Canvas { w: 1, h: 2, px: &mut px }.picture(&img, 0, 0, Px(0, 0, 1, 2), Px(0, 0, 1, 2), 0.0, &Lay { mix, fade, ..crate::layout::PLAIN }); px };
        assert_eq!(mix(Mix::Screen, None), [0xff40_4040, 0xffa0_a0a0]);
        assert_eq!(mix(Mix::Multiply, None), [0xff00_0000, 0xff20_2020]);
        assert_eq!(mix(Mix::Plain, Some([0.0, 0.0, 0.5, 1.0])), [0xff40_4040, 0xff80_8080]);
    }
    #[test]
    fn stretching_keeps_the_picture() {
        let img = Bitmap { w: 40, h: 30, px: (0..1200u32).map(|i| if i % 40 < 20 { 0xFF20_4060 } else { 0 }).collect(), art: None };
        let b = stretch(&img, 100, 75);
        assert_eq!((b.px[10], b.px[90], b.px.len()), (0xFF20_4060, 0, 7500));
        let big = Bitmap { w: 1280, h: 800, px: vec![0x8010_2030; 1280 * 800], art: None };
        let t = std::time::Instant::now();
        assert_eq!(stretch(&big, 2400, 1500).px[5000], 0x8010_2030);
        eprintln!("stretch took {:?}", t.elapsed());
    }
}
