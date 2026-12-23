//! The shop's blanks, read from its own maker pages, and a quick picture of some art engraved on one.

use crate::json::Json;
use crate::raster::Bitmap;
use crate::{html, raster};

#[derive(Clone, Debug, PartialEq)]
pub struct Blank {
    pub label: String,
    /// Where it's ordered.
    pub maker: String,
    pub kind: String,
    /// Corner radius or hole radius in mm, or the superellipse's power.
    pub r: f32,
    pub w: f32,
    pub h: f32,
    pub seam: f32,
}

/// The blanks a maker page offers, and the other makers it knows of. Whatever is added in the shop shows up here.
pub fn read(page: &str, address: &str) -> (Vec<Blank>, Vec<String>) {
    let d = html::parse_document(page);
    let Some(j) = d.descendants(crate::dom::Dom::ROOT).into_iter().find_map(|n| d.attr(n, "data-config")).and_then(Json::read) else { return (vec![], vec![]) };
    let mut out = vec![];
    for (_, s) in j.get("shapes").map_or(&[][..], Json::pairs) {
        let Some(form) = s.get("form") else { continue };
        // The largest size stands for the blank.
        let size = s.get("sizes").map_or(&[][..], Json::pairs).iter().filter_map(|(_, z)| Some((z.num("w")?, z.num("h")?))).max_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)));
        let Some((w, h)) = size.filter(|z| z.0 > 0.0 && z.1 > 0.0) else { continue };
        out.push(Blank { label: s.str("label").into(), maker: address.into(), kind: form.str("kind").into(), r: form.num("r").or(form.num("n")).or(form.num("holeR")).unwrap_or(0.0), w, h, seam: form.num("seam").unwrap_or(0.0) });
    }
    (out, j.get("apps").map_or(&[][..], Json::pairs).iter().map(|a| a.1.str("base").to_string()).collect())
}

impl Blank {
    /// How far inside the edge a point is, in mm; negative is outside.
    fn inside(&self, x: f32, y: f32) -> f32 {
        let (hw, hh) = (self.w / 2.0, self.h / 2.0);
        let (x, y) = (x - hw, y - hh);
        let round = |r: f32| {
            let r = r.min(hw).min(hh);
            let (qx, qy) = (x.abs() - hw + r, y.abs() - hh + r);
            r - (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0))
        };
        let power = |n: f32| (1.0 - ((x / hw).abs().powf(n) + (y / hh).abs().powf(n)).powf(1.0 / n)) * hw.min(hh);
        match self.kind.as_str() {
            "circle" => power(2.0),
            "superellipse" => power(self.r.max(1.0)),
            "tag" => {
                let hole = (x.hypot(y + hh - self.r * 2.6)) - self.r;
                round(hw * 0.8).min(hole)
            }
            "coffin" => {
                // Widest at the shoulders, a little over a quarter of the way down.
                let t = (y + hh) / self.h;
                let half = if t < 0.28 { hw * (0.55 + 0.45 * t / 0.28) } else { hw * (1.0 - 0.45 * (t - 0.28) / 0.72) };
                (half - x.abs()).min(hh - y.abs())
            }
            _ => round(self.r),
        }
    }

    /// The art, cropped to fill the blank, darkened into brass. `size` is the long side in pixels.
    pub fn mock(&self, art: &Bitmap, size: usize) -> Bitmap {
        let s = size as f32 / self.w.max(self.h);
        let (w, h) = ((self.w * s) as usize + 24, (self.h * s) as usize + 24);
        let k = ((self.w * s) / art.w as f32).max(self.h * s / art.h as f32);
        let art = raster::scale(art, ((art.w as f32 * k) as usize).max(1), ((art.h as f32 * k) as usize).max(1));
        let light = |x: i32, y: i32| {
            let p = art.px[y.clamp(0, art.h as i32 - 1) as usize * art.w + x.clamp(0, art.w as i32 - 1) as usize];
            let a = (p >> 24) as f32 / 255.0;
            // Clear parts of a picture count as bare metal.
            ((p >> 16 & 255) as f32 * 0.3 + (p >> 8 & 255) as f32 * 0.59 + (p & 255) as f32 * 0.11) / 255.0 + 1.0 - a
        };
        let (ox, oy) = ((art.w as i32 - w as i32) / 2, (art.h as i32 - h as i32) / 2);
        let mut px = vec![0u32; w * h];
        for (i, out) in px.iter_mut().enumerate() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let (mx, my) = ((x as f32 - 11.5) / s, (y as f32 - 11.5) / s);
            let d = self.inside(mx, my) * s;
            let cover = (d + 0.5).clamp(0.0, 1.0);
            if cover == 0.0 {
                continue;
            }
            let (ax, ay) = (x + ox, y + oy);
            // Cut deeper where the art is dark, lit from the top left.
            let l = light(ax, ay);
            let slope = light(ax + 1, ay + 1) - light(ax - 1, ay - 1);
            let mut v = 0.30 + 0.70 * l - slope * 0.35;
            let rim = (d / (1.6 * s)).min(1.0);
            v = v * rim + (1.05 - 0.25 * (mx / self.w + my / self.h)) * (1.0 - rim);
            if self.seam > 0.0 && ((my / self.h - self.seam) * self.h * s).abs() < 1.2 {
                v *= 0.35;
            }
            v *= 1.08 - 0.22 * (mx / self.w + my / self.h) / 2.0;
            let c = |b: f32| ((b * v).clamp(0.0, 255.0) * cover) as u32;
            *out = ((cover * 255.0) as u32) << 24 | c(226.0) << 16 | c(186.0) << 8 | c(104.0);
        }
        Bitmap { w, h, px, art: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blanks_come_from_the_page() {
        let page = r#"<main data-config='{"apps":{"coin":{"base":"/custom/coin/"}},"shapes":{"coin":{"label":"Round coin","form":{"kind":"circle"},"sizes":{"30":{"w":30,"h":30},"42":{"w":42,"h":42}}},"tag":{"label":"Dog tag","form":{"kind":"tag","holeR":1.75},"sizes":{"l":{"w":29,"h":51}}}}}'></main>"#;
        let (b, m) = read(page, "https://x/");
        assert_eq!((b.len(), b[0].label.as_str(), b[0].w, b[1].r, m[0].as_str()), (2, "Round coin", 42.0, 1.75, "/custom/coin/"));
        let art = Bitmap { w: 4, h: 2, px: vec![0xFF808080; 8], art: None };
        let p = b[0].mock(&art, 200);
        assert!(p.px[0] == 0 && p.px[p.w * (p.h / 2) + p.w / 2] >> 24 == 255);
        for kind in ["coffin", "superellipse", "roundrect", "new-thing", "tag"] {
            let b = Blank { kind: kind.into(), r: 3.0, ..b[1].clone() };
            assert!(b.inside(b.w / 2.0, b.h / 2.0) > 0.0 && b.inside(-2.0, 5.0) < 0.0, "{kind}");
        }
    }
}
