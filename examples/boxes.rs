//! Print where every element with an id lands, to compare with another browser: `cargo run --example boxes -- <page.html>`
//! A picture called 400x200.png is that size.
use pwb::layout::{layout, Font, Metrics};
use pwb::{css::Viewport, html, style};

struct M;
impl Metrics for M {
    fn width(&mut self, t: &str, f: &Font) -> f32 { t.chars().count() as f32 * f.size10 as f32 / 20.0 }
    fn vertical(&mut self, f: &Font) -> (f32, f32) { let s = f.size10 as f32 / 10.0; (s * 0.9, s * 0.25) }
    fn image(&self, s: &str) -> Option<(f32, f32)> {
        let (w, h) = s.rsplit('/').next()?.split('.').next()?.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    }
}

fn main() {
    let text = std::fs::read_to_string(std::env::args().nth(1).expect("a page")).expect("readable");
    let dom = html::parse_document(&text);
    let vp = Viewport { width: 1000.0, height: 800.0 };
    let st = style::compute(&dom, &style::inline_sheets(&dom), vp);
    let p = layout(&dom, &st, vp, &mut M);
    for b in &p.boxes {
        if let Some(id) = dom.attr(b.0, "id") {
            println!("{id} {:.0} {:.0} {:.0} {:.0}", b.1.w, b.1.h, b.1.x, b.1.y);
        }
    }
}
