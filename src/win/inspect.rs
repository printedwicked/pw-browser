//! Inspect mode: a second window listing every request this browser makes, where one can be read, changed and sent
//! again, or held on its way out and in. Opens with a short lesson on the owner's own site.

use super::ffi::*;
use super::wire::{self, Choice};
use super::{net, save, with};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering::SeqCst;

const LIST: i32 = 10;
const SENT: i32 = 11;
const ANSWER: i32 = 12;
const SEND: i32 = 13;
const DROP: i32 = 14;
const HOLD: i32 = 15;
const SITES: i32 = 16;
const SAVE: i32 = 17;
const CLEAR: i32 = 18;
const TITLE: i32 = 20;
const WORDS: i32 = 21;
const SHOW: i32 = 22;
const NEXT: i32 = 23;
const LESSON: i32 = 24;
const L_LIST: i32 = 30;
const L_SENT: i32 = 31;
const L_ANSWER: i32 = 32;
const L_SITES: i32 = 33;

struct State {
    dpi: f32,
    fonts: Vec<H>,
    pale: H,
    /// Ids behind the list's rows.
    rows: Vec<u64>,
    chosen: u64,
    /// Select the next hand-sent request when it lands.
    waiting: bool,
    held: bool,
    step: Option<usize>,
}

thread_local!(static S: RefCell<Option<State>> = const { RefCell::new(None) });
thread_local!(static REHEARSE: RefCell<Option<(usize, String)>> = const { RefCell::new(None) });

fn st<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    S.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

const NOWHERE: &str = "GET https://printedwicked.com/this-page-is-not-real\r\nAccept: text/html\r\n\r\n";

/// (title, words, what "Show me" does)
const STEPS: [(&str, &str, u8); 8] = [
    ("1 of 8.  Hello!", "When you open a page, your browser asks the site for things, and the site answers. This window lets you watch them talk. Press Show me and I'll open printedwicked.com.", 1),
    ("2 of 8.  The list", "See the list on the left? Each line is one thing the page asked for: the page, its styles, its pictures. 200 means \"here you go\". 404 means \"I don't have that\". Press Show me to pick the first one.", 2),
    ("3 of 8.  Two boxes", "The TOP box is what your browser SAID. The first line is the important one: GET means \"please give me\", then the address. The BOTTOM box is what your site ANSWERED. Scroll down in it and you'll see your page's code.", 2),
    ("4 of 8.  Change something", "Now the fun part. You can change what the browser says. Press Show me and I'll write a request for a page that isn't real. Look at the end of the first line in the top box.", 3),
    ("5 of 8.  Send it", "Press Show me (or the Send button) and watch the bottom box. Your site should say 404: \"I don't have that.\" You just asked your own site a question nobody asked before. That is the whole trick: change ONE thing, send, read the answer.", 4),
    ("6 of 8.  Hold a page", "Tick \"Hold my pages\" and the next page from your site stops here first, so you can change it before it goes. Press Show me. The top box turns into the waiting request. Then press Let it go.", 5),
    ("7 of 8.  Hold the answer", "The answer stops here too, before it's drawn. Find a word you know in the bottom box, change it, and press Let it go. Only YOUR screen changes, never the real site.", 6),
    ("8 of 8.  The one rule", "You can only send to sites on the My sites list at the bottom. Add a site only if it's yours, or if a bug bounty program says in writing that it's allowed. GET just looks. POST can change real things, so I'll ask you first. That's it. Have fun!", 0),
];

/// Walk the lesson by itself up to step `n`, then save a picture. For checking this window without a person.
pub fn rehearse(n: usize, path: &str) {
    REHEARSE.with(|r| *r.borrow_mut() = Some((n.clamp(1, STEPS.len()), path.to_string())));
}

