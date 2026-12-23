//! Private mode: a home of its own with pins, a watch-later queue that has videos ready before they're wanted, and what
//! gets watched most. Everything is in one file encrypted by Windows for this account and shown only while the mode is
//! on. Nothing from it reaches the shelf, the digest, the request list or Claude. Its films go to PW Archive's locker
//! (encrypted, shown nowhere else) or stay on this computer, as chosen on its page.

use super::locker::{self, No};
use super::{archive, bench, brain, copies, frames, grab, relay, shelf, wire};
use crate::{memory, site, url};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;

pub static ON: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
static NOW: Mutex<String> = Mutex::new(String::new());
static ALL: Mutex<Option<Vec<Item>>> = Mutex::new(None);
/// What stands between here and the locker, in words for the page.
static TROUBLE: Mutex<String> = Mutex::new(String::new());
/// The copying was started since private mode came on.
pub static COPYING: AtomicBool = AtomicBool::new(false);
/// Something changed: don't sit out the wait.
static NUDGE: AtomicBool = AtomicBool::new(false);
/// When the archive last let this browser in; 0 if it hasn't since private mode was turned on.
pub static LET_IN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// How far the server is with each film: its name there, what it's doing, bytes, and what went wrong.
static THERE: Mutex<Vec<locker::Kept>> = Mutex::new(vec![]);

pub fn on() -> bool {
    ON.load(SeqCst)
}

#[derive(Clone, Default)]
struct Item {
    /// `h` visited, `p` pinned, `w` waiting, `r` ready here, `c` in the locker (`file` is its name there, `secs` its
    /// length once it's in), `m` here and on its way there (`from` is its name there), `f` failed; `s` a setting.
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

pub fn dir() -> PathBuf {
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
        let same = url::plain(address);
        if !v.iter().any(|i| "wrcm".contains(i.kind.as_str()) && url::plain(&i.url) == same) {
            v.push(Item { kind: "w".into(), when: shelf::now(), url: address.into(), title: title.into(), from: page.into(), ..Item::default() });
        }
    });
    work();
}

/// Put every video page listed on this one in line. How many of them are new.
pub fn later_all(list: &[(String, String)]) -> usize {
    let new = with(|v| {
        let mut had: std::collections::HashSet<String> = v.iter().filter(|i| "wrcm".contains(i.kind.as_str())).map(|i| url::plain(&i.url)).collect();
        let new: Vec<&(String, String)> = list.iter().filter(|l| had.insert(url::plain(&l.0))).collect();
        v.retain(|i| !(i.kind == "f" && new.iter().any(|l| l.0 == i.url)));
        v.extend(new.iter().map(|l| Item { kind: "w".into(), when: shelf::now(), url: l.0.clone(), title: l.1.clone(), ..Item::default() }));
        new.len()
    });
    work();
    new
}

/// Films stay on this computer, instead of going to the locker.
fn here() -> bool {
    with(|v| v.iter().any(|i| i.kind == "s" && i.url == "here"))
}

fn trouble(n: No) -> String {
    match n {
        No::Away => "PW Archive is locked, or the VPN is off. Unlock it at <a href='http://100.64.0.5:8392'>100.64.0.5:8392</a>; the line goes on by itself after that.".into(),
        No::Key => "PW Archive wants its passphrase. <a href='about:status?sign=in'>Sign in</a>".into(),
        No::Old => "PW Archive on the server doesn't have its locker yet.".into(),
        No::Said(s) => s.replace('<', "&lt;"),
    }
}
fn set_trouble(s: String) {
    if let Ok(mut t) = TROUBLE.lock() {
        *t = s;
    }
}

/// The passphrase box was answered.
pub fn signed_in(r: Result<bool, String>) {
    match r {
        Ok(true) => {
            set_trouble(String::new());
            LET_IN.store(shelf::now(), SeqCst);
            NUDGE.store(true, SeqCst);
            copies::go();
            work();
        }
        Ok(false) => set_trouble("That isn't the archive's passphrase. <a href='about:status?sign=in'>Try again</a>".into()),
        Err(e) => set_trouble(e),
    }
}

pub fn title(film: &str) -> Option<String> {
    let id = film.strip_prefix(&locker::address(""))?;
    with(|v| v.iter().find(|i| i.kind == "c" && i.file == id).map(|i| i.title.clone())).filter(|t| !t.is_empty())
}

