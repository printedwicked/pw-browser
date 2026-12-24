//! CSS gradients: straight, round and conic, with as many colours as the page likes, and box shadows.

use crate::color::Rgba;
use crate::css::split_top;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// From a point, along a direction, for this long.
    Line { from: (f32, f32), dir: (f32, f32), len: f32 },
    Round { at: (f32, f32), r: (f32, f32) },
    /// Around a point, from an angle (in turns).
    Cone { at: (f32, f32), from: f32 },
}

/// A gradient measured out for a box of a certain size.
#[derive(Debug, Clone, PartialEq)]
pub struct Shade {
    way: Way,
    /// Where each colour is, and the colour, already multiplied by its alpha (0 to 255).
    stops: Vec<(f32, [f32; 4])>,
    again: bool,
    /// The box it was measured for.
    pub size: (f32, f32),
    /// One tile: where it starts, how large it is, and whether it repeats across and down.
    pub tile: Option<([f32; 4], bool, bool)>,
}

/// `50deg`, `0.5turn` and so on, in turns.
fn turns(v: &str) -> Option<f32> {
    let v = v.trim();
    if v == "0" { return Some(0.0); }
    [("grad", 1.0 / 400.0), ("deg", 1.0 / 360.0), ("turn", 1.0), ("rad", 1.0 / std::f32::consts::TAU)].iter().find_map(|(u, k)| v.strip_suffix(u)?.trim().parse::<f32>().ok().map(|n| n * k))
}

/// `at` a place: along each side.
fn place(v: &str, w: f32, h: f32, len: &dyn Fn(&str, f32) -> Option<f32>) -> (f32, f32) {
    let parts = split_top(v, ' ');
    let one = |p: &str, full: f32| match p { "left" | "top" => 0.0, "right" | "bottom" => full, "center" => full / 2.0, p => len(p, full).unwrap_or(full / 2.0) };
    match parts.iter().map(String::as_str).filter(|p| !p.is_empty()).collect::<Vec<_>>()[..] {
        [a] if matches!(a, "top" | "bottom") => (w / 2.0, one(a, h)),
        [a] => (one(a, w), h / 2.0),
        [a, b] if matches!(a, "top" | "bottom") || matches!(b, "left" | "right") => (one(b, w), one(a, h)),
        [a, b] => (one(a, w), one(b, h)),
        [a, x, b, y] => {
            let side = |k: &str, v: &str, full: f32| { let v = len(v, full).unwrap_or(0.0); if matches!(k, "right" | "bottom") { full - v } else { v } };
            if matches!(a, "top" | "bottom") { (side(b, y, w), side(a, x, h)) } else { (side(a, x, w), side(b, y, h)) }
        }
        _ => (w / 2.0, h / 2.0),
    }
}

