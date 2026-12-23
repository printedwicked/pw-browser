//! Pages worth finding again: the ones that were read for a while, and the ones kept on purpose. One small text file
//! each, on this computer, with the page's own words so a page can be found by what it said.

use std::path::Path;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Entry {
    pub url: String,
    pub title: String,
    /// Last visit, in seconds since 1970.
    pub last: u64,
    /// Seconds spent reading, over all visits.
    pub spent: u64,
    /// Kept on purpose: goes in the next digest until it has been in one.
    pub kept: bool,
    pub digested: bool,
    pub note: String,
    pub words: String,
}

const WORDS: usize = 20_000;
const PAGES: usize = 3000;

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn cut(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

impl Entry {
    pub fn id(&self) -> String {
        id(&self.url)
    }
    fn to_text(&self) -> String {
        format!("{}\n{}\n{} {} {} {}\n{}\n\n{}", one_line(&self.url), one_line(&self.title), self.last, self.spent, self.kept as u8, self.digested as u8, one_line(&self.note), cut(&self.words, WORDS))
    }
    fn from_text(t: &str) -> Option<Entry> {
        let mut p = t.splitn(6, '\n');
        let (url, title, nums, note) = (p.next()?, p.next()?, p.next()?, p.next()?);
        p.next()?;
        let n: Vec<u64> = nums.split(' ').filter_map(|x| x.parse().ok()).collect();
        let [last, spent, kept, digested] = n[..] else { return None };
        Some(Entry { url: url.into(), title: title.into(), last, spent, kept: kept == 1, digested: digested == 1, note: note.into(), words: p.next().unwrap_or("").into() })
    }
}

/// A file name for an address (FNV-1a).
pub fn id(url: &str) -> String {
    let u = crate::url::without_fragment(url);
    format!("{:016x}", u.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)))
}

/// Every page, newest visit first.
pub fn all(dir: &Path) -> Vec<Entry> {
    let Ok(d) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<Entry> = d.flatten().filter(|f| f.path().extension().map_or(false, |e| e == "txt")).filter_map(|f| Entry::from_text(&std::fs::read_to_string(f.path()).ok()?)).collect();
    v.sort_by(|a, b| b.last.cmp(&a.last));
    v
}

/// Write a page down, adding to what is already known about it.
pub fn add(dir: &Path, new: Entry) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let file = dir.join(new.id() + ".txt");
    let old = std::fs::read_to_string(&file).ok().and_then(|t| Entry::from_text(&t)).unwrap_or_default();
    let e = Entry {
        spent: old.spent + new.spent,
        digested: if new.kept { false } else { old.digested },
        kept: old.kept || new.kept,
        note: if new.note.is_empty() { old.note } else { new.note.clone() },
        words: if new.words.is_empty() { old.words } else { new.words.clone() },
        ..new
    };
    put(dir, &e)?;
    // Let the oldest unkept pages go.
    let known = all(dir);
    for gone in known.iter().filter(|e| !e.kept).skip(PAGES) {
        forget(dir, &gone.id());
    }
    Ok(())
}

pub fn put(dir: &Path, e: &Entry) -> std::io::Result<()> {
    std::fs::write(dir.join(e.id() + ".txt"), e.to_text())
}

pub fn forget(dir: &Path, id: &str) {
    if id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        let _ = std::fs::remove_file(dir.join(format!("{id}.txt")));
    }
}

/// Words that say nothing about which page is meant.
const SMALL: &str = " a an the that this those these i we you it is was were are be been to of in on at for from with and or my me page pages site website thing one looked look looking at saw read find found show open last week month day yesterday today ago about where what which when some did had have do can could please back get ";

