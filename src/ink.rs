//! Quick smooth lines, dots and boxes straight onto a picture, for things that move thirty times a second. The page's own
//! canvas (`canvas.rs`) is exact and slower.

pub type C = (u8, u8, u8);

pub struct Ink<'a> {
    pub w: i32,
    pub h: i32,
    pub px: &'a mut [u32],
    /// Left, top, right, bottom.
    pub clip: (i32, i32, i32, i32),
    /// Add light instead of covering what is there.
    pub glow: bool,
}

impl<'a> Ink<'a> {
    pub fn new(px: &'a mut [u32], w: i32, h: i32) -> Ink<'a> {
        assert!(px.len() >= (w.max(0) * h.max(0)) as usize);
        Ink { w, h, px, clip: (0, 0, w, h), glow: false }
    }

    /// Keep drawing inside this part of the picture.
    pub fn within(mut self, x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        self.clip = (x0.clamp(0, self.w), y0.clamp(0, self.h), x1.clamp(0, self.w), y1.clamp(0, self.h));
        self
    }

    #[inline]
    fn put(&mut self, x: i32, y: i32, c: C, a: f32) {
        if x < self.clip.0 || y < self.clip.1 || x >= self.clip.2 || y >= self.clip.3 || a <= 0.004 {
            return;
        }
        let p = &mut self.px[(y * self.w + x) as usize];
        let k = (a.min(1.0) * 256.0) as u32;
        let glow = self.glow;
        let f = |s: u32, v: u8| {
            let d = *p >> s & 255;
            (if glow { (d + (v as u32 * k >> 8)).min(255) } else { (d * (256 - k) + v as u32 * k) >> 8 }) << s
        };
        *p = 0xFF00_0000 | f(16, c.0) | f(8, c.1) | f(0, c.2);
    }

    pub fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, c: C, a: f32) {
        let (x0, y0, x1, y1) = ((x.round() as i32).max(self.clip.0), (y.round() as i32).max(self.clip.1), ((x + w).round() as i32).min(self.clip.2), ((y + h).round() as i32).min(self.clip.3));
        for py in y0..y1 {
            for px in x0..x1 {
                self.put(px, py, c, a);
            }
        }
    }