/// Open the window, or bring it forward. `quiet` is for opening by itself on the owner's sites: it never takes the keyboard.
pub fn open(main: H, quiet: bool) {
    let old = wire::WATCHER.load(SeqCst) as H;
    unsafe {
        if !old.is_null() {
            if quiet {
                return;
            }
            ShowWindow(old, 9);
            SetForegroundWindow(old);
            return;
        }
        let inst = GetModuleHandleW(null());
        let class = wide("pwb-inspect");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 3,
            lpfnWndProc: window,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: super::icon(),
            hCursor: LoadCursorW(null_mut(), 32512 as *const u16),
            hbrBackground: 16 as H,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        });
        let dpi = GetDpiForWindow(main) as f32 / 96.0;
        // Bottom right of the screen, so the page stays in view behind it.
        let mut area = RECT::default();
        SystemParametersInfoW(0x30, 0, &mut area as *mut RECT as _, 0);
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        let (cw, ch) = (((1120.0 * dpi) as i32).min(aw * 3 / 5).max((760.0 * dpi) as i32), ((780.0 * dpi) as i32).min(ah * 4 / 5));
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("Inspect - pwb").as_ptr(), 0x02CF_0000, area.right - cw, area.bottom - ch, cw, ch, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        let make = |class: &str, text: &str, style: u32, ex: u32, id: i32| {
            CreateWindowExW(ex, wide(class).as_ptr(), wide(text).as_ptr(), 0x5000_0000 | style, 0, 0, 10, 10, hwnd, id as usize as H, inst, null())
        };
        let (edit, tab, scroll) = (0x0004 | 0x0040 | 0x1000, 0x0001_0000, 0x0020_0000);
        make("STATIC", "", 0, 0, TITLE);
        make("STATIC", "", 0, 0, WORDS);
        make("BUTTON", "Show me", tab, 0, SHOW);
        make("BUTTON", "Next", tab, 0, NEXT);
        make("STATIC", "Everything the browser asked for", 0, 0, L_LIST);
        make("LISTBOX", "", tab | scroll | 0x0001 | 0x0080 | 0x0100, 0x200, LIST);
        make("BUTTON", "Clear list", tab, 0, CLEAR);
        make("BUTTON", "Hold my pages", tab | 0x0003, 0, HOLD);
        make("STATIC", "What the browser said (you can change this)", 0, 0, L_SENT);
        make("EDIT", "", edit | tab | scroll, 0x200, SENT);
        make("BUTTON", "Send", tab, 0, SEND);
        make("BUTTON", "Drop it", tab, 0, DROP);
        make("STATIC", "What the site answered", 0, 0, L_ANSWER);
        make("EDIT", "", edit | tab | scroll | 0x0800, 0x200, ANSWER);
        make("STATIC", "My sites", 0, 0, L_SITES);
        make("EDIT", &wire::sites(), tab | 0x0080, 0x200, SITES);
        make("BUTTON", "Save list", tab, 0, SAVE);
        make("BUTTON", "Lesson", tab, 0, LESSON);
        for e in [SENT, ANSWER] {
            SendMessageW(GetDlgItem(hwnd, e), 0xC5, 4 << 20, 0);
        }
        let rehearsing = REHEARSE.with(|r| r.borrow().is_some());
        let first = rehearsing || wire::first_time();
        S.with(|s| {
            *s.borrow_mut() = Some(State { dpi, fonts: vec![], pale: CreateSolidBrush(0x00D9_EEFA), rows: vec![], chosen: 0, waiting: false, held: false, step: first.then_some(0) })
        });
        wire::WATCHER.store(hwnd as isize, SeqCst);
        arrange(hwnd, true);
        lesson(hwnd);
        refresh(hwnd);
        ShowWindow(hwnd, if rehearsing || quiet { 4 } else { 1 });
        if rehearsing {
            SetTimer(hwnd, 2, 3000, null());
        }
    }
}

unsafe fn text(h: H, id: i32) -> String {
    let e = GetDlgItem(h, id);
    let mut t = vec![0u16; GetWindowTextLengthW(e) as usize + 1];
    let n = GetWindowTextW(e, t.as_mut_ptr(), t.len() as i32);
    String::from_utf16_lossy(&t[..n as usize])
}

unsafe fn put(h: H, id: i32, s: &str) {
    // Edit boxes want \r\n.
    let s = s.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    SetWindowTextW(GetDlgItem(h, id), wide(&s).as_ptr());
}

