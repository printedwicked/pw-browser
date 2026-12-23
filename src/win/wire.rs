//! What Inspect mode records and holds: every request this browser makes, and the reply to it.
//!
//! Only this browser's own traffic passes through here, and only sites on the owner's list can be held or re-sent.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::SeqCst};
use std::sync::{Condvar, Mutex};

#[derive(Clone, Default)]
pub struct Trade {
    pub id: u64,
    pub method: String,
    pub url: String,
    pub sent: String,
    pub status: u32,
    pub answer: String,
    pub size: usize,
    pub ms: u128,
    /// Sent by hand from the Inspect window.
    pub by_hand: bool,
}

#[derive(Clone, PartialEq)]
pub enum Choice {
    Go(String),
    Drop,
}

#[derive(Clone)]
pub struct Held {
    pub answer: bool,
    pub text: String,
}

/// The Inspect window, told when something here changes.
pub static WATCHER: AtomicIsize = AtomicIsize::new(0);
pub static HOLD: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
static LOG: Mutex<VecDeque<Trade>> = Mutex::new(VecDeque::new());
static DESK: Mutex<(Option<Held>, Option<Choice>)> = Mutex::new((None, None));
static BELL: Condvar = Condvar::new();
static SITES: Mutex<Vec<String>> = Mutex::new(Vec::new());

const KEEP: usize = 500;
const BODY: usize = 200_000;

fn tell() {
    let w = WATCHER.load(SeqCst);
    if w != 0 {
        unsafe { super::ffi::PostMessageW(w as super::ffi::H, 0x8003, 0, 0) };
    }
}

pub fn record(mut t: Trade) -> u64 {
    t.id = NEXT.fetch_add(1, SeqCst);
    let id = t.id;
    if let Ok(mut l) = LOG.lock() {
        l.push_back(t);
        while l.len() > KEEP {
            l.pop_front();
        }
    }
    tell();
    id
}

pub fn log() -> Vec<Trade> {
    LOG.lock().map(|l| l.iter().cloned().collect()).unwrap_or_default()
}

pub fn clear() {
    if let Ok(mut l) = LOG.lock() {
        l.clear();
    }
    tell();
}

/// A reply's body as something a person can read.
pub fn readable(kind: &str, body: &[u8]) -> String {
    let texty = kind.is_empty() || ["text", "json", "xml", "javascript", "form"].iter().any(|k| kind.contains(k));
    if !texty || body.iter().take(400).any(|b| *b == 0) {
        return format!("[{} - {} bytes, not text]", if kind.is_empty() { "data" } else { kind }, body.len());
    }
    let mut end = body.len().min(BODY);
    while end < body.len() && end > 0 && body[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    let mut s = String::from_utf8_lossy(&body[..end]).into_owned();
    if end < body.len() {
        s.push_str(&format!("\n\n[{} more bytes not shown]", body.len() - end));
    }
    s
}

// ---- holding

/// Wait for the owner to let this message go. Returns None when it was dropped.
pub fn hold(answer: bool, text: String) -> Option<String> {
    if !HOLD.load(SeqCst) || WATCHER.load(SeqCst) == 0 {
        return Some(text);
    }
    let Ok(mut desk) = DESK.lock() else { return Some(text) };
    // One at a time.
    while desk.0.is_some() {
        desk = BELL.wait(desk).ok()?;
    }
    *desk = (Some(Held { answer, text: text.clone() }), None);
    tell();
    loop {
        if let Some(c) = desk.1.take() {
            desk.0 = None;
            BELL.notify_all();
            tell();
            return match c {
                Choice::Go(t) => Some(t),
                Choice::Drop => None,
            };
        }
        desk = BELL.wait(desk).ok()?;
    }
}

pub fn held() -> Option<Held> {
    DESK.lock().ok().and_then(|d| d.0.clone())
}

pub fn decide(c: Choice) {
    if let Ok(mut d) = DESK.lock() {
        if d.0.is_some() {
            d.1 = Some(c);
        }
    }
    BELL.notify_all();
}

/// Stop holding, and let whatever is waiting go unchanged.
pub fn release_all() {
    HOLD.store(false, SeqCst);
    if let Some(h) = held() {
        decide(Choice::Go(h.text));
    }
}

// ---- whose sites

const FIRST: &str = "printedwicked.com, brasslighter.com, standardcontraband.com";

pub fn path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("PWB_HOME") {
        return Some(p.into());
    }
    Some(std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("pwb"))
}