/// See to what's waiting, one at a time, for as long as the mode is on. It picks up where it left off next time.
pub fn work() {
    if !on() || BUSY.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        while on() {
            let (next, going) = with(|v| {
                // The same video under a second address leaves the line.
                let mut had: std::collections::HashSet<String> = v.iter().filter(|i| "rcm".contains(i.kind.as_str())).map(|i| url::plain(&i.url)).collect();
                v.retain(|i| i.kind != "w" || had.insert(url::plain(&i.url)));
                (v.iter().find(|i| i.kind == "w").cloned(), v.iter().any(|i| i.kind == "m" || i.kind == "c" && i.secs == 0))
            });
            let away = !here();
            // With nothing to do it still asks once, so the page can say how the archive stands.
            if next.is_none() && !(away && (going || LET_IN.load(SeqCst) == 0)) {
                break;
            }
            let ok = !away || match locker::list() {
                Ok(l) => {
                    set_trouble(String::new());
                    LET_IN.store(shelf::now(), SeqCst);
                    arrived(l);
                    if !COPYING.swap(true, SeqCst) {
                        copies::go();
                    }
                    true
                }
                Err(n) => {
                    LET_IN.store(0, SeqCst);
                    set_trouble(trouble(n));
                    false
                }
            };
            match next.filter(|_| ok) {
                Some(i) if away => send(&i),
                Some(i) => take(&i),
                // The server is at it, or can't be reached: look again in a while.
                None => (0..20).take_while(|_| on() && !NUDGE.swap(false, SeqCst)).for_each(|_| std::thread::sleep(std::time::Duration::from_millis(500))),
            }
        }
        BUSY.store(false, SeqCst);
        if let Ok(mut n) = NOW.lock() {
            n.clear();
        }
    });
}

/// The films in the locker, by their names there.
pub fn films() -> Vec<String> {
    with(|v| v.iter().filter(|i| i.kind == "c" && i.secs > 0).map(|i| i.file.clone()).collect())
}

/// Are they copied to this computer too?
pub fn copying() -> bool {
    with(|v| !v.iter().any(|i| i.kind == "s" && i.url == "nocopies"))
}

/// Change an item still in line.
fn settle(url: &str, f: impl FnOnce(&mut Item)) {
    with(|v| {
        if let Some(x) = v.iter_mut().find(|x| x.kind == "w" && x.url == url) {
            f(x)
        }
    });
}

/// Fetch one to this computer.
fn take(i: &Item) {
    let r = fetch(i);
    // Turned off half way: it stays in line.
    if !on() {
        return;
    }
    settle(&i.url, |x| match r {
        Ok((file, secs, title)) => {
            (x.kind, x.file, x.secs) = ("r".into(), file, secs);
            if x.title.is_empty() {
                x.title = title;
            }
        }
        Err(e) => (x.kind, x.file) = ("f".into(), e),
    });
}

/// Find the film on its page, and have the server fetch it into the locker.
fn send(i: &Item) {
    let r = find(i).map_err(No::Said).and_then(|(film, page, title)| {
        let title = if i.title.is_empty() { title } else { i.title.clone() };
        locker::put(&memory::id(&i.url), &film, &page, &title).map(|id| (id, title))
    });
    match r {
        Ok((id, title)) => settle(&i.url, |x| (x.kind, x.file, x.title) = ("c".into(), id, title)),
        Err(No::Said(e)) => settle(&i.url, |x| (x.kind, x.file) = ("f".into(), e)),
        // Not this film's fault: it keeps its place.
        Err(n) => set_trouble(trouble(n)),
    }
    // Easy on the site: a page a second.
    std::thread::sleep(std::time::Duration::from_secs(1));
}