unsafe fn arrange(h: H, new_fonts: bool) {
    let Some((dpi, step, held)) = st(|s| (s.dpi, s.step, s.held)) else { return };
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let k = |v: f32| (v * dpi).round() as i32;
    if new_fonts {
        let make = |px: f32, weight: i32, face: &str| {
            let mut l: LOGFONTW = std::mem::zeroed();
            l.lfHeight = -k(px);
            l.lfWeight = weight;
            l.lfQuality = 5;
            l.lfCharSet = 1;
            for (d, c) in l.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                *d = c;
            }
            CreateFontIndirectW(&l)
        };
        let fonts = vec![make(14.0, 400, "Segoe UI"), make(20.0, 600, "Segoe UI"), make(16.0, 400, "Segoe UI"), make(13.0, 400, "Consolas"), make(13.0, 600, "Segoe UI")];
        for (id, f) in [
            (TITLE, 1), (WORDS, 2), (SHOW, 2), (NEXT, 2), (LIST, 3), (SENT, 3), (ANSWER, 3), (SEND, 2), (DROP, 0), (HOLD, 0), (SITES, 0), (SAVE, 0), (CLEAR, 0), (LESSON, 0), (L_LIST, 4),
            (L_SENT, 4), (L_ANSWER, 4), (L_SITES, 4),
        ] {
            SendMessageW(GetDlgItem(h, id), 0x30, fonts[f] as usize, 1);
        }
        // Column stops, in quarters of a character.
        let stops = [22i32, 48];
        SendMessageW(GetDlgItem(h, LIST), 0x192, 2, stops.as_ptr() as isize);
        st(|s| {
            for f in s.fonts.drain(..) {
                DeleteObject(f);
            }
            s.fonts = fonts;
        });
    }
    let (w, hh, g) = (r.right, r.bottom, k(12.0));
    let at = |id: i32, x: i32, y: i32, cw: i32, ch: i32, show: bool| {
        let c = GetDlgItem(h, id);
        SetWindowPos(c, null_mut(), x, y, cw.max(1), ch.max(1), 0x14);
        ShowWindow(c, show as i32 * 5);
    };
    let on = step.is_some();
    let strip = if on { k(116.0) } else { 0 };
    let bw = k(110.0);
    at(TITLE, k(18.0), k(10.0), w - bw - k(50.0), k(28.0), on);
    at(WORDS, k(18.0), k(42.0), w - bw - k(50.0), k(70.0), on);
    at(SHOW, w - bw - g, k(18.0), bw, k(38.0), on && STEPS[step.unwrap_or(0)].2 != 0);
    at(NEXT, w - bw - g, k(62.0), bw, k(38.0), on);
    let top = strip + g;
    let bottom = hh - k(46.0);
    let lw = ((w as f32 * 0.38) as i32).max(k(260.0));
    at(L_LIST, g, top, lw, k(20.0), true);
    at(LIST, g, top + k(22.0), lw, bottom - top - k(22.0) - k(40.0), true);
    at(CLEAR, g, bottom - k(32.0), k(90.0), k(28.0), true);
    at(HOLD, g + k(104.0), bottom - k(32.0), lw - k(104.0), k(28.0), true);
    let (rx, rw) = (g + lw + g, w - lw - 3 * g);
    let sent_h = ((bottom - top) as f32 * 0.32) as i32;
    at(L_SENT, rx, top, rw, k(20.0), true);
    at(SENT, rx, top + k(22.0), rw, sent_h - k(22.0), true);
    let by = top + sent_h + k(8.0);
    at(SEND, rx, by, k(130.0), k(36.0), true);
    at(DROP, rx + k(140.0), by, k(90.0), k(36.0), held);
    at(L_ANSWER, rx, by + k(46.0), rw, k(20.0), true);
    at(ANSWER, rx, by + k(68.0), rw, bottom - by - k(72.0), true);
    at(L_SITES, g, bottom + k(12.0), k(64.0), k(22.0), true);
    at(SITES, g + k(66.0), bottom + k(8.0), w - k(66.0) - 2 * g - k(200.0), k(26.0), true);
    at(SAVE, w - g - k(190.0), bottom + k(7.0), k(90.0), k(28.0), true);
    at(LESSON, w - g - k(90.0), bottom + k(7.0), k(90.0), k(28.0), true);
    InvalidateRect(h, null(), 1);
}

