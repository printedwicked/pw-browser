//! Draw SVG files as plain RGBA, 96 pixels square: `cargo run --example draw -- <out folder> <in.svg>...`
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    for f in &a[1..] {
        let Some(d) = pwb::svg::file(&std::fs::read_to_string(f).unwrap_or_default()) else { println!("cannot read {f}"); continue };
        let t = std::time::Instant::now();
        let b = d.draw(96, 96);
        if t.elapsed().as_millis() > 50 { println!("{f}: {} ms", t.elapsed().as_millis()); }
        let name = f.rsplit('/').next().unwrap_or("x");
        std::fs::write(format!("{}/{name}.rgba", a[0]), b.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect::<Vec<u8>>()).expect("written");
    }
}