/// The pages that best match what someone remembers, best first.
pub fn search<'a>(pages: &'a [Entry], asked: &str) -> Vec<&'a Entry> {
    let low = asked.to_lowercase();
    let terms: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1 && !SMALL.contains(&format!(" {w} "))).collect();
    if terms.is_empty() {
        return vec![];
    }
    let mut hits: Vec<(f32, &Entry)> = pages
        .iter()
        .filter_map(|p| {
            let (head, note, words) = (format!("{} {}", p.title, p.url).to_lowercase(), p.note.to_lowercase(), p.words.to_lowercase());
            let mut score = 0.0;
            for t in &terms {
                // "suppliers" should find "supplier".
                let t = if t.len() > 4 { t.trim_end_matches('s') } else { t };
                let n = words.matches(t).take(8).count() as f32;
                score += if head.contains(t) { 6.0 } else { 0.0 } + if note.contains(t) { 5.0 } else { 0.0 } + if n > 0.0 { 2.0 + n * 0.25 } else { 0.0 };
            }
            (score > 0.0).then(|| (score + p.kept as u8 as f32 + (p.spent as f32 / 300.0).min(1.0), p))
        })
        .collect();
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = hits.first().map_or(0.0, |h| h.0);
    hits.into_iter().take_while(|h| h.0 > best * 0.3).map(|h| h.1).collect()
}

pub fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} minutes ago", (s + 30) / 60),
        5400..=86_399 => format!("{} hours ago", ((s + 1800) / 3600).max(2)),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}

/// The opening of a page's own words, for when there is nobody to write a summary.
pub fn opening(words: &str) -> String {
    let body: Vec<&str> = words.lines().filter(|l| l.len() > 90 && l.contains(". ") || l.len() > 160).collect();
    let text = one_line(&body.join(" "));
    let mut out = String::new();
    for s in text.split_inclusive(". ") {
        if out.len() + s.len() > 420 && !out.is_empty() {
            break;
        }
        out.push_str(s);
    }
    // Drop link numbers such as [12].
    let mut clean = String::new();
    let mut rest = cut(&out, 600);
    while let Some(i) = rest.find('[') {
        clean.push_str(&rest[..i]);
        match rest[i..].find(']').filter(|e| rest[i + 1..i + e].bytes().all(|b| b.is_ascii_digit())) {
            Some(e) => rest = rest[i + e + 1..].trim_start(),
            None => {
                clean.push('[');
                rest = &rest[i + 1..];
            }
        }
    }
    clean.push_str(rest);
    clean.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, title: &str, words: &str, last: u64) -> Entry {
        Entry { url: url.into(), title: title.into(), words: words.into(), last, spent: 40, ..Entry::default() }
    }

    #[test]
    fn found_by_what_it_said() {
        let p = [page("https://a.com/", "Online Metals", "Brass bar stock, 360 brass", 9), page("https://b.com/", "News", "Weather and more", 8), page("https://c.com/", "Bread", "supplies of flour", 7)];
        let r = search(&p, "that brass supplier I looked at last week");
        assert_eq!(r[0].url, "https://a.com/");
        assert!(!r.iter().any(|e| e.url == "https://b.com/"));
        assert!(search(&p, "the one I looked at").is_empty());
    }

    #[test]
    fn written_down_and_read_back() {
        let d = std::env::temp_dir().join(format!("pwb-mem-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        add(&d, page("https://a.com/#x", "A\nB", "one\n\ntwo", 5)).unwrap();
        add(&d, Entry { kept: true, note: "for the mill".into(), ..page("https://a.com/", "A", "", 9) }).unwrap();
        let v = all(&d);
        assert_eq!((v.len(), v[0].spent, v[0].kept, v[0].last, v[0].words.as_str(), v[0].note.as_str()), (1, 80, true, 9, "one\n\ntwo", "for the mill"));
        forget(&d, "../../x");
        forget(&d, &v[0].id());
        assert!(all(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn openings_and_ages() {
        let w = "Menu\n[3] Shop\nBrass is an alloy of [4] copper and zinc that is easy to machine and looks good. It resists corrosion in most air. Third sentence here.";
        assert!(opening(w).starts_with("Brass is an alloy of copper and zinc"));
        assert_eq!((ago(100, 100).as_str(), ago(0, 3600 * 5).as_str(), ago(0, 86_400 * 7).as_str()), ("just now", "5 hours ago", "7 days ago"));
    }
}