impl Shade {
    /// Read `linear-gradient(…)` and its kin for a box `w` by `h`. `len` measures a length against a full side; `paint` reads a colour.
    pub fn read(v: &str, w: f32, h: f32, len: &dyn Fn(&str, f32) -> Option<f32>, paint: &dyn Fn(&str) -> Option<Rgba>) -> Option<Shade> {
        let (name, args) = v.trim().strip_suffix(')')?.split_once('(')?;
        let name = name.trim().trim_start_matches("-webkit-").trim_start_matches("-moz-");
        let again = name.starts_with("repeating-");
        let kind = name.trim_start_matches("repeating-");
        let mut parts = split_top(args, ',');
        let first = parts.first()?.trim().to_string();
        // `in oklab`, `in hsl longer hue`: how to mix; plain mixing is close enough.
        let head = format!(" {first}");
        let head = head.split(" in ").next().unwrap_or("").trim().to_string();
        let told = paint(split_top(&first, ' ').first().map_or("", String::as_str)).is_none();
        if told { parts.remove(0); }
        let head = if told { head } else { String::new() };
        let (shape, at) = match head.strip_prefix("at ") { Some(a) => ("", Some(a)), None => head.split_once(" at ").map_or((head.as_str(), None), |(s, a)| (s, Some(a))) };
        let at = at.map_or((w / 2.0, h / 2.0), |a| place(a, w, h, len));
        let (way, full) = match kind {
            "linear-gradient" => {
                let old = v.trim().starts_with('-') && !head.starts_with("to ");
                let a = if let Some(to) = head.strip_prefix("to ").or(if old && !head.is_empty() && turns(&head).is_none() { Some(head.as_str()) } else { None }) {
                    let has = |k| to.split_whitespace().any(|p| p == k);
                    let (x, y) = (has("right") as i32 - has("left") as i32, has("bottom") as i32 - has("top") as i32);
                    // Into a corner, the middle colour runs through the other two.
                    let (dx, dy) = if x != 0 && y != 0 { (x as f32 * h, y as f32 * w) } else { (x as f32, y as f32) };
                    let a = dx.atan2(-dy);
                    if old { a + std::f32::consts::PI } else { a }
                } else {
                    turns(&head).map_or(std::f32::consts::PI, |t| t * std::f32::consts::TAU)
                };
                let dir = (a.sin(), -a.cos());
                let l = (w * dir.0).abs() + (h * dir.1).abs();
                (Way::Line { from: (w / 2.0 - dir.0 * l / 2.0, h / 2.0 - dir.1 * l / 2.0), dir, len: l.max(0.01) }, l)
            }
            "radial-gradient" => {
                let circle = shape.split_whitespace().any(|s| s == "circle");
                let sizes: Vec<String> = split_top(shape, ' ').into_iter().filter(|s| len(s, 1.0).is_some()).collect();
                let (dx, dy) = ((at.0.abs(), (w - at.0).abs()), (at.1.abs(), (h - at.1).abs()));
                let near = shape.contains("closest");
                let pick = |d: (f32, f32)| if near { d.0.min(d.1) } else { d.0.max(d.1) };
                let r = match sizes.len() {
                    1 => { let r = len(&sizes[0], w)?; (r, r) }
                    2 => (len(&sizes[0], w)?, len(&sizes[1], h)?),
                    _ => {
                        let (x, y) = (pick(dx), pick(dy));
                        let side = shape.contains("side");
                        if circle {
                            let r = if side { if near { x.min(y) } else { x.max(y) } } else { x.hypot(y) };
                            (r, r)
                        } else if side { (x, y) } else { (x * std::f32::consts::SQRT_2, y * std::f32::consts::SQRT_2) }
                    }
                };
                (Way::Round { at, r: (r.0.max(0.01), r.1.max(0.01)) }, r.0)
            }
            "conic-gradient" => (Way::Cone { at, from: shape.strip_prefix("from ").and_then(turns).unwrap_or(0.0) }, 1.0),
            _ => return None,
        };
        let cone = matches!(way, Way::Cone { .. });
        let spot = |v: &str| if cone { v.strip_suffix('%').and_then(|p| p.parse::<f32>().ok()).map(|p| p / 100.0).or_else(|| turns(v)) } else { len(v, full).map(|x| x / full.max(0.01)) };
        let mut stops: Vec<(Option<f32>, Option<Rgba>)> = vec![];
        for p in &parts {
            let words: Vec<String> = split_top(p, ' ').into_iter().filter(|s| !s.is_empty()).collect();
            let c = words.iter().find_map(|x| paint(x));
            let at: Vec<f32> = words.iter().filter(|x| paint(x).is_none()).filter_map(|x| spot(x)).collect();
            match (c, at.is_empty()) {
                (Some(_), true) => stops.push((None, c)),
                (Some(_), false) => stops.extend(at.iter().map(|a| (Some(*a), c))),
                // A place alone is where the two either side are half mixed.
                (None, false) => stops.push((Some(at[0]), None)),
                _ => return None,
            }
        }
        if stops.is_empty() || stops[0].1.is_none() || stops[stops.len() - 1].1.is_none() || stops.len() > 200 { return None; }
        let n = stops.len();
        stops[0].0 = stops[0].0.or(Some(0.0));
        stops[n - 1].0 = stops[n - 1].0.or(Some(1.0));
        let mut most = f32::MIN;
        for s in &mut stops {
            if let Some(a) = &mut s.0 { *a = a.max(most); most = *a; }
        }
        let mut i = 0;
        while i < n {
            if stops[i].0.is_some() { i += 1; continue; }
            let end = (i..n).find(|&k| stops[k].0.is_some())?;
            let (a, b) = (stops[i - 1].0?, stops[end].0?);
            for k in i..end { stops[k].0 = Some(a + (b - a) * (k + 1 - i) as f32 / (end + 1 - i) as f32); }
            i = end;
        }
        let pre = |c: Rgba| { let a = c.3 as f32 / 255.0; [c.0 as f32 * a, c.1 as f32 * a, c.2 as f32 * a, c.3 as f32] };
        let mut out: Vec<(f32, [f32; 4])> = vec![];
        for i in 0..n {
            let c = match stops[i].1 {
                Some(c) => pre(c),
                None => { let (a, b) = (out.last()?.1, pre(stops[i + 1].1?)); std::array::from_fn(|k| (a[k] + b[k]) / 2.0) }
            };
            out.push((stops[i].0?, c));
        }
        Some(Shade { way, stops: out, again, size: (w, h), tile: None })
    }

