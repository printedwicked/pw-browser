//! CSS lengths -> pixels: every unit, `%`, `calc()`, `min()`, `max()` and `clamp()`.

use crate::css::Viewport;

thread_local!(static ROOT: std::cell::Cell<f32> = const { std::cell::Cell::new(16.0) });
/// The text size of the page's outermost element, which `rem` counts in.
pub fn root_px() -> f32 {
    ROOT.with(|r| r.get())
}
pub fn set_root_px(px: f32) -> f32 {
    ROOT.with(|r| r.replace(px))
}

/// None for `auto`, keywords, and a percentage with nothing to be a percentage of.
pub fn resolve(value: &str, font: f32, base: Option<f32>, vp: Viewport) -> Option<f32> {
    let v = value.trim();
    if v.is_empty() || v == "auto" || v == "none" || v == "normal" {
        return None;
    }
    let mut p = Parser { b: v.as_bytes(), i: 0, font, base, vp, depth: 0 };
    let n = p.sum()?;
    p.space();
    (p.i == p.b.len() && !n.is_nan()).then(|| n.clamp(-1e7, 1e7))
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    font: f32,
    base: Option<f32>,
    vp: Viewport,
    depth: u32,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.b.get(self.i).map_or(false, u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn sum(&mut self) -> Option<f32> {
        self.depth += 1;
        if self.depth > 40 {
            return None;
        }
        let mut n = self.product()?;
        loop {
            self.space();
            match self.b.get(self.i) {
                Some(b'+') => {
                    self.i += 1;
                    n += self.product()?;
                }
                Some(b'-') => {
                    self.i += 1;
                    n -= self.product()?;
                }
                _ => break,
            }
        }
        self.depth -= 1;
        Some(n)
    }

    fn product(&mut self) -> Option<f32> {
        let mut n = self.value()?;
        loop {
            self.space();
            match self.b.get(self.i) {
                Some(b'*') => {
                    self.i += 1;
                    n *= self.value()?;
                }
                Some(b'/') => {
                    self.i += 1;
                    n /= self.value()?;
                }
                _ => return Some(n),
            }
        }
    }

    fn value(&mut self) -> Option<f32> {
        self.space();
        let start = self.i;
        if self.b.get(self.i) == Some(&b'(') {
            self.i += 1;
            let n = self.sum()?;
            return self.close(n);
        }
        while self.b.get(self.i).map_or(false, |c| c.is_ascii_digit() || *c == b'.' || (self.i == start && (*c == b'-' || *c == b'+'))) {
            self.i += 1;
        }
        // 3.4e38px, for as round as can be.
        if self.i > start && matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            let sign = matches!(self.b.get(self.i + 1), Some(b'+' | b'-')) as usize;
            if self.b.get(self.i + 1 + sign).map_or(false, u8::is_ascii_digit) {
                self.i += 1 + sign;
                while self.b.get(self.i).map_or(false, u8::is_ascii_digit) {
                    self.i += 1;
                }
            }
        }
        let num = std::str::from_utf8(&self.b[start..self.i]).ok()?;
        let word = self.i;
        while self.b.get(self.i).map_or(false, |c| c.is_ascii_alphabetic() || *c == b'%' || (num.is_empty() && *c == b'-')) {
            self.i += 1;
        }
        let unit = std::str::from_utf8(&self.b[word..self.i]).ok()?.to_ascii_lowercase();
        if num.is_empty() || num == "-" {
            if unit.trim_start_matches('-') == "infinity" {
                return Some(if num == "-" || unit.starts_with('-') { -1e30 } else { 1e30 });
            }
            if self.b.get(self.i) != Some(&b'(') {
                return None;
            }
            self.i += 1;
            // round(up, a, b): the way to round comes first, and may be left out.
            let way = ["nearest", "up", "down", "to-zero"].into_iter().find(|w| unit == "round" && self.b[self.i..].trim_ascii_start().starts_with(w.as_bytes()));
            if let Some(w) = way {
                self.space();
                self.i += w.len();
                self.space();
                self.i += (self.b.get(self.i) == Some(&b',')) as usize;
            }
            let mut args = vec![self.sum()?];
            loop {
                self.space();
                if self.b.get(self.i) != Some(&b',') {
                    break;
                }
                self.i += 1;
                args.push(self.sum()?);
            }
            let n = match unit.as_str() {
                "calc" => args[0],
                "min" => args.iter().copied().fold(f32::MAX, f32::min),
                "max" => args.iter().copied().fold(f32::MIN, f32::max),
                "clamp" if args.len() == 3 => args[1].min(args[2]).max(args[0]),
                "round" if args.len() < 3 => {
                    let step = args.get(1).copied().unwrap_or(1.0).abs();
                    let n = args[0] / step;
                    step * match way {
                        Some("up") => n.ceil(),
                        Some("down") => n.floor(),
                        Some("to-zero") => n.trunc(),
                        _ => (n + 0.5).floor(),
                    }
                }
                _ => return None,
            };
            return self.close(if num == "-" { -n } else { n });
        }
        let n: f32 = num.parse().ok()?;
        let (w, h) = (self.vp.width / 100.0, self.vp.height / 100.0);
        Some(match unit.as_str() {
            "" | "px" => n,
            "em" => n * self.font,
            "rem" => n * root_px(),
            "ex" | "ch" => n * self.font * 0.5,
            "%" => n * self.base? / 100.0,
            "vw" | "svw" | "dvw" | "lvw" | "vi" => n * w,
            "vh" | "svh" | "dvh" | "lvh" | "vb" => n * h,
            "vmin" => n * w.min(h),
            "vmax" => n * w.max(h),
            "pt" => n * 96.0 / 72.0,
            "pc" => n * 16.0,
            "in" => n * 96.0,
            "cm" => n * 96.0 / 2.54,
            "mm" => n * 96.0 / 25.4,
            _ => return None,
        })
    }

    fn close(&mut self, n: f32) -> Option<f32> {
        self.space();
        if self.b.get(self.i) != Some(&b')') {
            return None;
        }
        self.i += 1;
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_and_functions() {
        let vp = Viewport { width: 1000.0, height: 500.0 };
        let r = |v: &str| resolve(v, 20.0, Some(200.0), vp);
        assert_eq!(r("1.5em"), Some(30.0));
        assert_eq!(r("50%"), Some(100.0));
        assert_eq!(resolve("50%", 16.0, None, vp), None);
        assert_eq!(r("calc(100% - 2 * 10px)"), Some(180.0));
        assert_eq!(r("clamp(1rem, 5vw, 3rem)"), Some(48.0));
        assert_eq!(r("min(100%, 40rem)"), Some(200.0));
        assert_eq!(r("calc((1px + 2px) * 3)"), Some(9.0));
        assert_eq!((r("round(224px * 1.1, 10px)"), r("round(down, 19px, 10px)"), r("round(1px, 0px)")), (Some(250.0), Some(10.0), None));
        assert_eq!((r("calc(infinity * 1px)"), r("3.40282e38px"), r("2em")), (Some(1e7), Some(1e7), Some(40.0)));
        assert_eq!(r("-5px"), Some(-5.0));
        assert_eq!((r("auto"), r("red"), r("calc(1px")), (None, None, None));
    }
}