pub fn load_sites() -> String {
    let text = path().and_then(|p| std::fs::read_to_string(p.join("my-sites.txt")).ok()).unwrap_or_else(|| FIRST.into());
    set_sites(&text, false);
    sites()
}

pub fn sites() -> String {
    SITES.lock().map(|s| s.join(", ")).unwrap_or_default()
}

pub fn set_sites(text: &str, save: bool) {
    let list = tidy(text);
    if save {
        if let Some(p) = path() {
            let _ = std::fs::create_dir_all(&p);
            let _ = std::fs::write(p.join("my-sites.txt"), list.join(", "));
        }
    }
    if let Ok(mut s) = SITES.lock() {
        *s = list;
    }
}

fn tidy(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for w in text.split([',', ' ', ';', '\n', '\r', '\t']) {
        let w = w.trim().to_ascii_lowercase();
        let w = w.split_once("://").map_or(w.as_str(), |x| x.1).split(['/', ':']).next().unwrap_or("").trim_start_matches("*.").trim_start_matches("www.").to_string();
        // A bare ending such as "com" would match half the web.
        if w.contains('.') && !w.contains('*') && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// Is this address on one of the listed sites, or a subdomain of one?
pub fn mine(url: &str) -> bool {
    SITES.lock().map(|s| on_list(url, &s)).unwrap_or(false)
}

fn on_list(url: &str, list: &[String]) -> bool {
    let Some((_, host, _)) = crate::url::split(url) else { return false };
    let host = host.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    list.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// Has the lesson been shown on this computer?
pub fn lesson_seen() -> bool {
    path().map_or(true, |p| p.join("lesson-shown").exists())
}

/// First launch of Inspect: show the lesson once.
pub fn first_time() -> bool {
    let Some(p) = path() else { return true };
    let mark = p.join("lesson-shown");
    if mark.exists() {
        return false;
    }
    let _ = std::fs::create_dir_all(&p);
    let _ = std::fs::write(mark, "");
    true
}

// ---- a request as text

pub struct Raw {
    pub method: String,
    pub url: String,
    pub headers: String,
    pub body: String,
}

/// `METHOD address`, then headers, then an empty line, then the body.
pub fn read_request(text: &str) -> Result<Raw, String> {
    let text = text.replace("\r\n", "\n");
    let (head, body) = text.split_once("\n\n").unwrap_or((text.trim_end(), ""));
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("").trim();
    let (method, url) = first.split_once(' ').ok_or("The first line should look like: GET https://printedwicked.com/")?;
    let method = method.to_ascii_uppercase();
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err("The first word should be GET or POST.".into());
    }
    let url = url.trim().split(' ').next().unwrap_or("").to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("The address on the first line should start with https://".into());
    }
    let mut headers = String::new();
    for l in lines.filter(|l| !l.trim().is_empty()) {
        let Some((k, v)) = l.split_once(':') else { return Err(format!("This line needs a colon in it: {l}")) };
        // The network layer writes these two itself.
        if !matches!(k.trim().to_ascii_lowercase().as_str(), "host" | "content-length") {
            headers.push_str(&format!("{}: {}\r\n", k.trim(), v.trim()));
        }
    }
    Ok(Raw { method, url, headers, body: body.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_read_back() {
        let r = read_request("post https://a.com/x\r\nHost: a.com\r\nX-A:  1\r\n\r\na=b\r\n").unwrap();
        assert_eq!((r.method.as_str(), r.url.as_str(), r.headers.as_str(), r.body.as_str()), ("POST", "https://a.com/x", "X-A: 1\r\n", "a=b\n"));
        assert!(read_request("hello").is_err() && read_request("GET /x").is_err() && read_request("GET https://a.com\nnope").is_err());
    }

    #[test]
    fn only_listed_sites() {
        let l = tidy("https://www.PrintedWicked.com/shop, com; *.b.org");
        assert_eq!(l, ["printedwicked.com", "b.org"]);
        assert!(on_list("https://printedwicked.com/x", &l) && on_list("https://hub.printedwicked.com:8080/", &l));
        assert!(!on_list("https://notprintedwicked.com/", &l) && !on_list("https://printedwicked.com.evil.net/", &l));
        assert!(!on_list("https://printedwicked.com@evil.net/", &l) && !on_list("https://evil.net/printedwicked.com", &l));
    }
}