    fn mix(&self, t: f32) -> [f32; 4] {
        let s = &self.stops;
        let (a, b) = (s[0].0, s[s.len() - 1].0);
        let t = if self.again && b - a > 1e-5 { a + (t - a).rem_euclid(b - a) } else { t };
        let i = s.partition_point(|p| p.0 <= t);
        if i == 0 { return s[0].1; }
        if i == s.len() { return s[i - 1].1; }
        let (p, q) = (&s[i - 1], &s[i]);
        let k = (t - p.0) / (q.0 - p.0).max(1e-6);
        std::array::from_fn(|n| p.1[n] + (q.1[n] - p.1[n]) * k)
    }

    /// How far along the colours a spot in the box is.
    fn along(&self, x: f32, y: f32) -> f32 {
        match self.way {
            Way::Line { from, dir, len } => ((x - from.0) * dir.0 + (y - from.1) * dir.1) / len,
            Way::Round { at, r } => ((x - at.0) / r.0).hypot((y - at.1) / r.1),
            Way::Cone { at, from } => ((x - at.0).atan2(at.1 - y) / std::f32::consts::TAU - from).rem_euclid(1.0),
        }
    }

    /// The colour at a spot in the box, not multiplied.
    pub fn at(&self, x: f32, y: f32) -> Rgba {
        let c = self.mix(self.along(x, y));
        let a = c[3].max(0.01) / 255.0;
        Rgba((c[0] / a).round() as u8, (c[1] / a).round() as u8, (c[2] / a).round() as u8, c[3].round() as u8)
    }

    /// Something that gives the finished pixel for a spot in the box, quickly. `k` is how solid the whole is.
    pub fn pen(&self, k: f32) -> impl Fn(f32, f32) -> u32 + '_ {
        const N: usize = 1024;
        let (a, b) = (self.stops[0].0, self.stops[self.stops.len() - 1].0);
        // Repeating colours are worked out once around; others from the first to the last.
        let wide = (b - a).max(1e-5);
        let pack = move |c: [f32; 4]| { let f = |v: f32| (v * k + 0.5) as u32; f(c[3]) << 24 | f(c[0]) << 16 | f(c[1]) << 8 | f(c[2]) };
        let table: Vec<u32> = (0..=N).map(|i| pack(self.mix(if i == N && self.again { b - wide * 1e-4 } else { a + wide * i as f32 / N as f32 }))).collect();
        let (before, after) = (pack(self.stops[0].1), pack(self.stops[self.stops.len() - 1].1));
        move |mut x, mut y| {
            if let Some(([ox, oy, w, h], rx, ry)) = self.tile {
                (x, y) = (x - ox, y - oy);
                if !rx && !(0.0..w).contains(&x) || !ry && !(0.0..h).contains(&y) { return 0; }
                (x, y) = (x.rem_euclid(w), y.rem_euclid(h));
            }
            let t = (self.along(x, y) - a) / wide;
            let t = if self.again { t.rem_euclid(1.0) } else if t < 0.0 { return before } else if t >= 1.0 { return after } else { t };
            table[(t * N as f32) as usize]
        }
    }
}

/// One `box-shadow`: how far it's moved, how soft, how much larger, its colour, and whether it falls inside the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow { pub x: f32, pub y: f32, pub blur: f32, pub spread: f32, pub color: Rgba, pub inside: bool,
    /// Seen under the box as well.
    pub whole: bool }

