//! Work a variable font out at one weight: `cargo run --example face -- <in.ttf> <weight> <out.ttf>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).expect("a font");
    let t = std::time::Instant::now();
    let f = pwb::font::plain(&b, a[2].parse().expect("a weight"), "Test face").expect("a font this can read");
    eprintln!("{} ms, {} ranges", t.elapsed().as_millis(), pwb::font::covered(&f).len());
    std::fs::write(&a[3], f).expect("written");
}
