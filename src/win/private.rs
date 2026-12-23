//! Private mode: a home of its own with pins, a watch-later queue that has videos ready before they're wanted, and what
//! gets watched most. Everything is in one file encrypted by Windows for this account and shown only while the mode is
//! on. Nothing from it reaches the shelf, the digest, the request list, the archive or Claude.

use super::{archive, bench, brain, frames, grab, shelf, wire};
use crate::{memory, site, url};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;

pub static ON: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
static NOW: Mutex<String> = Mutex::new(String::new());
static ALL: Mutex<Option<Vec<Item>>> = Mutex::new(None);

pub fn on() -> bool {
    ON.load(SeqCst)
}

#[derive(Clone, Default)]
struct Item {
    /// `h` visited, `p` pinned, `w` waiting, `r` ready, `f` failed.
    kind: String,
    when: u64,
    /// Visits, or times played.
    n: u64,
    /// Seconds spent, or a video's length.
    secs: u64,
    url: String,
    title: String,
    /// A queued video's page, and then its file.
    from: String,
    file: String,
}

fn dir() -> PathBuf {
    wire::path().unwrap_or_else(std::env::temp_dir).join("p")
}

fn with<R>(f: impl FnOnce(&mut Vec<Item>) -> R) -> R {
    let mut l = ALL.lock().unwrap_or_else(|e| e.into_inner());
    let v = l.get_or_insert_with(|| {
        let text = std::fs::read(dir().join("p.bin")).ok().and_then(|b| archive::sealed(&b, true)).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned());
        text.lines()
            .filter_map(|l| {
                let p: Vec<&str> = l.split('\t').collect();
                let [kind, when, n, secs, url, title, from, file] = p[..] else { return None };
                Some(Item { kind: kind.into(), when: when.parse().ok()?, n: n.parse().ok()?, secs: secs.parse().ok()?, url: url.into(), title: title.into(), from: from.into(), file: file.into() })
            })
            .collect()
    });
    let r = f(v);
    // Old visits go first; pins and videos stay until removed.
    let mut visits = 0;
    v.retain(|i| i.kind != "h" || { visits += 1; visits <= 5000 });
    let c = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let text: String = v.iter().map(|i| format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", i.kind, i.when, i.n, i.secs, c(&i.url), c(&i.title), c(&i.from), c(&i.file))).collect();
    let _ = std::fs::create_dir_all(dir());
    if let Some(b) = archive::sealed(text.as_bytes(), false) {
        // Whole or not at all: a crash mustn't cost him the list.
        let t = dir().join("p.new");
        if std::fs::write(&t, b).is_ok() {
            let _ = std::fs::rename(&t, dir().join("p.bin"));
        }
    }
    r
}

pub fn visit(url: &str, title: &str, secs: u64) {
    with(|v| {
        let mut i = v.iter().position(|i| i.kind == "h" && i.url == url).map_or(Item { kind: "h".into(), url: url.into(), ..Item::default() }, |p| v.remove(p));
        i.when = shelf::now();
        i.n += (secs == 0) as u64;
        i.secs += secs;
        i.title = title.into();
        v.insert(0, i);
    });
}

pub fn pin(url: &str, title: &str) {
    with(|v| {
        if !v.iter().any(|i| i.kind == "p" && i.url == url) {
            v.push(Item { kind: "p".into(), when: shelf::now(), url: url.into(), title: title.into(), ..Item::default() });
        }
    });
}

/// Put a video, or a page with one on it, in line.
pub fn later(address: &str, page: &str, title: &str) {
    with(|v| {
        v.retain(|i| !(i.kind == "f" && i.url == address));
        if !v.iter().any(|i| "wr".contains(i.kind.as_str()) && i.url == address) {
            v.push(Item { kind: "w".into(), when: shelf::now(), url: address.into(), title: title.into(), from: page.into(), ..Item::default() });
        }
    });
    work();
}