    /// A line with round ends.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: C, alpha: f32) {
        self.part(a, b, width, c, alpha, true);
    }

    /// Lines end to end. Each pixel belongs to one of them, so see-through ones don't show beads where they meet.
    pub fn path(&mut self, p: &[(f32, f32)], width: f32, c: C, alpha: f32) {
        for w in p.windows(2) {
            self.part(w[0], w[1], width, c, alpha, false);
        }
    }

    fn part(&mut self, a: (f32, f32), b: (f32, f32), width: f32, c: C, alpha: f32, round: bool) {
        // Thinner than a pixel is drawn a pixel wide and fainter.
        let (r, alpha) = if width < 1.0 { (0.5, alpha * width) } else { (width / 2.0, alpha) };
        if ![a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()) {
            return;
        }
        let m = r + 1.0;
        let (l, t, rt, bt) = (self.clip.0 as f32 - m, self.clip.1 as f32 - m, self.clip.2 as f32 + m, self.clip.3 as f32 + m);
        if a.0.max(b.0) < l || a.0.min(b.0) > rt || a.1.max(b.1) < t || a.1.min(b.1) > bt {
            return;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        let len = len2.sqrt();
        // Walk the longer way, touching only pixels near the line.
        let tall = dy.abs() > dx.abs();
        let (s0, s1, lo, hi) = if tall { (a.1.min(b.1), a.1.max(b.1), t, bt) } else { (a.0.min(b.0), a.0.max(b.0), l, rt) };
        let reach = m * len / if tall { dy.abs() } else { dx.abs() }.max(len * 0.7);
        for s in (s0 - m).max(lo).floor() as i32..=(s1 + m).min(hi).ceil() as i32 {
            let at = s as f32 + 0.5;
            let u = (if tall { (at - a.1) / dy } else { (at - a.0) / if dx == 0.0 { 1e-6 } else { dx } }).clamp(0.0, 1.0);
            let mid = if tall { a.0 + dx * u } else { a.1 + dy * u };
            for o in (mid - reach - 0.5).floor() as i32..=(mid + reach).ceil() as i32 {
                let (px, py) = if tall { (o as f32 + 0.5, at) } else { (at, o as f32 + 0.5) };
                let n = ((px - a.0) * dx + (py - a.1) * dy) / len2;
                if !round && !(0.0..1.0).contains(&n) {
                    continue;
                }
                let n = n.clamp(0.0, 1.0);
                let d = (px - a.0 - dx * n).hypot(py - a.1 - dy * n);
                let cover = (r + 0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    if tall { self.put(o, s, c, cover * alpha) } else { self.put(s, o, c, cover * alpha) }
                }
            }
        }
    }

    pub fn dot(&mut self, at: (f32, f32), r: f32, c: C, a: f32) {
        if !at.0.is_finite() || !at.1.is_finite() || r > 4000.0 {
            return;
        }
        let y0 = ((at.1 - r - 1.0) as i32).max(self.clip.1);
        let x0 = ((at.0 - r - 1.0) as i32).max(self.clip.0);
        for y in y0..=((at.1 + r + 1.0) as i32).min(self.clip.3 - 1) {
            for x in x0..=((at.0 + r + 1.0) as i32).min(self.clip.2 - 1) {
                let d = (x as f32 + 0.5 - at.0).hypot(y as f32 + 0.5 - at.1);
                self.put(x, y, c, (r + 0.5 - d).clamp(0.0, 1.0) * a);
            }
        }
    }

    pub fn curve(&mut self, a: (f32, f32), m: (f32, f32), b: (f32, f32), width: f32, c: C, alpha: f32) {
        let n = (((m.0 - a.0).hypot(m.1 - a.1) + (b.0 - m.0).hypot(b.1 - m.1)) / 14.0).clamp(4.0, 28.0) as usize;
        let p: Vec<_> = (0..=n).map(|i| on_curve(a, m, b, i as f32 / n as f32)).collect();
        self.path(&p, width, c, alpha);
    }

    pub fn ring(&mut self, at: (f32, f32), r: f32, from: f32, turn: f32, width: f32, c: C, a: f32) {
        let n = (r * turn.abs() / 4.0).clamp(4.0, 60.0) as usize;
        let p = |i: usize| { let t = from + turn * i as f32 / n as f32; (at.0 + r * t.cos(), at.1 + r * t.sin()) };
        self.path(&(0..=n).map(p).collect::<Vec<_>>(), width, c, a);
    }
}

pub fn on_curve(a: (f32, f32), m: (f32, f32), b: (f32, f32), u: f32) -> (f32, f32) {
    let v = 1.0 - u;
    (v * v * a.0 + 2.0 * v * u * m.0 + u * u * b.0, v * v * a.1 + 2.0 * v * u * m.1 + u * u * b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_land_where_they_should_and_stay_inside() {
        let mut px = vec![0xFF00_0000u32; 20 * 20];
        let mut i = Ink::new(&mut px, 20, 20).within(0, 5, 20, 20);
        i.line((-50.0, 10.5), (70.0, 10.5), 1.0, (255, 0, 0), 1.0);
        i.line((10.5, -9.0), (10.5, 90.0), 3.0, (0, 255, 0), 1.0);
        i.line((f32::NAN, 0.0), (3.0, 3.0), 2.0, (9, 9, 9), 1.0);
        i.line((4.0, 4.0), (4.0, 4.0), 4.0, (0, 0, 255), 1.0);
        i.dot((-3.0, -3.0), 90.0, (0, 0, 0), 0.0);
        let at = |x: usize, y: usize| px[y * 20 + x] & 0xFF_FFFF;
        assert!(at(2, 10) >> 16 > 250 && at(2, 12) == 0 && at(10, 15) >> 8 & 255 > 250 && at(9, 15) >> 8 & 255 > 250 && at(13, 15) == 0);
        assert!(px[..100].iter().all(|p| *p == 0xFF00_0000), "nothing above the clip");
    }

    #[test]
    fn slanted_lines_have_no_gaps() {
        for k in 0..40 {
            let t = k as f32 * 0.157;
            let mut px = vec![0u32; 200 * 200];
            Ink::new(&mut px, 200, 200).line((100.0, 100.0), (100.0 + 80.0 * t.cos(), 100.0 + 80.0 * t.sin()), 2.0, (255, 255, 255), 1.0);
            for s in 0..80 {
                let (x, y) = (100.0 + s as f32 * t.cos(), 100.0 + s as f32 * t.sin());
                assert!(px[y as usize * 200 + x as usize] & 255 > 60, "gap at {s} of {t}");
            }
        }
    }
}
