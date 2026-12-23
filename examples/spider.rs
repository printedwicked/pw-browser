//! Picture the crawler without a window: `cargo run --release --example spider -- <out folder>`
//! Two PNGs: the brain with a made-up shelf, and the spider part way through a page of plain boxes.
use pwb::brain::{shelve, Brain, Part};
use pwb::crawl::{Walk, Word};
use pwb::ink::Ink;
use pwb::layout::Rect;
use pwb::memory::Entry;

fn save(path: &str, px: &[u32], w: usize, h: usize) {
    let rgba: Vec<u8> = px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
    std::fs::write(path, pwb::web::png(&rgba, w, h)).expect("write");
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or(".".into());
    let about = ["brass spindle coolant cutter feed vise", "laser depth relief focus engraving greyscale", "antenna coax dipole repeater tuning radio", "layout parser cascade engine render script"];
    let all: Vec<Entry> = (0..90).map(|i| Entry { url: format!("https://{}.com/p{i}", ["printedwicked", "wikipedia", "hackaday", "rust-lang", "lightburn", "qrz"][i % 6]), title: format!("Page {i}"), words: about[i % 4].into(), kept: i % 5 == 0, last: i as u64, ..Entry::default() }).collect();
    let mut b = Brain::default();
    b.load(&shelve(&all, &|u| u.contains("printedwicked")));
    let here = b.add("https://hackaday.com/new", "New page", Part::Walked);
    let s = b.site("https://hackaday.com/new");
    b.tie(here, s, false);
    for i in 0..24 {
        let n = b.add(&format!("https://hackaday.com/a{i}"), "", if i < 9 { Part::Walked } else { Part::Ahead });
        b.tie(here, n, false);
    }
    b.tie(here, 3, true);
    (b.here, b.turning) = (Some(here), false);
    b.warm(here);
    let (w, h) = (860usize, 1000usize);
    let mut px = vec![0xFF0F_0D0Bu32; w * h];
    b.draw(&mut Ink::new(&mut px, w as i32, h as i32), 0.0, 2.0, false, None);
    save(&format!("{out}/brain.png"), &px, w, h);

    let text = "Cutting brass needs sharp cutters and steady coolant because heat builds quickly #596 and the spindle stalled twice with an error before version v2.4.1 fixed the feed table which now covers engraving brass lighters";
    let words: Vec<Word> = text.split(' ').enumerate().map(|(i, t)| Word { text: t.into(), bare: t.to_lowercase(), r: Rect::new(30.0 + (i % 6) as f32 * 95.0, 40.0 + (i / 6) as f32 * 42.0, 84.0, 22.0) }).collect();
    let mut k = Walk::default();
    k.arrive("https://hackaday.com/new", words.clone(), &[]);
    for _ in 0..230 {
        k.step(1.0 / 30.0, (0.0, 320.0), 320.0, 620.0);
    }
    for (name, paper) in [("light", 0xFFFF_FFFFu32), ("dark", 0xFF14_110E)] {
        let (w, h) = (1240usize, 640usize);
        let mut px = vec![paper; w * h];
        let mut ink = Ink::new(&mut px, w as i32, h as i32);
        for t in &words {
            ink.fill(t.r.x * 2.0, t.r.y * 2.0 + 12.0, t.r.w * 2.0, 18.0, (128, 128, 128), 0.5);
        }
        k.draw(&mut ink, 2.0, (0.0, 0.0), 2.0);
        save(&format!("{out}/spider-{name}.png"), &px, w, h);
    }
}
