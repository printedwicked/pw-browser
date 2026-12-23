//! Open a Brotli file: `cargo run --example unbr -- <in.br> <out>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).expect("a file");
    let t = std::time::Instant::now();
    match pwb::brotli::open(&b, 1 << 28) {
        Some(o) => { eprintln!("{} ms", t.elapsed().as_millis()); std::fs::write(&a[2], o).expect("written") }
        None => { eprintln!("damaged"); std::process::exit(1) }
    }
}