unsafe fn lesson(h: H) {
    let Some(step) = st(|s| s.step) else { return };
    if let Some(i) = step {
        put(h, TITLE, STEPS[i].0);
        put(h, WORDS, STEPS[i].1);
        put(h, NEXT, if i + 1 == STEPS.len() { "Done" } else { "Next" });
    }
    put(h, LESSON, if step.is_some() { "Hide lesson" } else { "Lesson" });
    arrange(h, false);
}

/// Do what a lesson step describes.
unsafe fn show_me(h: H, what: u8) {
    match what {
        1 => {
            with(|b| b.open("https://printedwicked.com/"));
        }
        2 => {
            // The page itself, not one of its pictures.
            let id = wire::log().iter().find(|t| t.url.trim_end_matches('/') == "https://printedwicked.com" && !t.by_hand).map(|t| t.id);
            match id {
                Some(id) => choose(h, id),
                None => {
                    with(|b| b.open("https://printedwicked.com/"));
                }
            }
        }
        3 => {
            put(h, SENT, NOWHERE);
            put(h, ANSWER, "");
        }
        4 => {
            if !text(h, SENT).contains("printedwicked.com") {
                put(h, SENT, NOWHERE);
            }
            send(h);
        }
        5 => {
            SendMessageW(GetDlgItem(h, HOLD), 0xF1, 1, 0);
            wire::HOLD.store(true, SeqCst);
            with(|b| b.open("https://printedwicked.com/"));
        }
        6 => match wire::held() {
            Some(x) if !x.answer => decide(h, false),
            Some(_) => {}
            None => show_me(h, 5),
        },
        _ => {}
    }
}

fn row(t: &wire::Trade) -> String {
    let (host, path) = crate::url::split(&t.url).map_or(("", t.url.as_str()), |x| (x.1, x.2));
    let status = if t.status == 0 { "---".to_string() } else { t.status.to_string() };
    let path: String = if path.is_empty() { "/" } else { path }.chars().take(90).collect();
    format!("{status}\t{}{}\t{path}   ({host})", if t.by_hand { ">" } else { "" }, t.method)
}

/// Bring the list and the boxes in line with the log and with whatever is being held.
unsafe fn refresh(h: H) {
    let log = wire::log();
    let list = GetDlgItem(h, LIST);
    let (old, chosen, waiting) = match st(|s| (s.rows.clone(), s.chosen, s.waiting)) {
        Some(x) => x,
        None => return,
    };
    let ids: Vec<u64> = log.iter().map(|t| t.id).collect();
    if ids != old {
        SendMessageW(list, 0x0B, 0, 0);
        // Usually only new rows at the end.
        let grown = ids.starts_with(&old);
        if !grown {
            SendMessageW(list, 0x184, 0, 0);
        }
        for t in &log[if grown { old.len() } else { 0 }..] {
            SendMessageW(list, 0x180, 0, wide(&row(t)).as_ptr() as isize);
        }
        if let Some(i) = ids.iter().position(|i| *i == chosen) {
            SendMessageW(list, 0x186, i, 0);
        }
        SendMessageW(list, 0x0B, 1, 0);
        InvalidateRect(list, null(), 1);
        st(|s| s.rows = ids);
    }
    if waiting {
        if let Some(t) = log.iter().rev().find(|t| t.by_hand && t.id > chosen) {
            st(|s| s.waiting = false);
            choose(h, t.id);
            EnableWindow(GetDlgItem(h, SEND), 1);
        }
    }
    // Something new to hold, or nothing any more.
    let held = wire::held();
    let was = st(|s| std::mem::replace(&mut s.held, held.is_some())).unwrap_or(false);
    if let Some(x) = &held {
        let (id, label) = if x.answer { (ANSWER, "HOLDING the answer. Change it below, then press Let it go") } else { (SENT, "HOLDING this request. Change it if you like, then press Let it go") };
        put(h, id, &x.text);
        put(h, if x.answer { L_ANSWER } else { L_SENT }, label);
        if !x.answer {
            put(h, ANSWER, "Nothing yet. The request hasn't left.");
        }
        SendMessageW(GetDlgItem(h, ANSWER), 0xCF, !x.answer as usize, 0);
        put(h, SEND, "Let it go");
        EnableWindow(GetDlgItem(h, SEND), 1);
        SetForegroundWindow(h);
    } else if was {
        put(h, L_SENT, "What the browser said (you can change this)");
        put(h, L_ANSWER, "What the site answered");
        SendMessageW(GetDlgItem(h, ANSWER), 0xCF, 1, 0);
        put(h, SEND, "Send");
    }
    if was != held.is_some() {
        arrange(h, false);
    }
}