/// Put every video page listed on this one in line. How many of them are new.
pub fn later_all(list: &[(String, String)]) -> usize {
    let new = with(|v| {
        let had: std::collections::HashSet<String> = v.iter().filter(|i| "wr".contains(i.kind.as_str())).map(|i| i.url.clone()).collect();
        let new: Vec<&(String, String)> = list.iter().filter(|l| !had.contains(&l.0)).collect();
        v.retain(|i| !(i.kind == "f" && new.iter().any(|l| l.0 == i.url)));
        v.extend(new.iter().map(|l| Item { kind: "w".into(), when: shelf::now(), url: l.0.clone(), title: l.1.clone(), ..Item::default() }));
        new.len()
    });
    work();
    new
}

/// Fetch what's waiting, one at a time, for as long as the mode is on. It picks up where it left off next time.
pub fn work() {
    if !on() || BUSY.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        while let Some(i) = on().then(|| with(|v| v.iter().find(|i| i.kind == "w").cloned())).flatten() {
            let r = fetch(&i);
            // Turned off half way: it stays in line.
            if !on() {
                break;
            }
            with(|v| {
                if let Some(x) = v.iter_mut().find(|x| x.kind == "w" && x.url == i.url) {
                    match r {
                        Ok((file, secs, title)) => {
                            (x.kind, x.file, x.secs) = ("r".into(), file, secs);
                            if x.title.is_empty() {
                                x.title = title;
                            }
                        }
                        Err(e) => (x.kind, x.file) = ("f".into(), e),
                    }
                }
            });
        }
        BUSY.store(false, SeqCst);
        if let Ok(mut n) = NOW.lock() {
            n.clear();
        }
    });
}

fn fetch(i: &Item) -> Result<(String, u64, String), String> {
    let film = !site::videos(&format!("\"{}\"", i.url), &i.url).is_empty();
    let (src, page, title) = if film {
        (i.url.clone(), i.from.clone(), i.title.clone())
    } else {
        let g = grab::got(&i.url, &i.url).filter(|g| g.status < 400).ok_or("The page wouldn't load.")?;
        let html = String::from_utf8_lossy(&g.body).into_owned();
        let d = crate::html::parse(&html);
        let title = d.find_tag("title").first().map(|&t| d.text_content(t).trim().to_string()).unwrap_or_default();
        let src = site::videos(&html, &g.url).into_iter().next().ok_or("No plain video file on that page.")?;
        (src, g.url, title)
    };
    let say = |s: String| {
        if let Ok(mut n) = NOW.lock() {
            *n = s;
        }
    };
    let file = grab::video_into(&src, &page, &dir(), &format!("{}-{:x}", &memory::id(&i.url)[..8], shelf::now()), &|s| say(s), &|| on())?;
    let secs = frames::strip(&file, 6).map_or(0, |(secs, strip)| {
        if let Some(b) = archive::sealed(&bench::bmp(&strip), false) {
            let _ = std::fs::write(file.with_extension("strip"), b);
        }
        secs
    });
    Ok((file.display().to_string(), secs, title))
}

/// The stills for a video, only while the mode is on.
pub fn strip(id: &str) -> Option<Vec<u8>> {
    if !on() {
        return None;
    }
    let f = with(|v| v.iter().find(|i| i.kind == "r" && memory::id(&i.url) == id).map(|i| i.file.clone()))?;
    archive::sealed(&std::fs::read(PathBuf::from(f).with_extension("strip")).ok()?, true)
}