pub fn shadows(v: &str, len: &dyn Fn(&str) -> Option<f32>, own: Rgba, paint: &dyn Fn(&str) -> Option<Rgba>) -> Vec<Shadow> {
    if matches!(v, "" | "none") { return vec![]; }
    split_top(v, ',').iter().take(20).filter_map(|one| {
        let (mut n, mut color, mut inside) = (vec![], own, false);
        for w in split_top(one, ' ').iter().filter(|w| !w.is_empty()) {
            if w == "inset" { inside = true } else if let Some(l) = len(w) { n.push(l) } else if let Some(c) = paint(w) { color = c }
        }
        (n.len() >= 2 && color.3 > 0).then(|| Shadow { x: n[0], y: n[1], blur: n.get(2).map_or(0.0, |b| b.clamp(0.0, 300.0)), spread: n.get(3).copied().unwrap_or(0.0), color, inside, whole: false })
    }).filter(|s| s.x != 0.0 || s.y != 0.0 || s.blur != 0.0 || s.spread != 0.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(v: &str) -> Shade {
        let len = |v: &str, full: f32| if v == "0" { Some(0.0) } else { v.strip_suffix("px").and_then(|x| x.parse().ok()).or_else(|| v.strip_suffix('%').and_then(|x| x.parse::<f32>().ok()).map(|x| x * full / 100.0)) };
        Shade::read(v, 200.0, 100.0, &len, &crate::color::parse).unwrap()
    }
    #[test]
    fn gradients_run_as_told() {
        let g = read("linear-gradient(to right, red, lime 50%, blue)");
        assert_eq!((g.at(0.0, 9.0), g.at(100.0, 50.0), g.at(200.0, 0.0)), (Rgba(255, 0, 0, 255), Rgba(0, 255, 0, 255), Rgba(0, 0, 255, 255)));
        assert_eq!(read("linear-gradient(red, blue)").at(7.0, 0.0), Rgba(255, 0, 0, 255));
        assert_eq!(read("-webkit-linear-gradient(top, red, blue)").at(7.0, 0.0), Rgba(255, 0, 0, 255));
        // Into a corner: the other two corners are half way.
        let g = read("linear-gradient(to top right in oklab, #000, #fff)");
        assert!((g.at(0.0, 0.0).0 as i32 - 128).abs() < 3 && (g.at(200.0, 100.0).0 as i32 - 128).abs() < 3, "{g:?}");
        let g = read("radial-gradient(circle at 25% 50%, red 10px, transparent 20px)");
        assert_eq!((g.at(50.0, 55.0), g.at(80.0, 50.0).3), (Rgba(255, 0, 0, 255), 0));
        let g = read("repeating-linear-gradient(90deg, red 0 10px, blue 10px 20px)");
        assert_eq!((g.at(45.0, 0.0), g.at(55.0, 0.0)), (Rgba(255, 0, 0, 255), Rgba(0, 0, 255, 255)));
        assert_eq!(g.pen(1.0)(45.0, 0.0), 0xffff_0000);
        let g = read("conic-gradient(red 25%, blue 0)");
        assert_eq!((g.at(150.0, 10.0), g.at(10.0, 10.0)), (Rgba(255, 0, 0, 255), Rgba(0, 0, 255, 255)));
        let len = |v: &str, _: f32| v.strip_suffix("px").and_then(|x| x.parse().ok());
        for bad in ["linear-gradient()", "linear-gradient(,)", "linear-gradient(10px)", "radial-gradient(red,)", "url(x)", "linear-gradient(red,30px)"] { let _ = Shade::read(bad, 10.0, 0.0, &len, &crate::color::parse); }
    }
    #[test]
    fn shadows_are_read() {
        let len = |v: &str| if v == "0" { Some(0.0) } else { v.strip_suffix("px").and_then(|x| x.parse().ok()) };
        let s = shadows("0 1px 3px 0 rgba(0,0,0,.5), inset 0 0 0 1px red, 0 0 #0000", &len, Rgba(9, 9, 9, 255), &crate::color::parse);
        assert_eq!((s.len(), s[0].blur, s[0].color.3, s[1].inside, s[1].spread), (2, 3.0, 128, true, 1.0));
    }
}