unsafe fn choose(h: H, id: u64) {
    let log = wire::log();
    let Some((i, t)) = log.iter().enumerate().find(|(_, t)| t.id == id) else { return };
    st(|s| s.chosen = id);
    SendMessageW(GetDlgItem(h, LIST), 0x186, i, 0);
    if wire::held().is_none() {
        put(h, SENT, &t.sent);
        put(h, ANSWER, &t.answer);
        put(h, L_ANSWER, &if t.status == 0 { "It didn't get an answer".to_string() } else { format!("What the site answered:  {} {}   ({} bytes, {} ms)", t.status, meaning(t.status), t.size, t.ms) });
    }
}

fn meaning(s: u32) -> &'static str {
    match s {
        200..=299 => "here you go",
        301 | 302 | 303 | 307 | 308 => "it moved, look over there",
        304 => "you already have it",
        400 => "I didn't understand that",
        401 => "sign in first",
        403 => "you're not allowed",
        404 => "I don't have that",
        405 => "not that way",
        429 => "slow down",
        500..=599 => "something broke on the site",
        _ => "",
    }
}

unsafe fn say(h: H, title: &str, words: &str, flags: u32) -> i32 {
    MessageBoxW(h, wide(words).as_ptr(), wide(title).as_ptr(), flags)
}

unsafe fn send(h: H) {
    let raw = match wire::read_request(&text(h, SENT)) {
        Ok(r) => r,
        Err(e) => {
            say(h, "Not quite", &e, 0x40);
            return;
        }
    };
    if !wire::mine(&raw.url) {
        let host = crate::url::split(&raw.url).map_or("That site", |x| x.1).to_string();
        say(h, "Not on your list", &format!("{host} isn't on your My sites list, so nothing was sent.\n\nAdd it at the bottom only if the site is yours, or a bug bounty program says in writing that it's in scope."), 0x30);
        return;
    }
    if !matches!(raw.method.as_str(), "GET" | "HEAD" | "OPTIONS") {
        let q = format!("This is a {} request to\n{}\n\nIt can change real things on the live site, like orders or listings. Send it?", raw.method, raw.url);
        if say(h, "Send for real?", &q, 0x04 | 0x30 | 0x100) != 6 {
            return;
        }
    }
    st(|s| s.waiting = true);
    EnableWindow(GetDlgItem(h, SEND), 0);
    put(h, ANSWER, "Waiting for the answer...");
    std::thread::spawn(move || {
        let _ = net::send(&raw.method, &raw.url, &raw.headers, raw.body.as_bytes(), None, net::NO_REDIRECTS);
    });
}