pub fn page(arg: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if !on() {
        return None;
    }
    if let Some(id) = arg("play") {
        let f = with(|v| {
            v.iter_mut().find(|i| i.kind == "r" && memory::id(&i.url) == id).map(|i| {
                i.n += 1;
                i.when = shelf::now();
                i.file.clone()
            })
        });
        if let Some(f) = f.map(PathBuf::from).filter(|f| f.starts_with(dir()) && f.is_file()) {
            brain::play(&f);
        }
    }
    for (what, kinds) in [("unpin", "p"), ("drop", "wrf"), ("forget", "h")] {
        if let Some(id) = arg(what) {
            let gone = with(|v| {
                let gone: Vec<Item> = v.iter().filter(|i| kinds.contains(i.kind.as_str()) && memory::id(&i.url) == id).cloned().collect();
                v.retain(|i| !(kinds.contains(i.kind.as_str()) && memory::id(&i.url) == id));
                gone
            });
            for f in gone.iter().filter(|i| i.kind == "r").map(|i| PathBuf::from(&i.file)).filter(|f| f.starts_with(dir())) {
                let _ = std::fs::remove_file(f.with_extension("strip"));
                let _ = std::fs::remove_file(f);
            }
        }
    }
    if let Some(id) = arg("again") {
        with(|v| v.iter_mut().filter(|i| i.kind == "f" && memory::id(&i.url) == id).for_each(|i| i.kind = "w".into()));
        work();
    }
    let v = with(|v| v.clone());
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let name = |i: &Item| safe(memory::cut(if i.title.trim().is_empty() { &i.url } else { &i.title }, 90));
    let time = |s: u64| if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
    let mut h = String::from("<!doctype html><title>Private</title><style>body{margin:0;background:#101014;color:#c9c9d2;font-family:'Segoe UI',sans-serif}main{max-width:1000px;margin:34px auto;padding:0 28px}h2{font-weight:600;font-size:19px;margin:34px 0 10px;color:#e4e4ee}p{margin:0 0 10px;color:#85858f;line-height:1.6}a{color:#e4e4ee;text-decoration:none}.g{display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:10px}.g div{background:#1a1a21;border-radius:8px;padding:12px 14px}.g a{font-weight:600}.v{background:#1a1a21;border-radius:8px;padding:12px 14px;margin:0 0 12px}.v img{display:block;width:100%;margin:0 0 9px;border-radius:4px}.r{padding:7px 0;border-top:1px solid #26262e}span{display:block;color:#74747e;font-size:13px;margin-top:3px}span a{color:#8f8fa0;font-weight:normal}</style><main>");
    let find = arg("q").unwrap_or_default().to_lowercase();
    if !find.is_empty() {
        h.push_str(&format!("<h2>Matches for {}</h2>", safe(&find)));
        for i in v.iter().filter(|i| format!("{} {}", i.url, i.title).to_lowercase().contains(&find)).take(200) {
            h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{} &middot; {}</span></div>", safe(&i.url), name(i), safe(url::split(&i.url).map_or("", |x| x.1)), memory::ago(i.when, shelf::now())));
        }
        return Some(h + "<p><a href='about:private'>Back</a></p></main>");
    }
    h.push_str("<h2>Pinned</h2><div class=g>");
    for i in v.iter().filter(|i| i.kind == "p") {
        h.push_str(&format!("<div><a href=\"{}\">{}</a><span>{} &middot; <a href='about:private?unpin={}'>unpin</a></span></div>", safe(&i.url), name(i), safe(url::split(&i.url).map_or("", |x| x.1)), memory::id(&i.url)));
    }
    h.push_str("</div><p>Press Pin on a page to keep it here. Right-click a link or picture for Watch later.</p><h2>Ready to watch</h2>");
    let busy = NOW.lock().map(|n| n.clone()).unwrap_or_default();
    for i in v.iter().filter(|i| i.kind == "r") {
        let id = memory::id(&i.url);
        h.push_str(&format!("<div class=v><a href='about:private?play={id}'><img src='about:strip/{id}' alt=''>{}</a><span>{} &middot; watched {} time{} &middot; <a href='about:private?drop={id}'>delete</a></span></div>", name(i), time(i.secs), i.n, if i.n == 1 { "" } else { "s" }));
    }
    let wait = v.iter().filter(|i| i.kind == "w").count();
    h.push_str(&if wait > 0 { format!("<p>{wait} in line. {} <a href='about:private'>Refresh</a></p>", safe(&busy)) } else { "<p>Nothing in line.</p>".into() });
    for i in v.iter().filter(|i| i.kind == "w" || i.kind == "f") {
        let id = memory::id(&i.url);
        let state = if i.kind == "f" { format!("{} <a href='about:private?again={id}'>Try again</a>", safe(&i.file)) } else { "waiting".into() };
        h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{state} &middot; <a href='about:private?drop={id}'>remove</a></span></div>", safe(if i.from.is_empty() { &i.url } else { &i.from }), name(i)));
    }
    let mut films: Vec<&Item> = v.iter().filter(|i| i.kind == "r" && i.n > 0).collect();
    films.sort_by_key(|i| std::cmp::Reverse(i.n));
    if !films.is_empty() {
        h.push_str("<h2>Most watched</h2>");
        for i in films.iter().take(10) {
            h.push_str(&format!("<div class=r><a href='about:private?play={}'>{}</a><span>{} time{}</span></div>", memory::id(&i.url), name(i), i.n, if i.n == 1 { "" } else { "s" }));
        }
    }
    // Time by site, over every page of it.
    let mut sites: Vec<(String, u64, u64)> = vec![];
    for i in v.iter().filter(|i| i.kind == "h") {
        let s = url::split(&i.url).map_or("", |x| x.1).trim_start_matches("www.").to_string();
        match sites.iter_mut().find(|x| x.0 == s) {
            Some(x) => (x.1, x.2) = (x.1 + i.secs, x.2 + i.n),
            None => sites.push((s, i.secs, i.n)),
        }
    }
    sites.sort_by_key(|s| std::cmp::Reverse((s.1, s.2)));
    if !sites.is_empty() {
        h.push_str("<h2>Most time spent</h2>");
        for (s, secs, n) in sites.iter().take(10) {
            h.push_str(&format!("<div class=r><a href=\"https://{0}/\">{0}</a><span>{1} &middot; {n} page view{2}</span></div>", safe(s), time(*secs), if *n == 1 { "" } else { "s" }));
        }
    }
    h.push_str("<h2>History</h2><p>To search it, type <b>private</b> and a word in the address bar. Ctrl+Shift+H leaves this mode.</p>");
    for i in v.iter().filter(|i| i.kind == "h").take(100) {
        h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{} &middot; {} &middot; <a href='about:private?forget={}'>forget</a></span></div>", safe(&i.url), name(i), safe(url::split(&i.url).map_or("", |x| x.1)), memory::ago(i.when, shelf::now()), memory::id(&i.url)));
    }
    Some(h + "</main>")
}