/// News from the server: what's in, what failed.
fn arrived(l: Vec<locker::Kept>) {
    let waiting = with(|v| v.iter().filter(|i| i.kind == "m" || i.kind == "c" && i.secs == 0).cloned().collect::<Vec<_>>());
    for i in waiting {
        let id = if i.kind == "m" { &i.from } else { &i.file };
        let Some(k) = l.iter().find(|k| k.id == *id) else { continue };
        let change = |f: &dyn Fn(&mut Item)| with(|v| if let Some(x) = v.iter_mut().find(|x| x.kind == i.kind && x.url == i.url) { f(x) });
        match k.status.as_str() {
            "done" if k.bytes > 0 => {
                let old = PathBuf::from(&i.file);
                let _ = std::fs::remove_file(picture(&i.url));
                let (secs, strip) = relay::address(&locker::address(id), "about:private").and_then(|a| frames::strip(std::path::Path::new(&a), 6)).map_or((i.secs.max(1), None), |(s, b)| (s.max(1), Some(b)));
                if let Some(b) = strip.and_then(|b| archive::sealed(&bench::bmp(&b), false)) {
                    let _ = std::fs::write(picture(&i.url), b);
                }
                // One that's being moved stays here too until the copy there has been read back.
                if i.kind == "m" && !picture(&i.url).is_file() {
                    continue;
                }
                change(&|x| (x.kind, x.file, x.from, x.secs) = ("c".into(), k.id.clone(), String::new(), secs));
                copies::go();
                if i.kind == "m" && old.starts_with(dir()) {
                    let _ = std::fs::remove_file(old.with_extension("strip"));
                    let _ = std::fs::remove_file(old);
                }
            }
            "failed" if i.kind == "m" => change(&|x| (x.kind, x.from) = ("r".into(), String::new())),
            "failed" => change(&|x| (x.kind, x.file) = ("f".into(), k.error.clone())),
            _ => {}
        }
    }
    if let Ok(mut t) = THERE.lock() {
        *t = l;
    }
}

/// Where the stills of a film in the locker are kept.
fn picture(url: &str) -> PathBuf {
    dir().join(format!("{}.strip", memory::id(url)))
}