unsafe fn decide(h: H, drop: bool) {
    let Some(x) = wire::held() else { return };
    wire::decide(if drop { Choice::Drop } else { Choice::Go(text(h, if x.answer { ANSWER } else { SENT })) });
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    match m {
        // Size
        0x05 if w != 1 => arrange(h, false),
        0x02E0 => {
            st(|s| s.dpi = (w & 0xFFFF) as f32 / 96.0);
            let r = &*(l as *const RECT);
            SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, 0x14);
            arrange(h, true);
        }
        0x24 => {
            *(l as *mut POINT).add(3) = POINT { x: 760, y: 560 };
            return 0;
        }
        // Background, with the lesson strip in pale gold
        0x14 => {
            let mut r = RECT::default();
            GetClientRect(h, &mut r);
            FillRect(w as H, &r, 16 as H);
            if let Some((Some(_), dpi, pale)) = st(|s| (s.step, s.dpi, s.pale)) {
                r.bottom = (116.0 * dpi) as i32;
                FillRect(w as H, &r, pale);
            }
            return 1;
        }
        0x0138 => {
            let id = [TITLE, WORDS].into_iter().find(|i| GetDlgItem(h, *i) as isize == l);
            if let (Some(_), Some(pale)) = (id, st(|s| s.pale)) {
                SetBkColor(w as H, 0x00D9_EEFA);
                return pale as isize;
            }
        }
        // The log or the held message changed: settle once, not once per picture
        0x8003 => {
            SetTimer(h, 1, 60, null());
            return 0;
        }
        0x0113 if w == 1 => {
            KillTimer(h, 1);
            refresh(h);
            return 0;
        }
        0x0113 if w == 2 => {
            let Some((goal, path)) = REHEARSE.with(|r| r.borrow().clone()) else { return 0 };
            let now = st(|s| s.step).flatten().unwrap_or(0);
            if GetDlgItem(h, TITLE).is_null() {
                return 0;
            }
            let done = REHEARSE.with(|r| r.borrow().as_ref().map_or(false, |x| x.1.starts_with('*')));
            if done {
                KillTimer(h, 2);
                save(h, &path[1..]);
                wire::release_all();
                if let Some(main) = with(|b| b.hwnd) {
                    DestroyWindow(main);
                }
                return 0;
            }
            show_me(h, STEPS[now].2);
            if now + 1 >= goal {
                // One more beat for the result to arrive.
                REHEARSE.with(|r| *r.borrow_mut() = Some((goal, format!("*{path}"))));
            } else {
                SetTimer(h, 3, 2000, null());
            }
            return 0;
        }
        0x0113 if w == 3 => {
            KillTimer(h, 3);
            st(|s| s.step = s.step.map(|i| i + 1));
            lesson(h);
            return 0;
        }
        0x0111 => {
            let (id, code) = ((w & 0xFFFF) as i32, w >> 16);
            match (id, code) {
                (LIST, 1) => {
                    let i = SendMessageW(GetDlgItem(h, LIST), 0x188, 0, 0);
                    if let Some(Some(id)) = st(|s| s.rows.get(i as usize).copied()) {
                        choose(h, id);
                    }
                }
                (SEND, 0) => {
                    if wire::held().is_some() {
                        decide(h, false)
                    } else {
                        send(h)
                    }
                }
                (DROP, 0) => decide(h, true),
                (HOLD, 0) => {
                    if SendMessageW(GetDlgItem(h, HOLD), 0xF0, 0, 0) == 1 {
                        wire::HOLD.store(true, SeqCst);
                    } else {
                        wire::release_all();
                    }
                }
                (CLEAR, 0) => wire::clear(),
                (SAVE, 0) => {
                    wire::set_sites(&text(h, SITES), true);
                    put(h, SITES, &wire::sites());
                }
                (LESSON, 0) => {
                    st(|s| s.step = if s.step.is_some() { None } else { Some(0) });
                    lesson(h);
                }
                (SHOW, 0) => {
                    if let Some(Some(i)) = st(|s| s.step) {
                        show_me(h, STEPS[i].2);
                    }
                }
                (NEXT, 0) => {
                    st(|s| s.step = s.step.map(|i| i + 1).filter(|i| *i < STEPS.len()));
                    lesson(h);
                }
                _ => {}
            }
            return 0;
        }
        // Closed: nothing stays held
        0x02 => {
            wire::WATCHER.store(0, SeqCst);
            wire::release_all();
            S.with(|s| {
                if let Some(s) = s.borrow_mut().take() {
                    for f in s.fonts {
                        DeleteObject(f);
                    }
                    DeleteObject(s.pale);
                }
            });
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