/// `pwb check <video address>`: queue it, wait, and report, in a store of its own. Also tries the reading voice.
pub fn check(address: &str) -> i32 {
    let home = std::env::temp_dir().join("pwb-check");
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::create_dir_all(&home);
    std::env::set_var("PWB_HOME", &home);
    let wav = home.join("voice.wav");
    println!("voice: {:?}, {} bytes", super::speech::to_file("Here is your digest. Two pages today.", &wav), std::fs::metadata(&wav).map_or(0, |m| m.len()));
    println!("hello ready: {}", super::hello::ready());
    ON.store(true, SeqCst);
    pin("https://example.com/", "Example");
    visit("https://example.com/", "Example", 0);
    visit("https://example.com/", "Example", 65);
    later(address, address, "Test clip");
    for _ in 0..300 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if !BUSY.load(SeqCst) {
            break;
        }
    }
    // Read it back from the encrypted file, as the next start would.
    *ALL.lock().unwrap_or_else(|e| e.into_inner()) = None;
    for i in with(|v| v.clone()) {
        println!("{} n={} secs={} {} {}", i.kind, i.n, i.secs, i.title, i.file);
    }
    println!("stills: {} bytes", strip(&memory::id(address)).map_or(0, |b| b.len()));
    let raw = std::fs::read(dir().join("p.bin")).unwrap_or_default();
    println!("readable on disk: {}", raw.windows(7).any(|w| w == b"example"));
    println!("page: {} letters", page(&|_| None).map_or(0, |p| p.len()));
    if let Some(b) = strip(&memory::id(address)) {
        let _ = std::fs::write(home.join("strip.bmp"), b);
    }
    ON.store(false, SeqCst);
    println!("page when off: {}", page(&|_| None).is_some());
    0
}