/// Start films saved here on their way to the locker.
fn move_all() {
    std::thread::spawn(|| {
        for i in with(|v| v.iter().filter(|i| i.kind == "r").cloned().collect::<Vec<_>>()) {
            let Ok((film, page, title)) = find(&i) else { continue };
            let title = if i.title.is_empty() { title } else { i.title.clone() };
            match locker::put(&memory::id(&i.url), &film, &page, &title) {
                Ok(id) => with(|v| if let Some(x) = v.iter_mut().find(|x| x.kind == "r" && x.url == i.url) { (x.kind, x.from) = ("m".into(), id) }),
                Err(No::Said(_)) => {}
                Err(n) => return set_trouble(trouble(n)),
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        work();
    });
}

/// The film itself, the page it's on, and that page's title.
fn find(i: &Item) -> Result<(String, String, String), String> {
    if !site::videos(&format!("\"{}\"", i.url), &i.url).is_empty() {
        return Ok((i.url.clone(), i.from.clone(), i.title.clone()));
    }
    let g = grab::got(&i.url, &i.url).filter(|g| g.status < 400).ok_or("The page wouldn't load.")?;
    let html = String::from_utf8_lossy(&g.body).into_owned();
    let d = crate::html::parse(&html);
    let title = d.find_tag("title").first().map(|&t| d.text_content(t).trim().to_string()).unwrap_or_default();
    let src = site::videos(&html, &g.url).into_iter().next().ok_or("No plain video file on that page.")?;
    Ok((src, g.url, title))
}

fn fetch(i: &Item) -> Result<(String, u64, String), String> {
    let (src, page, title) = find(i)?;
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
    let f = with(|v| v.iter().find(|i| "rmc".contains(i.kind.as_str()) && memory::id(&i.url) == id).map(|i| if i.kind == "c" { picture(&i.url) } else { PathBuf::from(&i.file).with_extension("strip") }))?;
    archive::sealed(&std::fs::read(f).ok()?, true)
}

/// A new tab in this mode gives nothing away: no names, no sites, no word of the mode itself.
pub fn blank() -> Option<String> {
    on().then(|| "<!doctype html><title>New tab</title><style>body{margin:0;background:#101014}a{position:absolute;left:18px;top:14px;color:#3c3c46;font:13px 'Segoe UI',sans-serif;text-decoration:none}a:hover{color:#9a9aa6}</style><a href='about:status'>Status</a>".into())
}

/// Everything this mode keeps, and how it stands: `about:status`.
pub fn page(arg: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if !on() {
        return None;
    }
    if let Some(id) = arg("play") {
        let f = with(|v| {
            v.iter_mut().find(|i| (i.kind == "r" || i.kind == "m") && memory::id(&i.url) == id).map(|i| {
                i.n += 1;
                i.when = shelf::now();
                i.file.clone()
            })
        });
        if let Some(f) = f.map(PathBuf::from).filter(|f| f.starts_with(dir()) && f.is_file()) {
            brain::play(&f);
        }
    }
    for (what, kinds) in [("unpin", "p"), ("drop", "wrfcm"), ("forget", "h")] {
        if let Some(id) = arg(what) {
            let gone = with(|v| {
                let gone: Vec<Item> = v.iter().filter(|i| kinds.contains(i.kind.as_str()) && memory::id(&i.url) == id).cloned().collect();
                v.retain(|i| !(kinds.contains(i.kind.as_str()) && memory::id(&i.url) == id));
                gone
            });
            for i in gone.iter().filter(|i| i.kind == "c" || i.kind == "m") {
                let _ = std::fs::remove_file(picture(&i.url));
                copies::drop(if i.kind == "c" { &i.file } else { &i.from });
                if !locker::drop(if i.kind == "c" { &i.file } else { &i.from }) {
                    // Still there: it stays on the list, so it can be deleted when the archive can be reached.
                    with(|v| v.push(i.clone()));
                    set_trouble("The archive couldn't be reached, so that film wasn't deleted.".into());
                }
            }
            for f in gone.iter().filter(|i| i.kind == "r" || i.kind == "m" && !with(|v| v.iter().any(|x| x.url == i.url))).map(|i| PathBuf::from(&i.file)).filter(|f| f.starts_with(dir())) {
                let _ = std::fs::remove_file(f.with_extension("strip"));
                let _ = std::fs::remove_file(f);
            }
        }
    }
    if let Some(id) = arg("again") {
        with(|v| v.iter_mut().filter(|i| i.kind == "f" && memory::id(&i.url) == id).for_each(|i| i.kind = "w".into()));
        work();
    }
    if let Some(c) = arg("copies") {
        with(|v| {
            v.retain(|i| i.kind != "s" || i.url != "nocopies");
            if c == "off" {
                v.push(Item { kind: "s".into(), url: "nocopies".into(), ..Item::default() });
            }
        });
        if c == "off" { copies::clear() } else { copies::go() }
    }
    if let Some(p) = arg("keep") {
        with(|v| {
            v.retain(|i| i.kind != "s" || i.url != "here");
            if p == "here" {
                v.push(Item { kind: "s".into(), url: "here".into(), ..Item::default() });
            }
        });
        set_trouble(String::new());
        work();
    }
    if arg("move").is_some() && !here() {
        move_all();
    }
    let v = with(|v| v.clone());
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let name = |i: &Item| safe(memory::cut(if i.title.trim().is_empty() { &i.url } else { &i.title }, 90));
    let time = |s: u64| if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
    let mut h = String::from("<!doctype html><title>Status</title><style>body{margin:0;background:#101014;color:#c9c9d2;font-family:'Segoe UI',sans-serif}main{max-width:1000px;margin:34px auto;padding:0 28px}h2{font-weight:600;font-size:19px;margin:34px 0 10px;color:#e4e4ee}p{margin:0 0 10px;color:#85858f;line-height:1.6}a{color:#e4e4ee;text-decoration:none}.g{display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:10px}.g div{background:#1a1a21;border-radius:8px;padding:12px 14px}.g a{font-weight:600}.v{background:#1a1a21;border-radius:8px;padding:12px 14px;margin:0 0 12px}.v img{display:block;width:100%;margin:0 0 9px;border-radius:4px}.r{padding:7px 0;border-top:1px solid #26262e}span{display:block;color:#74747e;font-size:13px;margin-top:3px}span a{color:#8f8fa0;font-weight:normal}</style><main>");
    let find = arg("q").unwrap_or_default().to_lowercase();
    if !find.is_empty() {
        h.push_str(&format!("<h2>Matches for {}</h2>", safe(&find)));
        for i in v.iter().filter(|i| format!("{} {}", i.url, i.title).to_lowercase().contains(&find)).take(200) {
            h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{} &middot; {}</span></div>", safe(&i.url), name(i), safe(url::split(&i.url).map_or("", |x| x.1)), memory::ago(i.when, shelf::now())));
        }
        return Some(h + "<p><a href='about:status'>Back</a></p></main>");
    }
    h.push_str("<h2>Pinned</h2><div class=g>");
    for i in v.iter().filter(|i| i.kind == "p") {
        h.push_str(&format!("<div><a href=\"{}\">{}</a><span>{} &middot; <a href='about:status?unpin={}'>unpin</a></span></div>", safe(&i.url), name(i), safe(url::split(&i.url).map_or("", |x| x.1)), memory::id(&i.url)));
    }
    h.push_str("</div><p>Press Pin on a page to keep it here. Right-click a link or picture for Watch later.</p><h2>Ready to watch</h2>");
    let busy = NOW.lock().map(|n| n.clone()).unwrap_or_default();
    let (count, here) = (|k: &str| v.iter().filter(|i| i.kind == k).count(), here());
    h.push_str(&if here {
        "<p>New videos are saved on this computer. <a href='about:status?keep=locker'>Keep them in the PW Archive locker instead</a></p>".to_string()
    } else {
        format!("<p>New videos go to your PW Archive locker: encrypted storage, played from there. <a href='about:status?keep=here'>Save on this computer instead</a>{}</p>", if count("r") > 0 { format!(" &middot; <a href='about:status?move=all'>Move the {} saved here to the locker</a>", count("r")) } else { String::new() })
    });
    let bad = TROUBLE.lock().map(|t| t.clone()).unwrap_or_default();
    let ok = LET_IN.load(SeqCst);
    if !here {
        h.push_str(&if !bad.is_empty() {
            format!("<p style='color:#e6a45c'><b>Archive: not connected.</b> {bad}</p>")
        } else if ok > 0 {
            format!("<p style='color:#8fcf9a'><b>Archive: unlocked, and this browser is signed in.</b> Checked {}.</p>", memory::ago(ok, shelf::now()))
        } else {
            "<p style='color:#e6a45c'><b>Archive: not checked yet.</b> <a href='about:status'>Refresh</a> in a few seconds.</p>".into()
        });
        h.push_str(&format!("<p>{}</p>", copies::line()));
    }
    for i in v.iter().filter(|i| i.kind == "c" && i.secs > 0) {
        let id = memory::id(&i.url);
        h.push_str(&format!("<div class=v><a href='{}'><img src='about:strip/{id}' alt=''>{}</a><span>{} &middot; in the locker &middot; <a href='about:status?drop={id}'>delete</a></span></div>", locker::address(&i.file), name(i), if i.secs > 1 { time(i.secs) } else { "ready".into() }));
    }
    let there = THERE.lock().map(|t| t.clone()).unwrap_or_default();
    let coming: Vec<&Item> = v.iter().filter(|i| i.kind == "c" && i.secs == 0).collect();
    if !coming.is_empty() || count("m") > 0 {
        h.push_str(&format!("<p>{} on the way to the locker. The server fetches them itself, so this can be closed. <a href='about:status'>Refresh</a></p>", coming.len() + count("m")));
    }
    for i in coming {
        let k = there.iter().find(|k| k.id == i.file);
        let state = match k { Some(k) if k.status == "running" => format!("arriving, {}", site::weight(k.bytes)), _ => "in line at the server".into() };
        h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{state} &middot; <a href='about:status?drop={}'>remove</a></span></div>", safe(&i.url), name(i), memory::id(&i.url)));
    }
    for i in v.iter().filter(|i| i.kind == "r" || i.kind == "m") {
        let id = memory::id(&i.url);
        h.push_str(&format!("<div class=v><a href='about:status?play={id}'><img src='about:strip/{id}' alt=''>{}</a><span>{} &middot; watched {} time{} &middot; <a href='about:status?drop={id}'>delete</a></span></div>", name(i), time(i.secs), i.n, if i.n == 1 { "" } else { "s" }));
    }
    let wait = v.iter().filter(|i| i.kind == "w").count();
    h.push_str(&if wait > 0 { format!("<p>{wait} in line. {} <a href='about:status'>Refresh</a></p>", safe(&busy)) } else { "<p>Nothing in line.</p>".into() });
    for i in v.iter().filter(|i| i.kind == "w" || i.kind == "f") {
        let id = memory::id(&i.url);
        let state = if i.kind == "f" { format!("{} <a href='about:status?again={id}'>Try again</a>", safe(&i.file)) } else { "waiting".into() };
        h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{state} &middot; <a href='about:status?drop={id}'>remove</a></span></div>", safe(if i.from.is_empty() { &i.url } else { &i.from }), name(i)));
    }
    let mut films: Vec<&Item> = v.iter().filter(|i| (i.kind == "r" || i.kind == "m") && i.n > 0).collect();
    films.sort_by_key(|i| std::cmp::Reverse(i.n));
    if !films.is_empty() {
        h.push_str("<h2>Most watched</h2>");
        for i in films.iter().take(10) {
            h.push_str(&format!("<div class=r><a href='about:status?play={}'>{}</a><span>{} time{}</span></div>", memory::id(&i.url), name(i), i.n, if i.n == 1 { "" } else { "s" }));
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
        h.push_str(&format!("<div class=r><a href=\"{}\">{}</a><span>{} &middot; {} &middot; <a href='about:status?forget={}'>forget</a></span></div>", safe(&i.url), name(i), safe(url::split(&i.url).map_or("", |x| x.1)), memory::ago(i.when, shelf::now()), memory::id(&i.url)));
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
    with(|v| v.push(Item { kind: "s".into(), url: "here".into(), ..Item::default() }));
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
    // With a test archive: move that one there, add another, play a piece of it, and delete both.
    if let Ok(key) = std::env::var("PWB_ARCHIVE_KEY") {
        let show = |what: &str| {
            println!("-- {what}");
            for i in with(|v| v.clone()).iter().filter(|i| i.kind != "h" && i.kind != "p") {
                println!("   {} secs={} file={} from={} stills={}", i.kind, i.secs, i.file, i.from, strip(&memory::id(&i.url)).map_or(0, |b| b.len()));
            }
            println!("   trouble: {}", TROUBLE.lock().map(|t| t.clone()).unwrap_or_default());
        };
        let wait = |done: &dyn Fn(&[Item]) -> bool| (0..120).take_while(|_| !with(|v| done(v))).for_each(|_| std::thread::sleep(std::time::Duration::from_millis(500)));
        let old = with(|v| v.iter().find(|i| i.kind == "r").map(|i| i.file.clone())).unwrap_or_default();
        with(|v| v.retain(|i| i.kind != "s"));
        later_all(&[(format!("{address}?second"), "Second".into())]);
        std::thread::sleep(std::time::Duration::from_secs(2));
        show("not signed in");
        signed_in(archive::sign_in(&key));
        page(&|k| (k == "move").then(|| "all".into()));
        wait(&|v| v.iter().filter(|i| i.kind == "c" && i.secs > 0).count() == 2);
        show("signed in, moved and added");
        println!("   copy here gone: {}", !std::path::Path::new(&old).exists());
        if let Some(i) = with(|v| v.iter().find(|i| i.kind == "c").cloned()) {
            let film = locker::address(&i.file);
            println!("   title: {:?}; frame through the player's door: {:?}", title(&film), frames::still(&film, "about:private", 0.5, 360).map(|b| (b.w, b.h)));
            // The kept opening and what comes after it must join without a seam.
            let whole = super::net::exchange("GET", &film, &locker::sign(&film), b"", None, archive::OFF, &mut String::new()).map(|r| r.body).unwrap_or_default();
            for _ in 0..200 {
                if copies::Copy::at(&i.file).is_some_and(|c| c.whole()) { break }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            println!("   copied here whole: {:?}; {}", copies::Copy::at(&i.file).map(|c| (c.total, c.whole())), copies::line());
            let raw = std::fs::read(dir().join(format!("{}.film", i.file))).unwrap_or_default();
            println!("   copy readable on disk: {}", raw.windows(4).any(|w| w == b"moov" || w == b"ftyp"));
            let (n, h, f) = (whole.len() as u64, copies::PIECE, 5 * copies::PIECE);
            let door = relay::address(&film, "about:private").unwrap_or_default();
            for (a, z) in [(0, n - 1), (0, 99), (h - 5, h + 5), (h, h + 9), (h + 1000, h + 2000), (f, n - 1), (f - 3, f + 3), (n - 7, n - 1)] {
                let z = z.min(n - 1);
                if a > z { continue }
                let r = super::net::exchange("GET", &door, &format!("Range: bytes={a}-{z}\r\n"), b"", None, archive::OFF, &mut String::new());
                println!("   {a}-{z}: {}", r.is_ok_and(|r| r.status == 206 && r.body == whole[a as usize..=z as usize]));
            }
            let clock = std::time::Instant::now();
            let _ = frames::still(&film, "about:private", 0.0, 360);
            println!("   first picture after {} ms", clock.elapsed().as_millis());
            let bare = super::net::exchange("GET", &film, "", b"", None, archive::OFF, &mut String::new()).map(|r| r.status);
            println!("   without the sign-in: {bare:?}");
        }
        for i in with(|v| v.clone()).iter().filter(|i| i.kind == "c") {
            page(&|k| (k == "drop").then(|| memory::id(&i.url)));
        }
        show("deleted");
        println!("   left on the server: {:?}", locker::list().map(|l| l.len()).ok());
    }
    ON.store(false, SeqCst);
    println!("page when off: {}", page(&|_| None).is_some());
    0
}
